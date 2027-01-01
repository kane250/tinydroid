//! A file that was dropped on the window: what it is called, where it goes, and when all of it is there.
//! (The window on Linux gets a whole file at once; the page it replaces sent it in pieces.)
use tinydroid_core::tr;

/// `data`: the storage folder. `path`: the file that was dropped.
/// Returns its name in the device, and whether it is an app to open.
pub fn put(data: &str, path: &str) -> Option<(String, bool)> {
    let name = std::path::Path::new(path).file_name()?.to_string_lossy().into_owned();
    let n: String = name.chars().map(|c| if c < ' ' || "/\\:*?\"<>|".contains(c) { '_' } else { c }).collect();
    let n = n.trim().trim_start_matches('.').to_string();
    if n.is_empty() { return None; }
    let app = [".apk", ".xapk", ".apks", ".apkm"].iter().any(|x| n.to_lowercase().ends_with(x));
    let dir = format!("{data}/{}", if app { "data/app" } else { "storage/emulated/0/Download" });
    let _ = std::fs::create_dir_all(&dir);
    let part = format!("{dir}/.{n}.part");
    let Ok(bytes) = std::fs::read(path) else { return None };
    if std::fs::write(&part, &bytes).is_err() { return None; }
    let (a, z) = name.rsplit_once('.').map_or((name.clone(), String::new()), |x| (x.0.into(), format!(".{}", x.1)));
    let (mut n, mut k) = (name.clone(), 1);
    while !app && std::path::Path::new(&format!("{dir}/{n}")).exists() { n = format!("{a} ({k}){z}"); k += 1; }
    std::fs::rename(&part, format!("{dir}/{n}")).ok()?;
    Some((n, app))
}

/// What the device says about a file that came that way
pub fn said(data: &str, name: &str, app: bool) -> String {
    if app { format!("/data/app/{name}") } else { tr!("Copied to Downloads: {0}", name) }
}
