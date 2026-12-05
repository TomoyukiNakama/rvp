//! "Show in file manager": asks the file manager to open the file's folder with the
//! file selected (`org.freedesktop.FileManager1.ShowItems`, Nautilus/Dolphin/Nemo/…),
//! and falls back to opening the folder with `xdg-open` (in Flatpak: the OpenURI portal).
//! `gdbus` (GLib) does the D-Bus call, so no D-Bus crate is needed.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Runs in the background; failures are only logged.
pub fn show_in_file_manager(path: &Path) {
    let path = path.to_path_buf();
    let spawned = std::thread::Builder::new().name("rvp-reveal".into()).spawn(move || {
        if let Err(e) = show_items(&path) {
            log::info!("FileManager1.ShowItems failed ({e}); opening the folder instead");
            open_folder(&path);
        }
    });
    if let Err(e) = spawned {
        log::warn!("show in file manager: {e}");
    }
}

fn show_items(path: &Path) -> Result<(), String> {
    let uri = file_uri(path);
    // GVariant text: ['file:///…'] — single quotes and backslashes escaped.
    let arg = format!("['{}']", uri.replace('\\', "\\\\").replace('\'', "\\'"));
    let out = Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            "org.freedesktop.FileManager1",
            "--object-path",
            "/org/freedesktop/FileManager1",
            "--method",
            "org.freedesktop.FileManager1.ShowItems",
            &arg,
            "",
        ])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        log::debug!("shown in file manager: {}", path.display());
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

fn open_folder(path: &Path) {
    let dir = path.parent().map_or_else(|| PathBuf::from("/"), Path::to_path_buf);
    match Command::new("xdg-open").arg(&dir).stdin(Stdio::null()).status() {
        Ok(s) if s.success() => {}
        Ok(s) => log::warn!("xdg-open {} exited with {s}", dir.display()),
        Err(e) => log::warn!("xdg-open {}: {e}", dir.display()),
    }
}

/// `file://` URI with everything but unreserved characters and `/` percent-encoded.
pub fn file_uri(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut uri = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            uri.push(b as char);
        } else {
            uri.push_str(&format!("%{b:02X}"));
        }
    }
    uri
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_encoding() {
        assert_eq!(file_uri(Path::new("/home/a/My Video's.mkv")), "file:///home/a/My%20Video%27s.mkv");
        assert_eq!(file_uri(Path::new("/動画/a.mp4")), "file:///%E5%8B%95%E7%94%BB/a.mp4");
    }
}
