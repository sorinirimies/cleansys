//! "Where did my disk go?" — a size tree of one folder, biggest entries first.
//!
//! Read-only and bounded like the other walks: symlinks are not followed, a drive mounted
//! below the start folder is not entered, and the walk stops after `MAX_VISITED_DIRS`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use super::exec::{device_of_path, same_device};

const MAX_VISITED_DIRS: usize = 1_000_000;

/// One folder or file with its total size. `children` holds the biggest sub-entries (down
/// to the requested depth); `hidden` is what the cut-off ones add up to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Node {
    pub path: PathBuf,
    pub bytes: u64,
    pub is_dir: bool,
    pub children: Vec<Node>,
    /// Bytes in entries not listed in `children`.
    pub hidden: u64,
}

/// Size tree of `root`: `depth` levels of children, at most `top` per folder.
pub fn disk_usage(root: &Path, depth: usize, top: usize) -> Node {
    let visited = AtomicUsize::new(0);
    walk(root, depth, top.max(1), &visited)
}

fn walk(path: &Path, depth: usize, top: usize, visited: &AtomicUsize) -> Node {
    use rayon::prelude::*;
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Node {
            path: path.to_path_buf(),
            ..Node::default()
        };
    };
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Node {
            path: path.to_path_buf(),
            bytes: if meta.file_type().is_symlink() {
                0
            } else {
                disk_bytes(&meta)
            },
            ..Node::default()
        };
    }
    let mut node = Node {
        path: path.to_path_buf(),
        is_dir: true,
        ..Node::default()
    };
    if visited.fetch_add(1, Ordering::Relaxed) > MAX_VISITED_DIRS {
        return node;
    }
    let here = device_of_path(path);
    let Ok(rd) = fs::read_dir(path) else {
        return node;
    };
    let entries: Vec<fs::DirEntry> = rd
        .flatten()
        .filter(|e| e.file_type().map_or(true, |t| !t.is_dir()) || same_device(here, e))
        .collect();
    let mut kids: Vec<Node> = entries
        .par_iter()
        .map(|e| walk(&e.path(), depth.saturating_sub(1), top, visited))
        .collect();
    node.bytes = kids.iter().map(|k| k.bytes).sum();
    kids.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
    if depth > 0 {
        let rest = kids.split_off(top.min(kids.len()));
        node.hidden = rest.iter().map(|k| k.bytes).sum();
        node.children = kids;
    }
    node
}

// ── browser: the drill-down state every front-end shares ─────────────────

/// Entries listed per folder in the [`Browser`].
pub const BROWSE_TOP: usize = 200;

/// Levels measured per folder: the folder's entries *and* theirs, so opening a sub-folder
/// shows its contents at once (a finer measurement then replaces it in the background).
const BROWSE_DEPTH: usize = 2;

/// A delete waiting for the user's confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingDelete {
    pub path: PathBuf,
    pub bytes: u64,
    pub is_dir: bool,
    pub mode: super::trash::Mode,
    /// A reason to think twice, shown in the confirmation (see [`super::trash::warning_for`]).
    pub warning: Option<&'static str>,
}

/// "Where did my disk go?": a folder's biggest entries, opened and left one level at a
/// time, with a confirmed delete (to the trash where there is one). Measuring runs on a
/// helper thread; call [`Browser::poll`] to pick results up. The TUI (`U`), the GUI and the
/// web UI (`/usage`) all drive this one state machine.
#[derive(Debug)]
pub struct Browser {
    /// Folder shown (or being measured).
    pub path: PathBuf,
    /// Its measurement; `None` while the first one runs.
    pub node: Option<Node>,
    /// Highlighted entry of `node.children`.
    pub cursor: usize,
    /// Delete confirmation, when asked for.
    pub pending: Option<PendingDelete>,
    /// Result of the last delete (or why it was refused).
    pub message: Option<String>,
    rx: Option<std::sync::mpsc::Receiver<Node>>,
    /// Folders above this one: `(measured node, cursor)`, so going up is instant.
    stack: Vec<(Node, usize)>,
}

impl Browser {
    /// Start measuring `path`.
    pub fn open(path: PathBuf) -> Self {
        let mut b = Self {
            path: path.clone(),
            node: None,
            cursor: 0,
            pending: None,
            message: None,
            rx: None,
            stack: Vec::new(),
        };
        b.measure(path, None);
        b
    }

    /// Measure `path` in the background; `shown` is what to show meanwhile (the
    /// sub-folder's contents already known from its parent's measurement).
    fn measure(&mut self, path: PathBuf, shown: Option<Node>) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.path.clone_from(&path);
        self.node = shown;
        self.cursor = 0;
        self.rx = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(disk_usage(&path, BROWSE_DEPTH, BROWSE_TOP));
        });
    }

    /// Nothing to show yet.
    pub fn loading(&self) -> bool {
        self.node.is_none()
    }

    /// A measurement is still running (the folder may already be shown from its parent's).
    pub fn measuring(&self) -> bool {
        self.rx.is_some()
    }

    /// Pick up a finished measurement. `true` if anything changed.
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.rx else { return false };
        let node = match rx.try_recv() {
            Ok(n) => n,
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Node {
                path: self.path.clone(),
                is_dir: true,
                ..Node::default()
            },
        };
        self.rx = None;
        // Keep the highlighted entry when a finer measurement replaces a shown one.
        let keep = self
            .node
            .as_ref()
            .and_then(|n| n.children.get(self.cursor))
            .map(|c| c.path.clone());
        self.node = Some(node);
        self.cursor = keep
            .and_then(|p| self.children().iter().position(|c| c.path == p))
            .unwrap_or(0);
        true
    }

    /// Entries of the shown folder, biggest first.
    pub fn children(&self) -> &[Node] {
        self.node.as_ref().map_or(&[], |n| n.children.as_slice())
    }

    /// Move the highlight by `delta` entries (clamped).
    pub fn move_cursor(&mut self, delta: i32) {
        let len = self.children().len();
        if len > 0 {
            let at = i64::try_from(self.cursor).unwrap_or(i64::MAX);
            let max = i64::try_from(len - 1).unwrap_or(i64::MAX);
            self.cursor = usize::try_from((at + i64::from(delta)).clamp(0, max)).unwrap_or(0);
        }
    }

    /// Highlight entry `index` (ignored when out of range).
    pub fn select(&mut self, index: usize) {
        if index < self.children().len() {
            self.cursor = index;
        }
    }

    /// Open the highlighted folder. Its contents show at once when its parent's
    /// measurement already has them; a finer one follows in the background.
    pub fn descend(&mut self) {
        let Some(node) = self.node.take() else { return };
        match node.children.get(self.cursor) {
            Some(c) if c.is_dir => {
                let next = c.path.clone();
                let shown = (!c.children.is_empty() || c.bytes == 0).then(|| c.clone());
                self.stack.push((node, self.cursor));
                self.measure(next, shown);
            }
            _ => self.node = Some(node),
        }
    }

    /// Open entry `index` (highlight it, then [`Self::descend`]).
    pub fn open_child(&mut self, index: usize) {
        self.select(index);
        self.descend();
    }

    /// Back to the folder above (instant when it was shown before).
    pub fn ascend(&mut self) {
        self.pending = None;
        if let Some((node, cursor)) = self.stack.pop() {
            self.path.clone_from(&node.path);
            self.node = Some(node);
            self.cursor = cursor;
            self.rx = None;
        } else if let Some(parent) = self.path.parent().map(PathBuf::from) {
            self.measure(parent, None);
        }
    }

    /// Ask to delete the highlighted entry (to the trash by default, where there is one).
    pub fn request_delete(&mut self) {
        self.message = None;
        let Some(c) = self.children().get(self.cursor) else {
            return;
        };
        self.pending = Some(PendingDelete {
            path: c.path.clone(),
            bytes: c.bytes,
            is_dir: c.is_dir,
            mode: if super::trash::TRASH_SUPPORTED {
                super::trash::Mode::Trash
            } else {
                super::trash::Mode::Permanent
            },
            warning: super::trash::warning_for(&c.path),
        });
    }

    /// Switch the pending delete between trash and permanent (where there is a trash).
    pub fn toggle_permanent(&mut self) {
        use super::trash::Mode;
        if let Some(p) = self.pending.as_mut()
            && super::trash::TRASH_SUPPORTED
        {
            p.mode = if p.mode == Mode::Trash {
                Mode::Permanent
            } else {
                Mode::Trash
            };
        }
    }

    /// Drop the pending delete.
    pub fn cancel_delete(&mut self) {
        self.pending = None;
    }

    /// Carry out the pending delete (protected paths and the user's exclusions are
    /// refused by [`super::trash::delete_entry`]). The numbers are updated without a new
    /// measurement. Returns `true` when something was deleted. A front-end that must not
    /// block (the GUI) uses [`Self::take_pending`] and [`Self::finish_delete`] instead.
    pub fn confirm_delete(&mut self, cfg: &super::config::EngineConfig) -> bool {
        let Some(p) = self.take_pending() else {
            return false;
        };
        let r = super::trash::delete_entry(&p.path, p.mode, cfg).map(|_| ());
        self.finish_delete(&p, r)
    }

    /// The confirmed delete, to carry out elsewhere (then report it with
    /// [`Self::finish_delete`]).
    pub fn take_pending(&mut self) -> Option<PendingDelete> {
        self.pending.take()
    }

    /// Record how a delete went: the message, and on success the numbers (the entry
    /// leaves the list; this folder and the ones above shrink). Returns `true` on success.
    pub fn finish_delete(&mut self, p: &PendingDelete, result: Result<(), String>) -> bool {
        use super::trash::Mode;
        match result {
            Ok(()) => {
                let what = if p.mode == Mode::Trash {
                    "Moved to trash"
                } else {
                    "Deleted"
                };
                self.message = Some(format!(
                    "{what}: {} ({} freed)",
                    p.path.display(),
                    crate::format_size(p.bytes)
                ));
                if let Some(n) = self.node.as_mut()
                    && let Some(i) = n.children.iter().position(|c| c.path == p.path)
                {
                    n.children.remove(i);
                    n.bytes = n.bytes.saturating_sub(p.bytes);
                }
                for (anc, _) in &mut self.stack {
                    anc.bytes = anc.bytes.saturating_sub(p.bytes);
                }
                self.move_cursor(0);
                true
            }
            Err(e) => {
                self.message = Some(format!("Not deleted: {e}"));
                false
            }
        }
    }
}

/// Space the file really occupies (a sparse VM disk is not as big as its length).
#[cfg(unix)]
fn disk_bytes(m: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    m.blocks().saturating_mul(512)
}

#[cfg(not(unix))]
fn disk_bytes(m: &fs::Metadata) -> u64 {
    m.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(p: &Path, n: usize) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, vec![b'x'; n]).unwrap();
    }

    #[test]
    fn sums_folders_and_lists_the_biggest_first() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        // sizes are on-disk (block) sizes, so use clearly different magnitudes
        write(&r.join("big/a"), 2_000_000);
        write(&r.join("big/b"), 1_000_000);
        write(&r.join("small/c"), 100_000);
        write(&r.join("tiny"), 5);
        let n = disk_usage(r, 1, 2);
        assert_eq!(n.children.len(), 2);
        assert!(n.children[0].path.ends_with("big"));
        assert!(n.children[1].path.ends_with("small"));
        assert!(n.children[0].bytes >= 3_000_000);
        assert!(n.hidden > 0, "the cut-off entry is accounted for");
        let listed: u64 = n.children.iter().map(|c| c.bytes).sum();
        assert_eq!(n.bytes, listed + n.hidden);
        assert!(
            n.children[0].children.is_empty(),
            "depth 1: no grandchildren"
        );
    }

    fn settle(b: &mut Browser) {
        for _ in 0..2000 {
            b.poll();
            if !b.measuring() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("measuring never finished");
    }

    fn tree() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        write(&d.path().join("big/inner/f"), 2_000_000);
        write(&d.path().join("big/g"), 500_000);
        write(&d.path().join("small/f"), 10_000);
        d
    }

    #[test]
    fn browser_opens_a_folder_at_once_and_comes_back_to_the_same_row() {
        let d = tree();
        let mut b = Browser::open(d.path().to_path_buf());
        assert!(b.loading());
        settle(&mut b);
        assert!(b.children()[0].path.ends_with("big"));
        b.descend();
        assert!(b.path.ends_with("big"));
        assert!(!b.loading(), "shown at once from the parent's measurement");
        assert!(b.children()[0].path.ends_with("inner"));
        settle(&mut b);
        assert!(
            b.children()[0].path.ends_with("inner"),
            "the finer result agrees"
        );
        b.ascend();
        assert_eq!(b.path, d.path());
        assert!(!b.loading() && !b.measuring(), "going up is instant");
        b.open_child(1);
        assert!(b.path.ends_with("small"));
        settle(&mut b);
        b.ascend();
        assert_eq!(b.cursor, 1, "the row it came from");
    }

    #[test]
    fn browser_files_cannot_be_opened_and_the_cursor_is_clamped() {
        let d = tree();
        let mut b = Browser::open(d.path().join("big"));
        settle(&mut b);
        b.move_cursor(100);
        assert_eq!(b.cursor, b.children().len() - 1);
        b.move_cursor(-100);
        assert_eq!(b.cursor, 0);
        b.select(99);
        assert_eq!(b.cursor, 0, "out of range is ignored");
        b.select(1); // the file `g`
        b.descend();
        assert!(b.path.ends_with("big"), "a file is not opened");
    }

    #[test]
    fn browser_delete_needs_confirmation_refuses_exclusions_and_updates_the_numbers() {
        use super::super::config::EngineConfig;
        use super::super::trash::Mode;
        let d = tree();
        let mut b = Browser::open(d.path().to_path_buf());
        settle(&mut b);
        let before = b.node.as_ref().unwrap().bytes;
        b.request_delete();
        b.cancel_delete();
        assert!(b.pending.is_none() && d.path().join("big").exists());
        assert!(
            !b.confirm_delete(&EngineConfig::default()),
            "nothing pending"
        );

        // Excluded: refused.
        let cfg = EngineConfig {
            exclude: vec![d.path().join("big").to_string_lossy().into_owned()],
            ..EngineConfig::default()
        };
        b.request_delete();
        b.pending.as_mut().unwrap().mode = Mode::Permanent;
        assert!(!b.confirm_delete(&cfg));
        assert!(b.message.as_deref().unwrap().starts_with("Not deleted"));
        assert!(d.path().join("big").exists());

        // Permanent (a test never touches the real trash).
        b.request_delete();
        b.toggle_permanent();
        b.pending.as_mut().unwrap().mode = Mode::Permanent;
        assert!(b.confirm_delete(&EngineConfig::default()));
        assert!(!d.path().join("big").exists());
        assert_eq!(b.children().len(), 1);
        assert!(b.node.as_ref().unwrap().bytes < before);
        assert!(b.message.as_deref().unwrap().starts_with("Deleted"));
    }
}
