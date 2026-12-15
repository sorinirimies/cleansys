#![allow(
    dead_code,
    clippy::unwrap_used,
    reason = "each test binary uses some of these"
)]
//! Shared by the server tests: a real server on an ephemeral port, driven with plain
//! HTTP/1.1 over a `TcpStream` (no client dependency).
//!
//! The environment is pointed at a throw-away sandbox *before* anything reads it,
//! so these tests never see (or touch) the developer's real files or settings.

use std::{net::SocketAddr, path::PathBuf, sync::OnceLock, time::Duration};

use cleansys_web::{AllowedHosts, Shared, router};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

pub(crate) struct Sandbox {
    pub(crate) project: PathBuf,
}

#[allow(
    unsafe_code,
    reason = "set_var once, before any server thread reads the environment"
)]
pub(crate) fn sandbox() -> &'static Sandbox {
    static BOX: OnceLock<Sandbox> = OnceLock::new();
    BOX.get_or_init(|| {
        let root = std::env::temp_dir().join(format!("cleansys-web-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let projects = root.join("Projects");
        let project = projects.join("demo-rust");
        std::fs::create_dir_all(project.join("target/debug")).expect("sandbox project dir");
        std::fs::write(project.join("Cargo.toml"), "[package]\nname=\"demo\"\n")
            .expect("sandbox Cargo.toml");
        std::fs::write(project.join("target/debug/big.bin"), vec![b'x'; 200_000])
            .expect("sandbox build output");
        std::fs::create_dir_all(root.join("tmp")).expect("sandbox tmp");
        // Windows resolves the known folders from %USERPROFILE% and fails for a missing one
        // (`BaseDirs::new` is then `None`), so make the default AppData folders exist.
        for dir in ["AppData/Roaming", "AppData/Local"] {
            std::fs::create_dir_all(root.join(dir)).expect("sandbox AppData");
        }
        // SAFETY: runs once, inside `get_or_init`, before any server thread reads the
        // environment (every test calls `sandbox()` first).
        unsafe {
            std::env::set_var("HOME", &root);
            std::env::set_var("USERPROFILE", &root);
            std::env::set_var("CLEANSYS_HOME", &root);
            std::env::set_var("TMPDIR", root.join("tmp"));
            std::env::set_var("XDG_CACHE_HOME", root.join("xdg-cache"));
            std::env::set_var("XDG_CONFIG_HOME", root.join("xdg-config"));
            std::env::set_var("XDG_DATA_HOME", root.join("xdg-data"));
            std::env::set_var("APPDATA", root.join("appdata"));
            std::env::set_var("LOCALAPPDATA", root.join("localappdata"));
            std::env::set_var("CLEANSYS_SCAN_ROOTS", &projects);
        }
        // Clean fresh projects too (the default only touches ones idle for 14 days).
        let cfg = cleansys_core::engine::EngineConfig {
            min_age_days: 0,
            ..Default::default()
        };
        cfg.save().expect("sandbox config");
        Sandbox { project }
    })
}

/// A small, fast, deterministic category list: the real project-scan cleaner (confined to
/// the sandbox) plus two fake user/root cleaners. Scanning the machine's real caches and
/// system folders made these tests slow and machine-dependent (11 servers scan in parallel).
pub(crate) fn test_categories() -> Vec<cleansys_core::CleanerCategory> {
    use cleansys_core::{
        CleanedItem, CleanerCategory, CleanerItem, CleaningResult, Risk, cleaner_fn,
    };
    let fake = |id: &str, name: &str, root: bool, risk: Risk| CleanerItem {
        id: id.into(),
        risk,
        name: name.into(),
        description: format!("{name} (test)"),
        requires_root: root,
        selected: false,
        function: cleaner_fn(|_| {
            let mut r = CleaningResult::new();
            r.add_item(CleanedItem::file(
                PathBuf::from("/nonexistent/test-item"),
                1234,
                "test",
            ));
            Ok(r)
        }),
        bytes_cleaned: 0,
        last_result: None,
        status: None,
    };
    let mut real = cleansys_core::load_categories();
    for c in &mut real {
        c.items.retain(|i| i.id == "proj-rust");
    }
    real.retain(|c| !c.items.is_empty());
    let mut cats = vec![CleanerCategory {
        name: "User Land Cleaners".into(),
        description: "user".into(),
        items: vec![fake(
            "core-user-browser-caches",
            "Browser Caches",
            false,
            Risk::Safe,
        )],
    }];
    cats.extend(real);
    cats.push(CleanerCategory {
        name: "System Cleaners".into(),
        description: "system".into(),
        items: vec![fake(
            "core-sys-system-logs",
            "System Logs",
            true,
            Risk::Safe,
        )],
    });
    cats
}

pub(crate) async fn start() -> SocketAddr {
    start_with(test_categories()).await
}

pub(crate) async fn start_with(categories: Vec<cleansys_core::CleanerCategory>) -> SocketAddr {
    start_state(Shared::new(categories)).await
}

pub(crate) async fn start_state(state: Shared) -> SocketAddr {
    sandbox();
    state.set_root(false);
    state.start_scan();
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a free local port");
    let addr = listener.local_addr().expect("bound address");
    tokio::spawn(async move {
        let _ = topcoat::serve(listener, router(state, AllowedHosts::for_bind("127.0.0.1"))).await;
    });
    addr
}

pub(crate) struct Response {
    pub(crate) status: u16,
    pub(crate) headers: String,
    pub(crate) body: String,
}

impl Response {
    pub(crate) fn header(&self, name: &str) -> Option<String> {
        self.headers.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    }
}

pub(crate) async fn send(
    addr: SocketAddr,
    method: &str,
    path: &str,
    host: &str,
    body: Option<&str>,
) -> Response {
    let mut stream = TcpStream::connect(addr)
        .await
        .expect("connect to the test server");
    let body_part = body.unwrap_or("");
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nAccept: */*\r\n{}Content-Length: {}\r\n\r\n{body_part}",
        if body.is_some() {
            "Content-Type: application/x-www-form-urlencoded\r\n"
        } else {
            ""
        },
        body_part.len()
    );
    stream
        .write_all(req.as_bytes())
        .await
        .expect("send the request");
    let mut raw = Vec::new();
    stream
        .read_to_end(&mut raw)
        .await
        .expect("read the response");
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split(' ').nth(1))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    // Chunked bodies are tolerated: tests only assert on substrings.
    Response {
        status,
        headers: head.to_string(),
        body: body.to_string(),
    }
}

pub(crate) async fn get(addr: SocketAddr, path: &str) -> Response {
    send(addr, "GET", path, &addr.to_string(), None).await
}

/// Percent-encode a value for an `application/x-www-form-urlencoded` body.
pub(crate) fn form_encode(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub(crate) async fn post(addr: SocketAddr, path: &str, form: &str) -> Response {
    send(addr, "POST", path, &addr.to_string(), Some(form)).await
}

pub(crate) async fn wait_for_scan(addr: SocketAddr) {
    for _ in 0..1200 {
        let r = get(addr, "/api/status").await;
        if r.body.contains("\"scanning\":false") {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("scan did not finish");
}
