//! The `cleansys-web` binary itself: its flags, its start-up banner, the warning when it is
//! reachable from the network, the Host-header guard over a real socket (DNS rebinding), and
//! that it serves pages. Each run is a child process with its own sandboxed home and temp
//! folder, so nothing of the developer's machine is read, written or cleaned.
#![allow(clippy::unwrap_used, reason = "test helpers: a failure should panic")]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_cleansys-web");

fn command(root: &Path) -> Command {
    let home = root.join("home");
    let tmp = root.join("tmp");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&tmp).unwrap();
    let mut c = Command::new(BIN);
    c.env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", &home)
        .env("CLEANSYS_HOME", &home)
        .env("TMPDIR", &tmp)
        .env("TMP", &tmp)
        .env("TEMP", &tmp)
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env("CLEANSYS_SCAN_ROOTS", root.join("projects"))
        .env("CLEANSYS_DEEP_ROOTS", root.join("deep"));
    if let Some(v) = std::env::var_os("LLVM_PROFILE_FILE") {
        c.env("LLVM_PROFILE_FILE", v);
    }
    // Windows needs these (Winsock, the system directories) even with a clean environment.
    for key in ["SystemRoot", "SYSTEMDRIVE", "windir"] {
        if let Some(v) = std::env::var_os(key) {
            c.env(key, v);
        }
    }
    c
}

/// A running server: kills it on drop, and keeps its two output streams readable.
struct Server {
    child: Child,
    addr: String,
    out: mpsc::Receiver<String>,
    err: mpsc::Receiver<String>,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn lines<R: Read + Send + 'static>(r: R) -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for l in BufReader::new(r).lines().map_while(Result::ok) {
            if tx.send(l).is_err() {
                break;
            }
        }
    });
    rx
}

fn start(root: &Path, host: &str) -> Server {
    let mut child = command(root)
        .args(["--host", host, "--port", "0", "--no-open"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let out = lines(child.stdout.take().unwrap());
    let err = lines(child.stderr.take().unwrap());
    // "cleansys-web listening on http://127.0.0.1:PORT"
    let line = out
        .recv_timeout(Duration::from_secs(60))
        .unwrap_or_else(|e| {
            // Say why the server did not come up (its exit status and what it printed).
            let status = child.try_wait();
            let mut said = String::new();
            while let Ok(l) = err.try_recv() {
                said.push_str(&l);
                said.push('\n');
            }
            panic!("a banner: {e} (exit {status:?}); stderr:\n{said}")
        });
    let addr = line
        .strip_prefix("cleansys-web listening on http://")
        .unwrap_or_else(|| panic!("unexpected banner: {line}"))
        .to_string();
    Server {
        child,
        addr,
        out,
        err,
    }
}

/// A raw GET with the Host header of our choosing; the status code and the body.
fn get(addr: &str, path: &str, host: &str) -> (u16, String) {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
    write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut raw = String::new();
    s.read_to_string(&mut raw).unwrap();
    let status = raw
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    (status, raw)
}

#[test]
fn the_server_starts_on_loopback_serves_pages_and_refuses_a_foreign_host_header() {
    let root = tempfile::tempdir().unwrap();
    let srv = start(root.path(), "127.0.0.1");
    // Wait until the page comes up (it starts a scan first).
    let (status, body) = get(&srv.addr, "/", &srv.addr);
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("CleanSys"));
    for p in [
        "/dashboard",
        "/usage",
        "/machines",
        "/settings",
        "/about",
        "/api/status",
        "/app.js",
    ] {
        assert_eq!(get(&srv.addr, p, &srv.addr).0, 200, "{p}");
    }
    assert_eq!(get(&srv.addr, "/no-such-page", &srv.addr).0, 404);
    // DNS rebinding: a page that resolves some other name to 127.0.0.1 must not be served.
    for host in [
        "evil.example",
        "evil.example:3000",
        "127.0.0.1.evil.example",
        "",
    ] {
        assert_eq!(get(&srv.addr, "/", host).0, 403, "Host: {host:?}");
    }
    // `localhost` is a name for this machine and is fine.
    let port = srv.addr.rsplit(':').next().unwrap();
    assert_eq!(get(&srv.addr, "/", &format!("localhost:{port}")).0, 200);
    // Loopback means no warning and the "normal user" note says elevation is on.
    let banner: Vec<String> = srv.out.try_iter().collect();
    assert!(banner.iter().all(|l| !l.contains("WARNING")), "{banner:?}");
    assert!(srv.err.try_iter().all(|l| !l.contains("WARNING")));
}

#[test]
fn binding_to_every_interface_warns_that_there_is_no_authentication() {
    let root = tempfile::tempdir().unwrap();
    let srv = start(root.path(), "0.0.0.0");
    let warning = srv
        .err
        .recv_timeout(Duration::from_secs(30))
        .expect("a warning on stderr");
    assert!(
        warning.contains("WARNING") && warning.contains("no authentication"),
        "{warning}"
    );
    // Reachable through a loopback address too, and the destructive pages are not offered
    // when the server is open to the network.
    let port = srv.addr.rsplit(':').next().unwrap();
    let local = format!("127.0.0.1:{port}");
    let (status, _) = get(&local, "/machines", &local);
    assert_eq!(status, 200);
    let (_, usage) = get(&local, "/usage", &local);
    assert!(
        !usage.contains("/usage/delete"),
        "no delete buttons on a network-reachable server"
    );
}

#[test]
fn flags_list_themes_save_a_theme_and_refuse_an_unknown_one() {
    let root = tempfile::tempdir().unwrap();
    let out = command(root.path()).arg("--list-themes").output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && text.starts_with("System\n") && text.lines().count() > 10,
        "{text}"
    );
    let bad = command(root.path())
        .args(["--theme", "no-such-theme"])
        .output()
        .unwrap();
    assert_eq!(bad.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&bad.stderr).contains("unknown theme"));
    // A real theme name is accepted and remembered (the server then starts with it).
    let good = text.lines().nth(2).unwrap();
    let mut c = command(root.path())
        .args(["--theme", good, "--port", "0", "--no-open"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let out = lines(c.stdout.take().unwrap());
    let banner = out.recv_timeout(Duration::from_secs(60)).unwrap();
    assert!(banner.contains("listening"), "{banner}");
    let _ = c.kill();
    let _ = c.wait();
    // Where the settings land depends on the OS (XDG on Linux, Library on macOS), so look for it.
    // On Windows the folder comes from the Known Folders API, outside the test root.
    let saved = settings_under(root.path());
    if !cfg!(windows) {
        let saved = saved.expect("a settings.json under the test root");
        assert!(
            saved.contains(&format!("\"{good}\"")) || saved.contains(good),
            "{saved}"
        );
    }
    let system = command(root.path())
        .args(["--theme", "system", "--list-themes"])
        .output()
        .unwrap();
    assert!(system.status.success());
}

/// The contents of the first `settings.json` found under `dir`.
fn settings_under(dir: &Path) -> Option<String> {
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = settings_under(&path) {
                return Some(found);
            }
        } else if path.file_name().is_some_and(|n| n == "settings.json") {
            return std::fs::read_to_string(path).ok();
        }
    }
    None
}
