//! The theme the user picked, from the list the picker shows.
//!
//! Every entry is one complete theme — no light/dark axis to cross with it: the
//! light and dark variants of a family are separate entries, the way Zed lists
//! them (`Rosé Pine Dawn`, `Rosé Pine`, `GitHub Light`, `GitHub Dark`). The
//! library's own `Default Light` / `Default Dark` are listed too.
//!
//! `themes.json` overrides only the accent and surface colors this app paints
//! with; a color a config leaves out falls back to the library's value for that
//! theme's own mode, so a theme can never come out half-painted.
//!
//! The choice is one line — the theme name — in `<user data dir>/kta/theme`,
//! beside the database, so it survives a restart without a settings table.

use std::path::{Path, PathBuf};

use gpui_kit::App;
use gpui_kit::component::{Theme, ThemeMode, ThemeRegistry};

/// The themes in `themes.json`; the library ships `Default Light/Dark` itself.
const SHIPPED: &str = include_str!("themes.json");

/// What a first launch gets, and what any unknown saved name falls back to.
const DEFAULT_THEME: &str = "One Dark";

/// The two the library registers by itself. The app's own `gpui` entry stands
/// in for the neutral palette, so the picker shows one item, not three.
const LIBRARY_THEMES: [&str; 2] = ["Default Light", "Default Dark"];

/// Registers the shipped themes and applies the saved choice, or the app's
/// default when there is none or the file names a theme that is gone.
pub fn restore(cx: &mut App) {
    // Duplicate names are ignored by the registry, so this stays idempotent.
    let _ = ThemeRegistry::global_mut(cx).load_themes_from_str(SHIPPED);
    let saved = path()
        .and_then(|path| read(&path))
        .is_some_and(|name| apply(&name, cx));
    if !saved {
        apply(DEFAULT_THEME, cx);
    }
}

/// Every theme the picker offers, light ones before dark ones.
pub fn choices(cx: &App) -> Vec<(String, ThemeMode)> {
    ThemeRegistry::global(cx)
        .sorted_themes()
        .into_iter()
        .map(|theme| (theme.name.to_string(), theme.mode))
        .filter(|(name, _)| !LIBRARY_THEMES.contains(&name.as_str()))
        .collect()
}

/// The name of the theme in use, as the picker shows it.
pub fn current(cx: &App) -> String {
    Theme::global(cx).theme_name().to_string()
}

/// Applies a theme by name and remembers it. An unknown name (a theme file the
/// user removed) leaves the current theme alone.
pub fn pick(name: &str, cx: &mut App) {
    if apply(name, cx)
        && let Some(path) = path()
    {
        write(&path, name);
    }
}

/// Paints the named theme; `false` when no theme of that name is registered.
fn apply(name: &str, cx: &mut App) -> bool {
    let Some(config) = ThemeRegistry::global(cx).themes().get(name).cloned() else {
        return false;
    };
    Theme::update(cx, |theme| theme.apply_config(&config));
    true
}

fn path() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("kta").join("theme"))
}

/// The saved theme name. Files written by the earlier light/dark version start
/// with `light` or `dark`, which names no theme, so they fall back to the
/// library default instead of guessing.
fn read(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let name = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    Some(name.to_string())
}

/// Best effort: a file that cannot be written costs the preference, not this
/// launch.
fn write(path: &Path, name: &str) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, format!("{name}\n"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;

    fn temp_file(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("kta-theme-{name}-{}", std::process::id()))
    }

    #[test]
    fn a_saved_name_reads_back_and_a_missing_file_does_not() {
        let path = temp_file("round-trip");
        let _ = std::fs::remove_file(&path);
        assert_eq!(read(&path), None);

        write(&path, "Rosé Pine Dawn");
        assert_eq!(read(&path), Some("Rosé Pine Dawn".to_string()));

        // The light/dark file the first version wrote names no theme.
        std::fs::write(&path, "dark\nCatppuccin\n").unwrap();
        assert_eq!(read(&path), Some("dark".to_string()));
        let _ = std::fs::remove_file(&path);
    }

    /// The file has to parse and hold the themes the picker promises, in both
    /// modes, or the menu would list something that cannot paint.
    #[test]
    fn every_shipped_theme_parses() {
        let set: gpui_kit::component::ThemeSet =
            serde_json::from_str(SHIPPED).expect("themes.json parses");
        let names: Vec<&str> = set.themes.iter().map(|theme| theme.name.as_ref()).collect();
        for family in [
            "Rosé Pine Dawn",
            "Rosé Pine",
            "Catppuccin Latte",
            "Catppuccin Mocha",
            "Dracula",
            "Alucard",
            "Nord Light",
            "Nord",
            "Gruvbox Light",
            "Gruvbox Dark",
            "GitHub Light",
            "GitHub Dark",
            "Tokyo Night",
            "One Light",
            "One Dark",
            "Solarized Light",
            "Solarized Dark",
            "Kanagawa",
        ] {
            assert!(names.contains(&family), "{family} is missing");
        }
        assert!(
            set.themes.iter().any(|theme| theme.mode.is_dark())
                && set.themes.iter().any(|theme| !theme.mode.is_dark()),
            "the list needs both light and dark themes"
        );
    }

    /// A theme file that names nothing we ship (the old light/dark format, a
    /// theme removed later) leaves the app on its default.
    #[gpui_kit::test]
    fn an_unknown_saved_theme_falls_back_to_one_dark(cx: &mut TestAppContext) {
        // The startup path reads the real data dir; put the file back after.
        let saved = path().and_then(|path| std::fs::read(&path).ok());
        if let Some(path) = path() {
            write(&path, "dark");
        }

        cx.update(|cx| {
            gpui_kit::component::init(cx);
            restore(cx);
            assert_eq!(current(cx), DEFAULT_THEME);
            assert!(Theme::global(cx).is_dark());
        });

        if let Some(path) = path() {
            match saved {
                Some(saved) => {
                    let _ = std::fs::write(path, saved);
                }
                None => {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
    }

    /// The status bar's theme icon opens the whole catalog and applies what it
    /// lists — the wiring, not just `pick` on its own.
    #[gpui_kit::test]
    fn the_status_bar_theme_icon_picks_a_theme(cx: &mut TestAppContext) {
        use crate::ui::status_bar::StatusBar;
        use gpui_kit::base::test_support;
        use gpui_kit::{ElementId, Modifiers, SharedString};

        cx.update(|cx| {
            gpui_kit::component::init(cx);
            let _ = ThemeRegistry::global_mut(cx).load_themes_from_str(SHIPPED);
        });

        // The click remembers the choice in the real data dir; put it back.
        let saved = path().and_then(|path| std::fs::read(&path).ok());

        let (_, visual) = cx.add_window_view(|_, cx| StatusBar::new(cx));
        visual.update(|window, cx| window.draw(cx).clear(cx));

        let drawn = |visual: &mut gpui_kit::VisualTestContext, id: &str| {
            let id = ElementId::from(SharedString::from(id));
            visual.update(|window, _| {
                test_support::find(window, &[], &id).map(|found| found.bounds())
            })
        };

        let picker = drawn(visual, "theme-picker").expect("the status bar has a theme icon");
        visual.simulate_click(picker.center(), Modifiers::default());
        visual.update(|window, cx| window.draw(cx).clear(cx));

        let item = visual.update(|window, _| {
            test_support::snapshots(window)
                .into_iter()
                .find(|snapshot| snapshot.label() == Some("Catppuccin Latte") && snapshot.visible())
                .map(|snapshot| snapshot.bounds())
                .expect("the theme list offers Catppuccin Latte")
        });
        visual.simulate_click(item.center(), Modifiers::default());

        assert_eq!(
            visual.update(|_, cx| current(cx)),
            "Catppuccin Latte",
            "the picked theme is the active one"
        );
        if let Some(path) = path() {
            assert_eq!(read(&path), Some("Catppuccin Latte".to_string()));
            match saved {
                Some(saved) => {
                    let _ = std::fs::write(path, saved);
                }
                None => {
                    let _ = std::fs::remove_file(path);
                }
            }
        }
    }

    /// Picking any theme makes it current, paints its own colors, and reads
    /// back — the whole list, not just a sample.
    #[gpui_kit::test]
    fn every_theme_applies_and_is_read_back(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::component::init(cx);
            let _ = ThemeRegistry::global_mut(cx).load_themes_from_str(SHIPPED);

            let choices = choices(cx);
            assert!(choices.len() > 10, "the picker lists the whole catalog");
            let names: Vec<&str> = choices.iter().map(|(name, _)| name.as_str()).collect();
            assert!(names.contains(&"One Dark"), "the default is offered");
            assert!(names.contains(&"gpui"), "the library palette has one entry");
            assert!(
                !names.contains(&"Default Light") && !names.contains(&"Default Dark"),
                "and not the library's own two names"
            );
            let mut seen = std::collections::HashSet::new();
            for (name, mode) in choices {
                pick(&name, cx);
                assert_eq!(current(cx), name, "{name} must be the active theme");
                assert_eq!(Theme::global(cx).is_dark(), mode.is_dark(), "{name} mode");
                assert!(seen.insert(name), "the picker must not list a theme twice");
            }
        });
    }
}
