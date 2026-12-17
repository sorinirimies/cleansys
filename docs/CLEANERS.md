# What CleanSys cleans, and your own cleaners

Back to the [README](../README.md).

## What it cleans

Cleaners are grouped by theme; the UIs list a **User land** section first (everything that needs no password), then a **System · root** section. Each section starts with an **All** entry that lists every cleaner of that side. Homebrew, Xcode and Simulator cleanups live under *Developer Caches*; Browser Caches under *Web Browsers*.

| Category | Examples |
|----------|----------|
| **Everyday Junk** | App/thumbnail caches, temp files, Trash, Quick Look & icon caches, Explorer/WER/Internet caches, desktop-environment caches, user core dumps |
| **Developer Caches** | Gradle (caches, wrapper), Android SDK & Studio, Maven, Cargo git/src, sccache, npm/yarn/pnpm/bun, Go, uv/Poetry, Bazel, Playwright/Cypress, node-gyp/Expo, ESLint/Nx/Turbo, rustup temp + old pinned toolchains, shared `CARGO_TARGET_DIR`, **unused language runtimes** (nvm, fnm, volta, pyenv, uv, rbenv, rvm, sdkman, mise, asdf, ghcup, zvm, … — the selected version always stays), unused conda/virtualenvs, Hex, opam, PlatformIO/Arduino/ESP-IDF/Conan/Emscripten, JetBrains, Android SDK/emulators, Pulumi/Packer/SAM, Scala/Go/Kotlin/Swift tooling, Zed, VS Code/Cursor/Windsurf, Xcode, Ruby, NuGet, ccache… |
| **Project Build Artifacts** | ~55 ecosystems, found next to their marker file and only when idle: Rust `target/`, Gradle/Kotlin Multiplatform/Android, Maven, sbt/Mill/scala-cli, Haskell, Clojure, Elixir/Erlang, OCaml, Gleam, Elm, Crystal, D, `node_modules` + Astro/Nx/Vercel/Next/Nuxt/Vite output, React Native, Python caches/venvs/packaging, Ruby, PHP, Swift/Xcode/Tuist, CocoaPods, .NET, Visual Studio, C/C++ (Meson, clangd), ESP-IDF, PlatformIO, Unreal, Godot, Flutter, Zig, CMake, Terraform/CDK, Jekyll/Hugo/MkDocs/Sphinx, ML experiment output |
| **AI & LLM Caches** | Hugging Face, PyTorch/Keras, Ollama, LM Studio/GPT4All/Jan, Claude Code, Codex/Gemini CLI, agent session histories, code-index caches |
| **Detected App Caches** | Cache folders of apps installed here that have no dedicated cleaner (`~/.cache/*`, `~/Library/Caches/*`, `%LOCALAPPDATA%\*\Cache`): found automatically, one cleaner per app, moderate risk. Turn it off in Settings (next start) or with `CLEANSYS_NO_DISCOVER=1`. |
| **Web Browsers** | Cache, cookies & site data, history, sessions — Chrome, Chromium, Brave, Edge, Vivaldi, Opera, Arc, Firefox, LibreWolf, Zen, Safari, **Ladybird** (cache, history, sessions, crash reports, cookies, site data) · autofill, site preferences and saved passwords (caution, refused while the browser runs) |
| **Applications / Games** | Slack, Discord, Teams, Signal, Spotify, Zoom, Telegram, Office, Adobe, JetBrains logs · Steam shader cache, Epic, Lutris/Heroic, Wine, GPU shader caches |
| **Installers & Backups** | Installer files in `~/Downloads`, old *Install macOS* apps, iOS/iPadOS firmware & device backups, Mail downloads |
| **Large & Old Files** | Files over 500 MB, untouched for a year, old downloads, disk images, archives, dumps, duplicates (nothing ticked by default) |
| **Everyday Junk** *(deep scan)* | `.DS_Store` / `Thumbs.db` / `._*`, Vim swap files, `*~` / `*.bak` / `*.orig` backups |
| **Containers & Virtualization** | Docker/Podman prune, Flatpak unused runtimes, Nix GC, Conda, Kubernetes/Helm caches, Vagrant boxes |
| **Privacy Traces** | Recent-file lists, shell/REPL/editor histories, clipboard |
| **System Logs & Dumps** *(root)* | System logs, journal vacuum, rotated logs, crash reports, core dumps, ASL / setup / event logs, Defender history |
| **Package Managers** *(root)* | APT/DNF/pacman/zypper caches & orphans, old kernels, snap revisions, AppStream, DISM component cleanup |
| **Updates & Snapshots** *(root)* | Downloaded macOS updates, Time Machine local snapshots, Windows Update & Delivery Optimization caches |
| **Maintenance & Tuning** *(root)* | DNS flush, purge memory, font caches, Rosetta cache, periodic scripts, `fstrim`, print spool, hibernation file, Prefetch |

Run `cleansys list` for every cleaner and its id. Cleaners for software you don't have are hidden automatically.
Detected app caches are limited to the 60 most recently modified folders; ties use path order. Discovery
reads each folder's modification time at most once for sorting rather than repeating filesystem metadata lookups.


## Configuration & custom cleaners

**Project scanning** looks in `~/Projects`, `~/dev`, `~/src`, `~/code`, … (auto-detected). Adjust with
`cleansys config` or `~/.config/cleansys/engine.json`:

```json
{ "scan_roots": ["~/work"], "max_depth": 6, "min_age_days": 14, "exclude": ["~/work/keep-me/**"] }
```

`min_age_days` (default **14**): build output is only removed when nothing in the project changed for that
long — set `0` to disable. Change it live from the TUI (`[` / `]`), GUI or web UI (*Idle ≥* selector). `CLEANSYS_SCAN_ROOTS` overrides `scan_roots` (path-list).

### Deep clean (PC-wide, opt-in)

The **Large & Old Files** category finds big or forgotten files: files over 500 MB, large files untouched for a year, old downloads, disk images, archives, leftover installers and dumps. Every cleaner is `caution`/`moderate`, so nothing is ticked by default, never part of `--recommended`, and a scheduled run skips it unless you ask. Each file is listed and can be unticked (`→` / `v`), and `cleansys scan -c "Large & Old Files" --include-caution` previews it.

**Duplicate Files** hashes same-size files (size, then first 64 KiB, then the whole file, then a byte-for-byte check), keeps the oldest copy of each group and lists the rest. Hard links are not duplicates.

**Where did my disk go?** `cleansys usage [PATH] [-d depth] [-n top]` prints a size tree with bars, biggest first (real on-disk size, so sparse files are not overstated; never leaves the drive). In the TUI, `U` opens the same view as a browser: ↑/↓, Enter opens a folder, ← goes up, and `d` deletes the highlighted entry — after a confirmation, to the **trash** by default (`p` switches to permanent). Protected system paths and your "never delete" patterns are refused, Steam and app-data paths get a warning, and a file on another drive than your trash can only be deleted permanently.

It searches only the **deep roots**: your home folder, or `"deep_roots": ["~", "/mnt/data"]` in `engine.json` (`CLEANSYS_DEEP_ROOTS` overrides). A second drive is included only when you list it (settings `o`, or `cleansys config add-deep-root /mnt/data`). Symlinks, hidden folders, build/dependency trees, Wine prefixes, Steam libraries and the Android SDK are skipped, and a drive mounted below a root is never entered. The project scan likewise stays on the drive of its root.

**Your own cleaners** are plain TOML in `~/.config/cleansys/cleaners.d/*.toml` (same `id` overrides a built-in):

```toml
[[cleaner]]
id = "my-app-cache"
name = "My App Cache"
description = "Cache of my app"
category = "My Cleaners"
risk = "safe"                      # safe | moderate | caution
process = ["myapp"]                # refuse to run while this process is open
[[cleaner.action]]
type = "delete"                    # delete | command | project_artifacts
paths = ["~/.myapp/cache"]         # ~, $VAR, ${VAR:-default}, %VAR%, globs
linux = ["$XDG_CACHE_HOME/myapp"]  # per-OS lists: linux / macos / windows
```

Other actions: `command` (`program`, `args`, `sudo`, `measure = [paths]` to report freed bytes) and
`command` (run a program; `measure` folders report the real bytes freed, and `preview_args` — run with `preview_program` when that is not the program itself — is a read-only dry run whose listed files are what a preview reports; without it a preview can only show the whole folder. In arguments a single `$` followed by a letter is a variable: write `$$name` for a shell variable), `sqlite_rows` (clear named tables of a SQLite file — browser cookies, site storage — without deleting the file; SQLite is built in, so it works on Windows too), `project_artifacts` (`markers`, `artifacts`) and `large_files` (deep scan: `extensions` and/or `names` — exact, `*suffix`, `prefix*`; either list may match). `delete` also supports `contents_only`, `files_only`, `recreate`, regex filters
(`name_regex`, `not_name_regex`, `path_regex`, `not_path_regex`) and `min_age_days` (only items neither written nor
read for that many days; with `age_by_contents = true` a directory is judged by the newest file *inside* it, and the version a manager has selected — a `current`/`default` symlink, a `bin/` shim, a `version` or `alias/default` file — is never removed, nor any version a project under the scan roots pins in `.nvmrc`, `.node-version`, `.python-version`, `.ruby-version`, `.tool-versions`, `.sdkmanrc`, `rust-toolchain(.toml)`, `gradle-wrapper.properties` or `go.mod`). Project build folders that git tracks (a committed `vendor/` or `build/`) are never offered. Set `requires_root = true` for anything that
needs elevation — it will appear in the System · root section.

