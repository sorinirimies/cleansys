//! "Follow system" appearance: detect the OS dark/light setting and map it to a preset.

/// Persisted `theme_name` meaning "follow the operating system's light/dark setting".
pub const SYSTEM_THEME_NAME: &str = "System";

/// Preset used while the system is in dark mode (index into [`super::theme_names`]).
pub const SYSTEM_DARK_INDEX: usize = 0; // "Default"
/// Preset used while the system is in light mode (index into [`super::theme_names`]).
pub const SYSTEM_LIGHT_INDEX: usize = 1; // "Default Light"

/// Whether `name` is the "follow system" pseudo-theme (case-insensitive).
pub fn is_system_name(name: &str) -> bool {
    name.eq_ignore_ascii_case(SYSTEM_THEME_NAME)
}

/// The preset index to show for a given system appearance.
pub fn system_theme_index(dark: bool) -> usize {
    if dark {
        SYSTEM_DARK_INDEX
    } else {
        SYSTEM_LIGHT_INDEX
    }
}

/// Parse `defaults read -g AppleInterfaceStyle` output (macOS): prints `Dark` in dark mode.
pub fn parse_macos(out: &str) -> bool {
    out.trim().eq_ignore_ascii_case("dark")
}

/// Parse `gsettings get org.gnome.desktop.interface color-scheme` (`'prefer-dark'`, …).
pub fn parse_gsettings(out: &str) -> Option<bool> {
    let v = out.trim().trim_matches('\'');
    match v {
        "prefer-dark" => Some(true),
        "prefer-light" | "default" => Some(false),
        _ => None,
    }
}

/// Parse `reg query … /v AppsUseLightTheme` output (Windows): `0x0` means dark.
pub fn parse_windows(out: &str) -> Option<bool> {
    let v = out.split_whitespace().last()?;
    match v {
        "0x0" => Some(true),
        "0x1" => Some(false),
        _ => None,
    }
}

#[allow(dead_code)]
fn run(cmd: &str, args: &[&str]) -> Option<String> {
    let o = std::process::Command::new(cmd).args(args).output().ok()?;
    Some(String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Is the OS in dark mode? `None` when it can't be determined (callers pick a default).
pub fn detect_system_dark() -> Option<bool> {
    #[cfg(target_os = "macos")]
    {
        // Key is absent in light mode (command fails, empty stdout).
        Some(parse_macos(
            &run("defaults", &["read", "-g", "AppleInterfaceStyle"]).unwrap_or_default(),
        ))
    }
    #[cfg(target_os = "windows")]
    {
        parse_windows(&run(
            "reg",
            &[
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
                "/v",
                "AppsUseLightTheme",
            ],
        )?)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        if let Some(d) = run(
            "gsettings",
            &["get", "org.gnome.desktop.interface", "color-scheme"],
        )
        .and_then(|o| parse_gsettings(&o))
        {
            return Some(d);
        }
        std::env::var("GTK_THEME")
            .ok()
            .map(|t| t.to_ascii_lowercase().contains("dark"))
    }
}

/// How old a remembered light/dark answer may get before it is asked again (in the
/// background, so a caller never waits on `gsettings`, `defaults` or `reg`).
const REFRESH_AFTER: std::time::Duration = std::time::Duration::from_secs(2);

/// The last answer of a detector and when it was given.
#[derive(Debug)]
struct Cached {
    dark: Option<bool>,
    at: std::time::Instant,
    refreshing: bool,
}

type Cache = std::sync::Mutex<Option<Cached>>;

/// The remembered answer of `detect`. The very first call asks synchronously; after that a
/// call never blocks: an answer older than `max_age` is refreshed on a helper thread and
/// the old one is returned meanwhile.
fn cached_dark(
    cache: &'static Cache,
    detect: fn() -> Option<bool>,
    max_age: std::time::Duration,
) -> Option<bool> {
    let mut g = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(c) = g.as_mut() else {
        let dark = detect();
        *g = Some(Cached {
            dark,
            at: std::time::Instant::now(),
            refreshing: false,
        });
        return dark;
    };
    if c.at.elapsed() >= max_age && !c.refreshing {
        c.refreshing = true;
        std::thread::spawn(move || {
            let dark = detect();
            let mut g = cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *g = Some(Cached {
                dark,
                at: std::time::Instant::now(),
                refreshing: false,
            });
        });
    }
    c.dark
}

/// Is the OS in dark mode, as last seen? Cheap enough to call on every frame: it runs
/// the OS query at most every couple of seconds, off the calling thread.
pub fn system_dark_cached() -> Option<bool> {
    static CACHE: Cache = std::sync::Mutex::new(None);
    cached_dark(&CACHE, detect_system_dark, REFRESH_AFTER)
}

/// Preset index matching the current system appearance (dark if undetectable). Never
/// blocks after the first call (see [`system_dark_cached`]).
pub fn current_system_theme_index() -> usize {
    system_theme_index(system_dark_cached().unwrap_or(true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_name_is_case_insensitive_and_not_a_preset() {
        assert!(is_system_name("System") && is_system_name("system"));
        assert!(!is_system_name("Nord"));
        assert!(
            !super::super::theme_names()
                .iter()
                .any(|n| is_system_name(n))
        );
    }

    #[test]
    fn dark_and_light_map_to_matching_presets() {
        assert!(super::super::theme_by_index(system_theme_index(true)).is_dark);
        assert!(!super::super::theme_by_index(system_theme_index(false)).is_dark);
    }

    #[test]
    fn parsers() {
        assert!(parse_macos("Dark\n"));
        assert!(!parse_macos(""));
        assert_eq!(parse_gsettings("'prefer-dark'\n"), Some(true));
        assert_eq!(parse_gsettings("'default'"), Some(false));
        assert_eq!(parse_gsettings("garbage"), None);
        assert_eq!(
            parse_windows("    AppsUseLightTheme    REG_DWORD    0x0\r\n"),
            Some(true)
        );
        assert_eq!(
            parse_windows("AppsUseLightTheme REG_DWORD 0x1"),
            Some(false)
        );
        assert_eq!(parse_windows(""), None);
    }

    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    fn counting_detect() -> Option<bool> {
        CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Some(CALLS.load(std::sync::atomic::Ordering::SeqCst) % 2 == 1)
    }

    #[test]
    fn the_system_answer_is_remembered_and_refreshed_off_the_caller() {
        use std::sync::atomic::Ordering;
        use std::time::Duration;
        static CACHE: Cache = std::sync::Mutex::new(None);
        // First call asks once, synchronously.
        assert_eq!(
            cached_dark(&CACHE, counting_detect, Duration::from_secs(60)),
            Some(true)
        );
        assert_eq!(CALLS.load(Ordering::SeqCst), 1);
        // Fresh answers are reused: no new query.
        for _ in 0..50 {
            assert_eq!(
                cached_dark(&CACHE, counting_detect, Duration::from_secs(60)),
                Some(true)
            );
        }
        assert_eq!(CALLS.load(Ordering::SeqCst), 1);
        // A stale answer is still returned at once; the refresh lands a little later.
        assert_eq!(
            cached_dark(&CACHE, counting_detect, Duration::ZERO),
            Some(true)
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while cached_dark(&CACHE, counting_detect, Duration::from_secs(60)) != Some(false) {
            assert!(
                std::time::Instant::now() < deadline,
                "refresh never arrived"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            CALLS.load(Ordering::SeqCst),
            2,
            "exactly one background refresh"
        );
    }
}
