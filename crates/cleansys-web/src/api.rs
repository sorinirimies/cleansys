//! JSON and static routes.

use topcoat::{
    Result,
    context::{Cx, context},
    router::{
        Body, HeaderValue,
        content::{Css, Js, Json},
        header, route,
    },
};

use crate::{
    state::{Phase, Shared},
    style::CSS,
};

/// Every category and cleaner with its scan result: `/api/categories`.
#[route(GET "/api/categories")]
async fn categories(cx: &Cx) -> Result<Json<serde_json::Value>> {
    let st = context::<Shared>(cx).clone();
    st.poll();
    let snap = st.snapshot();
    let cats: Vec<_> = snap
        .categories
        .iter()
        .map(|c| {
            let items: Vec<_> = snap
                .items
                .iter()
                .filter(|i| i.category == c.index)
                .map(|i| {
                    serde_json::json!({
                        "id": i.id,
                        "name": i.name,
                        "description": i.description,
                        "risk": i.risk,
                        "requires_root": i.requires_root,
                        "selected": i.selected,
                        "bytes": i.scan.as_ref().map(|s| s.bytes),
                        "items": i.scan.as_ref().map(|s| s.items),
                        "error": i.scan.as_ref().and_then(|s| s.error.clone()),
                    })
                })
                .collect();
            serde_json::json!({
                "name": c.name,
                "description": c.description,
                "root": c.root,
                "bytes": c.bytes,
                "cleaners": items,
            })
        })
        .collect();
    Ok(Json(serde_json::json!({ "categories": cats })))
}

/// Scan / selection / run status: `/api/status`.
#[route(GET "/api/status")]
async fn status(cx: &Cx) -> Result<Json<serde_json::Value>> {
    let st = context::<Shared>(cx).clone();
    st.poll();
    let s = st.snapshot();
    Ok(Json(serde_json::json!({
        "root": s.is_root,
        "scanning": s.scanning,
        "scan_done": s.scan_done,
        "scan_total": s.scan_total,
        "reclaimable_bytes": s.total_bytes,
        "selected": s.selected_count,
        "selected_bytes": s.selected_bytes,
        "run": {
            "phase": match s.run.phase { Phase::Idle => "idle", Phase::Running => "running", Phase::Done => "done" },
            "done": s.run.done,
            "total": s.run.total,
            "freed_bytes": s.run.freed,
        }
    })))
}

/// Liveness probe.
#[route(GET "/api/health")]
async fn health(cx: &Cx) -> Result<Json<&'static str>> {
    Ok(Json("ok"))
}

/// Every colour theme with its palette (the same ones the TUI and GUI offer).
#[route(GET "/api/themes")]
async fn themes(cx: &Cx) -> Result<Json<serde_json::Value>> {
    Ok(Json(crate::theme::catalogue()))
}

/// The app icon (a copy of the master SVG, kept in step by `just icons`): the favicon
/// and the header logo.
const ICON_SVG: &str = include_str!("../assets/cleansys.svg");

#[route(GET "/icon.svg")]
async fn icon(cx: &Cx) -> Result<([(header::HeaderName, HeaderValue); 2], Body)> {
    Ok((
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("image/svg+xml"),
            ),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=86400"),
            ),
        ],
        Body::from(ICON_SVG),
    ))
}

#[route(GET "/style.css")]
async fn style(cx: &Cx) -> Result<Css<&'static str>> {
    Ok(Css(CSS))
}

/// Page-lifetime tracking: the UI is tied to its browser page. Each page load says
/// hello; closing a page says bye, and if no page says hello within the grace
/// period (reloads / navigation send bye then hello) the server exits.
static HELLOS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
const GRACE: std::time::Duration = std::time::Duration::from_secs(5);

const PAGE_JS: &str = "(function(){\
var p=function(u){try{navigator.sendBeacon(u)}catch(e){fetch(u,{method:'POST',keepalive:true})}};\
p('/api/hello');\
addEventListener('pageshow',function(e){if(e.persisted)p('/api/hello')});\
addEventListener('pagehide',function(){p('/api/bye')});\
addEventListener('keydown',function(e){\
if(e.ctrlKey||e.metaKey||e.altKey)return;\
var a=document.activeElement,t=a&&a.tagName;\
if(t==='INPUT'&&a.type!=='checkbox'||t==='TEXTAREA'||t==='SELECT')return;\
if(e.key==='s'){var w=a&&a.closest&&a.closest('.itemwrap');\
var b=w&&w.querySelector('.scan-switch');if(b){e.preventDefault();b.click()}}\
else if(e.key==='R'){var r=document.querySelector('button[name=op][value=rescan]');if(r){e.preventDefault();r.click()}}\
});\
})();";

#[route(GET "/app.js")]
async fn app_js(cx: &Cx) -> Result<Js<&'static str>> {
    Ok(Js(PAGE_JS))
}

#[route(POST "/api/hello")]
async fn hello(cx: &Cx) -> Result<Json<&'static str>> {
    HELLOS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    Ok(Json("ok"))
}

#[route(POST "/api/bye")]
async fn bye(cx: &Cx) -> Result<Json<&'static str>> {
    let seen = HELLOS.load(std::sync::atomic::Ordering::SeqCst);
    tokio::spawn(async move {
        tokio::time::sleep(GRACE).await;
        if HELLOS.load(std::sync::atomic::Ordering::SeqCst) == seen {
            println!("cleansys-web: page closed, exiting.");
            std::process::exit(0);
        }
    });
    Ok(Json("ok"))
}
