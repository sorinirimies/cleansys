//! Guard rails: paths that must never be deleted, plus user exclusions.

use std::path::{Path, PathBuf};

/// Absolute system directories that are never removable (the directory
/// itself; cache *subdirectories* below them can still be targeted).
const PROTECTED: &[&str] = &[
    "/",
    "/bin",
    "/boot",
    "/dev",
    "/etc",
    "/home",
    "/lib",
    "/lib64",
    "/opt",
    "/proc",
    "/root",
    "/run",
    "/sbin",
    "/srv",
    "/sys",
    "/tmp",
    "/usr",
    "/var",
    "/Users",
    "/System",
    "/Library",
    "/Applications",
    "/private",
    "/Volumes",
    "/usr/local",
    "/var/lib",
    "/var/log",
    "/var/cache",
];

/// `true` when removing `path` could damage the system or the user's home
/// layout: filesystem roots, system dirs, the home dir or any ancestor of it,
/// relative paths, and paths with `..` components.
pub fn is_protected(path: &Path) -> bool {
    is_protected_in(path, crate::cleaners::platform::home_dir().as_deref())
}

/// [`is_protected`] for a given home folder (`None`: unknown), so the rules about the home
/// can be tested without the machine's real one.
fn is_protected_in(path: &Path, home: Option<&Path>) -> bool {
    if !path.is_absolute() {
        return true;
    }
    if path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return true;
    }
    // Filesystem / drive roots ("C:\" has one normal component fewer).
    if path.parent().is_none() {
        return true;
    }
    let s = path.to_string_lossy();
    let trimmed = s.trim_end_matches('/');
    // (A path of only slashes has no parent and returned above, so `trimmed` is never empty.)
    if PROTECTED.contains(&trimmed) {
        return true;
    }
    if let Some(home) = home {
        // home itself or any ancestor of home (`starts_with` is true for home itself too)
        if home.starts_with(path) {
            return true;
        }
        // Top-level user dirs that hold personal data.
        for d in [
            "Documents",
            "Desktop",
            "Pictures",
            "Music",
            "Videos",
            "Movies",
            "Downloads",
            "Library",
            "Applications",
            ".ssh",
            ".gnupg",
            ".config",
            ".local",
            ".cache",
        ] {
            if path == home.join(d).as_path() {
                return true;
            }
        }
        if path == home.join(".local/share").as_path() {
            return true;
        }
    }
    false
}

/// `true` when `path` matches one of the user's exclusion glob patterns
/// (matched against the full path and every ancestor, so excluding a
/// directory also protects everything inside it).
pub fn is_excluded(path: &Path, patterns: &[String]) -> bool {
    if patterns.is_empty() {
        return false;
    }
    let opts = glob::MatchOptions {
        case_sensitive: !cfg!(any(target_os = "windows", target_os = "macos")),
        require_literal_separator: false,
        require_literal_leading_dot: false,
    };
    let compiled: Vec<glob::Pattern> = patterns
        .iter()
        .filter_map(|p| {
            glob::Pattern::new(&super::paths::expand(p, &super::paths::lookup_env)).ok()
        })
        .collect();
    let mut cur: Option<PathBuf> = Some(path.to_path_buf());
    while let Some(p) = cur {
        if compiled.iter().any(|pat| pat.matches_path_with(&p, opts)) {
            return true;
        }
        cur = p.parent().map(Path::to_path_buf);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roots_and_relative_protected() {
        assert!(is_protected(Path::new("/")));
        assert!(is_protected(Path::new("/usr")));
        assert!(is_protected(Path::new("relative/dir")));
        assert!(is_protected(Path::new("/tmp/../etc")));
    }

    #[test]
    fn every_listed_system_folder_is_protected_with_or_without_a_trailing_slash() {
        for p in PROTECTED {
            assert!(is_protected(Path::new(p)), "{p}");
            assert!(is_protected(Path::new(&format!("{p}/"))), "{p}/");
        }
    }

    #[test]
    #[cfg(unix)] // the paths are Unix paths; on Windows `/home/ann` is not absolute
    fn ordinary_absolute_paths_are_not_protected_even_next_to_protected_ones() {
        // Mutation testing found that nothing asserted this: a check that protected
        // everything would have passed every test.
        for p in [
            "/work/proj/target",
            "/mnt/data/node_modules",
            "/srv/build",
            "/usr/local/share/project/build",
            "/var/lib/someapp/cache/deep",
            "/optional",
            "/usrlocal",
        ] {
            assert!(!is_protected(Path::new(p)), "{p}");
        }
    }

    #[test]
    #[cfg(unix)] // the paths are Unix paths; on Windows `/home/ann` is not absolute
    fn the_home_and_every_folder_above_it_are_protected_whatever_the_depth() {
        // Deep enough that no folder above it is in the system list (found by mutation testing).
        let home = Path::new("/srv/people/ann/home");
        let at = |p: &str| is_protected_in(Path::new(p), Some(home));
        for p in [
            "/srv/people/ann/home",
            "/srv/people/ann",
            "/srv/people",
            "/srv",
        ] {
            assert!(at(p), "{p}");
        }
        for p in [
            "Documents",
            "Desktop",
            ".ssh",
            ".gnupg",
            ".config",
            ".local",
            ".cache",
            ".local/share",
        ] {
            assert!(at(&format!("/srv/people/ann/home/{p}")), "{p}");
        }
        for p in [
            "/srv/people/bob",
            "/srv/people/ann/home/proj/target",
            "/srv/people/ann/home/.cache/pip",
            "/srv/people/ann/homework",
            "/srv/people/ann/home/Documents/proj/target",
        ] {
            assert!(!at(p), "{p}");
        }
        assert!(
            !is_protected_in(Path::new("/srv/x"), None),
            "no home known: only the system list"
        );
    }

    #[test]
    fn home_protected_but_cache_subdir_is_not() {
        if let Some(home) = crate::cleaners::platform::home_dir() {
            assert!(is_protected(&home));
            assert!(is_protected(home.parent().unwrap()));
            assert!(is_protected(&home.join("Documents")));
            assert!(!is_protected(&home.join(".cache/huggingface")));
            assert!(!is_protected(&home.join("proj/target")));
        }
    }

    #[test]
    fn exclusions_cover_descendants() {
        let pats = vec!["/work/keep".to_string(), "**/important/**".to_string()];
        assert!(is_excluded(Path::new("/work/keep/target"), &pats));
        assert!(is_excluded(Path::new("/a/important/b/target"), &pats));
        assert!(!is_excluded(Path::new("/work/other/target"), &pats));
        assert!(
            !is_excluded(Path::new("/work/keeper"), &pats),
            "a name that only starts the same"
        );
        assert!(
            !is_excluded(Path::new("/work/keep/target"), &[]),
            "no patterns, no exclusions"
        );
    }

    #[test]
    fn exclusion_case_follows_the_file_system() {
        let pats = vec!["/Work/Keep".to_string()];
        let hit = is_excluded(Path::new("/work/keep/target"), &pats);
        // Case-insensitive on macOS and Windows, exact on Linux: deleting something the
        // user excluded because of its capital letters is the worse mistake.
        assert_eq!(hit, cfg!(any(target_os = "windows", target_os = "macos")));
        assert!(is_excluded(Path::new("/Work/Keep/target"), &pats));
    }
}
