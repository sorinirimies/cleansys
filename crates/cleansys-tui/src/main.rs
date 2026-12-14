use anyhow::Result;
use clap::{Parser, Subcommand};
use log::debug;
use std::io;

use cleansys_core::utils::elevate_if_needed;
use cleansys_core::{check_root, print_error, print_header, system_cleaners, user_cleaners};
use cleansys_tui::app::App;
use cleansys_tui::events::{Config, Event, Events};
use cleansys_tui::menu::Menu;
use cleansys_tui::render::ui;
use crossterm::{
    event::{DisableMouseCapture, EnableMouseCapture},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{Terminal, prelude::CrosstermBackend};

#[derive(Parser)]
#[command(
    name = "cleansys",
    author,
    version,
    about = "A modern terminal-based Linux system cleaner",
    long_about = "CleanSys is a Rust-based TUI tool that helps you clean your Linux system.
It provides an interactive terminal interface to select and clean user or system files.
System cleaners require root privileges."
)]
struct Cli {
    /// Verbose output mode
    #[arg(short, long)]
    verbose: bool,

    /// Colour theme for the TUI (`System` follows the OS; see --list-themes). Remembered.
    #[arg(long, value_name = "NAME", global = true)]
    theme: Option<String>,

    /// Print every theme name and exit
    #[arg(long)]
    list_themes: bool,

    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    /// Clean user-specific files and caches
    User {
        /// Skip confirmation prompts
        #[arg(short, long)]
        yes: bool,
    },
    /// Clean system files and caches (requires root)
    System {
        /// Skip confirmation prompts
        #[arg(short, long)]
        yes: bool,
    },
    /// List all available cleaners
    List,
    /// Preview what cleaners would free (deletes nothing); run again any time to rescan
    #[command(visible_alias = "rescan")]
    Scan {
        #[command(flatten)]
        select: SelectArgs,
        /// Machine-readable JSON output
        #[arg(long)]
        json: bool,
    },
    /// Which cleaners the interactive UIs scan: list, or switch a category / cleaner on or off
    Scanning {
        #[command(subcommand)]
        action: Option<ScanningCmd>,
    },
    /// Where did my disk go? Size tree of a folder (default: your home), biggest first
    Usage {
        /// Folder to measure (default: your home folder)
        path: Option<String>,
        /// How many folder levels to show
        #[arg(short, long, default_value_t = 2)]
        depth: usize,
        /// Entries shown per folder
        #[arg(short = 'n', long, default_value_t = 12)]
        top: usize,
    },
    /// One command: scan the recommended (safe) cleaners, show the result, ask once, clean
    Auto {
        #[command(flatten)]
        select: SelectArgs,
        /// Don't ask for confirmation
        #[arg(short, long)]
        yes: bool,
        /// Only report; delete nothing
        #[arg(short = 'n', long)]
        dry_run: bool,
        /// Machine-readable JSON output
        #[arg(long)]
        json: bool,
        /// Rescan afterwards and show what is still reclaimable
        #[arg(long)]
        rescan: bool,
        /// Used by the OS scheduler: follow the saved schedule, never prompt
        #[arg(long, hide = true)]
        scheduled: bool,
        /// Used by the OS scheduler: which schedule this run belongs to
        #[arg(long, hide = true, value_name = "ID")]
        schedule: Option<String>,
    },
    /// Automatic cleaning on a schedule (systemd/cron, launchd, Task Scheduler)
    Schedule {
        #[command(subcommand)]
        action: ScheduleCmd,
    },
    /// Show or change engine settings (project scan roots, exclusions, ...)
    Config {
        #[command(subcommand)]
        action: ConfigCmd,
    },
    /// Run selected cleaners non-interactively
    Clean {
        #[command(flatten)]
        select: SelectArgs,
        /// Skip confirmation prompts
        #[arg(short, long)]
        yes: bool,
        /// Only report what would be removed
        #[arg(short = 'n', long)]
        dry_run: bool,
        /// Machine-readable JSON output
        #[arg(long)]
        json: bool,
        /// Rescan afterwards and show what is still reclaimable
        #[arg(long)]
        rescan: bool,
    },
    /// Interactive menu to select specific cleaners (text-based)
    Menu,
    /// Interactive terminal UI (default)
    Tui,
}

#[derive(Subcommand)]
enum ScheduleCmd {
    /// List every schedule with its state and last run (the default)
    Show,
    /// Create or update a schedule (unspecified options keep their saved/default value)
    Install {
        /// Edit/create this schedule (default: the first one, or a new `default`)
        #[arg(long, value_name = "ID", conflicts_with = "new")]
        schedule: Option<String>,
        /// Add another schedule instead of changing the existing one
        #[arg(long)]
        new: bool,
        /// minutes | hourly | daily | weekly | monthly
        #[arg(long, value_parser = ["minutes", "hourly", "daily", "weekly", "monthly"])]
        every: Option<String>,
        /// Time of day, HH:MM (24h); hourly uses only the minute
        #[arg(long)]
        at: Option<String>,
        /// With --every minutes: run every N minutes (1-59)
        #[arg(long, value_parser = clap::value_parser!(u8).range(1..=59))]
        interval: Option<u8>,
        /// Weekly: weekday (mon, tue, ...); monthly: day of month (1-28)
        #[arg(long)]
        day: Option<String>,
        /// recommended (safe) | extended (safe + moderate) | selected (use --id)
        #[arg(long, value_parser = ["recommended", "extended", "selected"])]
        scope: Option<String>,
        /// Cleaner ids for --scope selected
        #[arg(short, long = "id", value_name = "ID")]
        ids: Vec<String>,
        /// auto | systemd | cron (Linux only)
        #[arg(long, value_parser = ["auto", "systemd", "cron"])]
        backend: Option<String>,
    },
    /// Delete a schedule and its OS job
    Remove {
        /// Schedule id (not needed when there is only one)
        id: Option<String>,
    },
    /// Keep a schedule but stop it from running
    Pause { id: Option<String> },
    /// Start a paused schedule again
    Resume { id: Option<String> },
    /// Run a schedule right now
    RunNow { id: Option<String> },
}

#[derive(Subcommand)]
enum ConfigCmd {
    /// Print the current engine configuration
    Show,
    /// Add a directory to scan for projects (target/, build/, `node_modules`/ ...)
    AddRoot { path: String },
    /// Stop scanning a directory
    RemoveRoot { path: String },
    /// Also search this folder (e.g. another drive) in the deep clean (large / duplicate files)
    AddDeepRoot { path: String },
    /// Stop searching this folder in the deep clean
    RemoveDeepRoot { path: String },
    /// Never delete anything matching this glob (e.g. '~/work/keep-me/**')
    Exclude { pattern: String },
    /// Only clean project build output untouched for N days (0 = always)
    MinAge { days: u64 },
}

#[derive(Subcommand)]
enum ScanningCmd {
    /// Show every category and whether it is scanned (the default)
    List,
    /// Scan this category (name) or cleaner (id) in the TUI, GUI and web UI
    On { name: String },
    /// Leave this category (name) or cleaner (id) out of those scans
    Off { name: String },
}

#[derive(clap::Args, Clone)]
struct SelectArgs {
    /// Cleaner ids (see `cleansys list`), e.g. proj-rust dev-gradle-caches
    #[arg(short, long = "id", value_name = "ID")]
    ids: Vec<String>,
    /// Whole category, e.g. "Project Build Artifacts" or "AI & LLM Caches"
    #[arg(short, long = "category", value_name = "NAME")]
    categories: Vec<String>,
    /// Every cleaner (caution-risk ones only with --include-caution)
    #[arg(short, long)]
    all: bool,
    /// The recommended preset: safe, user-land cleaners
    #[arg(short, long)]
    recommended: bool,
    /// With --recommended: also moderate-risk cleaners
    #[arg(long)]
    moderate: bool,
    /// Also include caution-risk cleaners (models, session histories)
    #[arg(long)]
    include_caution: bool,
    /// The cleaners ticked last time in the GUI/TUI/web
    #[arg(long)]
    saved: bool,
    /// Never touch this path or anything under it (repeatable)
    #[arg(short = 'x', long = "exclude", value_name = "PATH")]
    exclude: Vec<std::path::PathBuf>,
}

impl From<SelectArgs> for cleansys_core::engine::headless::Selection {
    fn from(a: SelectArgs) -> Self {
        Self {
            ids: a.ids,
            categories: a.categories,
            include_caution: a.include_caution,
            all: a.all,
            recommended: a.recommended,
            include_moderate: a.moderate,
            saved: a.saved,
            exclude: a.exclude,
        }
    }
}

/// Where TUI-mode logs go: stderr would be painted over the alternate screen and wreck the layout.
fn tui_log_target() -> env_logger::Target {
    env_logger::Target::Pipe(open_log_sink(
        &std::env::temp_dir().join("cleansys-tui.log"),
    ))
}

/// Append-mode log file at `path`; a sink if it cannot be opened (logging must never break the UI).
fn open_log_sink(path: &std::path::Path) -> Box<dyn io::Write + Send> {
    match std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        Ok(f) => Box::new(f),
        Err(_) => Box::new(io::sink()),
    }
}

fn setup_logger(verbose: bool, tui: bool) {
    let env = env_logger::Env::default()
        .filter_or("CLEANSYS_LOG", if verbose { "debug" } else { "info" });
    let mut b = env_logger::Builder::from_env(env);
    b.format_timestamp(None);
    if tui {
        b.target(tui_log_target());
    }
    b.init();
}

fn load_cleaners(app: &mut App) {
    // Saved preferences (hide empty, ask before cleaning); from here on changes are written back.
    app.categories = cleansys_core::load_categories();
    app.apply_settings(&cleansys_core::load_settings().unwrap_or_default());
    app.persist = true;
    // Measure what every cleaner can free, in the background.
    app.start_scan();
}

/// Put the terminal back (leave the alternate screen, raw mode and mouse reporting).
fn restore_terminal() {
    let _ = disable_raw_mode();
    let _ = execute!(io::stdout(), LeaveAlternateScreen, DisableMouseCapture);
}

fn run_tui() -> Result<()> {
    // Before the screen is taken over: a message from this would be lost in it.
    cleansys_core::engine::schedule::recover_and_report();
    // A panic must not leave the terminal raw with mouse reporting on (every mouse move would
    // print escape codes); restore first, then show the panic.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal();
        default_hook(info);
    }));
    // Setup terminal
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    // The screen belongs to the TUI: cleaners must not print progress lines over it.
    cleansys_core::utils::set_quiet(true);

    // Create app state
    let mut app = App::new();

    // Load cleaners into app
    load_cleaners(&mut app);

    // Event loop with frequent ticks for smooth animations
    let events = Events::with_config(Config {
        tick_rate: std::time::Duration::from_millis(100),
    });

    // Draw only when something changed: a key, a resize, new results, or an animation
    // frame. Redrawing an idle screen on every tick only burns CPU.
    let mut dirty = true;
    let result = loop {
        if dirty && let Err(e) = terminal.draw(|f| ui(f, &mut app)) {
            break Err(e.into());
        }

        match events.next() {
            Ok(Event::Input(key)) => match app.handle_key(key) {
                Ok(true) => break Ok(()),
                Ok(false) => dirty = true,
                Err(e) => break Err(e),
            },
            Ok(Event::Tick) => {
                // Progress of a running clean, the background scan and a preview.
                let moving = app.update_animation() | app.machines_changed();
                let run = app.poll_run();
                let scan = app.poll_scan();
                let preview = app.poll_preview();
                dirty = moving || run || scan || preview;
            }
            Ok(Event::Resize(width, height)) => {
                app.handle_resize(width, height);
                dirty = true;
            }
            Err(e) => break Err(e),
        }
    };

    cleansys_core::utils::set_quiet(false);

    // Restore terminal
    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    terminal.show_cursor()?;

    result
}

/// The schedule a command means: the given id, or the only one that exists.
fn resolve_schedule_id(id: Option<String>) -> Result<String> {
    let all = cleansys_core::engine::schedule::list();
    match id {
        Some(id) if all.iter().any(|s| s.id == id) => Ok(id),
        Some(id) => anyhow::bail!("no schedule with id '{id}' (see `cleansys schedule show`)"),
        None if all.len() == 1 => Ok(all[0].id.clone()),
        None if all.is_empty() => anyhow::bail!("no schedule yet"),
        None => anyhow::bail!(
            "several schedules ({}): give an id",
            all.iter()
                .map(|s| s.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn run_schedule_cmd(action: ScheduleCmd) -> Result<()> {
    use cleansys_core::engine::schedule::{
        self as sch, Backend, Frequency, LastRun, Schedule, Scope,
    };
    match action {
        ScheduleCmd::Show => {
            print_header("SCHEDULES");
            let all = sch::list();
            if all.is_empty() {
                println!("No schedule yet. Create one, e.g.:");
                println!("  cleansys schedule install --every weekly --day sun --at 03:30");
            }
            for s in &all {
                println!("  [{}] {}", s.id, s.describe());
                println!("      Cleans:   {}", s.scope_label());
                println!("      State:    {}", sch::state(s).label());
                if let Some(l) = LastRun::load_for(&s.id) {
                    println!(
                        "      Last run: {} — freed {} ({} cleaners{})",
                        l.ago(),
                        cleansys_core::format_size(l.bytes_freed),
                        l.cleaners_run,
                        if l.scheduled { ", scheduled" } else { "" }
                    );
                }
            }
            if !all.is_empty() {
                println!("  Log: {}", sch::log_path().display());
                println!(
                    "  Change: schedule install --schedule ID · pause ID · resume ID · remove ID"
                );
            }
        }
        ScheduleCmd::Install {
            schedule,
            new,
            every,
            at,
            interval,
            day,
            scope,
            ids,
            backend,
        } => {
            let all = sch::list();
            let mut s = if new {
                Schedule::new_draft()
            } else {
                match &schedule {
                    Some(id) => all
                        .iter()
                        .find(|s| &s.id == id)
                        .cloned()
                        .unwrap_or_else(|| Schedule {
                            id: id.clone(),
                            ..Schedule::default()
                        }),
                    None => all.first().cloned().unwrap_or_default(),
                }
            };
            if let Some(e) = every {
                s.frequency = match e.as_str() {
                    "minutes" => Frequency::Minutes,
                    "hourly" => Frequency::Hourly,
                    "daily" => Frequency::Daily,
                    "monthly" => Frequency::Monthly,
                    _ => Frequency::Weekly,
                };
            }
            if let Some(n) = interval {
                s.interval_minutes = n;
            }
            if let Some(t) = at {
                (s.hour, s.minute) = sch::parse_time(&t)?;
            }
            if let Some(d) = day {
                match s.frequency {
                    Frequency::Weekly => s.weekday = sch::parse_weekday(&d)?,
                    Frequency::Monthly => s.day_of_month = d.parse()?,
                    Frequency::Minutes | Frequency::Hourly | Frequency::Daily => {}
                }
            }
            if let Some(sc) = scope {
                s.scope = match sc.as_str() {
                    "extended" => Scope::Extended,
                    "selected" => Scope::Selected,
                    _ => Scope::Recommended,
                };
            }
            if !ids.is_empty() {
                s.ids = ids;
                s.scope = Scope::Selected;
            }
            if let Some(b) = backend {
                s.backend = match b.as_str() {
                    "systemd" => Backend::Systemd,
                    "cron" => Backend::Cron,
                    _ => Backend::Auto,
                };
            }
            let job = sch::install(&s)?;
            cleansys_core::utils::print_success(&format!(
                "Scheduled [{}]: {} — {} (via {})",
                s.id,
                s.describe(),
                s.scope_label(),
                job.backend
            ));
            println!("  Test it now with: cleansys schedule run-now {}", s.id);
        }
        ScheduleCmd::Remove { id } => {
            let id = resolve_schedule_id(id)?;
            sch::remove(&id)?;
            cleansys_core::utils::print_success(&format!("Schedule {id} removed."));
        }
        ScheduleCmd::Pause { id } => {
            let id = resolve_schedule_id(id)?;
            sch::set_enabled(&id, false)?;
            cleansys_core::utils::print_success(&format!(
                "Schedule {id} paused (resume with `schedule resume {id}`)."
            ));
        }
        ScheduleCmd::Resume { id } => {
            let id = resolve_schedule_id(id)?;
            let job = sch::set_enabled(&id, true)?;
            cleansys_core::utils::print_success(&format!(
                "Schedule {id} resumed{}.",
                job.map(|j| format!(" (via {})", j.backend))
                    .unwrap_or_default()
            ));
        }
        ScheduleCmd::RunNow { id } => {
            let id = resolve_schedule_id(id)?;
            cleansys_core::engine::headless::run_scheduled(Some(&id))?;
        }
    }
    Ok(())
}

/// `cleansys usage`: a size tree with bars, biggest first.
fn run_usage_cmd(path: Option<String>, depth: usize, top: usize) -> Result<()> {
    use cleansys_core::utils::format_size;
    let root = match path {
        Some(p) => std::path::PathBuf::from(cleansys_core::engine::paths::expand(
            &p,
            &cleansys_core::engine::paths::lookup_env,
        )),
        None => cleansys_core::cleaners::platform::home_dir()
            .ok_or_else(|| anyhow::anyhow!("no home folder; pass a path"))?,
    };
    anyhow::ensure!(root.is_dir(), "{} is not a folder", root.display());
    print_header("DISK USAGE");
    println!("Measuring {} …", root.display());
    let tree = cleansys_core::engine::usage::disk_usage(&root, depth, top);
    println!("{:>10}  {}", format_size(tree.bytes), root.display());
    fn show(node: &cleansys_core::engine::usage::Node, total: u64, indent: usize) {
        for c in &node.children {
            let frac = if total == 0 {
                0.0
            } else {
                c.bytes as f64 / total as f64
            };
            let bar = "█".repeat((frac * 20.0).round() as usize);
            let name = c
                .path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            println!(
                "{:>10}  {}{:<20} {}{}",
                format_size(c.bytes),
                "  ".repeat(indent),
                bar,
                name,
                if c.is_dir { "/" } else { "" }
            );
            show(c, total, indent + 1);
        }
        if node.hidden > 0 {
            println!(
                "{:>10}  {}… the rest",
                format_size(node.hidden),
                "  ".repeat(indent)
            );
        }
    }
    show(&tree, tree.bytes, 1);
    Ok(())
}

/// `cleansys scanning`: the scan opt-in / opt-out the interactive UIs share.
/// Explicit commands (`scan`, `clean`, `auto`, schedules) are not affected by it.
fn run_scanning_cmd(action: Option<ScanningCmd>) -> Result<()> {
    let categories = cleansys_core::load_categories();
    match action.unwrap_or(ScanningCmd::List) {
        ScanningCmd::List => {
            let s = cleansys_core::load_settings().unwrap_or_default();
            let off = s.scan_off_ids(&categories);
            print_header("SCANNING (TUI / GUI / web)");
            for c in &categories {
                let n_off = c.items.iter().filter(|i| off.contains(&i.id)).count();
                let state = match n_off {
                    0 => "on".to_string(),
                    n if n == c.items.len() => "off".to_string(),
                    n => format!("{} of {} on", c.items.len() - n, c.items.len()),
                };
                println!("  {:<28} {}", c.name, state);
            }
            println!("\nChange: cleansys scanning on|off <category or cleaner id>");
        }
        ScanningCmd::On { name } => set_scanning(&categories, &name, true)?,
        ScanningCmd::Off { name } => set_scanning(&categories, &name, false)?,
    }
    Ok(())
}

fn set_scanning(
    categories: &[cleansys_core::CleanerCategory],
    name: &str,
    enabled: bool,
) -> Result<()> {
    let mut what = String::new();
    let mut err = None;
    cleansys_core::update_settings(|s| match s.set_scan_by_name(categories, name, enabled) {
        Ok(w) => what = w,
        Err(e) => err = Some(e),
    })?;
    if let Some(e) = err {
        anyhow::bail!(e);
    }
    cleansys_core::utils::print_success(&format!(
        "Scanning {} for {what}.",
        if enabled { "on" } else { "off" }
    ));
    Ok(())
}

fn run_config_cmd(action: ConfigCmd) -> Result<()> {
    use cleansys_core::engine::EngineConfig;
    // Edits start from what is saved; `show` reports what is in effect (env overrides too).
    let mut cfg = if matches!(action, ConfigCmd::Show) {
        EngineConfig::load()
    } else {
        EngineConfig::load_saved()
    };
    let (scan_env, deep_env) = EngineConfig::env_overrides();
    match action {
        ConfigCmd::Show => {
            print_header("ENGINE CONFIG");
            let roots = cfg.effective_roots();
            println!(
                "Project scan roots ({}):",
                if scan_env {
                    "from CLEANSYS_SCAN_ROOTS for this session"
                } else if cfg.scan_roots.is_empty() {
                    "auto-detected"
                } else {
                    "configured"
                }
            );
            if scan_env {
                let saved = EngineConfig::load_saved().scan_roots;
                println!(
                    "  saved in engine.json: {}",
                    if saved.is_empty() {
                        "(none — auto-detect)".to_string()
                    } else {
                        saved.join(", ")
                    }
                );
            }
            if roots.is_empty() {
                println!("  (none found — add one: cleansys config add-root ~/code)");
            }
            for r in roots {
                println!("  • {}", r.display());
            }
            println!(
                "Deep clean searches ({}):",
                if deep_env {
                    "from CLEANSYS_DEEP_ROOTS for this session"
                } else if cfg.deep_roots.is_empty() {
                    "home folder"
                } else {
                    "configured"
                }
            );
            for r in cfg.effective_deep_roots() {
                println!("  • {}", r.display());
            }
            println!("Max depth:     {}", cfg.max_depth);
            println!("Min age (days): {}", cfg.min_age_days);
            println!(
                "Excluded:      {}",
                if cfg.exclude.is_empty() {
                    "-".to_string()
                } else {
                    cfg.exclude.join(", ")
                }
            );
            println!("File:          {}", EngineConfig::path()?.display());
            return Ok(());
        }
        ConfigCmd::AddRoot { path } => {
            if cfg.scan_roots.is_empty() {
                // Start from what is auto-detected so adding one doesn't drop the rest.
                cfg.scan_roots = cfg
                    .effective_roots()
                    .iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect();
            }
            if !cfg.scan_roots.contains(&path) {
                cfg.scan_roots.push(path);
            }
        }
        ConfigCmd::RemoveRoot { path } => {
            if cfg.scan_roots.is_empty() {
                cfg.scan_roots = cfg
                    .effective_roots()
                    .iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect();
            }
            cfg.scan_roots.retain(|r| r != &path);
        }
        ConfigCmd::AddDeepRoot { path } => {
            cfg.add_deep_root(&path).map_err(anyhow::Error::msg)?;
        }
        ConfigCmd::RemoveDeepRoot { path } => {
            cfg.deep_roots = cfg.deep_roots_for_editing();
            cfg.deep_roots.retain(|r| r != &path);
        }
        ConfigCmd::Exclude { pattern } => {
            if !cfg.exclude.contains(&pattern) {
                cfg.exclude.push(pattern);
            }
        }
        ConfigCmd::MinAge { days } => cfg.min_age_days = days,
    }
    cfg.save()?;
    cleansys_core::utils::print_success("Saved. See it with `cleansys config show`.");
    Ok(())
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    if cli.list_themes {
        println!("{}", cleansys_core::SYSTEM_THEME_NAME);
        for e in cleansys_tui::theme::entries() {
            println!("{}", e.label);
        }
        return Ok(());
    }
    if let Some(name) = &cli.theme {
        if let Some(choice) = cleansys_tui::theme::find(name) {
            let saved = match choice {
                None => cleansys_core::SYSTEM_THEME_NAME.to_string(),
                Some(i) => cleansys_tui::theme::name_for_save(i),
            };
            let _ = cleansys_core::update_settings(|s| s.theme_name = Some(saved));
        } else {
            eprintln!("unknown theme '{name}' (try --list-themes)");
            std::process::exit(2);
        }
    }

    let tui = matches!(cli.command, Some(Commands::Tui) | None);
    setup_logger(cli.verbose, tui);
    debug!(
        "Starting CleanSys with arguments: {:?}",
        std::env::args().collect::<Vec<_>>()
    );

    let is_root = check_root();

    match cli.command {
        Some(Commands::User { yes }) => {
            print_header("USER CLEANER");
            user_cleaners::run_all(yes)?;
        }
        Some(Commands::System { yes }) => {
            print_header("SYSTEM CLEANER");
            if !is_root {
                // Prompt for elevation
                if !elevate_if_needed()? {
                    print_error("Cannot proceed without root privileges.");
                    return Ok(());
                }
                // After elevation, check if we now have root
                if !check_root() {
                    print_error("Elevation was approved but system cleaners still require sudo.");
                    println!("Please run: sudo cleansys system");
                    return Ok(());
                }
            }
            let opts = if yes {
                cleansys_core::RunOptions::execute()
            } else {
                cleansys_core::RunOptions::execute_with_confirmation()
            };
            let sel = cleansys_core::engine::headless::Selection {
                categories: vec!["system".into()],
                ..Default::default()
            };
            cleansys_core::engine::headless::run_selection(&sel, opts, false)?;
            system_cleaners::run_all(yes)?;
        }
        Some(Commands::List) => {
            print_header("AVAILABLE CLEANERS");
            println!("\nUser cleaners (no root required):");
            for cleaner in user_cleaners::list_cleaners() {
                println!("  • {cleaner}");
            }

            println!("\nSystem cleaners (some require root/admin):");
            for cleaner in system_cleaners::list_cleaners() {
                println!("  • {cleaner}");
            }

            println!("\nAll cleaners (ids work with `scan`/`clean --id`, ~ moderate, ! caution):");
            cleansys_core::engine::headless::print_list();
        }
        Some(Commands::Scan { select, json }) => {
            if !json {
                print_header("SCAN (preview)");
            }
            cleansys_core::engine::headless::run_selection(
                &select.into(),
                cleansys_core::RunOptions::preview(),
                json,
            )?;
        }
        Some(Commands::Scanning { action }) => run_scanning_cmd(action)?,
        Some(Commands::Usage { path, depth, top }) => run_usage_cmd(path, depth, top)?,
        Some(Commands::Clean {
            select,
            yes,
            dry_run,
            json,
            rescan,
        }) => {
            if !json {
                print_header(if dry_run { "CLEAN (dry run)" } else { "CLEAN" });
            }
            let opts = if dry_run {
                cleansys_core::RunOptions::preview()
            } else if yes {
                cleansys_core::RunOptions::execute()
            } else {
                cleansys_core::RunOptions::execute_with_confirmation()
            };
            let sel: cleansys_core::engine::headless::Selection = select.into();
            cleansys_core::engine::headless::run_selection(&sel, opts, json)?;
            if rescan && !dry_run && !json {
                print_header("RESCAN (preview)");
                cleansys_core::engine::headless::run_selection(
                    &sel,
                    cleansys_core::RunOptions::preview(),
                    false,
                )?;
            }
        }
        Some(Commands::Auto {
            select,
            yes,
            dry_run,
            json,
            rescan,
            scheduled,
            schedule,
        }) => {
            if scheduled {
                cleansys_core::engine::headless::run_scheduled(schedule.as_deref())?;
            } else {
                if !json {
                    print_header("AUTO CLEAN");
                }
                let mut sel: cleansys_core::engine::headless::Selection = select.into();
                cleansys_core::engine::headless::run_auto(&sel, yes, dry_run, json)?;
                if rescan && !dry_run && !json {
                    print_header("RESCAN (preview)");
                    sel.recommended = true;
                    cleansys_core::engine::headless::run_selection(
                        &sel,
                        cleansys_core::RunOptions::preview(),
                        false,
                    )?;
                }
            }
        }
        Some(Commands::Schedule { action }) => run_schedule_cmd(action)?,
        Some(Commands::Config { action }) => run_config_cmd(action)?,
        Some(Commands::Menu) => {
            let menu = Menu::new();
            menu.run_interactive()?;
        }
        Some(Commands::Tui) | None => {
            // Default behavior - show terminal UI
            run_tui()?;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn log_sink_appends_to_file_not_stderr() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tui.log");
        open_log_sink(&path).write_all(b"one\n").unwrap();
        open_log_sink(&path).write_all(b"two\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\ntwo\n");
    }

    #[test]
    fn log_sink_falls_back_to_sink_when_unopenable() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        // A directory cannot be opened as a file: the sink must swallow writes, not panic.
        let mut w = open_log_sink(dir.path());
        assert!(w.write_all(b"dropped").is_ok());
    }

    #[test]
    fn cli_parses_exclude_saved_and_rescan() {
        let c = Cli::try_parse_from([
            "cleansys", "clean", "--saved", "-x", "/a", "-x", "/b", "--rescan",
        ])
        .unwrap();
        match c.command {
            Some(Commands::Clean { select, rescan, .. }) => {
                assert!(select.saved && rescan);
                let sel: cleansys_core::engine::headless::Selection = select.into();
                assert_eq!(sel.exclude.len(), 2);
                assert!(sel.saved);
            }
            _ => panic!("expected clean"),
        }
    }

    #[test]
    fn rescan_is_an_alias_of_scan() {
        let c = Cli::try_parse_from(["cleansys", "rescan", "--all"]).unwrap();
        assert!(matches!(c.command, Some(Commands::Scan { .. })));
    }
}
