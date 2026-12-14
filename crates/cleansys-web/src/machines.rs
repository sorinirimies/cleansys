//! Your other machines (`/machines`): the fleet's shared [`cleansys_fleet::panel::Panel`] as a
//! page — the same screen as the TUI's `M` and the GUI's Machines dialog. Scanning is always
//! offered; cleaning other machines only when the server listens on this machine only, and
//! only after a confirmation that names the machines.

use topcoat::{
    Result,
    context::{Cx, context},
    router::{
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

/// One machine as the page draws it.
struct Row {
    name: String,
    state: &'static str,
    about: String,
    status: String,
    busy: bool,
}

struct PageData {
    broker: String,
    me: String,
    problem: Option<String>,
    rows: Vec<Row>,
    up: usize,
    scanned: u64,
    freed: u64,
    message: Option<String>,
    pending: Option<Vec<String>>,
    busy: bool,
}

fn data(st: &Shared) -> PageData {
    st.machines(|p| {
        let snap = p.snapshot();
        let me = p.me();
        let (scanned, freed) = p.totals();
        PageData {
            broker: p.broker().to_string(),
            problem: p.problem.clone(),
            rows: snap
                .machines
                .iter()
                .map(|m| Row {
                    name: m.name.clone(),
                    state: m.state_word(),
                    about: m.about(&me),
                    status: m.status_line(),
                    busy: m.busy.is_some(),
                })
                .collect(),
            up: snap.up(),
            me,
            scanned,
            freed,
            message: p.message.clone(),
            pending: p.pending.as_ref().map(|c| c.machines.clone()),
            busy: p.busy(),
        }
    })
}

#[page("/machines")]
async fn machines_page(cx: &Cx) -> Result<impl View> {
    let st = shared(cx);
    let theme_idx = crate::theme::saved_index();
    let local = st.is_local_only();
    let d = data(&st);
    // Live: a machine going up or down shows within a few seconds; faster while asking.
    let refresh = if d.problem.is_some() {
        0
    } else if d.busy {
        2
    } else {
        5
    };
    Ok(view! {
        document(refresh: refresh, theme: theme_idx, title: "Machines — CleanSys".to_string(),
            <header class="top">
                <h1>"🖧 Machines"</h1>
                <span class="grow dim">"Your other computers, live" if !d.broker.is_empty() { " · " (d.broker.clone()) " as " <code>(d.me.clone())</code> }</span>
                <a class="btn" href="/">"← Back"</a>
            </header>
            <div class="card machines">
                if let Some(p) = &d.problem {
                    <h2>"No fleet yet"</h2>
                    <p>(p.clone())</p>
                    <p class="dim">"Set it up once: " <code>"cleansys-fleet identity"</code> " · " <code>"trust"</code> " · " <code>"setup --broker <host> --machines a,b"</code></p>
                } else {
                    <p>
                        <form method="post" action="/machines/refresh" class="inline"><button title="Ask every machine to describe itself again">"⟳ Refresh"</button></form>
                        " "
                        <form method="post" action="/machines/scan" class="inline"><button title="Dry run on every machine: nothing is deleted">"🔍 Scan all"</button></form>
                        " "
                        if local {
                            <form method="post" action="/machines/clean" class="inline"><button class="primary" title="Asks first, and only on machines that allow you">"🧹 Clean…"</button></form>
                        }
                        if d.busy { " " spinner() }
                    </p>
                    if let Some(m) = &d.message { <p class="warn">(m.clone())</p> }
                    if let Some(names) = &d.pending {
                        <div class="card confirm">
                            <h2>"Clean the recommended cleaners?"</h2>
                            <p>"On: " <b>(names.join(", "))</b></p>
                            <p class="dim">"Safe, user-land cleaners only; what is removed is regenerated. This runs on those machines, not here."</p>
                            <form method="post" action="/machines/confirm" class="inline"><button class="primary">"Clean"</button></form>
                            " "
                            <form method="post" action="/machines/cancel" class="inline"><button>"Cancel"</button></form>
                        </div>
                    }
                    <table class="usage-table">
                        for r in &d.rows {
                            <tr>
                                <td class=(if r.state == "up" { "ok" } else if r.state == "DOWN" { "err" } else { "dim" })>(if r.state == "up" { "●" } else if r.state == "DOWN" { "○" } else { "◌" })</td>
                                <td><b>(r.name.clone())</b></td>
                                <td class=(if r.state == "up" { "ok" } else if r.state == "DOWN" { "err" } else { "dim" })>(r.state)</td>
                                <td class="dim">(r.about.clone())</td>
                                <td>if r.busy { spinner() " " } (r.status.clone())</td>
                            </tr>
                        }
                    </table>
                    <p class="dim">(d.up) " of " (d.rows.len()) " up · " (fmt(d.scanned)) " reclaimable found · " (fmt(d.freed)) " freed"</p>
                    if !local { <p class="dim">"Cleaning other machines from this page is only offered when the server listens on this machine only. Scanning is always available."</p> }
                }
            </div>
        )
    })
}

#[route(POST "/machines/refresh")]
async fn machines_refresh(cx: &Cx) -> Result<SeeOther> {
    shared(cx).machines(cleansys_fleet::panel::Panel::refresh);
    Ok(see_other("/machines"))
}

#[route(POST "/machines/scan")]
async fn machines_scan(cx: &Cx) -> Result<SeeOther> {
    shared(cx).machines(cleansys_fleet::panel::Panel::scan_all);
    Ok(see_other("/machines"))
}

#[route(POST "/machines/clean")]
async fn machines_clean(cx: &Cx) -> Result<SeeOther> {
    let st = shared(cx);
    if st.is_local_only() {
        st.machines(cleansys_fleet::panel::Panel::request_clean);
    }
    Ok(see_other("/machines"))
}

#[route(POST "/machines/confirm")]
async fn machines_confirm(cx: &Cx) -> Result<SeeOther> {
    let st = shared(cx);
    if st.is_local_only() {
        st.machines(cleansys_fleet::panel::Panel::confirm_clean);
    }
    Ok(see_other("/machines"))
}

#[route(POST "/machines/cancel")]
async fn machines_cancel(cx: &Cx) -> Result<SeeOther> {
    shared(cx).machines(cleansys_fleet::panel::Panel::cancel);
    Ok(see_other("/machines"))
}
