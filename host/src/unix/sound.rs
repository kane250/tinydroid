//! The speaker through ALSA: pieces of 20 ms go to it as they come. libasound is loaded with
//! the first sound and does not cost anything before. What blocks is the speaker itself:
//! a piece is written when it has room for it, so this paces the device like a phone does.
//! (What the browser did with Web Audio.)
use std::ffi::{c_char, c_void, CString};
use libc::c_int;
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use std::time::{Duration, Instant};

const FRAMES: usize = 960;
type P = *mut c_void;

extern "C" { fn dlopen(n: *const c_char, f: i32) -> P; fn dlsym(h: P, n: *const c_char) -> P; }

struct As {
    open: unsafe extern "C" fn(*mut P, *const c_char, c_int, c_int) -> c_int,
    hw_malloc: unsafe extern "C" fn(*mut P) -> c_int,
    hw_free: unsafe extern "C" fn(P) -> c_int,
    hw_any: unsafe extern "C" fn(P, P) -> c_int,
    hw_params: unsafe extern "C" fn(P, P) -> c_int,
    hw_set_access: unsafe extern "C" fn(P, P, c_int) -> c_int,
    hw_set_format: unsafe extern "C" fn(P, P, c_int) -> c_int,
    hw_set_channels: unsafe extern "C" fn(P, P, c_int) -> c_int,
    hw_set_rate: unsafe extern "C" fn(P, P, *mut u32, c_int) -> c_int,
    hw_set_periods: unsafe extern "C" fn(P, P, *mut c_int, c_int) -> c_int,
    hw_set_period_size: unsafe extern "C" fn(P, P, *mut u32, c_int) -> c_int,
    hw_prepare: unsafe extern "C" fn(P, P) -> c_int,
    writei: unsafe extern "C" fn(P, *const c_void, u32) -> isize,
    recover: unsafe extern "C" fn(P, c_int, c_int) -> c_int,
    drain: unsafe extern "C" fn(P) -> c_int,
    close: unsafe extern "C" fn(P) -> c_int,
}
static mut AS_: Option<As> = None;

/// Functions of libasound, once
unsafe fn asound() -> Result<&'static As, &'static str> {
    if AS_.is_some() { return Ok(AS_.as_ref().unwrap()); }
    let a = CString::new("libasound.so.2").unwrap();
    let h = dlopen(a.as_ptr(), 2 | 256);
    if h.is_null() { return Err("no libasound.so.2 here"); }
    let s = |n: &str| CString::new(n).unwrap().as_ptr();
    macro_rules! f { ($n:literal) => { { let p = dlsym(h, s($n)); if p.is_null() { return Err("libasound has no function"); } std::mem::transmute(p) } } }
    AS_ = Some(As {
        open: f!("snd_pcm_open"), hw_malloc: f!("snd_pcm_hw_params_malloc"), hw_free: f!("snd_pcm_hw_params_free"),
        hw_any: f!("snd_pcm_hw_params_any"), hw_params: f!("snd_pcm_hw_params"), hw_set_access: f!("snd_pcm_hw_params_set_access"),
        hw_set_format: f!("snd_pcm_hw_params_set_format"), hw_set_channels: f!("snd_pcm_hw_params_set_channels"), hw_set_rate: f!("snd_pcm_hw_params_set_rate_near"),
        hw_set_periods: f!("snd_pcm_hw_params_set_periods_near"), hw_set_period_size: f!("snd_pcm_hw_params_set_period_size_near"), hw_prepare: f!("snd_pcm_prepare"),
        writei: f!("snd_pcm_writei"), recover: f!("snd_pcm_recover"), drain: f!("snd_pcm_drain"), close: f!("snd_pcm_close"),
    });
    Ok(AS_.as_ref().unwrap())
}

static mut H: P = std::ptr::null_mut();
static mut HW: P = std::ptr::null_mut();
/// 0: nobody, 1: being opened, 2: there, 3: there is none
static STEP: AtomicU32 = AtomicU32::new(0);
static mut LEFT: Vec<i16> = Vec::new();
static mut AGAIN: Option<Instant> = None;
static mut COUNT: usize = 0;
static mut MOVED: Option<Instant> = None;
static mut QUIET: u32 = 0;

/// Begin to open it. False: there is nothing to do it with.
unsafe fn open() -> bool {
    let a = match asound() { Ok(a) => a, Err(_) => return false };
    let dev = CString::new("default").unwrap();
    let mut pcm: P = std::ptr::null_mut();
    if (a.open)(&mut pcm, dev.as_ptr(), 0, 0) != 0 || pcm.is_null() { return false; }
    let mut hw: P = std::ptr::null_mut();
    if (a.hw_malloc)(&mut hw) != 0 || hw.is_null() { return false; }
    if (a.hw_any)(pcm, hw) != 0 { (a.hw_free)(hw); return false; }
    // 48 kHz, two channels, signed 16 little endian, interleaved, eight periods of 20 ms
    if (a.hw_set_access)(pcm, hw, 3) != 0 { fail(&a, pcm, hw); return false; }
    if (a.hw_set_format)(pcm, hw, 2) != 0 { fail(&a, pcm, hw); return false; }
    if (a.hw_set_channels)(pcm, hw, 2) != 0 { fail(&a, pcm, hw); return false; }
    let mut rate: u32 = 48000;
    if (a.hw_set_rate)(pcm, hw, &mut rate, 0) != 0 { fail(&a, pcm, hw); return false; }
    let mut periods: c_int = 8;
    if (a.hw_set_periods)(pcm, hw, &mut periods, 0) != 0 { fail(&a, pcm, hw); return false; }
    let mut size: u32 = FRAMES as u32;
    if (a.hw_set_period_size)(pcm, hw, &mut size, 0) != 0 { fail(&a, pcm, hw); return false; }
    if (a.hw_params)(pcm, hw) != 0 { fail(&a, pcm, hw); return false; }
    if (a.hw_prepare)(pcm, hw) != 0 { fail(&a, pcm, hw); return false; }
    H = pcm;
    HW = hw;
    STEP.store(2, SeqCst);
    true
}
unsafe fn fail(a: &As, pcm: P, hw: P) { (a.close)(pcm); (a.hw_free)(hw); }

/// Write one piece; false: the speaker is gone
unsafe fn piece(d: &[i16]) -> bool {
    let a = match AS_.as_ref() { Some(a) => a, None => return false };
    let r = (a.writei)(H, d.as_ptr() as *const c_void, (d.len() / 2) as u32);
    if r < 0 {
        // a piece that was missed: put it back and go on
        if (a.recover)(H, (-r) as c_int, 1) != 0 { return false; }
        let r = (a.writei)(H, d.as_ptr() as *const c_void, (d.len() / 2) as u32);
        r as usize == d.len() / 2
    } else { r as usize == d.len() / 2 }
}

/// 48 kHz, left and right in turn
#[allow(static_mut_refs)]
pub fn play(pcm: &[i16]) {
    unsafe {
        let silent = pcm.iter().all(|v| *v == 0);
        if STEP.load(SeqCst) == 0 {
            let none = if silent || AGAIN.map_or(false, |t| t > Instant::now()) { true } else { open() };
            if none { STEP.store(3, SeqCst); AGAIN = Some(Instant::now() + Duration::from_secs(5)); return; }
        }
        if H.is_null() { return; }
        COUNT += pcm.len() / FRAMES;
        MOVED = Some(Instant::now());
        QUIET = if silent { QUIET + pcm.len() as u32 / 2 } else { 0 };
        if QUIET > 48000 * 5 { LEFT.clear(); close_all(); return; }
        LEFT.extend_from_slice(pcm);
        // what the speaker takes now; a piece that is written when it has room for it
        while LEFT.len() >= FRAMES * 2 {
            if !piece(&LEFT[..FRAMES * 2]) { close_all(); AGAIN = Some(Instant::now() + Duration::from_secs(1)); return; }
            LEFT.drain(..FRAMES * 2);
        }
        // too far ahead of the speaker
        let much = FRAMES * 2 * 6;
        if LEFT.len() > much { let n = (LEFT.len() - much) & !1; LEFT.drain(..n); }
    }
}

unsafe fn close_all() {
    if H.is_null() { return; }
    let a = match AS_.as_ref() { Some(a) => a, None => return };
    (a.drain)(H);
    (a.close)(H);
    if !HW.is_null() { (a.hw_free)(HW); }
    H = std::ptr::null_mut();
    HW = std::ptr::null_mut();
    LEFT.clear();
    STEP.store(0, SeqCst);
}

/// Is there a speaker? How many pieces it was given, and how long ago it took one
#[allow(static_mut_refs)]
pub fn state() -> Option<(usize, usize)> {
    unsafe {
        match STEP.load(SeqCst) { 1 => Some((0, 0)), 2 if H.is_null() => None, _ => Some((COUNT, MOVED.map_or(0, |t| t.elapsed().as_millis() as usize))) }
    }
}

/// Does anybody want to hear the device
pub fn is_on() -> bool { STEP.load(SeqCst) == 2 }

/// This process ends: nothing is to be heard any more.
#[allow(static_mut_refs)]
pub fn stop() { unsafe { close_all(); } }
