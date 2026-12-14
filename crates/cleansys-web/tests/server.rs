//! End-to-end tests: a real server on an ephemeral port, driven with plain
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

struct Sandbox {
    project: PathBuf,
}

#[allow(
    unsafe_code,
    reason = "set_var once, before any server thread reads the environment"
)]
fn sandbox() -> &'static Sandbox {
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
fn test_categories() -> Vec<cleansys_core::CleanerCategory> {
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

async fn start() -> SocketAddr {
    start_with(test_categories()).await
}

async fn start_with(categories: Vec<cleansys_core::CleanerCategory>) -> SocketAddr {
    start_state(Shared::new(categories)).await
}

async fn start_state(state: Shared) -> SocketAddr {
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

struct Response {
    status: u16,
    headers: String,
    body: String,
}

impl Response {
    fn header(&self, name: &str) -> Option<String> {
        self.headers.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    }
}

async fn send(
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

async fn get(addr: SocketAddr, path: &str) -> Response {
    send(addr, "GET", path, &addr.to_string(), None).await
}

/// Percent-encode a value for an `application/x-www-form-urlencoded` body.
fn form_encode(value: &str) -> String {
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

async fn post(addr: SocketAddr, path: &str, form: &str) -> Response {
    send(addr, "POST", path, &addr.to_string(), Some(form)).await
}

async fn wait_for_scan(addr: SocketAddr) {
    for _ in 0..1200 {
        let r = get(addr, "/api/status").await;
        if r.body.contains("\"scanning\":false") {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("scan did not finish");
}

#[tokio::test]
async fn home_renders_categories_and_the_user_root_split() {
    let addr = start().await;
    let r = get(addr, "/").await;
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(r.body.contains("CleanSys"));
    assert!(r.body.contains("User land"));
    assert!(
        r.body.contains("name=\"viewport\""),
        "responsive viewport meta"
    );
    assert!(r.body.contains("/style.css"));
    wait_for_scan(addr).await;
    let r = get(addr, "/").await;
    assert!(
        r.body.contains("System · root")
            || r.body.contains("System &middot; root")
            || r.body.contains("root")
    );
}

#[tokio::test]
async fn the_app_icon_is_served_and_linked() {
    let addr = start().await;
    let icon = get(addr, "/icon.svg").await;
    assert_eq!(icon.status, 200);
    assert_eq!(
        icon.header("content-type").as_deref(),
        Some("image/svg+xml")
    );
    assert!(icon.body.starts_with("<svg"));
    let master = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/icons/cleansys.svg"
    );
    if let Ok(master) = std::fs::read_to_string(master) {
        assert_eq!(icon.body, master, "run `just icons`");
    }
    let page = get(addr, "/").await.body;
    assert!(page.contains(r#"rel="icon""#) && page.contains(r#"src="/icon.svg""#));
}

#[tokio::test]
async fn stylesheet_is_responsive() {
    let addr = start().await;
    let r = get(addr, "/style.css").await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("max-width:980px") && r.body.contains("max-width:700px"));
}

#[tokio::test]
async fn json_api_exposes_categories_status_and_themes() {
    let addr = start().await;
    wait_for_scan(addr).await;
    let cats = get(addr, "/api/categories").await;
    assert_eq!(cats.status, 200);
    assert!(cats.body.contains("\"User Land Cleaners\""));
    assert!(cats.body.contains("\"proj-rust\""));
    let health = get(addr, "/api/health").await;
    assert!(health.body.contains("ok"));
    let themes = get(addr, "/api/themes").await;
    assert!(themes.body.contains("Catppuccin Mocha"));
}

#[tokio::test]
async fn unknown_host_header_is_rejected_dns_rebinding_guard() {
    let addr = start().await;
    let r = send(addr, "GET", "/", "evil.example", None).await;
    assert_eq!(r.status, 403);
    let r = send(addr, "GET", "/api/categories", "evil.example:3000", None).await;
    assert_eq!(r.status, 403);
}

#[tokio::test]
async fn toggling_ticks_a_cleaner_and_redirects_back_safely() {
    let addr = start().await;
    wait_for_scan(addr).await;
    let r = post(addr, "/toggle", "id=proj-rust&back=%2F%3Fcat%3D2").await;
    assert_eq!(r.status, 303);
    assert_eq!(r.header("location").as_deref(), Some("/?cat=2"));
    let s = get(addr, "/api/status").await;
    assert!(s.body.contains("\"selected\":1"), "{}", s.body);

    // open redirects are refused
    let r = post(addr, "/toggle", "id=proj-rust&back=%2F%2Fevil.example").await;
    assert_eq!(r.header("location").as_deref(), Some("/"));
    let s = get(addr, "/api/status").await;
    assert!(s.body.contains("\"selected\":0"));
}

#[tokio::test]
async fn root_cleaners_cannot_be_ticked_without_root() {
    let addr = start().await;
    wait_for_scan(addr).await;
    let before = get(addr, "/api/status").await.body;
    let r = post(addr, "/toggle", "id=core-sys-system-logs&back=%2F").await;
    assert_eq!(r.status, 303);
    assert_eq!(get(addr, "/api/status").await.body, before);
}

#[tokio::test]
async fn search_filters_across_categories() {
    let addr = start().await;
    wait_for_scan(addr).await;
    let r = get(addr, "/?q=Rust+target").await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("Search results"));
    assert!(r.body.contains("Rust target/ Directories"));
}

#[tokio::test]
async fn confirm_preview_run_and_progress_clean_the_sandbox_project() {
    let addr = start().await;
    wait_for_scan(addr).await;
    let project = &sandbox().project;
    assert!(project.join("target").exists());

    // nothing selected -> confirm says so, run is a no-op
    let r = get(addr, "/confirm").await;
    assert!(r.body.contains("Nothing is selected"));

    post(addr, "/toggle", "id=proj-rust&back=%2F").await;
    let r = get(addr, "/preview").await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("Nothing has been deleted"));
    // The page shows the path with the platform's separator (`\` on Windows).
    let shown = format!("demo-rust{}target", std::path::MAIN_SEPARATOR);
    assert!(r.body.contains(&shown), "preview lists {shown}");
    assert!(project.join("target").exists(), "preview must not delete");

    let r = get(addr, "/confirm").await;
    assert!(r.body.contains("Yes, clean now"));

    let r = post(addr, "/run", "").await;
    assert_eq!(r.status, 303);
    assert_eq!(r.header("location").as_deref(), Some("/progress"));
    for _ in 0..200 {
        if get(addr, "/api/status")
            .await
            .body
            .contains("\"phase\":\"done\"")
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!project.join("target").exists(), "target/ should be gone");
    assert!(project.join("Cargo.toml").exists(), "marker file must stay");
    let r = get(addr, "/progress").await;
    assert!(r.body.contains("Done") && r.body.contains("Rust target"));
    let r = post(addr, "/dismiss", "").await;
    assert_eq!(r.status, 303);
}

#[tokio::test]
async fn schedule_page_renders_the_form() {
    let addr = start().await;
    let r = get(addr, "/schedule?new=1").await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("Automatic cleaning"));
    assert!(r.body.contains("name=\"every\"") && r.body.contains("Recommended"));
    for v in ["minutes", "hourly", "daily", "weekly", "monthly"] {
        assert!(r.body.contains(&format!("value=\"{v}\"")), "missing {v}");
    }
    assert!(r.body.contains("name=\"interval\""));
}

/// Paused schedules only, so no test installs a real OS job.
fn seed_paused(ids: &[&str]) {
    let all: Vec<_> = ids
        .iter()
        .map(|id| cleansys_core::engine::schedule::Schedule {
            id: (*id).into(),
            enabled: false,
            ..Default::default()
        })
        .collect();
    cleansys_core::engine::schedule::save_list(&all).expect("seed the schedules");
}

#[tokio::test]
async fn schedule_page_lists_every_schedule_and_edits_or_deletes_one() {
    let addr = start().await;
    seed_paused(&["web-a", "web-b"]);

    let list = get(addr, "/schedule").await;
    assert_eq!(list.status, 200);
    assert!(list.body.contains("[web-a]") && list.body.contains("[web-b]"));
    assert!(list.body.contains("paused"), "state is shown");
    assert!(
        list.body.contains("Resume"),
        "a paused schedule offers Resume"
    );
    assert!(
        list.body.contains("/schedule?edit=web-a") && list.body.contains("/schedule?delete=web-b")
    );
    assert!(list.body.contains("/schedule?new=1"));
    assert!(
        !list.body.contains("name=\"every\""),
        "the list is not the editor"
    );

    // Editing shows the form for that schedule, with its id carried along.
    let edit = get(addr, "/schedule?edit=web-b").await;
    assert!(edit.body.contains("name=\"every\""));
    assert!(edit.body.contains("value=\"web-b\""));
    assert!(edit.body.contains("(paused)"));

    // Deleting asks first, then removes just that one.
    let ask = get(addr, "/schedule?delete=web-a").await;
    assert!(ask.body.contains("Delete schedule [web-a]?"));
    assert!(ask.body.contains("action=\"/schedule/remove\""));
    let gone = post(addr, "/schedule/remove", "id=web-a").await;
    assert!(gone.status == 303 || gone.status == 302, "{}", gone.status);
    let after = get(addr, "/schedule").await;
    assert!(!after.body.contains("[web-a]") && after.body.contains("[web-b]"));

    // A confirm for an id that does not exist is ignored; an unknown edit id shows the list.
    let ghost = get(addr, "/schedule?delete=ghost").await;
    assert!(!ghost.body.contains("Delete schedule [ghost]?"));

    cleansys_core::engine::schedule::save_list(&[]).unwrap();
}

#[tokio::test]
async fn cross_origin_post_is_refused() {
    let addr = start().await;
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let body = "id=proj-rust&back=%2F";
    let req = format!(
        "POST /toggle HTTP/1.1\r\nHost: {addr}\r\nOrigin: https://evil.example\r\nSec-Fetch-Site: cross-site\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut raw = String::new();
    stream.read_to_string(&mut raw).await.unwrap();
    assert!(raw.starts_with("HTTP/1.1 403"), "{raw}");
}

#[tokio::test]
async fn header_badge_switches_to_root_when_a_root_category_is_open() {
    let addr = start().await;
    wait_for_scan(addr).await;
    let cats: serde_json::Value =
        serde_json::from_str(&get(addr, "/api/categories").await.body).unwrap();
    let list = cats["categories"].as_array().unwrap();
    let user_idx = list.iter().position(|c| c["root"] == false).unwrap();
    // `hide=0`: on a CI box the root categories can be empty, and empty ones are hidden by default.
    let root_idx = list.iter().position(|c| c["root"] == true).unwrap();

    let user = get(addr, &format!("/?cat={user_idx}&hide=0")).await;
    assert!(user.body.contains("badge user"), "user land shows USER");
    assert!(!user.body.contains("System (root) section"));

    let root = get(addr, &format!("/?cat={root_idx}&hide=0")).await;
    assert!(
        root.body.contains("System (root) section"),
        "root category shows ROOT"
    );
    assert!(!root.body.contains("badge user"));
}

#[tokio::test]
async fn totals_show_a_spinner_while_the_scan_is_running_and_numbers_after() {
    use cleansys_core::{
        CleanedItem, CleanerCategory, CleanerItem, CleaningResult, Risk, cleaner_fn,
    };
    let slow = CleanerItem {
        id: "slow".into(),
        risk: Risk::Safe,
        name: "Slow cleaner".into(),
        description: "takes a moment".into(),
        requires_root: false,
        selected: false,
        function: cleaner_fn(|_| {
            std::thread::sleep(Duration::from_millis(1500));
            let mut r = CleaningResult::new();
            r.add_item(CleanedItem::file(
                PathBuf::from("/nonexistent/slow"),
                4096,
                "t",
            ));
            Ok(r)
        }),
        bytes_cleaned: 0,
        last_result: None,
        status: None,
    };
    let addr = start_with(vec![CleanerCategory {
        name: "User Land Cleaners".into(),
        description: "u".into(),
        items: vec![slow],
    }])
    .await;

    post(addr, "/toggle", "id=slow&back=%2F").await;
    let during = get(addr, "/").await;
    assert!(
        during.body.contains("class=\"spin\""),
        "spinner while scanning"
    );
    assert!(during.body.contains("measuring"), "label says measuring");
    assert!(
        !during.body.contains("selected ·"),
        "no partial total while scanning"
    );
    assert!(
        during.body.contains("you can clean now"),
        "cleaning is not blocked by the scan"
    );
    assert!(
        during.body.contains("href=\"/confirm\""),
        "clean button is live while scanning"
    );
    assert!(
        during.body.contains("http-equiv=\"refresh\""),
        "page refreshes itself"
    );

    wait_for_scan(addr).await;
    let after = get(addr, "/").await;
    assert!(!after.body.contains("measuring"));
    assert!(
        after.body.contains("selected ·")
            && after.body.contains("selected ·")
            && after.body.contains("to free"),
        "numbers appear once ready"
    );
}

#[tokio::test]
async fn auth_page_explains_when_password_entry_is_unavailable() {
    let addr = start().await;
    let r = get(addr, "/auth").await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("Password entry is disabled"), "{}", r.body);
    assert!(!r.body.contains("type=\"password\""));
}

#[tokio::test]
async fn auth_post_is_rejected_when_elevation_is_off() {
    let addr = start().await;
    let r = post(addr, "/auth", "password=hunter2").await;
    assert_eq!(r.status, 303);
    let loc = r.header("location").unwrap_or_default();
    assert!(loc.starts_with("/auth?msg="), "{loc}");
}

#[tokio::test]
async fn foreign_origin_post_is_forbidden() {
    let addr = start().await;
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "POST /select HTTP/1.1\r\nHost: {addr}\r\nOrigin: http://evil.example\r\nConnection: close\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: 7\r\n\r\nop=none"
    );
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    let text = String::from_utf8_lossy(&raw);
    assert!(text.starts_with("HTTP/1.1 403"), "{text}");
}

/// One user cleaner that reports two skippable paths (its own, so this test never races the
/// tests that really clean the shared sandbox project).
fn two_path_categories() -> Vec<cleansys_core::CleanerCategory> {
    use cleansys_core::{
        CleanedItem, CleanerCategory, CleanerItem, CleaningResult, Risk, cleaner_fn,
    };
    vec![CleanerCategory {
        name: "User Land Cleaners".into(),
        description: "user".into(),
        items: vec![CleanerItem {
            id: "multi".into(),
            risk: Risk::Safe,
            name: "Multi".into(),
            description: "two paths".into(),
            requires_root: false,
            selected: false,
            function: cleaner_fn(|_| {
                let mut r = CleaningResult::new();
                r.add_item(
                    CleanedItem::directory(
                        PathBuf::from("/fake/alpha/target"),
                        3072,
                        "Rust build: alpha",
                    )
                    .skippable(),
                );
                r.add_item(
                    CleanedItem::directory(
                        PathBuf::from("/fake/beta/target"),
                        1024,
                        "Rust build: beta",
                    )
                    .skippable(),
                );
                Ok(r)
            }),
            bytes_cleaned: 0,
            last_result: None,
            status: None,
        }],
    }]
}

#[tokio::test]
async fn details_expand_lists_entries_and_entry_toggle_changes_the_selected_size() {
    let addr = start_with(two_path_categories()).await;
    wait_for_scan(addr).await;
    // Collapsed: a "Details" link but no entry forms.
    let r = get(addr, "/?cat=0").await;
    assert!(r.body.contains("Details"), "{}", r.body);
    assert!(!r.body.contains("action=\"/toggle-entry\""));

    // Expanded: both paths listed, each with a checkbox form.
    let r = get(addr, "/?cat=0&open=multi").await;
    assert!(
        r.body.contains("/fake/alpha/target") && r.body.contains("/fake/beta/target"),
        "{}",
        r.body
    );
    assert!(r.body.contains("action=\"/toggle-entry\""));
    assert!(r.body.contains("4.00 KB"), "full size before unticking");
    assert!(!r.body.contains("of it selected"));

    // Tick the cleaner, untick alpha: only beta's 1 KB remains selected.
    post(addr, "/toggle", "id=multi&back=%2F").await;
    let r = post(
        addr,
        "/toggle-entry",
        "path=%2Ffake%2Falpha%2Ftarget&back=%2F%3Fcat%3D0%26open%3Dmulti",
    )
    .await;
    assert_eq!(r.status, 303);
    assert_eq!(r.header("location").as_deref(), Some("/?cat=0&open=multi"));
    let r = get(addr, "/?cat=0&open=multi").await;
    assert!(
        r.body.contains("of it selected"),
        "partial selection badge:\n{}",
        r.body
    );
    assert!(r.body.contains("1.00 KB of it selected"), "{}", r.body);

    // Select none / all via the bulk form.
    post(addr, "/entries", "id=multi&on=0&back=%2F").await;
    let r = get(addr, "/?cat=0&open=multi").await;
    assert!(r.body.contains("nothing selected"), "{}", r.body);
    post(addr, "/entries", "id=multi&on=1&back=%2F").await;
    let r = get(addr, "/?cat=0&open=multi").await;
    assert!(!r.body.contains("of it selected") && !r.body.contains("nothing selected"));
}

#[tokio::test]
async fn min_age_post_redirects_back_without_the_open_cleaner() {
    let addr = start().await;
    let r = post(
        addr,
        "/min-age",
        "days=0&back=%2F%3Fcat%3D1%26open%3Dproj-rust",
    )
    .await;
    assert_eq!(r.status, 303);
    assert_eq!(r.header("location").as_deref(), Some("/?cat=1"));
    let home = get(addr, "/").await;
    assert!(home.body.contains("Minimum project idle days"));
}

#[tokio::test]
async fn every_page_shows_the_version_and_links_to_settings_and_about() {
    let addr = start().await;
    let ver = cleansys_core::appinfo::version_label();
    for path in ["/", "/settings", "/about", "/schedule"] {
        let r = get(addr, path).await;
        assert_eq!(r.status, 200, "{path}");
        assert!(r.body.contains(&ver), "{path} lacks {ver}");
        assert!(
            r.body.contains(cleansys_core::appinfo::GITHUB_PROFILE),
            "{path} lacks the GitHub link"
        );
    }
    let home = get(addr, "/").await;
    assert!(home.body.contains("href=\"/settings\"") && home.body.contains("href=\"/about\""));
}

#[tokio::test]
async fn about_page_lists_developer_and_links() {
    let addr = start().await;
    let r = get(addr, "/about").await;
    for needle in [
        cleansys_core::appinfo::AUTHOR,
        cleansys_core::appinfo::GITHUB_PROFILE,
        cleansys_core::appinfo::REPO_URL,
        "License",
        "Platform",
        "rel=\"noopener noreferrer\"",
    ] {
        assert!(r.body.contains(needle), "missing {needle}");
    }
}

#[tokio::test]
async fn settings_page_shows_every_section() {
    let addr = start().await;
    let r = get(addr, "/settings").await;
    for needle in [
        "Scanning",
        "Project idle for at least",
        "Scan depth",
        "Hide cleaners with nothing to clean",
        "Ask before cleaning",
        "Project folders scanned",
        "Never delete",
        "action=\"/settings/root-add\"",
        "action=\"/settings/exclude-add\"",
        "action=\"/settings/deep-root-add\"",
    ] {
        assert!(r.body.contains(needle), "missing {needle}");
    }
}

#[tokio::test]
async fn settings_forms_validate_and_report_back() {
    let addr = start().await;
    // Invalid input is refused with a message and changes nothing.
    // An absolute path that does not exist on this platform: `/x/y` is not
    // absolute on Windows, which would fail on a different message.
    let missing = std::env::temp_dir().join("definitely-not-a-dir");
    let body = format!("path={}", form_encode(&missing.to_string_lossy()));
    let r = post(addr, "/settings/root-add", &body).await;
    assert_eq!(r.status, 303);
    let loc = r.header("location").unwrap_or_default();
    assert!(loc.starts_with("/settings?msg="), "{loc}");
    let body = format!("path={}", form_encode(&missing.to_string_lossy()));
    let r = post(addr, "/settings/deep-root-add", &body).await;
    assert!(
        r.header("location")
            .unwrap_or_default()
            .contains("not%20a%20folder")
    );
    let r = post(addr, "/settings/exclude-add", "pattern=%5B").await;
    assert!(
        r.header("location")
            .unwrap_or_default()
            .contains("not%20a%20valid")
    );
    let r = post(addr, "/settings/root-remove", "idx=999").await;
    assert!(
        r.header("location")
            .unwrap_or_default()
            .contains("no%20such")
    );
    let r = post(addr, "/settings/exclude-remove", "idx=999").await;
    assert!(
        r.header("location")
            .unwrap_or_default()
            .contains("no%20such")
    );
    // Re-saving today's values is harmless (these tests share one sandbox config).
    let r = post(addr, "/settings/depth", "depth=6").await;
    assert_eq!(r.status, 303);
    let r = post(addr, "/settings/prefs", "hide_empty=1&confirm=1").await;
    assert_eq!(
        r.header("location").as_deref(),
        Some("/settings?msg=Saved.")
    );
    let page = get(addr, "/settings?msg=Saved.").await;
    assert!(page.body.contains("Saved."));
}

#[tokio::test]
async fn progress_bar_and_spinner_are_animated_in_the_stylesheet() {
    let addr = start().await;
    let css = get(addr, "/style.css").await.body;
    for needle in [
        "@keyframes spin",
        "@keyframes sweep",
        ".progress > span::after",
        "animation:sweep",
    ] {
        assert!(css.contains(needle), "stylesheet lacks `{needle}`");
    }
    // The progress page (idle) renders without a bar; the home page shows one while scanning
    // or the spinner class is available to every page.
    let r = get(addr, "/progress").await;
    assert_eq!(r.status, 200);
}

#[tokio::test]
async fn scan_is_a_switch_and_the_page_script_has_shortcuts() {
    let addr = start().await;
    wait_for_scan(addr).await;
    let home = get(addr, "/").await;
    assert!(home.body.contains("scan-switch"), "scan toggle is a switch");
    assert!(!home.body.contains("Scan: on"), "no text button any more");
    let js = get(addr, "/app.js").await;
    assert!(js.body.contains("scan-switch") && js.body.contains("rescan"));
}

#[tokio::test]
async fn the_menu_offers_an_all_entry_per_area_and_it_opens() {
    let addr = start().await;
    wait_for_scan(addr).await;
    let home = get(addr, "/").await;
    assert!(home.body.contains("All user land"), "user All entry");
    let n = get(addr, "/api/categories")
        .await
        .body
        .matches("\"root\"")
        .count();
    let all = get(addr, &format!("/?cat={n}")).await;
    assert_eq!(all.status, 200);
    assert!(all.body.contains("<h2>All user land</h2>"));
}

#[tokio::test]
async fn a_cleaner_with_scanning_off_is_called_out_on_the_page_in_shared_wording() {
    let addr = start().await;
    wait_for_scan(addr).await;
    let before = get(addr, "/").await;
    assert!(
        !before.body.contains("scanning off"),
        "nothing is switched off yet"
    );
    post(addr, "/toggle-scan", "id=proj-rust&back=%2F").await;
    wait_for_scan(addr).await;
    let after = get(addr, "/").await;
    assert!(
        after.body.contains("1 cleaner has scanning off"),
        "the totals line names the count"
    );
    // Hide-empty would drop the unscanned row; show everything to see its badge.
    let n = get(addr, "/api/categories")
        .await
        .body
        .matches("\"root\"")
        .count();
    let rows = get(addr, &format!("/?cat={n}&hide=0")).await;
    assert!(
        rows.body.contains("scan off · use the Scan switch"),
        "the row says how to turn it back on"
    );
    // Switching it back on clears both cues.
    post(addr, "/toggle-scan", "id=proj-rust&back=%2F").await;
    wait_for_scan(addr).await;
    let again = get(addr, "/").await;
    assert!(
        !again.body.contains("scanning off"),
        "count disappears when none are off"
    );
}

// ── disk usage page (/usage) and stopping a scan ──────────────────────

/// Load `/usage` until the browser has finished measuring.
async fn usage_settled(addr: SocketAddr) -> Response {
    for _ in 0..600 {
        let r = get(addr, "/usage").await;
        if r.status == 200 && !r.body.contains("measuring…") {
            return r;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the disk usage page never finished measuring");
}

/// The `i` of the table row that names `entry`.
fn row_index(body: &str, entry: &str) -> Option<usize> {
    body.split("<tr>")
        .find(|row| row.contains(entry))
        .and_then(|row| {
            let at = row.find("name=\"i\" value=\"")? + "name=\"i\" value=\"".len();
            row[at..].split('"').next()?.parse().ok()
        })
}

#[tokio::test]
async fn disk_usage_page_browses_the_home_folder_and_deletes_only_after_confirming() {
    let sb = sandbox();
    let home = sb
        .project
        .parent()
        .and_then(|p| p.parent())
        .expect("sandbox home");
    let junk = home.join("usage-junk-test");
    std::fs::create_dir_all(&junk).unwrap();
    std::fs::write(junk.join("blob.bin"), vec![b'u'; 300_000]).unwrap();

    let state = Shared::new(test_categories());
    state.set_local_only(true);
    let addr = start_state(state).await;

    let page = usage_settled(addr).await;
    assert!(page.body.contains("Disk usage"), "{}", page.body);
    assert!(page.body.contains("usage-junk-test/"), "folders are listed");
    let i = row_index(&page.body, "usage-junk-test").expect("a row for the folder");

    // Open it, then go back up.
    assert_eq!(
        post(addr, "/usage/open", &format!("i={i}")).await.status,
        303
    );
    let inside = usage_settled(addr).await;
    assert!(inside.body.contains("blob.bin"), "{}", inside.body);
    assert_eq!(post(addr, "/usage/up", "").await.status, 303);
    let page = usage_settled(addr).await;
    let i = row_index(&page.body, "usage-junk-test").expect("listed again");

    // Asking to delete only asks; cancelling keeps the folder.
    post(addr, "/usage/delete", &format!("i={i}")).await;
    let asking = get(addr, "/usage").await;
    assert!(asking.body.contains("Move to trash?") || asking.body.contains("Delete permanently?"));
    post(addr, "/usage/cancel", "").await;
    assert!(junk.exists(), "cancel deletes nothing");

    // Out-of-range rows are ignored.
    post(addr, "/usage/delete", "i=9999").await;
    assert!(!get(addr, "/usage").await.body.contains("Move to trash?"));

    // Confirmed, permanently (a test never touches the real trash).
    post(addr, "/usage/delete", &format!("i={i}")).await;
    if cleansys_core::engine::trash::TRASH_SUPPORTED {
        post(addr, "/usage/mode", "").await;
    }
    assert!(
        get(addr, "/usage")
            .await
            .body
            .contains("Delete permanently?")
    );
    assert_eq!(post(addr, "/usage/confirm", "").await.status, 303);
    assert!(!junk.exists(), "deleted after confirming");
    assert!(get(addr, "/usage").await.body.contains("Deleted:"));
}

#[tokio::test]
async fn disk_usage_page_offers_no_delete_unless_the_server_is_local_only() {
    let addr = start().await; // `set_local_only` was never called
    let page = usage_settled(addr).await;
    assert!(!page.body.contains("/usage/delete"), "no delete buttons");
    assert!(
        page.body
            .contains("only offered when the server listens on this machine only")
    );
    post(addr, "/usage/delete", "i=0").await;
    post(addr, "/usage/confirm", "").await;
    assert!(
        !get(addr, "/usage")
            .await
            .body
            .contains("Delete permanently?")
    );
}

#[tokio::test]
async fn stop_scan_button_stops_the_running_scan() {
    let addr = start().await;
    // The test cleaners are quick: stop right away, then the status must say idle.
    let r = post(addr, "/select", "op=stop&back=%2F").await;
    assert_eq!(r.status, 303);
    let status = get(addr, "/api/status").await;
    assert!(
        status.body.contains("\"scanning\":false"),
        "{}",
        status.body
    );
}

#[tokio::test]
async fn dashboard_sums_up_the_scan_like_the_tui_and_gui() {
    let addr = start().await;
    wait_for_scan(addr).await;
    let r = get(addr, "/dashboard").await;
    assert_eq!(r.status, 200);
    assert!(r.body.contains("Reclaimable by category"), "{}", r.body);
    assert!(r.body.contains("By risk") && r.body.contains("Biggest cleaners"));
    // The fake cleaners report 1234 bytes each; they show by name and category.
    assert!(r.body.contains("Browser Caches"), "{}", r.body);
    assert!(r.body.contains("User Land Cleaners"), "{}", r.body);
    let home = get(addr, "/").await;
    assert!(home.body.contains("href=\"/dashboard\"") && home.body.contains("href=\"/usage\""));
}

/// `attr='val'` / `attr=val` pairs of a CSS selector, as they appear in HTML.
fn selector_attrs(sel: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = sel;
    while let Some(open) = rest.find('[') {
        let Some(close) = rest[open..].find(']') else {
            break;
        };
        let inner = &rest[open + 1..open + close];
        if let Some((attr, val)) = inner.split_once('=') {
            out.push(format!("{attr}=\"{}\"", val.trim_matches('\'')));
        }
        rest = &rest[open + close + 1..];
    }
    out
}

#[tokio::test]
async fn every_shortcut_target_exists_on_some_page_and_the_help_is_on_every_page() {
    let sb = sandbox();
    let home = sb
        .project
        .parent()
        .and_then(|p| p.parent())
        .expect("sandbox home");
    std::fs::create_dir_all(home.join("keys-dir")).unwrap();
    std::fs::write(home.join("keys-dir/f"), vec![0u8; 50_000]).unwrap();
    let state = Shared::new(test_categories());
    state.set_local_only(true);
    let addr = start_state(state).await;
    wait_for_scan(addr).await;
    // Tick something so Preview / Clean / the confirmation are live.
    post(addr, "/select", "op=all&back=%2F").await;
    let mut bodies = String::new();
    for path in [
        "/",
        "/preview",
        "/confirm",
        "/dashboard",
        "/schedule",
        "/settings",
        "/about",
    ] {
        let r = get(addr, path).await;
        assert!(
            r.body.contains("<dialog id=\"keys\""),
            "{path} has no shortcut help"
        );
        bodies.push_str(&r.body);
    }
    bodies.push_str(&usage_settled(addr).await.body);
    let i = row_index(&bodies, "keys-dir").expect("a usage row");
    post(addr, "/usage/delete", &format!("i={i}")).await;
    bodies.push_str(&get(addr, "/usage").await.body);
    post(addr, "/usage/cancel", "").await;
    // Buttons shown only in a moment the test can't hold (■ Stop scan while a scan
    // runs) are looked up in the page source instead.
    for src in [
        include_str!("../src/components.rs"),
        include_str!("../src/pages.rs"),
        include_str!("../src/usage.rs"),
    ] {
        bodies.push_str(src);
    }

    for s in cleansys_web::keys::SHORTCUTS {
        for t in s.targets {
            if t.starts_with("rows:") {
                assert!(bodies.contains("class=\"usage-table\""));
                continue;
            }
            let sel = t.trim_start_matches("row:").trim_start_matches("focus:");
            for attr in selector_attrs(sel) {
                assert!(
                    bodies.contains(&attr),
                    "shortcut {:?}: `{attr}` (from `{t}`) is on no page",
                    s.keys
                );
            }
        }
    }
    let js = get(addr, "/app.js").await.body;
    assert!(js.contains("\"Escape\"") && js.contains("showModal"));
}

// ── machines page (/machines) ────────────────────────────────────────

/// Load `/machines` until `ok(body)`.
async fn machines_until(addr: SocketAddr, what: &str, ok: impl Fn(&str) -> bool) -> String {
    for _ in 0..1500 {
        let r = get(addr, "/machines").await;
        if r.status == 200 && ok(&r.body) {
            return r.body;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("/machines never showed: {what}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn machines_page_shows_the_fleet_live_scans_always_and_cleans_only_after_confirming() {
    let mut demo = cleansys_fleet::demo::demo();
    assert!(demo.settle(), "the demo machines came up");
    let state = Shared::new(test_categories());
    state.set_local_only(true);
    state.set_machines(demo.take_panel());
    let addr = start_state(state).await;

    let page = machines_until(addr, "both up and described, gone down", |b| {
        b.contains("laptop")
            && b.contains("you may clean")
            && b.contains("scan only")
            && b.contains("DOWN")
    })
    .await;
    assert!(
        page.contains("gone") && page.contains("DOWN"),
        "a machine that never started is down"
    );
    assert!(page.contains("2 of 3 up"), "{page}");
    assert!(
        page.contains("as <code>desk</code>") || page.contains("desk"),
        "{page}"
    );

    // Scanning every machine is a dry run.
    assert_eq!(post(addr, "/machines/scan", "").await.status, 303);
    machines_until(addr, "both scanned", |b| {
        b.matches("reclaimable").count() >= 3
    })
    .await;
    assert_eq!(
        demo.laptop.cleans.load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    assert!(demo.laptop.scans.load(std::sync::atomic::Ordering::SeqCst) >= 1);

    // Cleaning asks first, names the machines, and cancelling runs nothing.
    post(addr, "/machines/clean", "").await;
    let ask = get(addr, "/machines").await.body;
    assert!(
        ask.contains("Clean the recommended cleaners?") && ask.contains("<b>laptop</b>"),
        "{ask}"
    );
    // The confirmation names exactly the machine that is up and allows `desk`.
    assert!(ask.contains("On: <b>laptop</b>"), "{ask}");
    post(addr, "/machines/cancel", "").await;
    assert!(
        !get(addr, "/machines")
            .await
            .body
            .contains("Clean the recommended")
    );
    assert_eq!(
        demo.laptop.cleans.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "asking is not cleaning"
    );

    // Confirmed: it runs on the laptop only, and the nas (which does not allow `desk`) is not touched.
    post(addr, "/machines/clean", "").await;
    assert_eq!(post(addr, "/machines/confirm", "").await.status, 303);
    // The row says "freed <size>" once the report is in (the footer always says "… freed").
    machines_until(addr, "the clean reported", |b| {
        b.contains("freed 2.") && !b.contains("cleaning…")
    })
    .await;
    assert_eq!(
        demo.laptop.cleans.load(std::sync::atomic::Ordering::SeqCst),
        1
    );
    assert_eq!(demo.nas.cleans.load(std::sync::atomic::Ordering::SeqCst), 0);
    // A second confirmation with nothing pending does nothing.
    post(addr, "/machines/confirm", "").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        demo.laptop.cleans.load(std::sync::atomic::Ordering::SeqCst),
        1
    );

    // Refresh is harmless; the footer links here; the shortcut `M` points here.
    assert_eq!(post(addr, "/machines/refresh", "").await.status, 303);
    assert!(get(addr, "/").await.body.contains("href=\"/machines\""));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn machines_page_never_offers_or_runs_a_clean_unless_the_server_is_local_only() {
    let mut demo = cleansys_fleet::demo::demo();
    assert!(demo.settle());
    let state = Shared::new(test_categories()); // `set_local_only` never called
    state.set_machines(demo.take_panel());
    let addr = start_state(state).await;
    let page = machines_until(addr, "described", |b| b.contains("you may clean")).await;
    assert!(!page.contains("/machines/clean"), "no clean button: {page}");
    assert!(page.contains("only offered when the server listens on this machine only"));
    // Forged requests do nothing either.
    post(addr, "/machines/clean", "").await;
    post(addr, "/machines/confirm", "").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        !get(addr, "/machines")
            .await
            .body
            .contains("Clean the recommended")
    );
    assert_eq!(
        demo.laptop.cleans.load(std::sync::atomic::Ordering::SeqCst),
        0
    );
    // Scanning still works.
    post(addr, "/machines/scan", "").await;
    machines_until(addr, "scanned", |b| b.contains("reclaimable")).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn machines_page_without_a_fleet_says_how_to_set_one_up() {
    let state = Shared::new(test_categories());
    state.set_machines(cleansys_fleet::panel::Panel::with_problem(
        "no fleet set up: `cleansys-fleet setup --broker <host> --machines a,b`".into(),
    ));
    let addr = start_state(state).await;
    let r = get(addr, "/machines").await;
    assert_eq!(r.status, 200);
    assert!(
        r.body.contains("No fleet yet") && r.body.contains("cleansys-fleet identity"),
        "{}",
        r.body
    );
    assert!(
        !r.body.contains("http-equiv=\"refresh\""),
        "nothing to refresh without a fleet"
    );
    for p in [
        "/machines/refresh",
        "/machines/scan",
        "/machines/clean",
        "/machines/confirm",
        "/machines/cancel",
    ] {
        assert_eq!(post(addr, p, "").await.status, 303, "{p} is harmless");
    }
}
