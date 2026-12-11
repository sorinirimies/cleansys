//! Deep clean: find big and long-untouched files in the configured deep roots.
//!
//! Strictly bounded: only the given roots are searched, symlinks are never followed, a
//! drive mounted below a root is skipped, hidden folders and build/dependency trees are
//! not entered (other cleaners own those), and the walk stops after `MAX_VISITED_DIRS`
//! directories. Only the biggest `MAX_MATCHES` hits are kept.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::config::EngineConfig;
use super::exec::{SKIP_DESCENT, device_of_path, same_device};
use super::safety::{is_excluded, is_protected};

/// Hard cap on directories visited per deep search.
const MAX_VISITED_DIRS: usize = 500_000;
/// Most matches kept (the biggest ones).
const MAX_MATCHES: usize = 5_000;
/// Folders deeper than this below a root are not searched.
const MAX_DEPTH: usize = 24;

/// Trees owned by an installed application: a file in there is part of that app, not
/// something forgotten (Wine prefixes, Steam libraries, the Android SDK, ...).
const APP_TREES: &[&str] = &[
    "drive_c",
    "steamapps",
    "Sdk",
    "Program Files",
    "Program Files (x86)",
    "WindowsApps",
    "Windows",
];

/// Folders directly in the home folder that the deep scan never enters: the OS's own
/// per-app data (`~/Library` on macOS — app containers, Mail, Messages, iCloud Drive in
/// `Mobile Documents`, Dropbox/OneDrive/Google Drive in `CloudStorage`; `AppData` on
/// Windows). They hold hundreds of thousands of small files, so walking them made the
/// deep scan slow, and the caches in them are handled by dedicated cleaners. Deleting a
/// "large file" in a cloud folder would also delete it from the cloud.
const HOME_SYSTEM_TREES: &[&str] = if cfg!(target_os = "macos") {
    &["Library"]
} else if cfg!(windows) {
    &["AppData", "OneDrive"]
} else {
    &[]
};

/// Document bundles (folders that macOS shows as one file). Removing a file inside one
/// corrupts it — a Photos or Final Cut library — so the deep scan never looks inside.
const BUNDLE_SUFFIXES: &[&str] = &[
    ".app",
    ".photoslibrary",
    ".photolibrary",
    ".musiclibrary",
    ".tvlibrary",
    ".aplibrary",
    ".imovielibrary",
    ".fcpbundle",
    ".logicx",
    ".band",
    ".lrlibrary",
    ".lrdata",
    ".bundle",
    ".framework",
    ".xcarchive",
    ".sparsebundle",
];

/// Does the deep scan skip directory `name` found in `parent`?
fn skip_deep_dir(parent: &Path, name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if BUNDLE_SUFFIXES.iter().any(|s| lower.ends_with(s)) {
        return true;
    }
    if HOME_SYSTEM_TREES.contains(&name) || (cfg!(windows) && name.starts_with("OneDrive")) {
        return crate::cleaners::platform::home_dir().is_some_and(|h| h == parent);
    }
    false
}

/// What to look for.
#[derive(Debug, Clone)]
pub struct Query {
    pub roots: Vec<PathBuf>,
    pub min_bytes: u64,
    /// Not modified for at least this long (zero = any age).
    pub min_age: Duration,
    /// Lower-case extensions without the dot; empty = any.
    pub extensions: Vec<String>,
    /// Lower-case file names: exact, `*suffix` or `prefix*`. A file passes when it matches
    /// an extension *or* a name; both empty = any file.
    pub names: Vec<String>,
}

impl Query {
    fn accepts(&self, name: &str, size: u64, modified: Option<SystemTime>) -> bool {
        if size == 0 || size < self.min_bytes {
            return false;
        }
        if (!self.extensions.is_empty() || !self.names.is_empty())
            && !name_matches(name, &self.extensions, &self.names)
        {
            return false;
        }
        if !self.min_age.is_zero() {
            let age = modified
                .and_then(|m| SystemTime::now().duration_since(m).ok())
                .unwrap_or_default();
            if age < self.min_age {
                return false;
            }
        }
        true
    }
}

/// `name` has one of `extensions` (lower-case, no dot) or matches one of `names`
/// (lower-case: exact, `*suffix` or `prefix*`). The two lists are alternatives.
fn name_matches(name: &str, extensions: &[String], names: &[String]) -> bool {
    let lower = name.to_ascii_lowercase();
    let by_ext = extensions.iter().any(|e| {
        lower.len() > e.len()
            && lower.ends_with(e.as_str())
            && lower.as_bytes()[lower.len() - e.len() - 1] == b'.'
    });
    by_ext
        || names.iter().any(|n| {
            if let Some(suffix) = n.strip_prefix('*') {
                lower.ends_with(suffix) && lower.len() > suffix.len()
            } else if let Some(prefix) = n.strip_suffix('*') {
                lower.starts_with(prefix) && lower.len() > prefix.len()
            } else {
                lower == *n
            }
        })
}

/// Name filters of the built-in and user small-file cleaners (`min_mb` below the index
/// threshold, by extension or name: editor swap files, `.DS_Store`, backups). The shared
/// index records their files too, so they need no walk of their own.
fn small_filters() -> &'static (Vec<String>, Vec<String>) {
    static F: std::sync::OnceLock<(Vec<String>, Vec<String>)> = std::sync::OnceLock::new();
    F.get_or_init(|| {
        let mut ext = std::collections::BTreeSet::new();
        let mut names = std::collections::BTreeSet::new();
        let specs =
            super::registry::load_all_unfiltered(super::registry::user_spec_dir().as_deref());
        for spec in &specs {
            for a in &spec.actions {
                if let super::spec::Action::LargeFiles {
                    min_mb,
                    extensions,
                    names: n,
                    ..
                } = a
                    && min_mb.saturating_mul(1 << 20) < INDEX_MIN_BYTES
                    && !(extensions.is_empty() && n.is_empty())
                {
                    ext.extend(extensions.iter().map(|e| e.to_ascii_lowercase()));
                    names.extend(n.iter().map(|e| e.to_ascii_lowercase()));
                }
            }
        }
        (ext.into_iter().collect(), names.into_iter().collect())
    })
}

/// The shared index holds every file `q` can accept.
fn index_covers(q: &Query) -> bool {
    if q.min_bytes >= INDEX_MIN_BYTES {
        return true;
    }
    let (ext, names) = small_filters();
    (!q.extensions.is_empty() || !q.names.is_empty())
        && q.extensions.iter().all(|e| ext.contains(e))
        && q.names.iter().all(|n| names.contains(n))
}

/// A regular file seen by the walk.
#[derive(Debug, Clone)]
struct Entry {
    path: PathBuf,
    size: u64,
    modified: Option<SystemTime>,
}

/// Smallest file the shared index records. Queries below it walk on their own.
const INDEX_MIN_BYTES: u64 = 1 << 20;
/// How long a shared index may be reused (one scan, however long the cleaners take).
const INDEX_TTL: Duration = Duration::from_secs(60);

type Shared = std::sync::Arc<Vec<Entry>>;

type Cache = std::collections::HashMap<Vec<PathBuf>, (std::time::Instant, Shared)>;

fn index_cache() -> &'static std::sync::Mutex<Cache> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Cache>> = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Forget the shared file index (a scan is about to start, or files were removed).
pub fn clear_index() {
    if let Ok(mut g) = index_cache().lock() {
        g.clear();
    }
}

/// Walk `roots` once, recording every file `keep(name, size, modified)` accepts.
fn walk<K>(roots: &[PathBuf], keep: &K) -> Vec<Entry>
where
    K: Fn(&str, u64, Option<SystemTime>) -> bool + Sync,
{
    let found: Vec<Vec<Entry>> = super::walk::walk_levels(
        roots.to_vec(),
        MAX_DEPTH,
        MAX_VISITED_DIRS,
        "deep scan",
        |d, _| {
            let (files, dirs) = scan_dir(d, keep);
            ((!files.is_empty()).then_some(files), dirs)
        },
    );
    found.into_iter().flatten().collect()
}

/// One walk shared by every large-file / duplicate cleaner of a scan, instead of one
/// walk of the whole home folder each. Builds are serialised on a helper thread (like the
/// project index) so a waiting scan worker never runs a nested parallel walk itself.
fn shared_index(roots: &[PathBuf]) -> Shared {
    static BUILD: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _build = BUILD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Ok(g) = index_cache().lock()
        && let Some((at, idx)) = g.get(roots)
        && at.elapsed() < INDEX_TTL
    {
        return idx.clone();
    }
    // Big files, and the small ones a small-file cleaner looks for by name.
    let (ext, names) = small_filters();
    let keep = |name: &str, size: u64, _: Option<SystemTime>| {
        size >= INDEX_MIN_BYTES || (size > 0 && name_matches(name, ext, names))
    };
    let entries =
        std::thread::scope(|sc| sc.spawn(|| walk(roots, &keep)).join().unwrap_or_default());
    let idx: Shared = std::sync::Arc::new(entries);
    if let Ok(mut g) = index_cache().lock() {
        g.insert(roots.to_vec(), (std::time::Instant::now(), idx.clone()));
    }
    idx
}

/// `(path, bytes)` of every matching file, biggest first.
pub fn find_files(q: &Query, cfg: &EngineConfig) -> Vec<(PathBuf, u64)> {
    let mut hits: Vec<(PathBuf, u64)> = if index_covers(q) {
        shared_index(&q.roots)
            .iter()
            .filter(|e| {
                let name = e.path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                q.accepts(name, e.size, e.modified)
            })
            .map(|e| (e.path.clone(), e.size))
            .collect()
    } else {
        walk(&q.roots, &|n: &str, s, m| q.accepts(n, s, m))
            .into_iter()
            .map(|e| (e.path, e.size))
            .collect()
    };
    hits.retain(|(p, _)| !is_protected(p) && !is_excluded(p, &cfg.exclude));
    hits.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    hits.truncate(MAX_MATCHES);
    hits
}

fn scan_dir<K>(dir: &Path, keep: &K) -> (Vec<Entry>, Vec<PathBuf>)
where
    K: Fn(&str, u64, Option<SystemTime>) -> bool,
{
    let Ok(rd) = fs::read_dir(dir) else {
        return (Vec::new(), Vec::new());
    };
    let here = device_of_path(dir);
    let mut found = Vec::new();
    let mut children = Vec::new();
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let name = e.file_name();
        let Some(name) = name.to_str() else { continue };
        if ft.is_file() {
            if let Ok(m) = e.metadata() {
                let modified = m.modified().ok();
                if keep(name, m.len(), modified) {
                    found.push(Entry {
                        path: e.path(),
                        size: m.len(),
                        modified,
                    });
                }
            }
        } else if ft.is_dir()
            && !name.starts_with('.')
            && !SKIP_DESCENT.contains(&name)
            && !APP_TREES.contains(&name)
            && !skip_deep_dir(dir, name)
            && (name != "mod" || dir.file_name().is_none_or(|d| d != "pkg")) // Go module cache
            && same_device(here, &e)
        {
            children.push(e.path());
        }
    }
    (found, children)
}

/// Redundant copies of identical files: `(path, bytes)` of every file that has a
/// byte-for-byte twin elsewhere in the roots, biggest first. One copy per group — the
/// oldest, then the shortest path — is the keeper and is never listed. Hard links to the
/// same data are not duplicates (removing one frees nothing).
pub fn find_duplicates(q: &Query, cfg: &EngineConfig) -> Vec<(PathBuf, u64)> {
    use rayon::prelude::*;
    use std::collections::HashMap;

    // Candidates by size: a file with a unique size cannot have a twin.
    let mut by_size: HashMap<u64, Vec<PathBuf>> = HashMap::new();
    for (p, size) in find_files(q, cfg) {
        by_size.entry(size).or_default().push(p);
    }
    let groups: Vec<(u64, Vec<PathBuf>)> = by_size
        .into_iter()
        .map(|(size, v)| (size, unique_inodes(v)))
        .filter(|(_, v)| v.len() > 1)
        .collect();

    let mut out: Vec<(PathBuf, u64)> = groups
        .par_iter()
        .flat_map_iter(|(size, paths)| {
            // Cheap first: hash samples (the start, the end and blocks spread between), then
            // the whole file of the survivors. Files of one size with one header (training
            // checkpoints, VM disks) split on the samples without being read whole.
            let mut by_head: HashMap<u64, Vec<&PathBuf>> = HashMap::new();
            for p in paths {
                if let Some(h) = sample_hash(p, *size) {
                    by_head.entry(h).or_default().push(p);
                }
            }
            let mut dups = Vec::new();
            for same_head in by_head.into_values().filter(|v| v.len() > 1) {
                // A pair (the usual case) is compared byte for byte below anyway: hashing
                // both whole first would read each file twice for nothing.
                let candidates: Vec<Vec<&PathBuf>> = if same_head.len() == 2 {
                    vec![same_head]
                } else {
                    let mut by_full: HashMap<u64, Vec<&PathBuf>> = HashMap::new();
                    for p in same_head {
                        if let Some(h) = hash_file(p) {
                            by_full.entry(h).or_default().push(p);
                        }
                    }
                    by_full.into_values().collect()
                };
                for mut twins in candidates.into_iter().filter(|v| v.len() > 1) {
                    // One `stat` per file, not one per comparison.
                    twins.sort_by_cached_key(|p| {
                        (
                            fs::metadata(p).and_then(|m| m.modified()).ok(),
                            p.as_os_str().len(),
                            (*p).clone(),
                        )
                    });
                    let keeper = twins[0];
                    // The hash is not proof: only offer files that really are identical.
                    dups.extend(
                        twins[1..]
                            .iter()
                            .filter(|p| same_bytes(keeper, p))
                            .map(|p| ((*p).clone(), *size)),
                    );
                }
            }
            dups
        })
        .collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out
}

/// Drop paths that are hard links to a file already in the list.
#[cfg(unix)]
fn unique_inodes(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let mut seen = std::collections::HashSet::new();
    paths
        .into_iter()
        .filter(|p| fs::symlink_metadata(p).is_ok_and(|m| seen.insert((m.dev(), m.ino()))))
        .collect()
}

#[cfg(not(unix))]
fn unique_inodes(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    paths
}

/// A fast, non-cryptographic 64-bit hash state (multiply-xorshift over 8-byte words).
/// Equal hashes are never taken as proof: twins are compared byte for byte at the end.
#[derive(Debug, Clone, Copy)]
struct FastHash(u64);

impl FastHash {
    const K: u64 = 0x9E37_79B9_7F4A_7C15;

    fn new() -> Self {
        Self(Self::K)
    }

    fn word(&mut self, w: u64) {
        self.0 = (self.0 ^ w).wrapping_mul(Self::K).rotate_left(29);
    }

    fn write(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks::<8>();
        for w in words {
            self.word(u64::from_le_bytes(*w));
        }
        let mut tail = [0u8; 8];
        tail[..rest.len()].copy_from_slice(rest);
        self.word(u64::from_le_bytes(tail) ^ (rest.len() as u64) << 56);
    }

    fn finish(self) -> u64 {
        let mut x = self.0;
        x ^= x >> 33;
        x = x.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
        x ^ (x >> 33)
    }
}

/// Hash of the whole file.
fn hash_file(p: &Path) -> Option<u64> {
    use std::io::Read;
    let mut f = fs::File::open(p).ok()?;
    let mut h = FastHash::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.write(&buf[..n]);
    }
    Some(h.finish())
}

/// Blocks read by [`sample_hash`] between the first and the last 64 KiB.
const SAMPLES: u64 = 14;
const SAMPLE_BYTES: u64 = 4096;
const EDGE_BYTES: u64 = 64 * 1024;

/// Hash of the first and last 64 KiB and [`SAMPLES`] blocks spread evenly between
/// them (the whole file when it is small). At most ~190 KiB read per file.
fn sample_hash(p: &Path, size: u64) -> Option<u64> {
    if size <= 2 * EDGE_BYTES + SAMPLES * SAMPLE_BYTES {
        return hash_file(p);
    }
    let f = fs::File::open(p).ok()?;
    let mut h = FastHash::new();
    let mut buf = vec![0u8; usize::try_from(EDGE_BYTES).ok()?];
    let mut read_at = |off: u64, len: u64, h: &mut FastHash| -> Option<()> {
        let len = usize::try_from(len).ok()?;
        read_exact_at(&f, &mut buf[..len], off).ok()?;
        h.write(&buf[..len]);
        Some(())
    };
    read_at(0, EDGE_BYTES, &mut h)?;
    let span = size - 2 * EDGE_BYTES - SAMPLE_BYTES;
    for i in 0..SAMPLES {
        read_at(EDGE_BYTES + span * i / (SAMPLES - 1), SAMPLE_BYTES, &mut h)?;
    }
    read_at(size - EDGE_BYTES, EDGE_BYTES, &mut h)?;
    Some(h.finish())
}

#[cfg(unix)]
fn read_exact_at(f: &fs::File, buf: &mut [u8], off: u64) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(f, buf, off)
}

#[cfg(not(unix))]
fn read_exact_at(mut f: &fs::File, buf: &mut [u8], off: u64) -> std::io::Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    f.seek(SeekFrom::Start(off))?;
    f.read_exact(buf)
}

fn same_bytes(a: &Path, b: &Path) -> bool {
    use std::io::Read;
    let (Ok(mut fa), Ok(mut fb)) = (fs::File::open(a), fs::File::open(b)) else {
        return false;
    };
    let (mut ba, mut bb) = (vec![0u8; 256 * 1024], vec![0u8; 256 * 1024]);
    loop {
        let Ok(na) = fa.read(&mut ba) else {
            return false;
        };
        let mut nb = 0;
        while nb < na {
            match fb.read(&mut bb[nb..na]) {
                Ok(0) | Err(_) => return false,
                Ok(n) => nb += n,
            }
        }
        if na == 0 {
            return matches!(fb.read(&mut bb), Ok(0));
        }
        if ba[..na] != bb[..na] {
            return false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(p: &Path, bytes: usize) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, vec![b'x'; bytes]).unwrap();
    }

    fn query(root: &Path) -> Query {
        Query {
            roots: vec![root.to_path_buf()],
            min_bytes: 1000,
            min_age: Duration::ZERO,
            extensions: Vec::new(),
            names: Vec::new(),
        }
    }

    #[test]
    fn names_and_extensions_are_alternatives() {
        let q = Query {
            roots: vec![],
            min_bytes: 0,
            min_age: Duration::ZERO,
            extensions: vec!["bak".into()],
            names: vec![".ds_store".into(), "*~".into(), "._*".into()],
        };
        let hit = |n: &str| q.accepts(n, 10, None);
        assert!(hit(".DS_Store") && hit("notes.txt~") && hit("a.BAK") && hit("._img.jpg"));
        assert!(!hit("~") && !hit("notes.txt") && !hit("ds_store.txt"));
    }

    #[test]
    fn finds_big_files_biggest_first_and_skips_small_hidden_and_build_dirs() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        write(&r.join("a/big.bin"), 5000);
        write(&r.join("b/bigger.bin"), 9000);
        write(&r.join("small.bin"), 10);
        write(&r.join(".hidden/huge.bin"), 90_000);
        write(&r.join("proj/node_modules/huge.bin"), 90_000);
        write(&r.join("pfx/drive_c/huge.bin"), 90_000);
        write(&r.join("Android/Sdk/huge.img"), 90_000);
        let hits = find_files(&query(r), &EngineConfig::default());
        let names: Vec<_> = hits
            .iter()
            .map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["bigger.bin", "big.bin"]);
    }

    /// One attempt: does a second query inside the TTL reuse the first walk?
    /// `None` = a concurrent test (any scan calls the global `clear_index()`) wiped the cache
    /// between the two queries, so this attempt proves nothing either way.
    fn second_query_reuses_walk() -> Option<(usize, usize)> {
        let tmp = tempfile::tempdir().unwrap();
        write(&tmp.path().join("a.iso"), 3 << 20);
        write(&tmp.path().join("b.zip"), 3 << 20);
        let cfg = EngineConfig::default();
        let mut q = query(tmp.path());
        q.min_bytes = 2 << 20;
        q.extensions = vec!["iso".into()];
        let iso = find_files(&q, &cfg);
        // Delete the files: a second query inside the TTL is answered from the index.
        std::fs::remove_file(tmp.path().join("b.zip")).unwrap();
        q.extensions = vec!["zip".into()];
        let zip = find_files(&q, &cfg);
        if zip.is_empty() {
            return None;
        }
        // The cleared index walks again (and now finds nothing).
        clear_index();
        assert!(
            find_files(&q, &cfg).is_empty(),
            "a cleared index walks again"
        );
        Some((iso.len(), zip.len()))
    }

    #[test]
    fn queries_share_one_walk_and_still_filter_on_their_own() {
        // A racing `clear_index()` can only make an attempt inconclusive (never a false
        // positive), so retry on fresh directories until one runs undisturbed.
        let got = (0..50).find_map(|_| second_query_reuses_walk());
        assert_eq!(got, Some((1, 1)), "second query reused the first walk");
    }

    /// Like [`second_query_reuses_walk`], for the small files the index records by name.
    fn small_named_files_come_from_the_shared_walk() -> Option<()> {
        let tmp = tempfile::tempdir().unwrap();
        write(&tmp.path().join("notes.txt.swp"), 12);
        write(&tmp.path().join("old.bak"), 34);
        write(&tmp.path().join("plain.txt"), 56);
        let cfg = EngineConfig::default();
        let mut q = query(tmp.path());
        q.min_bytes = 0;
        q.extensions = vec!["swp".into()];
        assert!(
            index_covers(&q),
            "the built-in vim-swap cleaner's filter is indexed"
        );
        assert_eq!(find_files(&q, &cfg).len(), 1);
        std::fs::remove_file(tmp.path().join("old.bak")).unwrap();
        q.extensions = vec!["bak".into()];
        (find_files(&q, &cfg).len() == 1).then_some(())
    }

    #[test]
    fn small_file_cleaners_share_the_walk_and_unknown_filters_walk_alone() {
        assert!(
            (0..50)
                .find_map(|_| small_named_files_come_from_the_shared_walk())
                .is_some(),
            "a second small-file query reused the walk"
        );
        let d = tempfile::tempdir().unwrap();
        write(&d.path().join("x.weird"), 7);
        let mut q = query(d.path());
        q.min_bytes = 0;
        q.extensions = vec!["weird".into()];
        assert!(!index_covers(&q), "not a built-in filter");
        assert_eq!(
            find_files(&q, &EngineConfig::default()).len(),
            1,
            "found by its own walk"
        );
        q.extensions.clear();
        assert!(!index_covers(&q), "every file of any size is never indexed");
    }

    #[test]
    fn name_matching_needs_a_real_extension_dot() {
        let e = |n: &str| name_matches(n, &["swp".into()], &[]);
        assert!(e("a.swp") && e("A.SWP") && e(".x.swp"));
        assert!(!e("swp") && !e("aswp") && !e(".swp_old"));
        assert!(e(".swp"), "as before: the name ends in .swp");
        let n = |x: &str| name_matches(x, &[], &["*~".into(), "._*".into(), "thumbs.db".into()]);
        assert!(n("file~") && n("._x") && n("Thumbs.db"));
        assert!(!n("~") && !n("._") && !n("thumbs.dbx"));
    }

    #[test]
    fn extension_filter_is_case_insensitive() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        write(&r.join("a.ISO"), 2000);
        write(&r.join("b.txt"), 2000);
        let mut q = query(r);
        q.extensions = vec!["iso".into()];
        let hits = find_files(&q, &EngineConfig::default());
        assert_eq!(hits.len(), 1);
        assert!(hits[0].0.ends_with("a.ISO"));
    }

    #[test]
    fn age_filter_skips_fresh_files() {
        let d = tempfile::tempdir().unwrap();
        write(&d.path().join("new.bin"), 2000);
        let mut q = query(d.path());
        q.min_age = Duration::from_secs(30 * 86_400);
        assert!(find_files(&q, &EngineConfig::default()).is_empty());
    }

    #[test]
    fn user_exclusions_are_honoured() {
        let d = tempfile::tempdir().unwrap();
        write(&d.path().join("keep/x.bin"), 2000);
        write(&d.path().join("drop/y.bin"), 2000);
        let cfg = EngineConfig {
            exclude: vec![format!("{}/keep", d.path().display())],
            ..EngineConfig::default()
        };
        let hits = find_files(&query(d.path()), &cfg);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].0.ends_with("drop/y.bin"));
    }

    #[test]
    fn duplicates_keep_the_oldest_and_ignore_near_twins_and_hard_links() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        write(&r.join("a/orig.bin"), 3000);
        std::thread::sleep(Duration::from_millis(20));
        write(&r.join("b/copy.bin"), 3000);
        write(&r.join("c/copy2.bin"), 3000);
        // same size, different content
        fs::create_dir_all(r.join("d")).unwrap();
        let mut other = vec![b'x'; 3000];
        other[2999] = b'y';
        fs::write(r.join("d/other.bin"), other).unwrap();
        #[cfg(unix)]
        fs::hard_link(r.join("a/orig.bin"), r.join("a/link.bin")).unwrap();
        let hits = find_duplicates(&query(r), &EngineConfig::default());
        let mut names: Vec<_> = hits
            .iter()
            .map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["copy.bin", "copy2.bin"]);
    }

    #[test]
    fn a_pair_with_the_same_start_is_only_a_duplicate_when_every_byte_matches() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        // Same size and the same first 64 KiB: only the tail tells them apart.
        let same = vec![b'z'; 200_000];
        let mut tail = same.clone();
        tail[199_999] = b'q';
        fs::create_dir_all(r.join("p")).unwrap();
        fs::write(r.join("p/one.bin"), &same).unwrap();
        fs::write(r.join("p/two.bin"), &tail).unwrap();
        assert!(
            find_duplicates(&query(r), &EngineConfig::default()).is_empty(),
            "a near twin is never offered"
        );
        // A real twin of a different size is found (and only the newer copy is offered).
        let other = vec![b'w'; 150_000];
        fs::write(r.join("p/old.bin"), &other).unwrap();
        std::thread::sleep(Duration::from_millis(20));
        fs::write(r.join("p/new.bin"), &other).unwrap();
        let hits = find_duplicates(&query(r), &EngineConfig::default());
        assert_eq!(hits.len(), 1);
        assert!(hits[0].0.ends_with("new.bin"));
        assert_eq!(hits[0].1, 150_000);
    }

    #[test]
    fn files_that_differ_only_between_the_samples_are_never_twins() {
        let size = 3 << 20;
        let base = vec![7u8; size];
        // A byte no sample reads: just past the first spread block.
        let mut odd = base.clone();
        let off = usize::try_from(EDGE_BYTES + SAMPLE_BYTES + 100).unwrap();
        odd[off] = 8;
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        fs::create_dir_all(r.join("p")).unwrap();
        fs::write(r.join("p/a.bin"), &base).unwrap();
        fs::write(r.join("p/b.bin"), &odd).unwrap();
        let (a, b) = (r.join("p/a.bin"), r.join("p/b.bin"));
        let n = size as u64;
        assert_eq!(
            sample_hash(&a, n),
            sample_hash(&b, n),
            "the samples can't tell them apart"
        );
        assert_ne!(hash_file(&a), hash_file(&b));
        clear_index();
        assert!(
            find_duplicates(&query(r), &EngineConfig::default()).is_empty(),
            "a pair: the byte comparison refuses it"
        );
        // A group of three (whole-file hashes): only the real twin is offered.
        std::thread::sleep(Duration::from_millis(20));
        fs::write(r.join("p/c.bin"), &base).unwrap();
        clear_index();
        let hits = find_duplicates(&query(r), &EngineConfig::default());
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!(hits[0].0.ends_with("c.bin"), "the newer copy of a.bin");
    }

    #[test]
    fn samples_split_files_that_differ_at_the_end_or_in_a_sampled_block() {
        let size = 2 << 20;
        let d = tempfile::tempdir().unwrap();
        let base = vec![1u8; size];
        let p0 = d.path().join("0");
        fs::write(&p0, &base).unwrap();
        let n = size as u64;
        let h0 = sample_hash(&p0, n);
        for at in [size - 1, usize::try_from(EDGE_BYTES).unwrap(), 10] {
            let mut v = base.clone();
            v[at] = 2;
            let p = d.path().join(format!("{at}"));
            fs::write(&p, &v).unwrap();
            assert_ne!(sample_hash(&p, n), h0, "a change at {at} is sampled");
        }
        // Small files are hashed whole.
        let small = d.path().join("s");
        fs::write(&small, b"abc").unwrap();
        assert_eq!(sample_hash(&small, 3), hash_file(&small));
    }

    #[test]
    fn fast_hash_sees_length_and_order() {
        let h = |b: &[u8]| {
            let mut x = FastHash::new();
            x.write(b);
            x.finish()
        };
        assert_ne!(h(b""), h(b"\0"));
        assert_ne!(h(b"ab"), h(b"ba"));
        assert_ne!(h(&[0u8; 8]), h(&[0u8; 9]));
        assert_eq!(h(b"same"), h(b"same"));
    }

    #[test]
    fn bundles_are_never_entered_and_os_trees_only_at_the_home_root() {
        let home = crate::cleaners::platform::home_dir().unwrap_or_default();
        for bundle in [
            "Photos Library.photoslibrary",
            "Movie.fcpbundle",
            "Xcode.app",
            "song.LOGICX",
        ] {
            assert!(skip_deep_dir(Path::new("/x/Pictures"), bundle), "{bundle}");
        }
        assert!(!skip_deep_dir(Path::new("/x"), "Movies"));
        // `Library` / `AppData` count only right in the home folder (a project may have
        // its own `Library` folder, e.g. Unity's, and those are still searched).
        if cfg!(target_os = "macos") {
            assert!(skip_deep_dir(&home, "Library"));
        }
        if cfg!(windows) {
            assert!(skip_deep_dir(&home, "AppData") && skip_deep_dir(&home, "OneDrive - Acme"));
        }
        assert!(!skip_deep_dir(&home.join("game"), "Library"));
        if cfg!(target_os = "linux") {
            assert!(!skip_deep_dir(&home, "Library"), "nothing special on Linux");
        }
    }
}
