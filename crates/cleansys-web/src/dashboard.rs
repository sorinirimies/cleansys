//! The dashboard (`/dashboard`): disk use and what the last scan found, per category,
//! per risk and the biggest cleaners — the shared [`cleansys_core::Overview`], as the
//! TUI's `D` and the GUI's Overview show it.

use cleansys_core::{RISK_NAMES, utils::disk_usage};
use topcoat::{
    Result,
    context::{Cx, context},
    router::page,
    view::{View, view},
};

use crate::{
    components::{document, spinner},
    state::Shared,
    util::fmt,
};

/// Percentage of `part` in `whole`, 0..=100.
fn pct(part: u64, whole: u64) -> u64 {
    (part.saturating_mul(100))
        .checked_div(whole)
        .unwrap_or(0)
        .min(100)
}

#[page("/dashboard")]
async fn dashboard(cx: &Cx) -> Result<impl View> {
    let st = context::<Shared>(cx).clone();
    st.poll();
    let theme_idx = crate::theme::saved_index();
    let scanning = st.snapshot().scanning;
    let o = st.overview();
    let disk = disk_usage();
    let max_cat = o.by_category.first().map_or(1, |(_, b)| (*b).max(1));
    let max_top = o.top.first().map_or(1, |(_, b)| (*b).max(1));
    Ok(view! {
        document(refresh: u32::from(scanning) * 2, theme: theme_idx, title: "Dashboard — CleanSys".to_string(),
            <header class="top">
                <h1>"📊 Dashboard"</h1>
                <span class="grow dim">if scanning { spinner() " still measuring…" } else { "From the last scan" }</span>
                <a class="btn" href="/usage">"💽 Disk usage"</a>
                <a class="btn" href="/">"← Back"</a>
            </header>
            <div class="card dash">
                if let Some(d) = disk {
                    <h2>"Disk"</h2>
                    <p>(fmt(d.used())) " of " (fmt(d.total)) " used · " <b>(fmt(d.free))</b> " free"</p>
                    <div class="progress"><span style=(format!("width:{}%", pct(d.used(), d.total)))></span></div>
                    <p class="dim">(fmt(o.total)) " reclaimable · " (pct(o.total, d.used())) "% of the used space"</p>
                }
                if o.is_empty() {
                    <p class="dim">if scanning { "Measuring what every cleaner can free…" } else { "Nothing to clean right now — the system is tidy." }</p>
                } else {
                    <h2>"Reclaimable by category"</h2>
                    <table class="usage-table">
                        for (name, b) in &o.by_category {
                            <tr>
                                <td>(name.clone())</td>
                                <td class="bar"><div class="progress"><span style=(format!("width:{}%", pct(*b, max_cat)))></span></div></td>
                                <td class="num">(fmt(*b))</td>
                            </tr>
                        }
                    </table>
                    <h2>"By risk"</h2>
                    <table class="usage-table">
                        for (i, b) in o.by_risk.iter().enumerate() {
                            <tr>
                                <td class=(["ok", "warn", "err"][i])>(RISK_NAMES[i])</td>
                                <td class="bar"><div class="progress"><span style=(format!("width:{}%", pct(*b, o.total)))></span></div></td>
                                <td class="num">(fmt(*b)) " · " (pct(*b, o.total)) "%"</td>
                            </tr>
                        }
                    </table>
                    <h2>"Biggest cleaners"</h2>
                    <table class="usage-table">
                        for (name, b) in &o.top {
                            <tr>
                                <td>(name.clone())</td>
                                <td class="bar"><div class="progress"><span style=(format!("width:{}%", pct(*b, max_top)))></span></div></td>
                                <td class="num">(fmt(*b))</td>
                            </tr>
                        }
                    </table>
                }
            </div>
        )
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn pct_is_bounded_and_safe_on_zero() {
        assert_eq!(super::pct(1, 0), 0);
        assert_eq!(super::pct(50, 200), 25);
        assert_eq!(super::pct(300, 200), 100);
        assert_eq!(super::pct(u64::MAX, u64::MAX), 100);
    }
}
