//! The form routes that **change settings** (idle days, depth, folders, patterns): in a test
//! binary of their own, because they persist to the sandbox's configuration, which every test
//! of `server.rs` would otherwise share and trip over.
#![allow(clippy::unwrap_used, reason = "test helpers: a failure should panic")]

mod common;
use common::*;

// ── the remaining form routes: toggles, selection, settings ─────────────

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_form_route_redirects_changes_what_it_names_and_survives_bad_input() {
    let sb = sandbox();
    let addr = start().await;
    wait_for_scan(addr).await;
    let see_other = |r: &Response| r.status == 303;

    // Ticking and the selection helpers.
    assert!(see_other(
        &post(addr, "/toggle", "id=proj-rust&back=%2F").await
    ));
    assert!(
        see_other(&post(addr, "/toggle", "id=no-such-cleaner").await),
        "unknown ids are ignored"
    );
    for op in ["recommended", "none", "all", "rescan", "stop"] {
        assert!(
            see_other(&post(addr, "/select", &format!("op={op}&back=%2F")).await),
            "{op}"
        );
    }
    assert!(see_other(&post(addr, "/select", "op=cat_all&cat=0").await));
    assert!(see_other(&post(addr, "/select", "op=cat_none&cat=0").await));
    assert!(
        see_other(&post(addr, "/select", "op=cat_all&cat=999").await),
        "an out-of-range category is ignored"
    );
    assert!(see_other(&post(addr, "/select", "op=nonsense").await));

    // Scan switches and per-path entries.
    assert!(see_other(
        &post(addr, "/toggle-scan", "id=proj-rust&back=%2F").await
    ));
    assert!(see_other(
        &post(addr, "/toggle-scan", "id=proj-rust&back=%2F").await
    ));
    assert!(see_other(
        &post(addr, "/toggle-scan-category", "cat=0&back=%2F").await
    ));
    assert!(see_other(
        &post(addr, "/toggle-scan-category", "cat=0&back=%2F").await
    ));
    assert!(see_other(
        &post(addr, "/toggle-entry", "path=%2Fnowhere&back=%2F").await
    ));
    assert!(see_other(
        &post(addr, "/entries", "id=proj-rust&on=1&back=%2F").await
    ));
    assert!(see_other(
        &post(addr, "/entries", "id=proj-rust&on=0").await
    ));
    // An open redirect is refused: `back` only ever names a local page.
    let r = post(
        addr,
        "/toggle",
        "id=proj-rust&back=https%3A%2F%2Fevil.example%2F",
    )
    .await;
    assert!(
        see_other(&r) && !r.headers.to_lowercase().contains("evil.example"),
        "{}",
        r.headers
    );

    // Idle days: absurd values are capped, not stored.
    assert!(see_other(&post(addr, "/min-age", "days=7&back=%2F").await));
    assert!(see_other(&post(addr, "/min-age", "days=99999999").await));

    // Settings: depth is clamped; folders and patterns are added and removed; bad ones say why.
    let page = |r: &Response| r.header("location").unwrap_or_default();
    assert!(page(&post(addr, "/settings/depth", "depth=0").await).starts_with("/settings"));
    assert!(page(&post(addr, "/settings/depth", "depth=500").await).starts_with("/settings"));
    let folder = sb
        .project
        .parent()
        .and_then(|p| p.parent())
        .unwrap()
        .join("extra-folder");
    std::fs::create_dir_all(&folder).unwrap();
    let enc = folder.display().to_string().replace('/', "%2F");
    let added = post(addr, "/settings/root-add", &format!("path={enc}")).await;
    assert!(page(&added).contains("Folder%20added"), "{}", page(&added));
    let bad = post(addr, "/settings/root-add", "path=%2Fno%2Fsuch%2Fplace").await;
    assert!(!page(&bad).contains("Folder%20added"), "{}", page(&bad));
    let deep = post(addr, "/settings/deep-root-add", &format!("path={enc}")).await;
    assert!(
        page(&deep).contains("Deep%20clean%20folder%20added"),
        "{}",
        page(&deep)
    );
    let pat = post(addr, "/settings/exclude-add", "pattern=*%2Fkeep-me").await;
    assert!(page(&pat).contains("Pattern%20added"), "{}", page(&pat));
    let shown = get(addr, "/settings").await.body;
    assert!(
        shown.contains("extra-folder") && shown.contains("keep-me"),
        "{shown}"
    );
    assert!(
        page(&post(addr, "/settings/exclude-remove", "idx=0").await).contains("Pattern%20removed")
    );
    assert!(
        page(&post(addr, "/settings/exclude-remove", "idx=999").await).starts_with("/settings")
    );
    assert!(
        page(&post(addr, "/settings/deep-root-remove", "idx=999").await).starts_with("/settings")
    );
    assert!(page(&post(addr, "/settings/root-remove", "idx=999").await).starts_with("/settings"));
    assert!(
        page(&post(addr, "/settings/prefs", "hide_empty=1&confirm=1&detect=1").await)
            .starts_with("/settings")
    );
    assert!(page(&post(addr, "/settings/prefs", "").await).starts_with("/settings"));

    // The run and auth pages: nothing is ticked, so there is nothing to run; auth is not offered
    // (this test server never allowed elevation) and a dismiss with no run is harmless.
    assert!(see_other(&post(addr, "/run", "").await));
    assert!(see_other(&post(addr, "/dismiss", "").await));
    assert_eq!(get(addr, "/auth").await.status, 200);
    let a = post(addr, "/auth", "password=wrong").await;
    assert!(see_other(&a), "{}", a.headers);
}
