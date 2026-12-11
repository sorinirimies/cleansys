//! Reusable view components.

use cleansys_core::Risk;
use topcoat::{
    Result,
    context::Cx,
    view::{Child, View, component, view},
};

use crate::state::{CatView, ItemView, Snapshot};
use crate::theme;
use crate::util::{fmt, item_class, nav_href, size_class};

/// HTML shell shared by every page. `refresh` (seconds, 0 = off) re-loads the page —
/// used while a scan or a clean is in progress.
#[component]
pub(crate) async fn document(
    cx: &Cx,
    refresh: u32,
    theme: usize,
    title: String,
    child: Child<'_>,
) -> Result<impl View> {
    let css = theme::css(theme);
    Ok(view! {
        <!DOCTYPE html>
        <html lang="en">
            <head>
                <meta charset="utf-8">
                <meta name="viewport" content="width=device-width, initial-scale=1">
                if refresh > 0 {
                    <meta http-equiv="refresh" content=(refresh.to_string())>
                }
                <title>(title)</title>
                <link rel="icon" type="image/svg+xml" href="/icon.svg">
                <link rel="stylesheet" href="/style.css">
                <style>(css)</style>
                <script src="/app.js" defer=""></script>
                topcoat::dev::script()
            </head>
            <body><main>(child)
                <dialog id="keys" aria-label="Keyboard shortcuts">
                    <h2>"⌨ Keyboard shortcuts"</h2>
                    <table class="keys">
                        for k in crate::keys::SHORTCUTS {
                            <tr><td><kbd>(k.label)</kbd></td><td>(k.what)</td></tr>
                        }
                        <tr><td><kbd>"s"</kbd></td><td>"Scanning on/off for the focused cleaner"</td></tr>
                        <tr><td><kbd>"?"</kbd></td><td>"This help (Esc closes)"</td></tr>
                    </table>
                    <form method="dialog"><button>"Close"</button></form>
                </dialog>
                <div class="verline">
                    <a href="#" onclick="document.getElementById('keys').showModal();return false" title="Keyboard shortcuts">"⌨ ? shortcuts"</a> " · "
                    (cleansys_core::appinfo::title()) " · "
                    <a href=(cleansys_core::appinfo::GITHUB_PROFILE) target="_blank" rel="noopener">"GitHub"</a> " · "
                    <a href="/about">"About"</a>
                </div>
            </main></body>
        </html>
    })
}

/// Tab bar shared by the Settings and About pages.
#[component]
pub(crate) async fn info_tabs(cx: &Cx, active: String) -> Result<impl View> {
    Ok(view! {
        <nav class="tabs" aria-label="Settings and About">
            <a class=(if active == "settings" { "tab active" } else { "tab" }) href="/settings">"⚙ Settings"</a>
            <a class=(if active == "about" { "tab active" } else { "tab" }) href="/about">"ℹ About"</a>
        </nav>
    })
}

/// Logo, user/root badge, search box, schedule link and theme picker.
#[component]
pub(crate) async fn top_bar(
    cx: &Cx,
    is_root: bool,
    q: String,
    cat: usize,
    hide: bool,
    theme: usize,
    back: String,
) -> Result<impl View> {
    Ok(view! {
        <header class="top">
            <h1><a href="/" class="logo"><img class="logo-img" src="/icon.svg" alt="" width="32" height="32"><span>"CleanSys"</span></a> <small class="ver">(cleansys_core::appinfo::version_label())</small></h1>
            if is_root {
                <span class="badge caut" title="System (root) section">"ROOT"</span>
            } else {
                <span class="badge user">"USER"</span>
            }
            <form class="search grow" method="get" action="/">
                <input type="search" name="q" value=(q) placeholder="Search cleaners…  (browsers, gradle, docker, logs)" aria-label="Search cleaners">
                <input type="hidden" name="cat" value=(cat.to_string())>
                if !hide {
                    <input type="hidden" name="hide" value="0">
                }
                <button type="submit" title="Search"><span class="ico">"🔎"</span><span class="lbl">"Search"</span></button>
            </form>
            <a class="btn" href="/schedule" title="Automatic cleaning"><span class="ico">"⏰"</span><span class="lbl">"⏰ Schedule"</span></a>
            <a class="btn" href="/settings" title="Settings"><span class="ico">"⚙"</span><span class="lbl">"⚙ Settings"</span></a>
            <a class="btn" href="/about" title="About CleanSys"><span class="ico">"ℹ"</span><span class="lbl">"ℹ About"</span></a>
            <form method="get" action=(back)>
                <select name="theme" onchange="this.form.submit()" aria-label="Theme">
                    <option value="System" selected=(theme == theme::system_index())>"System"</option>
                    for (i, n) in theme::names().iter().enumerate() {
                        <option value=(*n) selected=(i == theme)>(*n)</option>
                    }
                </select>
            </form>
        </header>
    })
}

fn cat_size(c: &CatView) -> (String, &'static str) {
    match c.bytes {
        Some(b) if b > 0 => (fmt(b), size_class(b)),
        Some(_) => ("—".to_string(), "dim"),
        None => (String::new(), "dim"),
    }
}

/// A small CSS-animated spinner shown instead of numbers that are not ready yet.
#[component]
pub(crate) async fn spinner(cx: &Cx) -> Result<impl View> {
    Ok(view! { <span class="spin" role="status" aria-label="measuring"></span> })
}

/// Sidebar: USER LAND above SYSTEM · ROOT, each starting with its "All" entry.
#[component]
pub(crate) async fn side_nav(
    cx: &Cx,
    categories: &[CatView],
    areas: &[CatView],
    active: usize,
    q: String,
    hide: bool,
    scanning: bool,
) -> Result<impl View> {
    let entries = |system: bool| -> Vec<(bool, &CatView)> {
        areas
            .iter()
            .filter(|a| a.root == system && a.visible)
            .map(|a| (true, a))
            .chain({
                // Categories with scanning switched off go to the end of their section.
                let mut own: Vec<&CatView> = categories
                    .iter()
                    .filter(|c| c.root == system && c.visible)
                    .collect();
                own.sort_by_key(|c| c.scan_off);
                own.into_iter().map(|c| (false, c))
            })
            .collect()
    };
    let user = entries(false);
    let root = entries(true);
    Ok(view! {
        <nav class="side" aria-label="Categories">
            <div class="section">"User land" <small>"no password needed"</small></div>
            for (all, c) in &user {
                <a class=(format!("cat{}{}{}", if c.index == active && q.trim().is_empty() { " active" } else { "" }, if *all { " all" } else { "" }, if c.scan_off { " parked" } else { "" })) href=(nav_href(c.index, &q, hide))>
                    <span class="name">(c.name.clone())</span>
                    if c.ticked > 0 { <span class="tick">(c.ticked) " ✓"</span> }
                    <span class=(format!("sz {}", cat_size(c).1))>
                        if c.scan_off { <span class="off-dot" title="Scanning is off for this category">"◌ scan off"</span> } else if c.bytes.is_none() && scanning { spinner() } else { (cat_size(c).0) }
                    </span>
                </a>
            }
            if !root.is_empty() {
                <div class="section">"System · root" <small>"asks for your password"</small></div>
                for (all, c) in &root {
                    <a class=(format!("cat{}{}{}", if c.index == active && q.trim().is_empty() { " active" } else { "" }, if *all { " all" } else { "" }, if c.scan_off { " parked" } else { "" })) href=(nav_href(c.index, &q, hide))>
                        <span class="name">(c.name.trim_end_matches(cleansys_core::model::ROOT_SUFFIX).to_string())</span>
                        if c.ticked > 0 { <span class="tick">(c.ticked) " ✓"</span> }
                        <span class=(format!("sz {}", cat_size(c).1))>
                            if c.scan_off { <span class="off-dot" title="Scanning is off for this category">"◌ scan off"</span> } else if c.bytes.is_none() && scanning { spinner() } else { (cat_size(c).0) }
                        </span>
                    </a>
                }
            }
            if scanning {
                <div class="section">"Scanning…"</div>
            }
        </nav>
    })
}

/// Drop-down navigation shown instead of the sidebar on narrow screens.
#[component]
pub(crate) async fn cat_pick(
    cx: &Cx,
    entries: &[CatView],
    active: usize,
    hide: bool,
) -> Result<impl View> {
    Ok(view! {
        <form class="catpick" method="get" action="/">
            if !hide { <input type="hidden" name="hide" value="0"> }
            <select name="cat" onchange="this.form.submit()" aria-label="Category">
                for c in entries.iter().filter(|c| c.visible) {
                    <option value=(c.index.to_string()) selected=(c.index == active)>
                        (c.name.clone()) (if c.bytes.unwrap_or(0) > 0 { format!(" · {}", fmt(c.bytes.unwrap_or(0))) } else { String::new() })
                    </option>
                }
            </select>
        </form>
    })
}

/// One cleaner: the whole row is a label, ticking it posts the change.
#[component]
pub(crate) async fn item_row(
    cx: &Cx,
    item: &ItemView,
    back: String,
    show_category: Option<String>,
    scanning_now: bool,
    open: bool,
    more_href: String,
) -> Result<impl View> {
    let size = item.scan.as_ref();
    let has_entries = size.is_some_and(|s| !s.entries.is_empty());
    let hidden_entries = size.map_or(0, |s| s.items.saturating_sub(s.entries.len()));
    let any_skippable = size.is_some_and(|s| s.entries.iter().any(|e| e.skippable));
    let ticked_note = match item.entry_state {
        cleansys_core::EntryState::Partial => format!(" · {} of it selected", fmt(item.sel_bytes)),
        cleansys_core::EntryState::Nothing => " · nothing selected".to_string(),
        _ => String::new(),
    };
    let back_url = back.clone();
    let class = item_class(item.selected, item.scan_off, item.selectable);
    Ok(view! {
        <div class="itemwrap">
        <form class="item" method="post" action="/toggle">
            <input type="hidden" name="id" value=(item.id.clone())>
            <input type="hidden" name="back" value=(back)>
            <label class=(class)>
                <input type="checkbox" checked=(item.selected) disabled=(!item.selectable) onchange="this.form.submit()" aria-label=(item.name.clone())>
                <span class="title">
                    (item.name.clone())
                    if item.risk == Risk::Moderate { <span class="badge mod" title="slow to rebuild or re-download">"MODERATE"</span> }
                    if item.risk == Risk::Caution { <span class="badge caut" title="large downloads or user data">"CAUTION"</span> }
                    if item.requires_root { <span class="badge root">"ROOT"</span> }
                    if let Some(c) = &show_category { <span class="dim">"· " (c.clone())</span> }
                </span>
                <span class="desc">(item.description.clone())</span>
                if let Some(top) = size.and_then(|s| s.top_path.clone()) {
                    <span class="path">"📁 " (top)</span>
                }
                <span class=(format!("size {}", match size { Some(s) if s.bytes > 0 => size_class(s.bytes), _ => "none" }))>
                    if let Some(s) = size {
                        if s.error.is_some() {
                            <span class="err">"scan failed"</span>
                        } else if s.bytes > 0 {
                            <b>(fmt(s.bytes))</b> <small>(s.items) " item(s)"</small>
                        } else {
                            "nothing to clean"
                        }
                    } else if item.scan_off {
                        (cleansys_core::scan_off_badge("use the Scan switch"))
                    } else if scanning_now {
                        spinner() " measuring…"
                    } else {
                        "—"
                    }
                </span>
                <noscript><button type="submit">"Toggle"</button></noscript>
            </label>
        </form>
        <form class="scanform" method="post" action="/toggle-scan">
            <input type="hidden" name="id" value=(item.id.clone())>
            <input type="hidden" name="back" value=(back_url.clone())>
            <label class="scantoggle" title="Include this cleaner when scanning for sizes (shortcut: s on the focused cleaner)">
                <input type="checkbox" class="scan-switch" role="switch" checked=(!item.scan_off) onchange="this.form.submit()" aria-label=(format!("Scan {}", item.name))>
                " Scan"
            </label>
            <noscript><button type="submit">"Toggle scan"</button></noscript>
        </form>
        if has_entries {
            <a class="more" href=(more_href) aria-expanded=(if open { "true" } else { "false" })>
                if open { "▾ Hide details" } else { "▸ Details" }
                <span class="dim">" · " (size.map_or(0, |s| s.items)) " item(s)" (ticked_note.clone())</span>
            </a>
        }
        if open && has_entries {
            <div class="entries">
                if any_skippable {
                    <form class="bulk" method="post" action="/entries">
                        <input type="hidden" name="id" value=(item.id.clone())>
                        <input type="hidden" name="back" value=(back_url.clone())>
                        <button name="on" value="1" type="submit">"Select all"</button>
                        <button name="on" value="0" type="submit">"Select none"</button>
                    </form>
                } else {
                    <p class="dim">"These are removed together — individual entries can't be unticked."</p>
                }
                for (n, e) in size.map(|s| s.entries.iter().enumerate()).into_iter().flatten() {
                    <form class="entry" method="post" action="/toggle-entry">
                        <input type="hidden" name="path" value=(e.path.clone())>
                        <input type="hidden" name="back" value=(back_url.clone())>
                        <label class=(if e.skippable { "e" } else { "e off" })>
                            <input type="checkbox" checked=(item.entry_on.get(n).copied().unwrap_or(true)) disabled=(!e.skippable) onchange="this.form.submit()" aria-label=(e.path.clone())>
                            <span class="p" title=(e.path.clone())>
                                <b>(e.label.clone())</b>
                                <small>(e.path.clone())</small>
                            </span>
                            <span class="n">(fmt(e.bytes))</span>
                        </label>
                    </form>
                }
                if hidden_entries > 0 {
                    <p class="dim">"… and " (hidden_entries) " smaller item(s) not listed"</p>
                }
            </div>
        }
        </div>
    })
}

/// Sticky bar: selection summary / progress and the action buttons.
#[component]
pub(crate) async fn action_bar(
    cx: &Cx,
    snap: &Snapshot,
    back: String,
    cat: usize,
    hide: bool,
) -> Result<impl View> {
    let can_run = snap.selected_count > 0 && snap.run.phase != crate::state::Phase::Running;
    let reclaim = snap.selected_bytes;
    Ok(view! {
        <div class="bar">
            <div class="inner">
                <div class="sum">
                    if snap.scanning && snap.selected_count == 0 {
                        <b>spinner() " Scanning your system… " (snap.scan_done) "/" (snap.scan_total) " · " (cleansys_core::anim::percent(snap.scan_done, snap.scan_total)) "%"</b>
                        <div class="progress"><span style=(format!("width:{}%", (snap.scan_done * 100).checked_div(snap.scan_total).unwrap_or(0)))></span></div>
                    } else if snap.selected_count == 0 {
                        <b>(fmt(snap.total_bytes)) " can be freed"</b>
                        <small>"tick cleaners or press Recommended"
                            if let Some(note) = cleansys_core::scan_off_note(snap.scan_off) { " · " (note) }
                        </small>
                    } else {
                        if snap.scanning {
                            <b>(snap.selected_count) " selected"</b>
                        } else {
                            <b>(snap.selected_count) " selected · " (fmt(reclaim)) " to free"</b>
                        }
                        if snap.scanning {
                            <small>spinner() " still scanning " (snap.scan_done) "/" (snap.scan_total) " — you can clean now"</small>
                        } else {
                            <small>(fmt(snap.total_bytes)) " reclaimable in total"
                                if let Some(note) = cleansys_core::scan_off_note(snap.scan_off) { " · " (note) }
                            </small>
                        }
                    }
                </div>
                <form method="post" action="/select">
                    <input type="hidden" name="back" value=(back.clone())>
                    <input type="hidden" name="cat" value=(cat.to_string())>
                    if !hide { <input type="hidden" name="hide" value="0"> }
                    <button name="op" value="recommended" title="Tick only the safe, user-land cleaners that have something to free (shortcut: r)"><span class="ico">"✨"</span><span class="lbl">"✨ Recommended"</span></button>
                    <button name="op" value="none" title="Untick everything"><span class="ico">"☐"</span><span class="lbl">"Select none"</span></button>
                    <button name="op" value="rescan" title="Measure what every cleaner can free again (shortcut: S)"><span class="ico">"⟳"</span><span class="lbl">"⟳ Scan"</span></button>
                    if snap.scanning {
                        <button name="op" value="stop" title="Stop measuring; the sizes found so far stay (shortcut: Esc)"><span class="ico">"■"</span><span class="lbl">"■ Stop scan"</span></button>
                    }
                </form>
                <form method="post" action="/min-age" class="age" title="Project build output (target/, node_modules, …) is only offered when its project was untouched this long">
                    <input type="hidden" name="back" value=(back.clone())>
                    <label>"Idle ≥ "
                        <select name="days" onchange="this.form.submit()" aria-label="Minimum project idle days">
                            for d in cleansys_core::engine::config::MIN_AGE_CHOICES.iter() {
                                <option value=(d.to_string()) selected=(*d == snap.min_age_days)>(cleansys_core::engine::config::min_age_label(*d))</option>
                            }
                            if !cleansys_core::engine::config::MIN_AGE_CHOICES.contains(&snap.min_age_days) {
                                <option value=(snap.min_age_days.to_string()) selected=(true)>(cleansys_core::engine::config::min_age_label(snap.min_age_days))</option>
                            }
                        </select>
                    </label>
                </form>
                <a class="btn" href=(if can_run { "/preview" } else { "#" }) aria-disabled=(if can_run { "false" } else { "true" }) title="Show exactly what would be removed, deletes nothing (shortcut: d)"><span class="ico">"🔍"</span><span class="lbl">"🔍 Preview"</span></a>
                if can_run && !snap.confirm_before_run {
                    <form method="post" action="/run">
                        <button class="btn primary" type="submit" title="Asking first is off in Settings">
                            "🧹 Clean " (snap.selected_count) " · " (fmt(reclaim))
                        </button>
                    </form>
                } else {
                <a class="btn primary" href=(if can_run { "/confirm" } else { "#" }) aria-disabled=(if can_run { "false" } else { "true" })>
                    if can_run {
                        "🧹 Clean " (snap.selected_count) " · " (fmt(reclaim))
                    } else {
                        "Select cleaners"
                    }
                </a>
                }
            </div>
        </div>
    })
}
