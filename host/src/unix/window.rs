//! The device in a window of its own on Linux: picture, mouse, wheel, keys, and files that are
//! dropped on it. (What the window of Windows is, with GTK4: everything runs on the thread of
//! the device, which is the thread of the window.)
use gtk4::prelude::*;
use gtk4::{gdk, gio, glib};
use gtk4::gio::prelude::ListModelExt;
use std::cell::RefCell;
use std::sync::Mutex;
use tinydroid_core::gfx::geom::IRect;
use tinydroid_core::machine::Machine;

/// What the window wants from the program
#[derive(Clone)]
pub enum Ask { Install(String), Fps(u32), Turn, Full(bool) }
/// What comes in from the window
enum In { Touch(i32, f32, f32), Wheel(f32, f32, f32, f32, bool), Key(bool, i32, i32), Text(String), Compose(String) }

pub struct W {
    win: gtk4::Window,
    pic: gtk4::Picture,
    gl: gtk4::GLArea,
    typing: bool,
    w: i32,
    h: i32,
    /// the whole picture, RGBA, for as long as the device draws with the processor
    px: RefCell<Vec<u8>>,
}
static mut W_: Option<W> = None;
fn w() -> &'static mut W { unsafe { W_.as_mut().unwrap() } }
static INPUT: Mutex<Vec<In>> = Mutex::new(Vec::new());
static ASKS: Mutex<Vec<Ask>> = Mutex::new(Vec::new());
static mut REVEALER: Option<gtk4::Revealer> = None;
static mut LABEL: Option<gtk4::Label> = None;
static MAIN_LOOP: std::sync::Mutex<Option<glib::MainLoop>> = std::sync::Mutex::new(None);

/// One window on this computer, at the size of the device
pub fn open(dev_w: i32, dev_h: i32) -> Result<(), String> {
    gtk4::init().map_err(|e| format!("GTK: {e}"))?;
    let (vw, vh) = fit(dev_w, dev_h);
    let win = gtk4::Window::new();
    win.set_title(Some("Tinydroid"));
    win.set_default_size(vw, vh);
    // the window is closed: the device does not go on without it
    win.connect_close_request(|_| { std::process::exit(0) });
    // the picture, the window for the graphics card, and the bar below
    let pic = gtk4::Picture::new();
    // the picture fills the window, whatever its shape: no bars beside it
    pic.set_content_fit(gtk4::ContentFit::Fill);
    pic.set_hexpand(true);
    pic.set_vexpand(true);
    let gl = gtk4::GLArea::new();
    gl.set_visible(false);
    // what a graphics card draws goes straight into the window of the device:
    // the surface of the GtkGLArea is used by the driver of the card
    gl.connect_render(|_, _| {
        // the first time: the window of the card is taken; then: what was drawn goes into it
        if super::gl::capture() || super::gl::swap_now() { glib::Propagation::Proceed } else { glib::Propagation::Stop }
    });
    let area = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    area.append(&pic);
    area.append(&gl);
    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let back = gtk4::Button::with_label("Back");
    back.set_width_request(80);
    back.connect_clicked(move |_| { key(4); });
    let home = gtk4::Button::with_label("Home");
    home.set_width_request(80);
    home.connect_clicked(move |_| { key(3); });
    let kb = gtk4::Button::with_label("Keyboard");
    kb.set_width_request(90);
    kb.connect_clicked(move |_| { ASKS.lock().unwrap().push(Ask::Full(false)); });
    let rot = gtk4::Button::with_label("Rotate");
    rot.set_width_request(80);
    rot.connect_clicked(move |_| { ASKS.lock().unwrap().push(Ask::Turn); });
    let full = gtk4::Button::with_label("Fullscreen");
    full.set_width_request(100);
    full.connect_clicked(move |_| { ASKS.lock().unwrap().push(Ask::Full(true)); });
    let install = gtk4::Button::with_label("Install APK…");
    install.set_width_request(110);
    install.connect_clicked(move |_| { file_dialog(); });
    let fps = gtk4::ComboBoxText::new();
    fps.set_width_request(110);
    for (i, t) in ["Dynamic", "30", "60", "90", "120"].iter().enumerate() { fps.append_text(t); if i == 0 { fps.set_active(Some(0)); } }
    fps.connect_changed(move |d| {
        match d.active().unwrap_or(0) { 0 => ASKS.lock().unwrap().push(Ask::Fps(0)), 1 => ASKS.lock().unwrap().push(Ask::Fps(30)), 2 => ASKS.lock().unwrap().push(Ask::Fps(60)), 3 => ASKS.lock().unwrap().push(Ask::Fps(90)), _ => ASKS.lock().unwrap().push(Ask::Fps(120)) }
    });
    bar.append(&back);
    bar.append(&home);
    bar.append(&kb);
    bar.append(&rot);
    bar.append(&full);
    bar.append(&install);
    bar.append(&fps);
    let mid = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    mid.append(&area);
    mid.append(&bar);
    // a word about what the device did: at the top, folded away until there is one.
    // An Overlay was tried before, but a child of it that is folded (the toast) still
    // stands in the way of the mouse there: this one is part of the column, where
    // nothing is hidden behind it.
    let toast_r = gtk4::Revealer::new();
    toast_r.set_transition_type(gtk4::RevealerTransitionType::Crossfade);
    let toast_b = gtk4::InfoBar::new();
    toast_b.set_message_type(gtk4::MessageType::Info);
    let tl = gtk4::Label::new(None);
    tl.set_halign(gtk4::Align::Center);
    toast_b.add_child(&tl);
    unsafe { LABEL = Some(tl.clone()); }
    toast_r.set_child(Some(&toast_b));
    unsafe { REVEALER = Some(toast_r.clone()); }
    let all = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    all.append(&toast_r);
    all.append(&mid);
    win.set_child(Some(&all));
    // ---- input on the picture ----
    install_on(pic.upcast_ref::<gtk4::Widget>());
    install_on(gl.upcast_ref::<gtk4::Widget>());
    // ---- files that are dropped on it ----
    let target = gtk4::DropTarget::new(glib::Type::STRING, gdk::DragAction::COPY);
    target.connect_drop_notify(|t| {
        let v = t.value().and_then(|v| v.get::<String>().ok()).unwrap_or_default();
        for f in v.split('\n').filter(|f| !f.is_empty()) {
            let f = f.strip_prefix("file://").unwrap_or(f);
            if let Some((name, app)) = crate::gift::put(&data(), f) {
                if app { ASKS.lock().unwrap().push(Ask::Install(format!("/data/app/{name}"))); }
                else { say(&format!("Copied to Downloads: {name}")); }
            }
        }
    });
    win.add_controller(target);
    unsafe { W_ = Some(W { win, pic, gl, typing: false, w: dev_w, h: dev_h, px: Default::default() }) };
    w().win.present();
    Ok(())
}


/// Input on one of the two places where the picture is
fn install_on(widget: &gtk4::Widget) {
    let drag = gtk4::GestureDrag::new();
    widget.add_controller(drag.clone());
    let w = widget.clone();
    drag.connect_drag_begin(move |_, x, y| { let (x, y) = at(&w, x as f32, y as f32); INPUT.lock().unwrap().push(In::Touch(0, x, y)); });
    let w = widget.clone();
    drag.connect_drag_update(move |_, x, y| { let (x, y) = at(&w, x as f32, y as f32); INPUT.lock().unwrap().push(In::Touch(2, x, y)); });
    let w = widget.clone();
    let w = widget.clone();
    drag.connect_drag_end(move |_, x, y| { let (x, y) = at(&w, x as f32, y as f32); INPUT.lock().unwrap().push(In::Touch(1, x, y)); });
    let scroll = gtk4::EventControllerScroll::new(gtk4::EventControllerScrollFlags::BOTH_AXES);
    widget.add_controller(scroll.clone());
    let w = widget.clone();
    scroll.connect_scroll(move |_, dx, dy| { let (x, y) = at(&w, 0., 0.); INPUT.lock().unwrap().push(In::Wheel(x, y, dx as f32 * 80., dy as f32 * 80., (dx.abs() + dy.abs()) >= 1.)); glib::Propagation::Proceed });
}

/// Where the device keeps its things
pub fn data() -> String { std::env::var("TINYDROID_DATA").unwrap_or_default() }

/// What an input method of this computer works on: its text goes into the device.
/// (gtk4-rs 0.10 gives a key without the event that an input method wants to look
/// at, so what can be typed is found here; the candidates of an input method are
/// a thing of a later version)
/// One of the keys of the device: down and up
fn key(k: i32) { INPUT.lock().unwrap().push(In::Key(false, k, 0)); INPUT.lock().unwrap().push(In::Key(true, k, 0)); }

/// A file to open: what the system shows for that
fn file_dialog() {
    let d = gtk4::FileDialog::new();
    d.set_title("An app to open");
    let f = d.open(Some(&w().win), None::<&gio::Cancellable>, move |r| match r {
        Ok(f) => if let Some(p) = f.path() { if let Some((name, app)) = crate::gift::put(&data(), &p.to_string_lossy().into_owned()) { if app { ASKS.lock().unwrap().push(Ask::Install(format!("/data/app/{name}"))); } else { say(&format!("Copied to Downloads: {name}")); } } },
        Err(e) => eprintln!("{e}"),
    });
    let _ = f;
}

/// The biggest usual screen that fits on this one without scaling
fn fit(dev_w: i32, dev_h: i32) -> (i32, i32) {
    let (mw, mh) = gdk::Display::default().and_then(|d| {
        let m = d.monitors().item(0)?.downcast::<gdk::Monitor>().ok()?;
        let g = m.geometry();
        Some((g.width().max(1), g.height().max(1)))
    }).unwrap_or((1280, 720));
    let k = ((mw - 40) as f32 / dev_w.max(1) as f32).min((mh - 120) as f32 / dev_h.max(1) as f32).min(1.);
    ((dev_w as f32 * k) as i32, (dev_h as f32 * k) as i32)
}

/// The device was turned: from the next picture on it is so big
pub fn turned(tw: i32, th: i32) {
    let me = w();
    me.w = tw;
    me.h = th;
    let (vw, vh) = fit(tw, th);
    me.win.set_default_size(vw, vh);
    me.win.queue_resize();
}

/// New pixels for `part` of the screen, `stride` bytes a line, RGBA
pub fn show(all: &IRect, part: &IRect, px: &[u8], stride: usize, more: bool) {
    let me = w();
    let (dw, dh) = (me.w as usize, me.h as usize);
    {
        // the whole picture of the device, in its own pixels: parts come at the place
        // where they belong (as absolute places of the device, like the window of
        // Windows reads them), so that a small change lands where it is, not at the
        // corner
        let buf = &mut me.px.borrow_mut();
        if buf.len() < dw * dh * 4 { buf.resize(dw * dh * 4, 0); }
        for y in 0..part.h() as usize {
            let at = (part.t as usize + y).min(dh.saturating_sub(1)) * dw * 4 + part.l as usize * 4;
            let src = &px[y * stride..][..part.w() as usize * 4];
            if at + src.len() <= buf.len() { buf[at..at + src.len()].copy_from_slice(src); }
        }
        let _ = all;
    }
    // the picture is shown when the frame is complete (the last part of it says so)
    if !more {
        let b = me.px.borrow();
        if b.len() == dw * dh * 4 {
            if let Some(t) = texture(&b, dw, dh) { me.pic.set_paintable(Some(&t)); me.pic.queue_draw(); }
        }
    }
}

/// RGBA into a texture of the picture
fn texture(px: &[u8], w: usize, h: usize) -> Option<gdk::Texture> {
    let b = glib::Bytes::from_owned(px.to_vec());
    Some(gdk::MemoryTexture::new(w as i32, h as i32, gdk::MemoryFormat::R8g8b8a8, &b, w * 4).upcast())
}

/// A graphics card draws: the window for it is used from now on
pub fn use_gl() {
    let me = w();
    me.gl.set_visible(true);
    me.pic.set_visible(false);
    me.gl.queue_resize();
    me.gl.queue_draw();
}

/// What the window wants now
pub fn asks() -> Vec<Ask> { std::mem::take(&mut ASKS.lock().unwrap()) }

/// Can a picture be taken now
pub fn ready() -> bool { true }

/// The name above the picture
pub fn title(s: &str) { w().win.set_title(Some(s)); }

/// Fullscreen, and the way the device lies
pub fn fullscreen(on: bool) { if on { w().win.fullscreen(); } else { w().win.unfullscreen(); } }

/// The window says that an input method is wanted, or not any more
pub fn typing(on: bool) { w().typing = on; }

/// The window ends
pub fn quit() { MAIN_LOOP.lock().unwrap().as_ref().unwrap().quit(); }

/// The loop of the window: it ends when the window is closed
pub fn run() {
    let l = glib::MainLoop::new(None, false);
    *MAIN_LOOP.lock().unwrap() = Some(l.clone());
    l.run();
}

/// A word about what the device did
pub fn say(s: &str) {
    let r = unsafe { REVEALER.as_ref().unwrap().clone() };
    let inf = r.child().unwrap().downcast::<gtk4::InfoBar>().unwrap();
    unsafe { LABEL.as_ref().unwrap().set_label(s); }
    r.set_reveal_child(true);
    glib::timeout_add_local_once(std::time::Duration::from_millis(6000), move || { r.set_reveal_child(false); });
}

/// The keys of the device in the codes that Android has
fn keycode(kv: gdk::Key) -> Option<i32> {
    use gdk::Key as K;
    Some(match kv {
        K::space => 62, K::BackSpace => 67, K::Return => 66, K::Tab => 61, K::Escape => 4, K::Delete => 112, K::Home => 122, K::End => 123,
        K::Up => 19, K::Down => 20, K::Left => 21, K::Right => 22,
        K::a => 29, K::b => 30, K::c => 31, K::d => 32, K::e => 33, K::f => 34, K::g => 35, K::h => 36, K::i => 37, K::j => 38, K::k => 39, K::l => 40, K::m => 41, K::n => 42, K::o => 43, K::p => 44, K::q => 45, K::r => 46, K::s => 47, K::t => 48, K::u => 49, K::v => 50, K::w => 51, K::x => 52, K::y => 53, K::z => 54,
        K::_0 => 7, K::_1 => 8, K::_2 => 9, K::_3 => 10, K::_4 => 11, K::_5 => 12, K::_6 => 13, K::_7 => 14, K::_8 => 15, K::_9 => 16,
        _ => return None,
    })
}

/// A letter that can go into a field of an app
fn printable(kv: gdk::Key) -> Option<String> {
    use gdk::Key as K;
    let c = match kv {
        K::space => ' ', K::Return => '\n', K::Tab => '\t',
        K::a => 'a', K::b => 'b', K::c => 'c', K::d => 'd', K::e => 'e', K::f => 'f', K::g => 'g', K::h => 'h', K::i => 'i', K::j => 'j', K::k => 'k', K::l => 'l', K::m => 'm', K::n => 'n', K::o => 'o', K::p => 'p', K::q => 'q', K::r => 'r', K::s => 's', K::t => 't', K::u => 'u', K::v => 'v', K::w => 'w', K::x => 'x', K::y => 'y', K::z => 'z',
        K::A => 'A', K::B => 'B', K::C => 'C', K::D => 'D', K::E => 'E', K::F => 'F', K::G => 'G', K::H => 'H', K::I => 'I', K::J => 'J', K::K => 'K', K::L => 'L', K::M => 'M', K::N => 'N', K::O => 'O', K::P => 'P', K::Q => 'Q', K::R => 'R', K::S => 'S', K::T => 'T', K::U => 'U', K::V => 'V', K::W => 'W', K::X => 'X', K::Y => 'Y', K::Z => 'Z',
        K::_0 => '0', K::_1 => '1', K::_2 => '2', K::_3 => '3', K::_4 => '4', K::_5 => '5', K::_6 => '6', K::_7 => '7', K::_8 => '8', K::_9 => '9',
        _ => return None,
    };
    Some(c.to_string())
}

/// Where the picture is, and how big it is there: pixels of the device. The picture fills
/// the whole area (ContentFit::Fill), so a place in the window is one in the device.
fn at(widget: &gtk4::Widget, x: f32, y: f32) -> (f32, f32) {
    let alloc = widget.allocation();
    (x / alloc.width().max(1) as f32 * w().w as f32, y / alloc.height().max(1) as f32 * w().h as f32)
}

/// Apply what came in, and what the window wants
pub fn pump(m: &mut Machine) {
    let mut v = INPUT.lock().unwrap();
    for i in std::mem::take(&mut *v) {
        match i {
            In::Touch(a, x, y) => m.touch(a, x, y),
            In::Wheel(x, y, dx, dy, n) => m.wheel(x, y, dx, dy, n),
            In::Key(up, k, meta) => m.key(if up { 1 } else { 0 }, k, meta),
            In::Text(s) => m.text(&s),
            In::Compose(s) => m.compose(&s),
        }
    }
}
