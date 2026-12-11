//! "Where did my disk go?" (`/usage`): the shared disk usage browser
//! ([`cleansys_core::engine::usage::Browser`]) as a page — the same view as the TUI's `U`
//! and the GUI's Disk usage panel. Rows are addressed by their position in the list the
//! server holds, never by a path from the browser, so a form can only open or delete
//! what the page showed. Deleting is offered on a loopback server only.

use cleansys_core::engine::EngineConfig;
use cleansys_core::engine::trash::{Mode, TRASH_SUPPORTED};
use serde::Deserialize;
use topcoat::{
    Result,
    context::{Cx, context},
    router::{
        content::Form,
        error::{SeeOther, see_other},
        page, route,
    },
    view::{View, view},
};

use crate::{
    components::{document, spinner},
    state::Shared,
    util::fmt,
};

fn shared(cx: &Cx) -> Shared {
    context::<Shared>(cx).clone()
}

/// One row as the page draws it.
struct Row {
    name: String,
    bytes: u64,
    pct: u64,
    is_dir: bool,
}

/// Everything the page needs, copied out of the browser.
struct UsageView {
    path: String,
    bytes: Option<u64>,
    measuring: bool,
    rows: Vec<Row>,
    hidden: u64,
    message: Option<String>,
    pending: Option<cleansys_core::engine::usage::PendingDelete>,
    can_go_up: bool,
}

fn view_of(b: &cleansys_core::engine::usage::Browser) -> UsageView {
    let total = b.node.as_ref().map_or(0, |n| n.bytes).max(1);
    UsageView {
        path: b.path.display().to_string(),
        bytes: b.node.as_ref().map(|n| n.bytes),
        measuring: b.measuring(),
        rows: b
            .children()
            .iter()
            .map(|c| Row {
                name: c.path.file_name().map_or_else(
                    || c.path.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                ),
                bytes: c.bytes,
                pct: crate::util::percent(c.bytes, total),
                is_dir: c.is_dir,
            })
            .collect(),
        hidden: b.node.as_ref().map_or(0, |n| n.hidden),
        message: b.message.clone(),
        pending: b.pending.clone(),
        can_go_up: b.path.parent().is_some(),
    }
}

#[page("/usage")]
async fn usage_page(cx: &Cx) -> Result<impl View> {
    let st = shared(cx);
    let theme_idx = crate::theme::saved_index();
    let deletes = st.usage_deletes_allowed();
    let v = st.usage(None, |b| view_of(b));
    let refresh = u32::from(v.measuring);
    Ok(view! {
        document(refresh: refresh, theme: theme_idx, title: "Disk usage — CleanSys".to_string(),
            <header class="top">
                <h1>"💽 Disk usage"</h1>
                <span class="grow dim">"Where did my disk go? Biggest first; nothing is deleted unless you confirm."</span>
                <a class="btn" href="/">"← Back"</a>
            </header>
            <div class="card usage">
                <p class="crumbs">
                    if v.can_go_up {
                        <form method="post" action="/usage/up" class="inline"><button title="The folder above">"↑ Up"</button></form>
                        " "
                    }
                    <b>(v.bytes.map_or_else(|| "measuring…".to_string(), fmt))</b> "  " <code>(v.path.clone())</code>
                    if v.measuring { " " spinner() <span class="dim">" measuring…"</span> }
                    " "
                    <form method="post" action="/usage/restart" class="inline"><button title="Measure again from your home folder">"⟳ Home"</button></form>
                </p>
                if let Some(m) = &v.message { <p class="warn">(m.clone())</p> }
                if let Some(p) = &v.pending {
                    <div class="card confirm">
                        <h2>if p.mode == Mode::Permanent { "Delete permanently?" } else { "Move to trash?" }</h2>
                        <p><code>(p.path.display().to_string())</code></p>
                        <p>(fmt(p.bytes)) " · " if p.is_dir { "folder and everything in it" } else { "file" }</p>
                        if let Some(w) = p.warning { <p class="warn">(w)</p> }
                        <p class="dim">if p.mode == Mode::Permanent { "Gone for good — this cannot be undone." } else { "You can restore it from the trash." }</p>
                        <form method="post" action="/usage/confirm" class="inline"><button class="primary">if p.mode == Mode::Permanent { "Delete" } else { "Move to trash" }</button></form>
                        " "
                        if TRASH_SUPPORTED {
                            <form method="post" action="/usage/mode" class="inline"><button>if p.mode == Mode::Permanent { "Use the trash instead" } else { "Delete permanently instead" }</button></form>
                            " "
                        }
                        <form method="post" action="/usage/cancel" class="inline"><button>"Cancel"</button></form>
                    </div>
                }
                if v.bytes.is_none() {
                    <p class="dim">"Measuring this folder (it can take a moment on big drives)…"</p>
                } else if v.rows.is_empty() && v.hidden == 0 {
                    <p class="dim">"Empty (or unreadable)."</p>
                } else {
                    <table class="usage-table">
                        for (i, r) in v.rows.iter().enumerate() {
                            <tr>
                                <td class="num">(fmt(r.bytes))</td>
                                <td class="bar"><div class="progress"><span style=(format!("width:{}%", r.pct))></span></div></td>
                                <td class="num dim">(r.pct) "%"</td>
                                <td>
                                    if r.is_dir {
                                        <form method="post" action="/usage/open" class="inline">
                                            <input type="hidden" name="i" value=(i.to_string())>
                                            <button class="link" title="Open this folder">"📁 " (r.name.clone()) "/"</button>
                                        </form>
                                    } else {
                                        "📄 " (r.name.clone())
                                    }
                                </td>
                                <td>
                                    if deletes {
                                        <form method="post" action="/usage/delete" class="inline">
                                            <input type="hidden" name="i" value=(i.to_string())>
                                            <button title="Asks before anything is deleted">"🗑"</button>
                                        </form>
                                    }
                                </td>
                            </tr>
                        }
                    </table>
                    if v.hidden > 0 { <p class="dim">"… " (fmt(v.hidden)) " in smaller entries"</p> }
                }
                if !deletes { <p class="dim">"Deleting from this page is only offered when the server listens on this machine only."</p> }
            </div>
        )
    })
}

#[derive(Deserialize)]
struct RowForm {
    i: usize,
}

#[route(POST "/usage/open")]
async fn usage_open(cx: &Cx, Form(f): Form<RowForm>) -> Result<SeeOther> {
    shared(cx).usage(None, |b| b.open_child(f.i));
    Ok(see_other("/usage"))
}

#[route(POST "/usage/up")]
async fn usage_up(cx: &Cx) -> Result<SeeOther> {
    shared(cx).usage(None, cleansys_core::engine::usage::Browser::ascend);
    Ok(see_other("/usage"))
}

#[route(POST "/usage/restart")]
async fn usage_restart(cx: &Cx) -> Result<SeeOther> {
    shared(cx).usage_restart();
    Ok(see_other("/usage"))
}

#[route(POST "/usage/delete")]
async fn usage_delete(cx: &Cx, Form(f): Form<RowForm>) -> Result<SeeOther> {
    let st = shared(cx);
    if st.usage_deletes_allowed() {
        st.usage(None, |b| {
            b.select(f.i);
            if b.cursor == f.i {
                b.request_delete();
            }
        });
    }
    Ok(see_other("/usage"))
}

#[route(POST "/usage/mode")]
async fn usage_mode(cx: &Cx) -> Result<SeeOther> {
    shared(cx).usage(
        None,
        cleansys_core::engine::usage::Browser::toggle_permanent,
    );
    Ok(see_other("/usage"))
}

#[route(POST "/usage/cancel")]
async fn usage_cancel(cx: &Cx) -> Result<SeeOther> {
    shared(cx).usage(None, cleansys_core::engine::usage::Browser::cancel_delete);
    Ok(see_other("/usage"))
}

#[route(POST "/usage/confirm")]
async fn usage_confirm(cx: &Cx) -> Result<SeeOther> {
    let st = shared(cx);
    if st.usage_deletes_allowed() {
        // Deleting a big folder can take a while: not on the async workers.
        let _ = tokio::task::spawn_blocking(move || {
            let cfg = EngineConfig::load();
            st.usage(None, |b| b.confirm_delete(&cfg));
        })
        .await;
    }
    Ok(see_other("/usage"))
}
