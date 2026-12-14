<p align="center">
  <img src="assets/icons/cleansys-256.png" width="128" alt="CleanSys icon">
</p>

# CleanSys - Modern System Cleaner (Linux, macOS, Windows)

[![Crates.io](https://img.shields.io/crates/v/cleansys)](https://crates.io/crates/cleansys)
[![Documentation](https://docs.rs/cleansys/badge.svg)](https://docs.rs/cleansys)
[![TUI Downloads](https://img.shields.io/crates/d/cleansys?label=TUI%20downloads)](https://crates.io/crates/cleansys)
[![GUI Downloads](https://img.shields.io/crates/d/cleansys-gui?label=GUI%20downloads)](https://crates.io/crates/cleansys-gui)
[![Web Downloads](https://img.shields.io/crates/d/cleansys-web?label=Web%20downloads)](https://crates.io/crates/cleansys-web)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](LICENSE)
[![CI](https://github.com/sorinirimies/cleansys/actions/workflows/ci.yml/badge.svg)](https://github.com/sorinirimies/cleansys/actions/workflows/ci.yml)
[![Audit](https://github.com/sorinirimies/cleansys/actions/workflows/security.yml/badge.svg)](https://github.com/sorinirimies/cleansys/actions/workflows/security.yml)
[![Fuzz](https://github.com/sorinirimies/cleansys/actions/workflows/fuzz.yml/badge.svg)](https://github.com/sorinirimies/cleansys/actions/workflows/fuzz.yml)

**CleanSys** finds and removes what quietly eats your disk — browser and app caches, package-manager and
build-tool caches, `target/` and `node_modules/` folders in old projects, AI/LLM model caches, logs and crash dumps —
from a **terminal UI**, a **desktop GUI**, a **local web UI** or the **command line**. It shows how much each cleaner
can free *before* you delete anything, never touches system folders, and can run **on a schedule**.

<p align="center">
  <img src="demo/previews/tui-overview.gif" alt="CleanSys terminal UI: live sizes, recommended preset, preview and search" width="900">
</p>

<p align="center">
  <a href="#-install"><b>Install</b></a> ·
  <a href="#-quick-start"><b>Quick start</b></a> ·
  <a href="#-highlights"><b>Highlights</b></a> ·
  <a href="#️-safety"><b>Safety</b></a> ·
  <a href="#-documentation"><b>Docs</b></a> ·
  <a href="https://github.com/sorinirimies/cleansys/releases/latest"><b>Downloads</b></a>
</p>

## 📦 Install

| Where | Command |
|---|---|
| macOS (Homebrew) | `brew tap sorinirimies/tap`, then `brew install --cask sorinirimies/tap/cleansys` (the app) and `brew install --formula sorinirimies/tap/cleansys sorinirimies/tap/cleansys-web` (terminal + web) |
| Linux (Homebrew) | the same, without the cask |
| Windows (winget) | `winget install SorinIrimies.CleanSys` |
| Windows (Scoop) | `scoop bucket add sorinirimies https://github.com/sorinirimies/scoop-bucket`, then `scoop install sorinirimies/cleansys` |
| Debian 12+, Ubuntu 22.04+, Pop!_OS, Mint (apt) | add the repository once ([below](#apt-repository)); updates then come with the system |
| Fedora, openSUSE | the `.rpm` from the [Releases page](https://github.com/sorinirimies/cleansys/releases/latest) |
| Arch, EndeavourOS, Manjaro | `yay -S cleansys` after adding the repository once ([below](#arch-linux)) |
| Linux (Snap) | `sudo snap install cleansys --classic` (terminal UI + CLI), `cleansys-web --classic` (web UI) |
| Linux (Flatpak) | `flatpak install flathub io.github.sorinirimies.CleanSys` (the desktop app) |
| Nix | `nix run github:sorinirimies/cleansys` (also `#cleansys-gui`, `#cleansys-web`) |
| Any Linux | the AppImage or `.tar.gz` from the Releases page |
| Windows, macOS | the installer / DMG from the Releases page |
| Anywhere with Rust | `cargo install cleansys` (terminal UI + CLI), `cleansys-gui`, `cleansys-web` (Rust 1.98+) |

Every package manager installs the same three programs: **`cleansys`** (terminal UI and CLI),
**`cleansys-gui`** (desktop app) and **`cleansys-web`** (local web UI). Channels go live as each store
account is set up ([`packaging/STORES.md`](packaging/STORES.md)); crates.io and the Releases page always work.

<a id="apt-repository"></a>
**apt repository** (amd64 and arm64, signed):

```sh
sudo install -d -m 0755 /etc/apt/keyrings
curl -fsSL https://sorinirimies.github.io/cleansys/cleansys.gpg | sudo tee /etc/apt/keyrings/cleansys.gpg > /dev/null
curl -fsSL https://sorinirimies.github.io/cleansys/cleansys.sources | sudo tee /etc/apt/sources.list.d/cleansys.sources > /dev/null
sudo apt update
sudo apt install cleansys cleansys-gui cleansys-web
```

**From source:** `git clone https://github.com/sorinirimies/cleansys && cd cleansys && cargo build --workspace --release`.

**Notes.** The macOS app is not notarized: if macOS refuses to open it, run
`xattr -dr com.apple.quarantine /Applications/CleanSys.app`. The Flatpak is limited to your home
folder, so the *System · root* cleaners need a native package.

**Why `--classic` for the snaps.** A normal (strict) snap runs in a sandbox that hides the hidden
folders in your home (`~/.cache`, `~/.cargo`, `~/.npm`, the Trash) and `/var` and `/tmp` from the
app — exactly what CleanSys cleans, so a sandboxed CleanSys would find nothing. *Classic* runs it
like any other installed program, without that sandbox, and Snap asks you to type `--classic` to
confirm you are fine with that. CleanSys still never deletes anything without showing it first.
If you prefer no flag, the apt repository above gives the same app on Ubuntu.
Release files, per app: `.deb` / `.rpm` (amd64, arm64), AppImage, `.tar.gz` (+ `.sha256`), one universal DMG, a Windows setup `.exe` and per-app `.zip`.

### Arch Linux
<a id="arch-linux"></a>

Works on Arch, EndeavourOS, Manjaro and CachyOS (x86_64). Prebuilt packages come from the
[arch-repo](https://github.com/sorinirimies/arch-repo) pacman repository, which repacks each
release, so `yay`, `paru` and `pacman` find CleanSys by name and updates come with
`yay -Syu`. The package installs `cleansys`, `cleansys-gui` and `cleansys-web`, the desktop entries and the icons.

**1. Add the repository, once** (safe to run again). bash, zsh or any POSIX `sh`:

```sh
U=https://github.com/sorinirimies/arch-repo/releases/download/x86_64
grep -q '^\[sorinirimies\]' /etc/pacman.conf || printf '\n[sorinirimies]\nSigLevel = Optional TrustAll\nServer = %s\n' "$U" | sudo tee -a /etc/pacman.conf >/dev/null
```

Nushell:

```nu
let url = "https://github.com/sorinirimies/arch-repo/releases/download/x86_64"
if not (open --raw /etc/pacman.conf | str contains "[sorinirimies]") {
    $"\n[sorinirimies]\nSigLevel = Optional TrustAll\nServer = ($url)\n" | ^sudo tee -a /etc/pacman.conf | ignore
}
```

**2. Install:**

```sh
sudo pacman -Syu cleansys      # or: yay -S cleansys
```

**Check it:** `pacman -Si cleansys` shows `Repository : sorinirimies`.

**Troubleshooting**

| You see | Fix |
|---|---|
| `target not found: cleansys` | Run `sudo pacman -Sy` (or `yay -Syu`) first; check `pacman-conf --repo=sorinirimies Server` prints the URL on one line. |
| `failed retrieving file … .sig` / `404` | The `SigLevel` line is missing or split over two lines. Open `/etc/pacman.conf` and make the block exactly three lines (`[sorinirimies]`, `SigLevel = Optional TrustAll`, `Server = …`). |
| `unknown trust` / `invalid or corrupted package` | The repo is not signed yet; keep `SigLevel = Optional TrustAll` until the signed setup is announced in the arch-repo README. |
| `error: unable to lock database` | Another pacman or yay is running; wait for it, or remove `/var/lib/pacman/db.lck` if none is. |

**Remove:** `sudo pacman -Rns cleansys`; to drop the repository too, delete the `[sorinirimies]` block from `/etc/pacman.conf`.

The repository is unsigned for now, so the packages are only protected by HTTPS from GitHub.
Prefer to build it yourself? Use `cargo install` or build from source.

## 🚀 Quick start

```bash
cleansys                 # interactive TUI — press r, then Enter
cleansys-gui             # desktop GUI
cleansys-web             # web UI on http://127.0.0.1:3000 (opens your browser)
cleansys auto            # no UI: scan the recommended set, show it, ask once, clean
cleansys auto -n         # …only report (dry run)
sudo cleansys            # also unlock the system (root) cleaners
```

<table>
<tr>
<td width="50%"><b>Web UI on a phone-sized window</b> — same app, narrow layout<br><img src="demo/previews/web-responsive.gif" alt="Web UI, responsive"></td>
<td width="50%"><b>Desktop GUI</b> — sidebar, sizes, risk badges<br><img src="demo/previews/gui-wide.png" alt="GUI"></td>
</tr>
<tr>
<td><b>Web UI</b> — the same app in a browser tab, no JavaScript bundle<br><img src="demo/previews/web-wide.png" alt="Web UI"></td>
<td><b>Command line</b> — <code>auto</code>, <code>scan --json</code>, schedule<br><img src="demo/previews/cli.gif" alt="CLI"></td>
</tr>
<tr>
<td><b>Clean for real</b> — confirm, live progress, summary<br><img src="demo/previews/tui-clean.gif" alt="TUI clean run"></td>
<td><b>Pick exact paths</b> — every path with its size<br><img src="demo/previews/tui-details.png" alt="TUI details"></td>
</tr>
<tr>
<td><b>User land vs root</b> — a password only when a root cleaner runs<br><img src="demo/previews/tui-system-root.gif" alt="TUI root cleaners"></td>
<td><b>Automatic cleaning</b> — every few minutes, hourly, daily, weekly or monthly<br><img src="demo/previews/tui-schedule.gif" alt="TUI schedule"></td>
</tr>
</table>

Every screenshot runs on a synthetic home folder ([`demo/fixture.nu`](demo/fixture.nu)) — nothing real is shown or deleted. More: [docs/USAGE.md](docs/USAGE.md#more-screenshots).

## ✨ Highlights

- **See before you delete** — every cleaner is measured in the background, biggest first; preview (`d` / 🔍) lists exact paths, and you can untick single paths.
- **~370 cleaners** — browsers, apps, IDEs, Gradle/Cargo/npm, Docker, AI/LLM caches, OS logs and more ([list](docs/CLEANERS.md)); your own are plain TOML.
- **Project build output** — `target/`, `node_modules/`, `.venv/`… next to a marker file, by default only in projects idle for 14 days.
- **Recommended preset** — `r` / ✨ ticks only safe, user-land cleaners with something to free. Risk levels: `safe`, `moderate` (`~`), `caution` (`!`, never in bulk or unattended runs).
- **Scan what you want** — slow categories start unscanned; switch any category or cleaner on or off ([how](docs/USAGE.md#choosing-what-is-scanned)). A clean stops a running scan; a new one starts when it ends.
- **Automatic cleaning** — as many schedules as you like (every few minutes, hourly, daily, weekly or monthly), each pausable, via systemd/cron, launchd or Task Scheduler ([how](docs/USAGE.md#automatic-cleaning)).
- **Disk usage and deep clean** — a disk usage browser in every front-end (TUI `U`, GUI *💽 Disk usage*, web `/usage`, `cleansys usage`) shows where the space went and deletes after asking; a dashboard sums up the scan; Large & Old Files and duplicates are opt-in.
- **All your machines** — `cleansys-fleet`: an agent on every machine, scan and clean them all from one place over MQTT; an identity per machine with post-quantum sealed frames, cleaning off unless a machine names the controller (CLI `cleansys-fleet`, and a live *Machines* screen in the TUI, GUI and web UI; [how](docs/USAGE.md#all-your-machines-cleansys-fleet)).
- **Four front-ends, one engine** — TUI, GUI, web UI and CLI share cleaners, scanner, scheduler, settings, safety rules and 104 themes.
- **Scriptable** — `--json`, stable cleaner ids, exit codes.

## 🛡️ Safety

- Nothing is deleted without a **confirmation** (TUI/GUI/CLI) except in explicit `--yes` / scheduled runs; every action has a **dry-run** (`-n`, `d`, 🔍 Preview).
- **Protected paths** can never be removed: filesystem roots, system directories, `$HOME` and its ancestors, `Documents`, `Desktop`, `.ssh`, `.gnupg`, `.config`… Paths are absolute, `..` is rejected, **symlinks are never followed**.
- Your **exclusion globs** (`cleansys config exclude '<glob>'`) always win.
- **Running apps** (browsers, Slack, …) make a cleaner refuse instead of corrupting a live profile.
- Project build output needs a **marker file** next to it and (by default) **14 days of inactivity**.
- Every byte reported is **measured**, not estimated; failures surface as real errors, not silent zeros.


## 🖥️ Platform Support

Cleaners are platform-native: each resolves OS-appropriate locations
([`cleansys-core::cleaners::platform`](crates/cleansys-core/src/cleaners/platform.rs)) and measures real freed bytes.

| Platform | TUI / CLI | GUI | Web | Typical cleaners (user · system/root) |
|----------|:---:|:---:|:---:|-------|
| Linux (x86_64, aarch64) | ✅ | ✅ | ✅ | `~/.cache`, browser caches, thumbnails, `/tmp`, Trash · apt/pacman/dnf caches, journald vacuum, old kernels, crash reports |
| macOS (Intel + Apple Silicon) | ✅ | ✅ | ✅ | `~/Library/Caches`, browser caches, QuickLook, `$TMPDIR`, `~/.Trash` · Xcode DerivedData, Simulator caches, system logs, crash reports; Homebrew cache runs **without** root |
| Windows (x86_64) | ✅ | ✅ | ✅ | Browser caches, INetCache, CrashDumps, `%TEMP%`, Recycle Bin · Windows Update cache, `C:\Windows\Temp` (Administrator) |

pip/npm/cargo caches are cleaned on all three. The GUI uses [Iced](https://iced.rs) (X11 + Wayland, Cocoa, Win32), the TUI works in any
terminal ([Ratatui](https://github.com/ratatui-org/ratatui)), and the web UI only needs a browser. Pre-built binaries: see [Releases](https://github.com/sorinirimies/cleansys/releases).


## 📚 Documentation

| | |
|---|---|
| [Using CleanSys](docs/USAGE.md) | TUI keys, desktop GUI, web UI, settings, scan opt-in/out, details view, full command line, scheduling |
| [Cleaners](docs/CLEANERS.md) | what is cleaned, deep clean, writing your own cleaners in TOML |
| [Developing](docs/DEVELOPMENT.md) | workspace layout, architecture, tests, demos, releases · [testing](docs/TESTING.md) |
| [Packaging](packaging/STORES.md) | where CleanSys is published and the one-time store setup |

## 🤝 Contributing

Pull requests are welcome; a new cleaner is usually just a TOML entry ([how](docs/CLEANERS.md#configuration--custom-cleaners)). `just check-all` is the gate.

## 📄 License

MIT — see [LICENSE](LICENSE). Links: [repository](https://github.com/sorinirimies/cleansys) · [downloads](https://github.com/sorinirimies/cleansys/releases/latest) · [crates.io](https://crates.io/crates/cleansys) · [docs.rs](https://docs.rs/cleansys)
