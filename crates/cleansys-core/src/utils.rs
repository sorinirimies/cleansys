use anyhow::{Context, Result};
use colored::Colorize;
use std::io::{self, Write};
use std::process::Command;

/// Replace the file at `path` with `bytes`, all or nothing: the bytes go to a temporary file
/// beside it, are flushed to disk, and only then renamed over the old one (and the folder
/// flushed on Unix). A crash or a power cut leaves the old file or the new, never a truncated
/// one, and a reader never sees a half-written file. Missing folders are created.
pub fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty());
    if let Some(d) = dir {
        std::fs::create_dir_all(d)?;
    }
    let mut tmp =
        tempfile::NamedTempFile::new_in(dir.unwrap_or_else(|| std::path::Path::new(".")))?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    #[cfg(unix)]
    if let Some(d) = dir {
        // Make the rename itself durable. Best effort: some filesystems refuse to sync a folder.
        let _ = std::fs::File::open(d).and_then(|f| f.sync_all());
    }
    Ok(())
}

/// How long a measuring command (a dry run, `yarn cache dir`, `git ls-files`) may take
/// before it is given up on. A stuck program (a Docker socket nobody answers) must not
/// hold a scan up forever.
pub const PROBE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// Programs that ran past [`PROBE_TIMEOUT`] once: not asked again in this process, so
/// the other cleaners that use them answer at once (a circuit breaker that stays open).
fn stuck_programs() -> &'static std::sync::Mutex<std::collections::HashSet<std::ffi::OsString>> {
    static S: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<std::ffi::OsString>>> =
        std::sync::OnceLock::new();
    S.get_or_init(Default::default)
}

/// Run `cmd` (stdin closed) and collect its output, killing it after `limit`. A program
/// that timed out before is not started again: `TimedOut` at once.
pub fn output_within(
    cmd: &mut Command,
    limit: std::time::Duration,
) -> io::Result<std::process::Output> {
    use std::io::Read;
    let program = cmd.get_program().to_os_string();
    if stuck_programs()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .contains(&program)
    {
        return Err(io::Error::new(io::ErrorKind::TimedOut, "timed out before"));
    }
    let mut child = cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    // Read both pipes while waiting, so a chatty program never blocks on a full pipe.
    let drain = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut v = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut v);
            }
            v
        })
    };
    let out = drain(
        child
            .stdout
            .take()
            .map(|r| Box::new(r) as Box<dyn Read + Send>),
    );
    let err = drain(
        child
            .stderr
            .take()
            .map(|r| Box::new(r) as Box<dyn Read + Send>),
    );
    let deadline = std::time::Instant::now() + limit;
    let mut pause = std::time::Duration::from_millis(1);
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            stuck_programs()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(program);
            return Err(io::Error::new(io::ErrorKind::TimedOut, "took too long"));
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(std::time::Duration::from_millis(50));
    };
    Ok(std::process::Output {
        status,
        stdout: out.join().unwrap_or_default(),
        stderr: err.join().unwrap_or_default(),
    })
}

/// Check if the program is running with root privileges (Unix) or an
/// elevated/Administrator token (Windows).
#[cfg(unix)]
#[allow(unsafe_code, reason = "libc::geteuid has no safe std equivalent")]
pub fn check_root() -> bool {
    (unsafe { libc::geteuid() }) == 0
}

/// Check if the current process token is elevated (running "as Administrator").
#[cfg(windows)]
pub fn check_root() -> bool {
    is_elevated::is_elevated()
}

#[cfg(not(any(unix, windows)))]
pub fn check_root() -> bool {
    false
}

/// Whether this platform's elevation model matches the interactive
/// sudo-password-prompt flow (Unix: `sudo -S`). Windows uses UAC/Administrator
/// tokens instead, which front-ends should present very differently (there is
/// no password to type — the user must relaunch the process elevated).
pub const fn supports_sudo_prompt() -> bool {
    cfg!(unix)
}

/// Prompt for sudo elevation if not already root
/// Returns true if elevation succeeded or already root, false otherwise
#[cfg(unix)]
pub fn elevate_if_needed() -> Result<bool> {
    if check_root() {
        return Ok(true);
    }

    print_warning("System cleaners require root privileges.");
    println!("You can either:");
    println!("  1. Run this command again with sudo");
    println!("  2. Enter your password to elevate now");
    print!("\nWould you like to elevate now? [Y/n]: ");
    io::stdout().flush()?;

    let mut response = String::new();
    io::stdin().read_line(&mut response)?;

    match response.trim().to_lowercase().as_str() {
        "n" | "no" => {
            print_warning("Skipping system cleaners. Only user cleaners will run.");
            Ok(false)
        }
        _ => {
            // Try to validate sudo access by running a simple command
            print!("Authenticating... ");
            io::stdout().flush()?;

            let status = Command::new("sudo")
                .args(["-v"])
                .status()
                .context("Failed to execute sudo")?;

            if status.success() {
                println!("{}", "✓ Authentication successful".green());
                Ok(true)
            } else {
                print_error("Authentication failed. Skipping system cleaners.");
                Ok(false)
            }
        }
    }
}

#[cfg(windows)]
pub fn elevate_if_needed() -> Result<bool> {
    if check_root() {
        return Ok(true);
    }
    print_warning(
        "Some system cleaners require Administrator privileges. Restart CleanSys as Administrator (right-click → 'Run as administrator') to use them.",
    );
    Ok(false)
}

#[cfg(not(any(unix, windows)))]
pub fn elevate_if_needed() -> Result<bool> {
    print_warning("System cleaners are only available on Unix-like systems and Windows.");
    Ok(false)
}

/// Execute a command with sudo if not already root.
///
/// If a password was previously cached via [`crate::auth::cache_sudo_password`]
/// (set by [`crate::auth::authenticate_sudo`] on success), it is piped
/// directly to `sudo -S` for this specific command — the same reliable
/// mechanism used to validate it in the first place. This avoids depending on
/// `sudo`'s own credential cache, which is normally keyed per-TTY/session and
/// is not guaranteed to be reusable across separate child processes spawned
/// by a GUI front-end that has no controlling TTY at all.
///
/// Falls back to non-interactive `sudo -n` (relying on `sudo`'s own ticket
/// cache) when no password has been cached — e.g. the TUI/CLI, which
/// pre-authenticates via a real interactive `sudo -v` prompt on an actual
/// terminal and never captures the raw password.
#[cfg(unix)]
pub fn execute_with_sudo(command: &str, args: &[&str]) -> Result<std::process::Output> {
    use std::io::Write;
    use std::process::Stdio;

    if check_root() {
        // Already root, execute directly
        return Command::new(command)
            .args(args)
            .output()
            .context(format!("Failed to execute command: {command}"));
    }

    if let Some(password) = crate::auth::cached_sudo_password() {
        let mut child = Command::new("sudo")
            .arg("-S")
            .arg(command)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context(format!("Failed to execute command with sudo: {command}"))?;

        if let Some(mut stdin) = child.stdin.take() {
            let _ = writeln!(stdin, "{password}");
        }

        return child
            .wait_with_output()
            .context(format!("Failed to execute command with sudo: {command}"));
    }

    // No cached password (TUI/CLI path) — rely on sudo's own ticket cache.
    // The -n flag prevents sudo from prompting for a password.
    let mut sudo_args = vec!["-n", command];
    sudo_args.extend_from_slice(args);

    Command::new("sudo")
        .args(sudo_args)
        .stdin(Stdio::null())
        .output()
        .context(format!("Failed to execute command with sudo: {command}"))
}

#[cfg(not(unix))]
pub fn execute_with_sudo(command: &str, args: &[&str]) -> Result<std::process::Output> {
    Command::new(command)
        .args(args)
        .output()
        .context(format!("Failed to execute command: {command}"))
}

static QUIET: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Silence the `print_*` helpers. Full-screen front-ends (the TUI) call this so a
/// cleaner's progress lines don't scribble over the screen they are drawing.
pub fn set_quiet(quiet: bool) {
    QUIET.store(quiet, std::sync::atomic::Ordering::Relaxed);
}

/// Whether the `print_*` helpers are currently silenced.
pub fn is_quiet() -> bool {
    QUIET.load(std::sync::atomic::Ordering::Relaxed)
}

/// Print a header with a colorful banner
pub fn print_header(text: &str) {
    if is_quiet() {
        return;
    }
    let width = 60;
    let padding = (width - text.len()) / 2;
    let line = "=".repeat(width);

    println!("\n{}", line.bright_blue());
    println!(
        "{}{}{}",
        " ".repeat(padding),
        text.bright_white().bold(),
        " ".repeat(padding)
    );
    println!("{}\n", line.bright_blue());
}

/// Print a success message
pub fn print_success(message: &str) {
    if is_quiet() {
        return;
    }
    println!("{} {}", "✓".green().bold(), message);
}

/// Print a warning message
pub fn print_warning(message: &str) {
    if is_quiet() {
        return;
    }
    println!("{} {}", "!".yellow().bold(), message);
}

/// Print an error message
pub fn print_error(message: &str) {
    if is_quiet() {
        return;
    }
    eprintln!("{} {}", "✗".red().bold(), message);
}

/// Ask for user confirmation
pub fn confirm(prompt: &str, default: bool) -> Result<bool> {
    let yes_no = if default { "[Y/n]" } else { "[y/N]" };
    loop {
        print!("{prompt} {yes_no} ");
        io::stdout().flush()?;

        let mut response = String::new();
        io::stdin().read_line(&mut response)?;

        match response.trim().to_lowercase().as_str() {
            "y" | "yes" => return Ok(true),
            "n" | "no" => return Ok(false),
            "" => return Ok(default),
            _ => {
                print_warning("Invalid response. Please enter 'y' or 'n'.");
                // Loop and re-prompt instead of recursing — an automated
                // or malicious pipe feeding endless invalid lines must not
                // be able to grow the call stack unboundedly.
            }
        }
    }
}

/// Capacity of the volume holding the user's files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskUsage {
    pub total: u64,
    pub free: u64,
}

impl DiskUsage {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.free)
    }

    /// Used share of the volume, 0..=100.
    pub fn used_percent(&self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            self.used() as f64 * 100.0 / self.total as f64
        }
    }
}

/// Total / free space of the volume holding the home directory (the one cleaning frees
/// space on). `None` when it cannot be determined (and always on non-Unix targets).
#[allow(unsafe_code, reason = "libc::statvfs has no safe std equivalent")]
pub fn disk_usage() -> Option<DiskUsage> {
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let path = directories::UserDirs::new().map_or_else(
            || std::path::PathBuf::from("/"),
            |d| d.home_dir().to_path_buf(),
        );
        let c = CString::new(path.as_os_str().as_bytes()).ok()?;
        // SAFETY: `c` is a valid NUL-terminated path and `st` is a properly sized out-buffer.
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(c.as_ptr(), &raw mut st) } != 0 {
            return None;
        }
        let frag = st.f_frsize as u64;
        // `f_blocks`/`f_bavail` are u32 on macOS and u64 on Linux.
        #[allow(clippy::useless_conversion)]
        let (blocks, avail) = (u64::from(st.f_blocks), u64::from(st.f_bavail));
        Some(DiskUsage {
            total: blocks.saturating_mul(frag),
            free: avail.saturating_mul(frag),
        })
    }
    #[cfg(not(unix))]
    {
        None
    }
}

/// Format bytes into human-readable sizes
pub fn format_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;
    const GB: u64 = MB * 1024;

    if bytes >= GB {
        format!("{:.2} GB", bytes as f64 / GB as f64)
    } else if bytes >= MB {
        format!("{:.2} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{:.2} KB", bytes as f64 / KB as f64)
    } else {
        format!("{bytes} bytes")
    }
}

/// Get the size of a directory or file in bytes.
///
/// Implemented as a pure-Rust recursive walk (no shell-out to `du`), so it
/// works identically on Linux, macOS, and Windows — the previous `du -sb`
/// implementation relied on a GNU-only flag and silently reported `0` on
/// BSD/macOS `du`. Symlinks are never followed and are always counted as
/// `0` bytes (matching `du`'s default, non-`-L` behaviour), avoiding both
/// infinite loops on cyclic symlinks and double-counting a target that a
/// regular file/directory entry elsewhere in the same tree may already
/// account for.
pub fn get_size(path: &str) -> Result<u64> {
    const MAX_DEPTH: u32 = 512;
    Ok(dir_size(std::path::Path::new(path), 0, MAX_DEPTH))
}

/// Safety net: a cached size older than this is measured again.
pub const SIZE_CACHE_TTL: std::time::Duration = std::time::Duration::from_secs(120);
/// Most folder sizes remembered (least recently used ones go first).
const SIZE_CACHE_MAX: usize = 50_000;

/// Remembered folder sizes: a church cache with a time to live and a size limit, on a
/// clock passed in (so tests expire entries by moving a manual clock).
pub struct SizeCache(crate::resilience::Cache<std::path::PathBuf, u64>);

impl std::fmt::Debug for SizeCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("SizeCache").field(&self.0.len()).finish()
    }
}

impl SizeCache {
    /// A cache of at most `max` sizes, each kept for [`SIZE_CACHE_TTL`].
    pub fn new(max: usize, clock: crate::resilience::SharedClock) -> Self {
        Self(crate::resilience::Cache::new(
            crate::resilience::CacheConfig {
                max_size: max,
                ttl: Some(SIZE_CACHE_TTL),
                eviction: crate::resilience::EvictionStrategy::Lru,
            },
            clock,
        ))
    }

    /// The remembered size of `path`, or `measure(path)` (then remembered).
    pub fn get_or(
        &self,
        path: &std::path::Path,
        measure: impl FnOnce(&std::path::Path) -> u64,
    ) -> u64 {
        let key = path.to_path_buf();
        if let Some(n) = self.0.get(&key) {
            return n;
        }
        let n = measure(path);
        self.0.put(key, n);
        n
    }

    /// Forget everything.
    pub fn clear(&self) {
        self.0.clear();
    }

    /// Hits, misses, evictions (for `CLEANSYS_SCAN_TIMING`).
    pub fn statistics(&self) -> crate::resilience::CacheStatistics {
        self.0.statistics()
    }
}

/// The size cache of this process.
pub fn size_cache() -> &'static SizeCache {
    static C: std::sync::OnceLock<SizeCache> = std::sync::OnceLock::new();
    C.get_or_init(|| SizeCache::new(SIZE_CACHE_MAX, crate::resilience::system_clock()))
}

/// Forget every remembered size. Call before a fresh scan and after anything is deleted.
pub fn clear_size_cache() {
    size_cache().clear();
}

/// Like [`get_size`] but remembers the result, so cleaners whose targets overlap
/// (or that are measured twice in one scan) walk each tree only once.
pub fn get_size_cached(path: &std::path::Path) -> u64 {
    size_cache().get_or(path, |p| dir_size(p, 0, 512))
}

/// Measure many paths concurrently into the size cache (many small trees are far
/// faster this way than one after another).
pub fn prewarm_sizes(paths: &[std::path::PathBuf]) {
    use rayon::prelude::*;
    // The same path can be listed twice (overlapping globs): measure it once.
    let mut unique: Vec<&std::path::PathBuf> = paths.iter().collect();
    unique.sort();
    unique.dedup();
    if unique.len() > 1 {
        unique.par_iter().for_each(|p| {
            get_size_cached(p);
        });
    }
}

/// Worker threads for scanning. Scans are I/O-bound (threads mostly wait on the disk),
/// so the default oversubscribes the CPU: 2× cores, clamped to 4..=32. Override with
/// `CLEANSYS_SCAN_THREADS` or the `scan_threads` setting (env wins).
pub fn scan_thread_count() -> usize {
    std::env::var("CLEANSYS_SCAN_THREADS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .or_else(|| {
            crate::settings::load_settings()
                .ok()
                .and_then(|s| s.scan_threads)
        })
        .filter(|n| *n > 0)
        .map_or_else(default_scan_threads, |n| n.min(256))
}

/// Twice the cores on Linux/Windows (the work is mostly waiting on the disk). On macOS
/// APFS serialises much of its metadata work, so extra threads queue instead of helping:
/// one per core, at most 16. `CLEANSYS_SCAN_THREADS` or the setting overrides both.
fn default_scan_threads() -> usize {
    let cores = std::thread::available_parallelism().map_or(8, std::num::NonZero::get);
    if cfg!(target_os = "macos") {
        cores.clamp(4, 16)
    } else {
        (cores * 2).clamp(4, 32)
    }
}

/// The single pool every scan runs on: cleaner jobs *and* the directory walks inside
/// them share its workers (rayon work-stealing), so cores stay busy until the very end.
#[allow(
    clippy::expect_used,
    reason = "a process that cannot start a thread pool cannot scan at all"
)]
pub fn scan_pool() -> &'static rayon::ThreadPool {
    static POOL: std::sync::OnceLock<rayon::ThreadPool> = std::sync::OnceLock::new();
    POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(scan_thread_count())
            .thread_name(|i| format!("cleansys-scan-{i}"))
            // A worker that waits on a nested scope steals other jobs onto its own stack, so
            // dozens of cleaners can pile up there. rayon's 2 MB default overflowed (aborting
            // the whole process); stack memory is only committed when touched.
            .stack_size(32 * 1024 * 1024)
            .build()
            .expect("scan thread pool")
    })
}

/// Size `paths` as they arrive from `iter`, so measuring starts while discovery is
/// still running (discovery and sizing overlap). Returns the paths in arrival order.
pub fn size_while_discovering<I>(iter: I) -> Vec<std::path::PathBuf>
where
    I: Iterator<Item = std::path::PathBuf>,
{
    let mut all = Vec::new();
    rayon::in_place_scope(|s| {
        for p in iter {
            all.push(p.clone());
            s.spawn(move |_| {
                get_size_cached(&p);
            });
        }
    });
    all
}

/// Directory levels (from the root) that fan out across threads. Deeper levels are
/// walked sequentially: by then there is plenty of parallelism and the overhead of
/// splitting tiny directories would only cost time.
const PARALLEL_DEPTH: u32 = 4;

/// Recursively delete a directory tree, spreading the first `PARALLEL_DEPTH` levels
/// over the rayon pool. Same semantics as [`std::fs::remove_dir_all`] (symlinks are
/// removed, never followed; the first error aborts), but several times faster on
/// big trees such as `target/`, `node_modules/` or Gradle caches.
pub fn remove_dir_all_parallel(path: &std::path::Path) -> std::io::Result<()> {
    // A symlink (even to a directory) is just a file as far as deletion goes.
    if std::fs::symlink_metadata(path)?.file_type().is_symlink() {
        return std::fs::remove_file(path);
    }
    remove_tree(path, 0)
}

fn remove_tree(path: &std::path::Path, depth: u32) -> std::io::Result<()> {
    let entries: Vec<std::fs::DirEntry> = std::fs::read_dir(path)?.flatten().collect();
    let one = |entry: &std::fs::DirEntry| -> std::io::Result<()> {
        if entry.file_type()?.is_dir() {
            remove_tree(&entry.path(), depth + 1)
        } else {
            std::fs::remove_file(entry.path())
        }
    };
    if depth < PARALLEL_DEPTH && entries.len() > 1 {
        use rayon::prelude::*;
        entries
            .par_iter()
            .map(one)
            .collect::<std::io::Result<()>>()?;
    } else {
        for e in &entries {
            one(e)?;
        }
    }
    std::fs::remove_dir(path)
}

fn dir_size(path: &std::path::Path, depth: u32, max_depth: u32) -> u64 {
    let Ok(metadata) = std::fs::symlink_metadata(path) else {
        return 0;
    };

    if metadata.file_type().is_symlink() {
        return 0;
    }
    if metadata.is_file() {
        return metadata.len();
    }
    if metadata.is_dir() {
        return dir_total(path, depth, max_depth);
    }
    0
}

/// Sum of everything below the directory `path`.
///
/// Uses `DirEntry::file_type` (no extra syscall) to skip symlinks and recurse into
/// directories, and `DirEntry::metadata` only for regular files. The first
/// [`PARALLEL_DEPTH`] levels are spread over the rayon pool, which is what makes
/// multi-gigabyte trees (Gradle/Cargo caches, `target/`, `node_modules/`) fast.
fn dir_total(path: &std::path::Path, depth: u32, max_depth: u32) -> u64 {
    // Guard against pathological/cyclic directory structures: give up on
    // descending further rather than risk a stack overflow. In practice no real
    // cache/temp/trash directory this tool targets comes close to this depth.
    if depth >= max_depth {
        log::warn!(
            "get_size: max recursion depth ({max_depth}) reached at {path:?}; size may be underestimated"
        );
        return 0;
    }
    let Ok(read) = std::fs::read_dir(path) else {
        return 0;
    };
    let entries: Vec<std::fs::DirEntry> = read.flatten().collect();

    let one = |entry: &std::fs::DirEntry| -> u64 {
        let Ok(ft) = entry.file_type() else { return 0 };
        if ft.is_symlink() {
            0
        } else if ft.is_file() {
            entry.metadata().map_or(0, |m| m.len())
        } else if ft.is_dir() {
            dir_total(&entry.path(), depth + 1, max_depth)
        } else {
            0
        }
    };

    // Shallow levels always fan out; deeper ones only when wide enough to be worth it.
    if entries.len() > 1 && (depth < PARALLEL_DEPTH || entries.len() >= 32) {
        use rayon::prelude::*;
        entries
            .par_iter()
            .map(one)
            .reduce(|| 0, u64::saturating_add)
    } else {
        entries.iter().map(one).fold(0, u64::saturating_add)
    }
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    #[test]
    fn get_size_cached_matches_a_fresh_walk() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("sub")).unwrap();
        std::fs::write(d.path().join("a.bin"), vec![0u8; 100]).unwrap();
        std::fs::write(d.path().join("sub/b.bin"), vec![0u8; 50]).unwrap();
        assert_eq!(get_size_cached(d.path()), 150);
        assert_eq!(get_size_cached(d.path()), 150, "second call is stable");
        assert_eq!(get_size_cached(&d.path().join("missing")), 0);
    }

    #[test]
    fn the_size_cache_expires_and_stays_within_its_limit_on_a_manual_clock() {
        let (clock, shared) = crate::resilience::manual_clock();
        let c = SizeCache::new(2, shared);
        let measured = std::cell::Cell::new(0);
        let m = |n: u64| {
            let measured = &measured;
            move |_: &std::path::Path| {
                measured.set(measured.get() + 1);
                n
            }
        };
        let (a, b, d) = (
            std::path::Path::new("/a"),
            std::path::Path::new("/b"),
            std::path::Path::new("/d"),
        );
        assert_eq!(c.get_or(a, m(1)), 1);
        assert_eq!(c.get_or(a, m(99)), 1, "remembered");
        assert_eq!(measured.get(), 1);
        // Expired after the time to live: measured again.
        clock.advance_ms(u64::try_from(SIZE_CACHE_TTL.as_millis()).unwrap() + 1);
        assert_eq!(c.get_or(a, m(2)), 2);
        // Full: the least recently used goes.
        c.get_or(b, m(3));
        c.get_or(a, m(0));
        c.get_or(d, m(4));
        assert_eq!(c.get_or(b, m(5)), 5, "b was evicted and is measured again");
        assert_eq!(c.statistics().evictions, 3, "one expiry and two by size");
        c.clear();
        assert_eq!(c.get_or(a, m(6)), 6);
    }

    #[test]
    fn prewarm_sizes_measures_every_path() {
        let d = tempfile::tempdir().unwrap();
        let dirs: Vec<_> = (0..4usize)
            .map(|n| {
                let p = d.path().join(format!("d{n}"));
                std::fs::create_dir(&p).unwrap();
                std::fs::write(p.join("f"), vec![0u8; (n + 1) * 10]).unwrap();
                p
            })
            .collect();
        prewarm_sizes(&dirs);
        for (n, p) in dirs.iter().enumerate() {
            assert_eq!(get_size_cached(p), ((n + 1) * 10) as u64);
        }
    }
}

#[cfg(test)]
mod atomic_tests {
    use super::write_atomic;

    #[test]
    fn write_atomic_replaces_whole_creates_folders_and_leaves_no_temp_files() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a/b/file.json");
        write_atomic(&p, b"one").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"one");
        write_atomic(&p, b"two, longer").unwrap();
        write_atomic(&p, b"3").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"3", "replaced, not overlaid");
        let names: Vec<_> = std::fs::read_dir(p.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["file.json"], "no temporary file is left behind");
    }

    #[test]
    fn a_failed_write_keeps_the_old_file() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("keep.json");
        write_atomic(&p, b"precious").unwrap();
        // The target is now a folder: the rename cannot succeed.
        let blocked = d.path().join("blocked");
        std::fs::create_dir(&blocked).unwrap();
        std::fs::write(blocked.join("inner"), b"x").unwrap();
        assert!(write_atomic(&blocked, b"new").is_err());
        assert!(
            blocked.join("inner").exists(),
            "a failed write changes nothing"
        );
        assert_eq!(std::fs::read(&p).unwrap(), b"precious");
        let left: Vec<_> = std::fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left.len(), 2, "no temporary file after a failure: {left:?}");
    }
}

#[cfg(all(test, unix))]
mod timeout_tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn output_within_returns_output_and_kills_a_stuck_program_once() {
        let o = output_within(
            Command::new("sh").args(["-c", "echo hi; echo err >&2"]),
            Duration::from_secs(10),
        )
        .unwrap();
        assert!(o.status.success());
        assert_eq!(o.stdout, b"hi\n");
        assert_eq!(o.stderr, b"err\n");
        // A big output never deadlocks on a full pipe.
        let big = output_within(
            Command::new("sh").args(["-c", "head -c 1000000 /dev/zero"]),
            Duration::from_secs(10),
        )
        .unwrap();
        assert_eq!(big.stdout.len(), 1_000_000);

        // `sleep` is stuck: killed at the deadline, then refused at once.
        let t = Instant::now();
        let e =
            output_within(Command::new("sleep").arg("30"), Duration::from_millis(200)).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::TimedOut);
        assert!(
            t.elapsed() < Duration::from_secs(5),
            "killed, not waited for"
        );
        let t = Instant::now();
        let e = output_within(Command::new("sleep").arg("0"), Duration::from_secs(10)).unwrap_err();
        assert_eq!(
            e.kind(),
            io::ErrorKind::TimedOut,
            "the program is not asked again"
        );
        assert!(t.elapsed() < Duration::from_millis(100));
    }
}
