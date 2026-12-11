//! The parallel (work-stealing) directory walk shared by the project scan and the
//! deep (large file / duplicate) scan.

use log::warn;
use std::path::{Path, PathBuf};

/// Walk `roots` in parallel: every directory is its own rayon task, so a deep folder
/// never waits for a whole level to finish (no barrier per level; idle threads steal).
///
/// `visit(dir, depth)` returns what it found in `dir` and the sub-directories to enter next.
/// Directories deeper than `max_depth` are not visited. At most `max_dirs` directories are
/// visited; past that the walk stops with a warning naming `what`. The order of the
/// results is not defined (callers sort).
pub(super) fn walk_levels<T, F>(
    roots: Vec<PathBuf>,
    max_depth: usize,
    max_dirs: usize,
    what: &str,
    visit: F,
) -> Vec<T>
where
    T: Send,
    F: Fn(&Path, usize) -> (Option<T>, Vec<PathBuf>) + Sync,
{
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    struct Walk<'a, T, F> {
        visit: &'a F,
        found: Mutex<Vec<T>>,
        visited: AtomicUsize,
        capped: AtomicBool,
        max_depth: usize,
        max_dirs: usize,
    }

    fn step<'s, T, F>(s: &rayon::Scope<'s>, w: &'s Walk<'s, T, F>, dir: PathBuf, depth: usize)
    where
        T: Send,
        F: Fn(&Path, usize) -> (Option<T>, Vec<PathBuf>) + Sync,
    {
        if w.visited.fetch_add(1, Ordering::Relaxed) >= w.max_dirs {
            w.capped.store(true, Ordering::Relaxed);
            return;
        }
        let (hit, children) = (w.visit)(&dir, depth);
        if let Some(h) = hit {
            w.found
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(h);
        }
        if depth < w.max_depth {
            for c in children {
                s.spawn(move |s| step(s, w, c, depth + 1));
            }
        }
    }

    let w = Walk {
        visit: &visit,
        found: Mutex::new(Vec::new()),
        visited: AtomicUsize::new(0),
        capped: AtomicBool::new(false),
        max_depth,
        max_dirs,
    };
    rayon::scope(|s| {
        for r in roots {
            let w = &w;
            s.spawn(move |s| step(s, w, r, 0));
        }
    });
    if w.capped.load(Ordering::Relaxed) {
        warn!("{what} stopped: too many directories");
    }
    w.found
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        for p in ["a/b/c", "a/x", "z"] {
            std::fs::create_dir_all(d.path().join(p)).unwrap();
        }
        d
    }

    fn children(dir: &Path) -> (Option<String>, Vec<PathBuf>) {
        let kids = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        (
            Some(dir.file_name().unwrap().to_string_lossy().into_owned()),
            kids,
        )
    }

    #[test]
    fn visits_every_level_and_collects_hits() {
        let d = tree();
        let mut names = walk_levels(vec![d.path().to_path_buf()], 10, 100, "t", |p, _| {
            children(p)
        });
        names.sort();
        assert_eq!(names.len(), 6);
        assert!(names.contains(&"c".to_string()));
    }

    #[test]
    fn depth_and_directory_caps_stop_the_walk() {
        let d = tree();
        let shallow = walk_levels(vec![d.path().to_path_buf()], 1, 100, "t", |p, _| {
            children(p)
        });
        assert_eq!(
            shallow.len(),
            3,
            "root plus its two children; a/b is level 2"
        );
        let capped = walk_levels(vec![d.path().to_path_buf()], 10, 2, "t", |p, _| children(p));
        assert_eq!(capped.len(), 2, "never more directories than the cap");
        assert!(
            walk_levels(vec![d.path().to_path_buf()], 10, 0, "t", |p, _| children(p)).is_empty()
        );
    }
}
