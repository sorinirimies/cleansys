//! Keyboard shortcuts of the web UI, mirroring the TUI's keys.
//!
//! One table drives both the script that handles the keys (in `/app.js`) and the
//! `?` help dialog on every page, so they can't disagree. A shortcut presses the
//! first *target* found on the page, so every key does the right thing on each page
//! (`d` previews on the cleaner list and deletes the highlighted row on `/usage`).
//! Keys never fire while typing in a field, nor with Ctrl / ⌘ / Alt held.
//!
//! Target kinds: a CSS selector (clicked), `focus:SEL` (focused), `row:SEL` (`SEL`
//! inside the table row that has the focus, clicked), `rows:+1` / `rows:-1` (focus the
//! next / previous row of a `.usage-table` that has buttons).

/// One shortcut.
#[derive(Debug, Clone, Copy)]
pub struct Shortcut {
    /// `KeyboardEvent.key` values that trigger it.
    pub keys: &'static [&'static str],
    /// How the key is shown in the help.
    pub label: &'static str,
    /// What it does.
    pub what: &'static str,
    /// What it presses, first match wins (see the module docs).
    pub targets: &'static [&'static str],
}

/// Every shortcut, in the order the help lists them.
pub const SHORTCUTS: &[Shortcut] = &[
    Shortcut {
        keys: &["/"],
        label: "/",
        what: "Search cleaners",
        targets: &["focus:input[name=q]"],
    },
    Shortcut {
        keys: &["S", "R"],
        label: "S",
        what: "Scan (measure every cleaner again)",
        targets: &["button[name=op][value=rescan]"],
    },
    Shortcut {
        keys: &["Escape"],
        label: "Esc",
        what: "Stop the scan · cancel · back",
        targets: &[
            "button[name=op][value=stop]",
            "form[action='/usage/cancel'] button",
            "a.btn[href='/']",
        ],
    },
    Shortcut {
        keys: &["r"],
        label: "r",
        what: "Tick the recommended cleaners",
        targets: &["button[name=op][value=recommended]"],
    },
    Shortcut {
        keys: &["N"],
        label: "N",
        what: "Untick everything",
        targets: &["button[name=op][value=none]"],
    },
    Shortcut {
        keys: &["d"],
        label: "d",
        what: "Preview (deletes nothing) · on Disk usage: delete the row (asks)",
        targets: &[
            "row:form[action='/usage/delete'] button",
            "a[href='/preview']",
        ],
    },
    Shortcut {
        keys: &["Enter"],
        label: "↩",
        what: "Clean the ticked cleaners (asks first)",
        targets: &["a.btn.primary[href='/confirm']"],
    },
    Shortcut {
        keys: &["y"],
        label: "y",
        what: "Yes — on a confirmation",
        targets: &[
            "form[action='/usage/confirm'] button",
            "form[action='/run'] button.danger",
        ],
    },
    Shortcut {
        keys: &["n"],
        label: "n",
        what: "No — on a confirmation",
        targets: &[
            "form[action='/usage/cancel'] button",
            "form[action='/run'] a.btn[href='/']",
        ],
    },
    Shortcut {
        keys: &["p"],
        label: "p",
        what: "Disk usage: trash ↔ delete permanently",
        targets: &["form[action='/usage/mode'] button"],
    },
    Shortcut {
        keys: &["ArrowDown", "j"],
        label: "↓ / j",
        what: "Disk usage: next row",
        targets: &["rows:+1"],
    },
    Shortcut {
        keys: &["ArrowUp", "k"],
        label: "↑ / k",
        what: "Disk usage: previous row",
        targets: &["rows:-1"],
    },
    Shortcut {
        keys: &["ArrowRight"],
        label: "→",
        what: "Disk usage: open the folder",
        targets: &["row:form[action='/usage/open'] button"],
    },
    Shortcut {
        keys: &["ArrowLeft", "Backspace"],
        label: "← / ⌫",
        what: "Disk usage: up one folder",
        targets: &["form[action='/usage/up'] button"],
    },
    Shortcut {
        keys: &["D"],
        label: "D",
        what: "Dashboard",
        targets: &["a[href='/dashboard']"],
    },
    Shortcut {
        keys: &["U"],
        label: "U",
        what: "Disk usage",
        targets: &["a[href='/usage']"],
    },
    Shortcut {
        keys: &["M"],
        label: "M",
        what: "Machines (your other computers)",
        targets: &["a[href='/machines']"],
    },
    Shortcut {
        keys: &["C"],
        label: "C",
        what: "Schedules (automatic cleaning)",
        targets: &["a[href='/schedule']"],
    },
    Shortcut {
        keys: &["o"],
        label: "o",
        what: "Settings",
        targets: &["a[href='/settings']"],
    },
    Shortcut {
        keys: &["i"],
        label: "i",
        what: "About",
        targets: &["a[href='/about']"],
    },
];

/// The page script: page-lifetime beacons, the `s` scan switch on a focused cleaner,
/// `?` help and [`SHORTCUTS`].
pub fn page_js() -> &'static str {
    static JS: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        let map: serde_json::Map<String, serde_json::Value> = SHORTCUTS
            .iter()
            .flat_map(|s| {
                s.keys
                    .iter()
                    .map(move |k| ((*k).to_string(), serde_json::json!(s.targets)))
            })
            .collect();
        let map = serde_json::Value::Object(map);
        format!(
            "(function(){{\
var p=function(u){{try{{navigator.sendBeacon(u)}}catch(e){{fetch(u,{{method:'POST',keepalive:true}})}}}};\
p('/api/hello');\
addEventListener('pageshow',function(e){{if(e.persisted)p('/api/hello')}});\
addEventListener('pagehide',function(){{p('/api/bye')}});\
var K={map};\
var ok=function(el){{return el&&el.getAttribute('aria-disabled')!=='true'&&el.getAttribute('href')!=='#'&&!el.disabled}};\
var rows=function(){{return Array.prototype.filter.call(document.querySelectorAll('.usage-table tr'),function(r){{return r.querySelector('button')}})}};\
var act=function(t){{var a=document.activeElement;\
if(t.indexOf('rows:')===0){{var rs=rows();if(!rs.length)return false;var i=rs.indexOf(a&&a.closest?a.closest('tr'):null);\
i=Math.max(0,Math.min(rs.length-1,i<0?0:i+parseInt(t.slice(5),10)));rs[i].querySelector('button').focus();return true}}\
if(t.indexOf('row:')===0){{var r=a&&a.closest&&a.closest('tr');var b=r&&r.querySelector(t.slice(4));if(ok(b)){{b.click();return true}}return false}}\
if(t.indexOf('focus:')===0){{var f=document.querySelector(t.slice(6));if(f){{f.focus();if(f.select)f.select();return true}}return false}}\
var el=document.querySelector(t);if(ok(el)){{el.click();return true}}return false}};\
addEventListener('keydown',function(e){{\
if(e.ctrlKey||e.metaKey||e.altKey)return;\
var h=document.getElementById('keys');\
if(h&&h.open){{if(e.key==='Escape'||e.key==='?'){{e.preventDefault();h.close()}}return}}\
var a=document.activeElement,t=a&&a.tagName;\
if(t==='INPUT'&&a.type!=='checkbox'||t==='TEXTAREA'||t==='SELECT'){{if(e.key==='Escape')a.blur();return}}\
if(e.key==='Enter'&&a&&a!==document.body)return;\
if(e.key==='?'){{if(h){{e.preventDefault();h.showModal()}}return}}\
if(e.key==='s'){{var w=a&&a.closest&&a.closest('.itemwrap');\
var b=w&&w.querySelector('.scan-switch');if(b){{e.preventDefault();b.click()}}return}}\
var ts=K[e.key];if(!ts)return;\
for(var i=0;i<ts.length;i++){{if(act(ts[i])){{e.preventDefault();return}}}}\
}});\
}})();"
        )
    });
    JS.as_str()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_key_is_bound_twice() {
        let mut seen = std::collections::HashSet::new();
        for s in SHORTCUTS {
            for k in s.keys {
                assert!(seen.insert(*k), "{k} is bound twice");
            }
        }
        for special in ["?", "s"] {
            assert!(
                !seen.contains(special),
                "{special} is handled by the script itself"
            );
        }
    }

    #[test]
    fn the_script_carries_every_key_and_target() {
        let js = page_js();
        for s in SHORTCUTS {
            assert!(!s.targets.is_empty() && !s.what.is_empty());
            for k in s.keys {
                assert!(js.contains(&format!("\"{k}\":")), "{k} missing");
            }
        }
        assert!(js.contains("/api/hello") && js.contains("scan-switch"));
        // Typing in a field never triggers a shortcut, modifiers neither.
        assert!(js.contains("t==='INPUT'") && js.contains("e.ctrlKey||e.metaKey||e.altKey"));
    }

    #[test]
    fn mirrors_the_tui_keys() {
        let label = |k: &str| {
            SHORTCUTS
                .iter()
                .find(|s| s.keys.contains(&k))
                .map_or("", |s| s.what)
        };
        assert!(label("D").contains("Dashboard"));
        assert!(label("U").contains("Disk usage"));
        assert!(label("C").contains("Schedule"));
        assert!(label("S").contains("Scan"));
        assert!(label("r").contains("recommended"));
        assert!(label("d").contains("Preview"));
        assert!(label("Escape").contains("Stop the scan"));
        assert!(label("o") == "Settings" && label("i") == "About");
    }
}
