//! The main window opens at a comfortable size instead of the whole screen,
//! and remembers the size the user last dragged it to. One line — `width
//! height` — in `<user data dir>/kta/window-size`, beside the theme.

use std::path::{Path, PathBuf};

use gpui_kit::*;

/// First launch size, and the cap when the saved size is missing or invalid.
const DEFAULT_SIZE: (f32, f32) = (1280., 800.);

/// The window's opening bounds: the saved size (or the default) clamped to the
/// primary display and centred on it.
pub fn initial_bounds(cx: &App) -> Bounds<Pixels> {
    let Some(display) = cx.primary_display() else {
        return Bounds {
            origin: point(px(0.), px(0.)),
            size: size(px(DEFAULT_SIZE.0), px(DEFAULT_SIZE.1)),
        };
    };
    let visible = display.visible_bounds();
    let (width, height) = path().and_then(|path| read(&path)).unwrap_or(DEFAULT_SIZE);
    let requested = size(px(width), px(height));
    Bounds::centered_at(visible.center(), requested.min(&visible.size))
}

/// Best effort: a file that cannot be written costs the remembered size, not
/// this launch.
pub fn remember(size: Size<Pixels>) {
    let Some(path) = path() else {
        return;
    };
    write(&path, (size.width.as_f32(), size.height.as_f32()));
}

fn path() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("kta").join("window-size"))
}

fn read(path: &Path) -> Option<(f32, f32)> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut parts = text.split_whitespace();
    let width: f32 = parts.next()?.parse().ok()?;
    let height: f32 = parts.next()?.parse().ok()?;
    (width.is_finite() && height.is_finite() && width > 0. && height > 0.)
        .then_some((width, height))
}

fn write(path: &Path, (width, height): (f32, f32)) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, format!("{width} {height}\n"));
}

#[cfg(test)]
mod tests {
    // No `use super::*`: that glob pulls GPUI's `test` attribute in, which
    // shadows Rust's `#[test]`.
    use super::{read, write};
    use std::path::PathBuf;

    fn temp_file(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("kta-window-{name}-{}", std::process::id()))
    }

    #[test]
    fn a_saved_size_reads_back_and_junk_is_ignored() {
        let path = temp_file("round-trip");
        let _ = std::fs::remove_file(&path);
        assert_eq!(read(&path), None);

        write(&path, (1024., 700.));
        assert_eq!(read(&path), Some((1024., 700.)));

        std::fs::write(&path, "wide\n").unwrap();
        assert_eq!(read(&path), None);
        std::fs::write(&path, "0 700\n").unwrap();
        assert_eq!(read(&path), None);
        let _ = std::fs::remove_file(&path);
    }
}
