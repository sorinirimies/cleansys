# Using CleanSys

The interfaces, settings, scanning, the command line and scheduling. Back to the [README](../README.md).

## The interfaces

### Terminal UI

A sidebar of categories (with sizes and tick counts) next to the cleaner list, a details box for the highlighted
cleaner, and a footer with what's selected and how much it would free. On terminals narrower than 90 columns the
sidebar collapses into a one-line category bar (Tab / Shift+Tab).

| Key | Action |
|-----|--------|
| `↑/↓`, `Tab` / `Shift+Tab` | Move through cleaners / categories (empty categories are skipped) |
| `Space` | Tick / untick |
| `→` | **Expand** a cleaner to see every path it would remove; `↑/↓` move, `Space` ticks one path, `a` / `n` all / none, `←` / `Esc` back |
| `[` / `]` | **Idle days** for project build output (`target/`, `node_modules`, …) — fewer / more; saved, then re-scans |
| `r` | **Recommended** — tick the safe, user-land cleaners that have something to free |
| `a` / `n`, `A` / `N` | Tick / untick everything listed, in this category / everywhere |
| `/` | **Filter** across all categories (Enter keeps it, Esc clears) |
| `e` | Hide / show cleaners with nothing to clean |
| `d` | Preview — exact paths and sizes, deletes nothing (measured in the background, all ticked cleaners side by side; the overlay opens when it is done) |
| `Enter` | Run (asks for confirmation; `y` toggles the prompt). Progress, the outcome and the log appear **under the list** — the view never changes; `q` / `Esc` cancels, `Esc` dismisses the summary |
| `S` | **Scan** — measure every cleaner (`R` still works as an alias). `Esc` stops a running scan; the sizes found so far stay |
| `x` | Opt the highlighted cleaner in / out of scanning (saved as `disabled_cleaners` in `settings.json`); a switched-off row says *scan off · x to enable* |
| `X` | Opt the whole category of the highlighted cleaner in / out of scanning (saved as `enabled_categories` / `disabled_categories`). Slow categories (project build folders, large and old files, app caches, games, …) start **off**; the list is `../crates/cleansys-core/src/scan_defaults.toml`. Precedence: cleaner, then category, then default. The GUI and web UI have a *Scan* switch per category and per cleaner |
| `C` | **Schedules** — list, add, edit, pause, delete automatic cleaning |
| `D` | **Dashboard** — disk use, reclaimable space per category and risk, the biggest cleaners (the GUI's *📊 Overview*, the web's `/dashboard`) |
| `U` | **Disk usage** — where did my disk go? `↑/↓` move, `Enter`/`→` open a folder (shown at once, refined in the background), `←` up, `d` delete (asks; trash by default, `p` permanent). The GUI's *💽 Disk usage*, the web's `/usage` |
| `L` | Show / hide the **activity log** under the list |
| `o` / `i` | **Settings** / **About** overlay (`Tab` switches; see [Settings & About](#settings--about)) |
| `?`, `Esc`, `q` | Help · back/cancel · quit |

Marks next to names: `~` moderate, `!` caution, `(root)` needs your password.

### Desktop GUI

- **Sidebar** (wide) / drop-down (narrow) of categories with live sizes; **USER LAND** above **SYSTEM · ROOT**.
- **Search box** filters every cleaner; **Hide empty cleaners** keeps the list short once the scan is done.
- **Action bar** is always visible: selection summary + progress, *Recommended*, *Preview*, *Scan*, *Activity* log, and the big **Clean N · X GB** button.
- **Details**: each cleaner has a *▸ Details* button listing every path with a checkbox — untick the projects you want to keep. The **Idle ≥** drop-down in the action bar sets how long a project must be untouched before its build output is offered.
- **Activity panel** — fills the full width, its height is set by dragging the grip along its top edge (remembered across launches), and **Clear** lights up only when there is something to clear.
- **Window resizer** — on macOS the GUI installs the standard **Window** menu (Zoom, *Move & Resize*, Fill, Center, Full Screen Tile), which winit's default menu bar lacks and which the system's tiling shortcuts (e.g. ⌃⌘←) need — see [`macos.rs`](../crates/cleansys-gui/src/macos.rs). It also has its own shortcuts: `⌘1`–`⌘4` Compact / Medium / Wide / Large (one per responsive layout), `⌘0` reset, `⌘+` / `⌘−` larger / smaller, `⌘⇧M` maximise, `⌃⌘F` or `F11` full screen (`Ctrl` instead of `⌘` on Windows/Linux). The same controls are in **⚙ Settings → Window**, and the size is remembered for the next launch.
- **Keyboard** (`⌘` on macOS, `Ctrl` elsewhere — plain letters stay free for typing): `⌘F` search · `⌘R` scan · `⌘.` stop · `⌘⇧R` recommended · `⌘P` preview · `⌘↩` clean (asks) · `⌘D` Overview · `⌘U` Disk usage · `⌘K` Schedule · `⌘L` log · `⌘,` Settings · `⌘I` About. `Esc` closes the dialog on top, else stops the scan, else clears the search. In Disk usage: `↑/↓` move, `↩`/`→` open, `←`/`⌫` up, `⌦` delete, then `↩`/`y` confirm, `p` trash ↔ permanent, `n`/`Esc` cancel. The list is in **⚙ Settings**.
- 📊 **Overview** sums up the last scan (disk use, per category, per risk, biggest cleaners); 💽 **Disk usage** browses folders biggest first and deletes after a confirmation (trash by default, on a worker thread).
- ⏰ **Schedule** opens the automatic-cleaning dialog. 43 themes (Catppuccin, Dracula, Nord, Tokyo Night…), remembered across restarts.
- Scans and runs happen on background threads — the window never freezes.
- **Details & day selector** — see [below](#details--fine-grained-selection).

### Settings & About

Every front-end has the same two screens, so you never have to edit `engine.json` by hand:

| | Settings | About |
|---|---|---|
| **TUI** | `o` — `↑/↓` move, `←/→` change a value, `Space` flip a switch / add an entry, `d` remove | `i` — `Enter` opens the highlighted link in your browser; `Tab` switches tabs, `Esc` closes |
| **GUI** | **⚙ Settings** in the header | **ℹ About** in the header (links are buttons) |
| **Web** | **⚙ Settings** → `/settings` | **ℹ About** → `/about` |

**Settings**

| Setting | What it does | Stored in |
|---|---|---|
| Project idle for at least | how long a project must be untouched before its build output is offered | `engine.json` (`min_age_days`) |
| Scan depth | how many folders below each root are searched for projects | `engine.json` (`max_depth`) |
| Project folders | the roots scanned for build output (add / remove; `~` and `$VAR` work) | `engine.json` (`scan_roots`) |
| Never delete | glob patterns that are never touched | `engine.json` (`exclude`) |
| Window (GUI) | size preset / larger / smaller / maximise / full screen / reset — the last size is restored on launch | `settings.json` (`window_size`) |
| Scan threads | worker threads for scans; lower on spinning disks / network mounts (default 2× cores) | `settings.json` (`scan_threads`), `CLEANSYS_SCAN_THREADS` |
| Hide cleaners with nothing to clean | tidy list after a scan | `settings.json` |
| Ask before cleaning | the confirmation step (the web UI then posts straight to *Run*) | `settings.json` |

Changing a scan setting saves it and re-measures. Invalid input (a folder that doesn't exist, a bad glob) is refused with a message.

**About** shows the version, developer ([Sorin Albu-Irimies](https://github.com/sorinirimies)), GitHub profile, repository, bug tracker, downloads, license, platform and the paths of the two config files. The version (`vX.Y.Z`) is also shown in the TUI title bar, the GUI header and on every web page.

### Choosing what is scanned

On a big disk a full scan takes a while, so the interactive UIs only measure the important categories at first and you opt in to the rest. Scanning only measures; it never deletes, and ticking or cleaning a cleaner works the same whether it was scanned or not.

| Front-end | Per cleaner | Per category |
|---|---|---|
| **TUI** | `x` | `X` |
| **GUI** | *Scan* switch on the row | *Scan* switch in the category header |
| **Web** | *Scan* switch on the row | *Scan category* switch in the header |
| **CLI** | `cleansys scanning on\|off <id>` | `cleansys scanning on\|off "<category>"` (`cleansys scanning` lists) |

- Precedence: the cleaner's own choice, then its category's, then the built-in default. Switching a whole category drops the per-cleaner choices inside it.
- Off by default: Project Build Artifacts, Large & Old Files, Applications, Games, Maintenance & Tuning, Privacy Traces, Installers & Backups (the list is [`scan_defaults.toml`](../crates/cleansys-core/src/scan_defaults.toml)). Everything else, including your own categories, is on.
- Stored in `settings.json` as `disabled_cleaners`, `enabled_cleaners`, `disabled_categories`, `enabled_categories`; all three front-ends and the CLI share them.
- A cleaner (or category) switched off looks switched off in every front-end: name dimmed, plus struck through in the TUI and web, with a *scan off* badge.
- Explicit commands (`cleansys scan`, `clean`, `auto`, schedules) do exactly what you select and ignore these switches.

### Details & fine-grained selection

Every front-end can open a cleaner to show **each path it would remove, with its size**, and lets you
untick individual paths. The classic case is *Rust target/ Directories*: expand it, see
`stem-mqtt 44 GB · synthazia 40 GB · …`, and keep the project you're still building.

| | Expand | Pick paths |
|---|---|---|
| **TUI** | `→` on a cleaner | `↑/↓` move · `Space` tick one · `a` / `n` all / none · `←` / `Esc` back |
| **GUI** | **▸ Details** on the row | checkbox per path · *Select all* / *Select none* |
| **Web** | **▸ Details** under the row | checkbox per path · *Select all* / *Select none* |

- The *"X selected"* size and the **Clean N · X GB** button count only the ticked paths; **Preview** and **Run** both leave unticked paths alone.
- Each cleaner lists its 300 biggest paths (the rest are noted as *"… and N smaller not listed"*).
- Cleaners that run a command (e.g. `docker prune`) show their paths for information but are removed as a whole — the list says so.
- Selections are for the current scan; a re-scan resets them. A new scan also clears the previous clean's result ("Freed X", summary); the automatic re-scan right after a clean keeps it.
- A cleaner's checkbox and its paths stay in sync: opening an **unticked** cleaner shows all its paths unticked; ticking any one path ticks the cleaner, and unticking the last one unticks it.

**Idle-days selector.** Project build output (`target/`, `node_modules`, …) is only offered once its
project has been untouched for *N* days (default 14) — so a category can look empty while you're actively
working. Change it right in the app, no config file needed: **TUI** `[` / `]`, **GUI** and **web** the
*Idle ≥* drop-down in the action bar (any age, 1, 3, 7, 14, 30, 60, 90 days). It's saved to `engine.json`
(`min_age_days`) and triggers a re-scan.

### Command line

```bash
cleansys auto [-n] [-y] [--json]        # recommended set: scan → show → confirm once → clean
cleansys list                           # all cleaners, grouped like the UIs, with ids
cleansys scan   [selection] [--json]    # preview only (alias: `rescan` — run it any time, results are never cached)
cleansys clean  [selection] [-n] [-y] [--rescan]   # run (prompts per item unless -y); --rescan shows what's left
cleansys auto   [-y] [--rescan]         # same --rescan after the auto clean
cleansys scan|clean|auto -x <path>      # never touch a path (details-view "untick", repeatable)
cleansys schedule install|show|pause|resume|remove|run-now
cleansys config show|add-root|remove-root|exclude|min-age
cleansys scanning [on|off <category|id>]  # what the TUI/GUI/web scan (see Choosing what is scanned)
cleansys user|system [-y]               # the classic one-shot runners
cleansys menu                           # plain-text menu
```

*Selection* flags: `-i <id>` (repeatable) · `-c <category>` (repeatable; also `user` / `system`) · `-a/--all` ·
`-r/--recommended` · `--moderate` · `--include-caution` · `--saved` (the cleaners last ticked in the TUI/GUI/web).
`caution` cleaners are only included when you name them with `-i` or pass `--include-caution`.

*Exclusion*: `-x/--exclude <path>` (repeatable) keeps a path — and everything under it — out of the preview and the
run, the CLI equivalent of unticking a path in **Details**. Works with `scan`, `clean` and `auto`.

```bash
cleansys scan -c user                                  # all user-land categories
cleansys scan -c "AI & LLM Caches" --include-caution
cleansys clean -i proj-rust -i dev-gradle-caches -n    # dry run
cleansys clean --saved -x ~/code/keep-me/target -y     # last ticked cleaners, minus one project
cleansys scan --all --json | jq '.[] | select(.bytes>1e9) | .name'
```


### Web UI

`cleansys-web` is the same app in a browser tab — **no JavaScript bundle, no Node**: a [Topcoat](https://github.com/tokio-rs/topcoat)
server renders plain HTML, every action is a normal form post, and pages refresh themselves while a scan or a clean is
running.

```bash
cleansys-web                     # http://127.0.0.1:3000, opens your browser
cleansys-web --port 8080 --no-open --theme "Tokyo Night"
sudo cleansys-web                # optional: run as root (no password prompt needed)
```

- **Details**: *▸ Details* under a cleaner lists every path with a checkbox (*Select all* / *Select none*); the **Idle ≥** drop-down in the action bar sets the project idle-days threshold.
- **Settings & About**: `/settings` (idle days, scan depth, folders, exclusions, preferences) and `/about` (version, developer, GitHub); the version is on every page.
- **Pages**: `/` cleaners (sidebar, search, hide-empty, risk badges, sizes; *■ Stop scan* while one runs) · `/preview` dry run · `/confirm` → `/progress` real clean · `/schedule` automatic cleaning · `/dashboard` the scan summed up · `/usage` disk usage browser (rows are addressed by position, never by a path from the browser; deleting is offered on a loopback server only).
- **Keyboard** (as in the TUI; never while typing in a field, never with Ctrl/⌘/Alt): `/` search · `S` scan · `Esc` stop the scan / cancel / back · `r` recommended · `N` untick all · `d` preview · `↩` clean (asks) · `D` dashboard · `U` disk usage · `C` schedules · `o` settings · `i` about · `s` scan switch of the focused cleaner. On `/usage`: `↓/↑` (`j/k`) rows, `→` open, `←`/`⌫` up, `d` delete (asks), `y`/`n` confirm/cancel, `p` trash ↔ permanent. `?` (or *⌨ ? shortcuts* at the bottom of every page) lists them; the list and the script come from one table (`crates/cleansys-web/src/keys.rs`).
- **JSON**: `/api/categories` · `/api/status` · `/api/themes` · `/api/health`.
- **Responsive**: ≥ 980 px sidebar · ≥ 700 px narrower sidebar · below that a category drop-down, icon-only buttons and a full-width *Clean* button.
- **Safe by construction**: binds to `127.0.0.1` (warns loudly otherwise), rejects unknown `Host` headers (DNS-rebinding), uses Topcoat's built-in cross-origin protection for every state-changing route, only redirects to same-site paths, and applies the same protected-path / `caution` / running-app rules as the other front-ends. Root cleaners can be ticked; on a loopback bind, running them asks for your sudo password in the browser (kept in memory only for that clean, then wiped). On a non-loopback bind they stay disabled unless the server itself runs as root.


## Responsive design

All three UIs use the same three tiers:

| Tier | TUI (columns) | GUI / web (px) | Layout |
|------|---------------|----------------|--------|
| **Wide** | ≥ 100 | ≥ 980 | category sidebar (with sizes, tick counts, USER LAND above SYSTEM · ROOT) + list + full action bar |
| **Medium** | 90 – 99 | 700 – 979 | narrower sidebar, compact action bar / footer |
| **Narrow** | < 90 | < 700 | no sidebar: a category drop-down / one-line category bar, compact footer, icon-only buttons with tooltips |

## Automatic cleaning

```bash
cleansys schedule install --every weekly --day sun --at 03:30     # recommended (safe) scope
cleansys schedule install --every daily --at 02:00 --scope extended
cleansys schedule install --every hourly --at 0:15                # every hour at :15
cleansys schedule install --every minutes --interval 10        # every 10 minutes (1-59)
cleansys schedule install --scope selected -i proj-rust -i dev-gradle-caches
```

You can have **several schedules** — say hourly for caches and weekly for a deeper clean. Each one has an id
(`default` for the first, then `2`, `3`, …) and its own OS job:

```bash
cleansys schedule install --new --every hourly --at 0:15   # add another schedule
cleansys schedule install --schedule 2 --every daily --at 04:00   # change schedule 2
cleansys schedule show                # every schedule: when, what, state (active / paused), last run
cleansys schedule pause 2             # keep it, stop it running
cleansys schedule resume 2
cleansys schedule remove 2            # delete it and its OS job
cleansys schedule run-now 2           # run it once, now
```

(`pause`, `resume`, `remove` and `run-now` need no id while there is only one schedule.) In the **TUI** (`C`),
**GUI** and **web UI** (`/schedule`) the same list is shown with Edit, Pause/Resume and Delete per schedule and a
*New schedule* button. Existing single-schedule setups keep working: the old schedule becomes `default`.

| OS | Mechanism |
|----|-----------|
| Linux | systemd **user timer** (preferred) or your **crontab** (managed block, other lines untouched) |
| macOS | launchd agent in `~/Library/LaunchAgents` |
| Windows | Task Scheduler (`schtasks`) |

Each job runs `cleansys auto --scheduled --schedule <id>`, which reads `~/.config/cleansys/schedules.json` — so changing the *scope*
needs no reinstall. Unattended runs **only touch user-land cleaners, skip applications that are running, and never
include `caution` cleaners** unless you explicitly ticked them (scope *selected*). The result ("freed 3.2 GB,
12 cleaners, 1 skipped") is recorded and shown in the TUI/GUI schedule screen; the log is
`~/.config/cleansys/scheduled.log` (`~/Library/Logs/cleansys-scheduled.log` on macOS).


## All your machines (`cleansys-fleet`)

An agent runs on every machine; any machine (or several) asks them all at once. They talk
through an MQTT broker (Mosquitto, EMQX, `stem-mqtt-broker`; `--tls` for port 8883).

```sh
cleansys-fleet identity                               # once per machine: prints a `trust` line and a fingerprint
cleansys-fleet trust desk <public identity>           # on the machines that should hear `desk` (and `desk` trusts them back)
cleansys-fleet agent --broker mqtt.lan                # every machine; scan only
cleansys-fleet agent --broker mqtt.lan --allow-clean --controller desk
cleansys-fleet status --broker mqtt.lan --machines laptop,nas,desk
cleansys-fleet watch  --broker mqtt.lan --machines laptop,nas,desk   # live up/down
cleansys-fleet scan   --broker mqtt.lan --machines laptop,nas --recommended
cleansys-fleet clean  --broker mqtt.lan --machines laptop,nas --recommended --name desk
```

Keep the agent running with a systemd user unit (`~/.config/systemd/user/cleansys-fleet.service`,
then `systemctl --user enable --now cleansys-fleet` and `loginctl enable-linger $USER`):

```ini
[Unit]
Description=CleanSys fleet agent
After=network-online.target

[Service]
ExecStart=%h/.cargo/bin/cleansys-fleet agent --broker mqtt.lan --allow-clean --controller desk
Restart=on-failure

[Install]
WantedBy=default.target
```

- The same fleet is in the apps: TUI `M`, GUI *🖧 Machines* (`⌘M`), web `/machines` (`M`): live up/down, disk, what you may do, *Scan all*, *Clean…* (asks first, names the machines). `cleansys-fleet setup --broker … --machines …` saves the fleet for all of them. The web page offers cleaning only on a loopback server.
- Every machine has its own identity (`~/.config/cleansys/fleet-identity.key`, mode 600) and a list of machines it trusts (`fleet-peers.txt`). Frames are sealed per pair (X25519 + ML-KEM-768): a machine can only speak in its own name, so `--controller desk` means that very desk. Compare fingerprints when you trust a machine (`trust … --fingerprint`); `untrust` + restart the agent revokes it.
- Scanning is a dry run. Cleaning is off unless the machine itself says `--allow-clean --controller <name>`; a refused clean never reaches the engine.
- Never a root cleaner, never above `--max-risk` (`safe`; `moderate` at most; `caution` is never run remotely).
- One question at a time per machine (the agent is an actor), so two controllers never clean one machine at once; a question resent after a lost frame runs once.
- An agent remembers the questions it answered in `~/.config/cleansys/fleet-seen.log`: restarted while a controller still resends a clean, it does not run it twice.
- A switched-off machine is reported as unreachable after `--wait` seconds; the others answer meanwhile. `--json` for scripts.

**Power cuts and schedules.** Adding, changing, pausing or removing a schedule touches the saved list *and* the system's job (systemd, cron, launchd, Task Scheduler). The change is written ahead (`schedule-intent.json`, progress in `schedule-saga.log`) and is all or nothing: if a step fails, the earlier ones are undone; if the machine dies half way, the next start of cleansys finishes the change (or finishes undoing it) and says so. Steps already done are not repeated.

## More screenshots
<summary><b>More screenshots</b> — responsive GUI and web layouts, web flow, settings, narrow terminals</summary>


### Desktop GUI — responsive layouts

| Wide | Medium | Narrow |
|:---:|:---:|:---:|
| <img src="../demo/previews/gui-wide.png" width="520"> | <img src="../demo/previews/gui-medium.png" width="320"> | <img src="../demo/previews/gui-narrow.png" width="190"> |

Sidebar with live sizes · search across every cleaner · risk badges · always-visible action bar ·
the sidebar becomes a drop-down on narrow windows.

<p align="center"><img src="../demo/previews/gui-schedule.png" alt="GUI schedule dialog" width="560"></p>

### Web UI (Topcoat) — `cleansys-web`

| Wide | Medium | Narrow |
|:---:|:---:|:---:|
| <img src="../demo/previews/web-wide.png" width="520"> | <img src="../demo/previews/web-medium.png" width="320"> | <img src="../demo/previews/web-narrow.png" width="190"> |

<table><tr>
<td><b>Tick → confirm → clean → progress</b><br><img src="../demo/previews/web-flow.gif" width="430"></td>
<td><b>Same page, three widths</b><br><img src="../demo/previews/web-responsive.gif" width="430"></td>
</tr><tr>
<td><b>Preview (dry run)</b><br><img src="../demo/previews/web-preview.png" width="430"></td>
<td><b>Schedule</b><br><img src="../demo/previews/web-schedule.png" width="430"></td>
</tr><tr>
<td><b>Details — pick exactly which paths go</b> (and the <i>Idle ≥</i> day selector in the bar)<br><img src="../demo/previews/web-details.png" width="430"></td>
<td><b>Settings</b><br><img src="../demo/previews/web-settings.png" width="430"></td>
</tr><tr>
<td><b>About</b> — version, developer, GitHub<br><img src="../demo/previews/web-about.png" width="430"></td>
<td></td>
</tr></table>

<p align="center"><img src="../demo/previews/web-api.gif" alt="cleansys-web JSON API driven from nushell" width="800"></p>

### Terminal UI

| | |
|---|---|
| **Run it for real** — pick paths (`→`), confirm, live progress and the activity log *under the list*, summary, automatic re-scan<br><img src="../demo/previews/tui-clean.gif" width="440"> | **Schedule it** — `C`<br><img src="../demo/previews/tui-schedule.gif" width="440"> |
| **User land vs root** — root cleaners ask for your password only when run<br><img src="../demo/previews/tui-system-root.gif" width="440"> | **Narrow terminals** — the sidebar collapses to a category bar<br><img src="../demo/previews/tui-narrow.gif" width="440"> |
| **Settings & About** — `o` / `i`<br><img src="../demo/previews/tui-settings.gif" width="440"> | |
| **Details** — `→` opens a cleaner: every path with its size, `Space` unticks one<br><img src="../demo/previews/tui-details.png" width="440"> | **Done** — the outcome, freed space and activity log stay in the main view; `Esc` dismisses<br><img src="../demo/previews/tui-clean-done.png" width="440"> |

### Command line

<p align="center"><img src="../demo/previews/cli.gif" alt="cleansys auto, scan --json and schedule help" width="900"></p>

> Every demo runs against a synthetic home directory ([`demo/fixture.nu`](../demo/fixture.nu)) — no real paths, nothing deleted. See [`demo/previews`](../demo/previews/README.md).

