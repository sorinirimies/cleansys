//! Update logic (Elm-style) for the CleanSys Iced GUI.

use cleansys_core::{RunOptions, Status, format_size};
use iced::Task;

use crate::message::Message;
use crate::state::CleanSysGui;

/// After a path tick: re-derive the owning cleaner's checkbox from its paths.
fn sync_parent_of_path(state: &mut CleanSysGui, path: &str) {
    let owner = state.expanded.iter().copied().find(|&(c, i)| {
        state
            .board
            .get(c, i)
            .is_some_and(|s| s.entries.iter().any(|e| e.path == path))
    });
    if let Some((c, i)) = owner {
        state
            .board
            .sync_item_to_entries(&mut state.categories, c, i);
        state.save_selections();
    }
}

/// Handle a [`Message`], mutating `state` and returning any follow-up work.
pub fn update(state: &mut CleanSysGui, message: Message) -> Task<Message> {
    match message {
        Message::ToggleItem(cat_idx, item_idx) => {
            if let Some(item) = state
                .categories
                .get_mut(cat_idx)
                .and_then(|c| c.items.get_mut(item_idx))
            {
                item.selected = !item.selected;
            }
            state
                .board
                .sync_entries_to_item(&state.categories, cat_idx, item_idx);
            state.save_selections();
            Task::none()
        }

        Message::SelectAllCategory(cat_idx) => {
            if let Some(category) = state.categories.get_mut(cat_idx) {
                for item in &mut category.items {
                    item.selected = true;
                }
            }
            state.board.sync_all_entries_to_items(&state.categories);
            state.save_selections();
            Task::none()
        }

        Message::DeselectAllCategory(cat_idx) => {
            if let Some(category) = state.categories.get_mut(cat_idx) {
                for item in &mut category.items {
                    item.selected = false;
                }
            }
            state.board.sync_all_entries_to_items(&state.categories);
            state.save_selections();
            Task::none()
        }

        Message::DeselectAllEverywhere => {
            for category in &mut state.categories {
                for item in &mut category.items {
                    item.selected = false;
                }
            }
            state.board.sync_all_entries_to_items(&state.categories);
            state.save_selections();
            Task::none()
        }

        Message::SearchChanged(q) => {
            state.search = q;
            Task::none()
        }
        Message::ClearSearch => {
            state.search.clear();
            Task::none()
        }
        Message::ToggleHideEmpty => {
            state.hide_empty = !state.hide_empty;
            state.ensure_active_visible();
            state.save_selections(); // also persists the preference
            Task::none()
        }
        Message::ToggleDetectApps => {
            state.detect_apps = !state.detect_apps;
            state.save_selections(); // also persists the preference
            Task::none()
        }
        Message::LogDragStart => {
            state.log_drag = Some(crate::state::LogDrag {
                anchor_y: None,
                start_height: state.log_height,
            });
            Task::none()
        }
        Message::LogDragMoved(y) => {
            if let Some(d) = state.log_drag.as_mut() {
                match d.anchor_y {
                    None => d.anchor_y = Some(y),
                    // The panel sits at the bottom: dragging its top edge up makes it taller.
                    Some(a) => {
                        let wanted = d.start_height + (a - y);
                        state.log_height =
                            crate::state::clamp_log_height(wanted, state.window_size.1);
                    }
                }
            }
            Task::none()
        }
        Message::LogDragEnd => {
            if state.log_drag.take().is_some() {
                state.save_selections(); // persists the panel height with the other preferences
            }
            Task::none()
        }
        Message::AnimationTick => {
            state.anim_tick = state.anim_tick.wrapping_add(1);
            if let Some(b) = state.usage.as_mut() {
                b.poll();
            }
            // Nothing to pick up for the machines: their state is read when drawn.
            Task::none()
        }
        Message::WindowPreset(p) => resize_window(state, p.size()),
        Message::WindowScale(f) => {
            let target = crate::window::scaled(state.window_size, f);
            resize_window(state, target)
        }
        Message::WindowReset => resize_window(state, crate::window::DEFAULT_SIZE),
        Message::ToggleFullscreen => {
            state.fullscreen = !state.fullscreen;
            let mode = if state.fullscreen {
                iced::window::Mode::Fullscreen
            } else {
                iced::window::Mode::Windowed
            };
            iced::window::latest().and_then(move |id| iced::window::set_mode(id, mode))
        }
        Message::ToggleMaximize => iced::window::latest().and_then(iced::window::toggle_maximize),
        Message::WindowResized(w, h) => {
            state.window_size = (w, h);
            let now = (w.round() as u32, h.round() as u32);
            let was_dirty = state.window_dirty;
            state.window_dirty = state.saved_window_size != Some(now);
            if state.window_dirty && !was_dirty && !cfg!(test) {
                // Save once the size has settled: one timer per burst of resizes, not per event.
                Task::perform(delay(std::time::Duration::from_secs(1)), |()| {
                    Message::SaveWindowSize
                })
            } else {
                Task::none()
            }
        }
        Message::SaveWindowSize => {
            if state.window_dirty && !state.fullscreen {
                let now = (
                    state.window_size.0.round() as u32,
                    state.window_size.1.round() as u32,
                );
                if cfg!(test)
                    || cleansys_core::update_settings(|s| s.window_size = Some(now)).is_ok()
                {
                    state.saved_window_size = Some(now);
                }
                state.window_dirty = false;
            }
            Task::none()
        }
        Message::OpenSettings(tab) => {
            if !state.is_running {
                state.open_settings(tab);
            }
            Task::none()
        }
        Message::CloseSettings => {
            state.settings_open = false;
            Task::none()
        }
        Message::SettingsTabSelected(tab) => {
            state.settings_tab = tab;
            state.settings_message.clear();
            Task::none()
        }
        Message::SetMaxDepth(d) => {
            if state.is_running || d == state.engine_cfg.max_depth {
                return Task::none();
            }
            state.engine_cfg.max_depth = d;
            if state.save_engine() {
                return start_scan(state);
            }
            Task::none()
        }
        Message::ToggleConfirm => {
            state.confirm_before_run = !state.confirm_before_run;
            state.save_selections();
            Task::none()
        }
        Message::NewRootChanged(v) => {
            state.new_root = v;
            Task::none()
        }
        Message::NewDeepRootChanged(v) => {
            state.new_deep_root = v;
            Task::none()
        }
        Message::AddDeepRoot => {
            match state.engine_cfg.add_deep_root(&state.new_deep_root) {
                Ok(()) => {
                    state.new_deep_root.clear();
                    state.settings_message = "Deep clean folder added.".into();
                    if state.save_engine() {
                        return start_scan(state);
                    }
                }
                Err(e) => state.settings_message = e,
            }
            Task::none()
        }
        Message::RemoveDeepRoot(i) => {
            match state.engine_cfg.remove_deep_root(i) {
                Ok(()) => {
                    state.settings_message = "Deep clean folder removed.".into();
                    if state.save_engine() {
                        return start_scan(state);
                    }
                }
                Err(e) => state.settings_message = e,
            }
            Task::none()
        }
        Message::NewExcludeChanged(v) => {
            state.new_exclude = v;
            Task::none()
        }
        Message::AddRoot => {
            match state.engine_cfg.add_scan_root(&state.new_root) {
                Ok(()) => {
                    state.new_root.clear();
                    state.settings_message = "Folder added.".into();
                    if state.save_engine() {
                        return start_scan(state);
                    }
                }
                Err(e) => state.settings_message = e,
            }
            Task::none()
        }
        Message::RemoveRoot(i) => {
            match state.engine_cfg.remove_scan_root(i) {
                Ok(()) => {
                    state.settings_message = "Folder removed.".into();
                    if state.save_engine() {
                        return start_scan(state);
                    }
                }
                Err(e) => state.settings_message = e,
            }
            Task::none()
        }
        Message::AddExclude => {
            match state.engine_cfg.add_exclude(&state.new_exclude) {
                Ok(()) => {
                    state.new_exclude.clear();
                    state.settings_message = "Pattern added.".into();
                    state.save_engine();
                }
                Err(e) => state.settings_message = e,
            }
            Task::none()
        }
        Message::RemoveExclude(i) => {
            match state.engine_cfg.remove_exclude(i) {
                Ok(()) => {
                    state.settings_message = "Pattern removed.".into();
                    state.save_engine();
                }
                Err(e) => state.settings_message = e,
            }
            Task::none()
        }
        Message::OpenUrl(url) => {
            state.settings_message = match cleansys_core::appinfo::open_url(&url) {
                Ok(()) => format!("Opened {url}"),
                Err(e) => format!("Could not open a browser: {e}"),
            };
            Task::none()
        }
        Message::ToggleLog => {
            state.show_log = !state.show_log;
            Task::none()
        }
        Message::ToggleExpand(c, i) => {
            if let Some(pos) = state.expanded.iter().position(|e| *e == (c, i)) {
                state.expanded.remove(pos);
            } else {
                state.expanded.push((c, i));
            }
            Task::none()
        }
        Message::ToggleEntry(path) => {
            if !state.is_running {
                state.board.toggle_entry(&path);
                sync_parent_of_path(state, &path);
            }
            Task::none()
        }
        Message::SetEntries(c, i, on) => {
            if !state.is_running {
                state.board.set_item_entries(c, i, on);
                state
                    .board
                    .sync_item_to_entries(&mut state.categories, c, i);
                state.save_selections();
            }
            Task::none()
        }
        Message::SetMinAge(days) => {
            if state.is_running || state.previewing || days == state.min_age_days {
                return Task::none();
            }
            state.engine_cfg.min_age_days = days;
            let saved = if cfg!(test) {
                Ok(())
            } else {
                cleansys_core::engine::EngineConfig::save_min_age_days(days)
            };
            match saved {
                Ok(()) => {
                    state.min_age_days = days;
                    state.expanded.clear();
                    state.push_log(format!(
                        "Project build output: only projects idle for {}",
                        cleansys_core::engine::config::min_age_label(days)
                    ));
                    start_scan(state)
                }
                Err(e) => {
                    state.push_log(format!("\u{274c} Could not save the setting: {e}"));
                    Task::none()
                }
            }
        }
        Message::ScanAll => start_scan(state),
        Message::StopScan => {
            stop_scan(state);
            Task::none()
        }
        Message::ScanStopped => Task::none(),
        Message::ToggleScan(cat_idx, item_idx) => {
            let Some(id) = state
                .categories
                .get(cat_idx)
                .and_then(|c| c.items.get(item_idx))
                .map(|i| i.id.clone())
            else {
                return Task::none();
            };
            let enable = state.disabled_cleaners.contains(&id);
            state.disabled_cleaners.retain(|d| d != &id);
            if !enable {
                state.disabled_cleaners.push(id.clone());
            }
            state.save_scan_pref(|s| s.set_scan_enabled(&id, enable));
            switch_scan(state, &[(cat_idx, item_idx)], enable)
        }
        Message::ToggleCategoryScan(cat_idx) => {
            let Some(cat) = state.categories.get(cat_idx) else {
                return Task::none();
            };
            let name = cat.name.clone();
            let ids: Vec<String> = cat.items.iter().map(|i| i.id.clone()).collect();
            let enable = ids.iter().all(|id| state.disabled_cleaners.contains(id));
            state.disabled_cleaners.retain(|d| !ids.contains(d));
            if !enable {
                state.disabled_cleaners.extend(ids.iter().cloned());
            }
            state.save_scan_pref(|s| s.set_category_scan(&name, enable, &ids));
            let cleaners: Vec<(usize, usize)> = (0..ids.len()).map(|ii| (cat_idx, ii)).collect();
            switch_scan(state, &cleaners, enable)
        }
        // A result of a scan that was stopped or replaced.
        Message::ScanItemFinished(gen_, ..) if gen_ != state.scan_gen => Task::none(),
        Message::ScanItemFinished(_, cat_idx, item_idx, info) => {
            if state
                .board
                .record_synced(&state.categories, cat_idx, item_idx, info)
            {
                state.ensure_active_visible();
                let total = state.total_reclaimable();
                state.push_log(format!(
                    "\u{1f50e} Scan complete \u{2014} {} can be freed",
                    format_size(total)
                ));
            }
            Task::none()
        }

        Message::SelectRecommended => {
            let include_root = state.can_run_root();
            let n = state
                .board
                .select_recommended(&mut state.categories, include_root);
            state.push_log(format!("Selected {n} recommended (safe) cleaners"));
            state.save_selections();
            Task::none()
        }

        Message::OpenSchedule => {
            state.open_schedule();
            Task::none()
        }
        Message::Escape => escape(state),
        Message::FocusSearch => {
            if state.is_running {
                return Task::none();
            }
            iced::widget::operation::focus(crate::view::SEARCH_ID)
                .chain(iced::widget::operation::select_all(crate::view::SEARCH_ID))
        }
        Message::UsageKey(k) => usage_key(state, k),
        Message::OpenMachines => {
            if state.machines.is_none() {
                state.machines = Some(cleansys_fleet::panel::Panel::open());
            }
            Task::none()
        }
        Message::CloseMachines => {
            state.machines = None;
            Task::none()
        }
        Message::MachinesRefresh => {
            if let Some(p) = state.machines.as_mut() {
                p.refresh();
            }
            Task::none()
        }
        Message::MachinesScan => {
            if let Some(p) = state.machines.as_mut() {
                p.scan_all();
            }
            Task::none()
        }
        Message::MachinesClean => {
            if let Some(p) = state.machines.as_mut() {
                p.request_clean();
            }
            Task::none()
        }
        Message::MachinesConfirm => {
            if let Some(p) = state.machines.as_mut() {
                p.confirm_clean();
            }
            Task::none()
        }
        Message::MachinesCancel => {
            if let Some(p) = state.machines.as_mut() {
                p.cancel();
            }
            Task::none()
        }
        Message::MachinesSelect(i) => {
            if let Some(p) = state.machines.as_mut() {
                p.select(i);
            }
            Task::none()
        }
        Message::OpenOverview => {
            state.overview_open = true;
            Task::none()
        }
        Message::CloseOverview => {
            state.overview_open = false;
            Task::none()
        }
        Message::OpenUsage => {
            if state.usage.is_none()
                && let Some(home) = cleansys_core::cleaners::platform::home_dir()
            {
                state.usage = Some(cleansys_core::engine::usage::Browser::open(home));
            }
            Task::none()
        }
        Message::CloseUsage => {
            if !state.usage_deleting {
                state.usage = None;
            }
            Task::none()
        }
        Message::UsageOpen(i) => {
            if let Some(b) = state.usage.as_mut() {
                b.open_child(i);
            }
            Task::none()
        }
        Message::UsageUp => {
            if let Some(b) = state.usage.as_mut() {
                b.ascend();
            }
            Task::none()
        }
        Message::UsageRestart => {
            if !state.usage_deleting
                && let Some(home) = cleansys_core::cleaners::platform::home_dir()
            {
                state.usage = Some(cleansys_core::engine::usage::Browser::open(home));
            }
            Task::none()
        }
        Message::UsageDelete(i) => {
            if let Some(b) = state.usage.as_mut() {
                b.select(i);
                if b.cursor == i {
                    b.request_delete();
                }
            }
            Task::none()
        }
        Message::UsageTogglePermanent => {
            if let Some(b) = state.usage.as_mut() {
                b.toggle_permanent();
            }
            Task::none()
        }
        Message::UsageCancel => {
            if let Some(b) = state.usage.as_mut() {
                b.cancel_delete();
            }
            Task::none()
        }
        Message::UsageConfirm => {
            let Some(p) = state
                .usage
                .as_mut()
                .and_then(cleansys_core::engine::usage::Browser::take_pending)
            else {
                return Task::none();
            };
            state.usage_deleting = true;
            let cfg = cleansys_core::engine::EngineConfig::load();
            let job = p.clone();
            // Deleting a big folder takes a while: never on the UI thread.
            let (tx, rx) = iced::futures::channel::oneshot::channel();
            std::thread::spawn(move || {
                let r = cleansys_core::engine::trash::delete_entry(&job.path, job.mode, &cfg)
                    .map(|_| ());
                let _ = tx.send(r);
            });
            Task::perform(
                async move {
                    rx.await
                        .unwrap_or_else(|_| Err("the delete stopped unexpectedly".to_string()))
                },
                move |r| Message::UsageDeleted(p.clone(), r),
            )
        }
        Message::UsageDeleted(p, r) => {
            state.usage_deleting = false;
            if let Some(b) = state.usage.as_mut() {
                if r.is_ok() {
                    // Sizes of the cleaners may have changed too.
                    cleansys_core::utils::clear_size_cache();
                }
                b.finish_delete(&p, r);
            }
            Task::none()
        }
        Message::CloseSchedule => {
            state.schedule_open = false;
            state.schedule_editing = false;
            state.schedule_confirm_delete = None;
            Task::none()
        }
        Message::ScheduleFrequency(f) => {
            state.schedule_draft.frequency = f;
            Task::none()
        }
        Message::ScheduleHour(h) => {
            state.schedule_draft.hour = h.min(23);
            Task::none()
        }
        Message::ScheduleMinute(m) => {
            state.schedule_draft.minute = m.min(59);
            Task::none()
        }
        Message::ScheduleInterval(n) => {
            state.schedule_draft.interval_minutes = n.clamp(1, 59);
            Task::none()
        }
        Message::ScheduleWeekday(d) => {
            state.schedule_draft.weekday = d.min(6);
            Task::none()
        }
        Message::ScheduleDayOfMonth(d) => {
            state.schedule_draft.day_of_month = d.clamp(1, 28);
            Task::none()
        }
        Message::ScheduleScope(sc) => {
            state.schedule_draft.scope = sc;
            Task::none()
        }
        Message::ScheduleBackend(b) => {
            state.schedule_draft.backend = b;
            Task::none()
        }
        Message::ScheduleApply => {
            state.schedule_apply();
            Task::none()
        }
        Message::ScheduleNew => {
            state.schedule_new();
            Task::none()
        }
        Message::ScheduleEdit(id) => {
            state.schedule_edit(&id);
            Task::none()
        }
        Message::ScheduleBack => {
            state.schedule_back();
            Task::none()
        }
        Message::ScheduleToggle(id) => {
            state.schedule_toggle(&id);
            Task::none()
        }
        Message::ScheduleDelete(id) => {
            state.schedule_delete(&id);
            Task::none()
        }

        Message::SwitchCategoryTab(idx) => {
            if idx < state.categories.len() {
                state.active_tab = idx;
                state.active_all = None;
            }
            Task::none()
        }

        Message::SwitchAllTab(system) => {
            state.active_all = Some(system);
            Task::none()
        }

        Message::SelectAllScope(system, on) => {
            state.set_scope_selected(cleansys_core::Scope::All { system }, on);
            state.save_selections();
            Task::none()
        }

        Message::ThemeChanged(idx) => {
            if idx == cleansys_core::theme_count() {
                // The "System" entry: follow the OS light/dark setting.
                state.follow_system = true;
                state.theme_index = cleansys_core::current_system_theme_index();
                state.save_theme();
            } else if idx < cleansys_core::theme_count() {
                state.follow_system = false;
                state.theme_index = idx;
                state.save_theme();
            }
            Task::none()
        }

        Message::SystemThemeTick => {
            if state.follow_system {
                state.theme_index = cleansys_core::current_system_theme_index();
            }
            Task::none()
        }

        Message::ClearLog => {
            state.logs.clear();
            Task::none()
        }

        Message::RequestRun => {
            if state.is_running || state.selected_indices().is_empty() {
                if state.selected_indices().is_empty() {
                    state.push_log(
                        "No items selected. Please select at least one cleaner.".to_string(),
                    );
                }
                Task::none()
            } else if state.confirm_before_run {
                state.confirm_run_pending = true;
                Task::none()
            } else {
                // "Ask before cleaning" is off in the settings: go straight to the run.
                run_selected(state)
            }
        }

        Message::CancelRunRequest => {
            state.confirm_run_pending = false;
            Task::none()
        }

        Message::ConfirmRun => {
            state.confirm_run_pending = false;
            run_selected(state)
        }

        Message::RequestPreview => request_preview(state),

        Message::ClosePreview => {
            state.preview_open = false;
            state.preview_results.clear();
            Task::none()
        }

        Message::PreviewFinished(cat_idx, item_idx, result) => {
            if let Some(item) = state
                .categories
                .get(cat_idx)
                .and_then(|c| c.items.get(item_idx))
            {
                let name = item.name.clone();
                match result {
                    Ok(cleaning_result) => state.preview_results.push((name, cleaning_result)),
                    Err(err) => state.push_log(format!(
                        "\u{26a0}\u{fe0f}  Preview failed for {name}: {err}"
                    )),
                }
            }

            state.operations_completed += 1;
            if state.operations_completed >= state.operations_total {
                state.previewing = false;
                state.preview_open = true;
                cleansys_core::engine::skip::clear_skipped();
            }

            Task::none()
        }

        Message::PasswordChanged(value) => {
            state.password_input = value;
            Task::none()
        }

        Message::PasswordCancel => {
            state.needs_password = false;
            state.password_input.clear();
            state.password_error = None;
            state.pending_root_ops.clear();
            // Nothing to clear from the shared sudo-password cache here: this
            // message only fires when the user backs out of the dialog
            // *before* ever submitting a password, so nothing has been
            // cached yet. Do NOT clear it after a successful run completes
            // either (see the `OperationFinished` handler below) — `is_root`
            // never resets back to false once elevated, so clearing the
            // cached password out from under it would make the *next* run
            // silently fall back to sudo's unreliable TTY/session-keyed
            // ticket cache instead of erroring or re-prompting.
            Task::none()
        }

        Message::PasswordSubmit => {
            let password = state.password_input.clone();
            Task::perform(
                async move {
                    match cleansys_core::check_sudo_password(&password) {
                        Ok(Ok(())) => Ok(()),
                        Ok(Err(why)) => Err(why.message()),
                        Err(e) => Err(format!("Could not run sudo: {e}")),
                    }
                },
                Message::AuthenticationResult,
            )
        }

        Message::AuthenticationResult(result) => {
            if let Err(why) = result {
                state.password_error = Some(why);
                state.password_input.clear();
                Task::none()
            } else {
                state.needs_password = false;
                state.password_input.clear();
                state.password_error = None;
                state.sudo_ok = true; // sudo credentials are now cached (the process is still not root)
                start_pending_operations(state)
            }
        }

        Message::AdminNoticeAcknowledged => {
            state.needs_admin_notice = false;
            state.pending_root_ops.clear();
            Task::none()
        }

        Message::RelaunchAsAdmin => {
            crate::platform::relaunch_as_admin();
            Task::none()
        }

        Message::OperationFinished(cat_idx, item_idx, result) => {
            let mut log_lines: Vec<String> = Vec::new();
            if let Some(item) = state
                .categories
                .get_mut(cat_idx)
                .and_then(|c| c.items.get_mut(item_idx))
            {
                match result {
                    Ok(cleaning_result) => {
                        let bytes = cleaning_result.total_bytes;
                        item.status = Some(Status::Success(format!(
                            "Cleaned {} across {} item(s)",
                            format_size(bytes),
                            cleaning_result.item_count()
                        )));
                        item.bytes_cleaned = bytes;
                        state.total_bytes_cleaned += bytes;

                        if bytes == 0 {
                            log_lines.push(format!(
                                "\u{2139}\u{fe0f}  {}: nothing to clean (already empty on this platform)",
                                item.name
                            ));
                        } else {
                            log_lines.push(format!(
                                "\u{2705} {}: freed {} across {} item(s)",
                                item.name,
                                format_size(bytes),
                                cleaning_result.item_count()
                            ));
                            for cleaned in &cleaning_result.items {
                                log_lines.push(format!(
                                    "   \u{2192} {} ({})",
                                    cleaned.path_str(),
                                    format_size(cleaned.size)
                                ));
                            }
                        }
                        item.last_result = Some(cleaning_result);
                    }
                    Err(err) => {
                        item.status = Some(Status::Error(err.clone()));
                        log_lines.push(format!("\u{274c} {}: {}", item.name, err));
                    }
                }
            }
            for line in log_lines {
                state.push_log(line);
            }

            state.operations_completed += 1;

            let still_running = state
                .categories
                .iter()
                .flat_map(|c| &c.items)
                .any(|i| matches!(i.status, Some(Status::Pending | Status::Running)));

            if !still_running {
                state.is_running = false;
                cleansys_core::engine::skip::clear_skipped();
                let summary = format!(
                    "Cleaning complete \u{2014} total freed: {}",
                    format_size(state.total_bytes_cleaned)
                );
                state.push_log(format!("\u{1f389} {summary}"));
                crate::platform::notify_completion(&summary);
                // Sizes changed: re-measure so the list shows what is left.
                return begin_scan(state);
            }

            Task::none()
        }
    }
}

/// Gather selected items, either running them immediately or — if any need
/// root and we don't have it yet — showing the appropriate elevation UI
/// first (sudo password dialog on Unix, an "needs Administrator" notice on
/// Windows, since there is no password to type there).
fn run_selected(state: &mut CleanSysGui) -> Task<Message> {
    if state.is_running {
        return Task::none();
    }

    let selected = state.selected_indices();

    if selected.is_empty() {
        state.push_log("No items selected. Please select at least one cleaner.".to_string());
        return Task::none();
    }

    if state.selection_needs_root() {
        state.pending_root_ops = selected;
        if state.supports_sudo_prompt() {
            state.needs_password = true;
        } else {
            state.needs_admin_notice = true;
        }
        return Task::none();
    }

    state.pending_root_ops = selected;
    start_pending_operations(state)
}

/// Run `f` on its own OS thread and await the result, so blocking cleaner
/// work (disk walks, `sudo` commands) never stalls the UI or async executor.
fn blocking(
    f: impl FnOnce() -> anyhow::Result<cleansys_core::CleaningResult> + Send + 'static,
) -> impl std::future::Future<Output = anyhow::Result<cleansys_core::CleaningResult>> {
    let (tx, rx) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    async move {
        rx.await
            .unwrap_or_else(|_| Err(anyhow::anyhow!("worker thread terminated unexpectedly")))
    }
}

/// Stop the running scan: not-yet-started cleaners are skipped, results in flight are
/// dropped, what was measured stays on the board.
/// Switch scanning on/off without a new scan: switched-off cleaners drop their size and
/// sort last, switched-on ones are measured on their own (their result arrives as a normal
/// `ScanItemFinished` of the current scan generation).
fn switch_scan(state: &mut CleanSysGui, cleaners: &[(usize, usize)], on: bool) -> Task<Message> {
    if !on {
        for &(c, i) in cleaners {
            if let Some(it) = state
                .categories
                .get_mut(c)
                .and_then(|cat| cat.items.get_mut(i))
            {
                it.selected = false;
            }
        }
        state.board.switch_off(cleaners);
        return Task::none();
    }
    let todo = state.board.switch_on(cleaners);
    if todo.is_empty() || state.is_running {
        return Task::none(); // a clean is running: everything is measured again when it ends
    }
    measure_alone(state, &todo)
}

/// Measure just these cleaners next to any running scan.
fn measure_alone(state: &mut CleanSysGui, cleaners: &[(usize, usize)]) -> Task<Message> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    type Tx = iced::futures::channel::oneshot::Sender<cleansys_core::ScanInfo>;
    let gen_ = state.scan_gen;
    let want: std::collections::HashSet<(usize, usize)> = cleaners.iter().copied().collect();
    let mut tasks = Vec::new();
    let mut senders: HashMap<(usize, usize), Tx> = HashMap::new();
    for &(cat_idx, item_idx) in cleaners {
        let (tx, rx) = iced::futures::channel::oneshot::channel();
        senders.insert((cat_idx, item_idx), tx);
        tasks.push(Task::perform(
            async move { rx.await.ok() },
            move |info| match info {
                Some(info) => Message::ScanItemFinished(gen_, cat_idx, item_idx, info),
                None => Message::ScanStopped,
            },
        ));
    }
    let senders = Arc::new(Mutex::new(senders));
    let handle = cleansys_core::spawn_scan_filtered(
        &state.categories,
        |ci, ii, _| want.contains(&(ci, ii)),
        move |ci, ii, info| {
            if let Some(tx) = senders
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&(ci, ii))
            {
                let _ = tx.send(info);
            }
            true
        },
    );
    state.extra_scans.push(handle);
    Task::batch(tasks)
}

fn stop_scan(state: &mut CleanSysGui) {
    if let Some(h) = state.scan_handle.take() {
        h.cancel();
    }
    for h in state.extra_scans.drain(..) {
        h.cancel();
    }
    state.scan_gen += 1;
    state.board.cancel();
}

/// Measure every cleaner the user did not opt out of in the background (read-only
/// previews), through the shared core scan so the GUI scans exactly like the TUI and web
/// front-ends. A scan already running is replaced. Every scan starts with nothing
/// ticked, so the user picks from the fresh sizes.
fn start_scan(state: &mut CleanSysGui) -> Task<Message> {
    if state.is_running {
        return Task::none();
    }
    // A new scan clears the "freed" info of the previous clean.
    state.total_bytes_cleaned = 0;
    state.operations_total = 0;
    state.operations_completed = 0;
    for cat in &mut state.categories {
        for item in &mut cat.items {
            item.bytes_cleaned = 0;
            item.status = None;
        }
    }
    begin_scan(state)
}

/// Scan without clearing the last clean's result (used right after a clean).
fn begin_scan(state: &mut CleanSysGui) -> Task<Message> {
    stop_scan(state);
    cleansys_core::scope::set_all_selected(&mut state.categories, false, true);
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    type Tx = iced::futures::channel::oneshot::Sender<cleansys_core::ScanInfo>;
    let gen_ = state.scan_gen;
    let off = cleansys_core::disabled_positions(&state.categories, &state.disabled_cleaners);
    let mut tasks = Vec::new();
    let mut senders: HashMap<(usize, usize), Tx> = HashMap::new();
    for (cat_idx, cat) in state.categories.iter().enumerate() {
        for item_idx in 0..cat.items.len() {
            if off.contains(&(cat_idx, item_idx)) {
                continue;
            }
            let (tx, rx) = iced::futures::channel::oneshot::channel();
            senders.insert((cat_idx, item_idx), tx);
            tasks.push(Task::perform(
                // A dropped sender = the scan was stopped: report nothing.
                async move { rx.await.ok() },
                move |info| match info {
                    Some(info) => Message::ScanItemFinished(gen_, cat_idx, item_idx, info),
                    None => Message::ScanStopped,
                },
            ));
        }
    }
    let senders = Arc::new(Mutex::new(senders));
    let handle = cleansys_core::spawn_scan_filtered(
        &state.categories,
        |ci, ii, _| !off.contains(&(ci, ii)),
        move |ci, ii, info| {
            if let Some(tx) = senders
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&(ci, ii))
            {
                let _ = tx.send(info);
            }
            true
        },
    );
    state.board.start_with(handle.total, off);
    state.scan_handle = Some(handle);
    Task::batch(tasks)
}

/// Spawn background tasks for every operation in `pending_root_ops`.
fn start_pending_operations(state: &mut CleanSysGui) -> Task<Message> {
    let ops = std::mem::take(&mut state.pending_root_ops);
    if ops.is_empty() {
        return Task::none();
    }

    // Don't wait for the scan: stop it, keep the sizes found so far, and measure again
    // automatically when the clean is done.
    stop_scan(state);
    state.is_running = true;
    state.show_log = true;
    state.total_bytes_cleaned = 0;
    state.operations_total = ops.len();
    state.operations_completed = 0;
    state.mark_selected_pending();
    // Paths unticked in the details view are left alone by this run.
    cleansys_core::engine::skip::set_skipped(state.board.skipped_paths());

    let mut tasks = Vec::with_capacity(ops.len());
    for (cat_idx, item_idx) in ops {
        let Some(item) = state
            .categories
            .get_mut(cat_idx)
            .and_then(|c| c.items.get_mut(item_idx))
        else {
            continue;
        };
        item.status = Some(Status::Running);
        let function = item.function.clone();
        let name = item.name.clone();
        state.push_log(format!("\u{1f504} Running: {name}"));

        tasks.push(Task::perform(
            blocking(move || function(RunOptions::execute().with_skips())),
            move |result| {
                Message::OperationFinished(cat_idx, item_idx, result.map_err(|e| e.to_string()))
            },
        ));
    }

    Task::batch(tasks)
}

/// Resolve after `d` without needing an async runtime (a short-lived thread sleeps).
async fn delay(d: std::time::Duration) {
    let (tx, rx) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        std::thread::sleep(d);
        let _ = tx.send(());
    });
    let _ = rx.await;
}

/// Resize the window to `target` (clamped), leaving full screen first if needed.
fn resize_window(state: &mut CleanSysGui, target: (f32, f32)) -> Task<Message> {
    let (w, h) = crate::window::clamp_size(target);
    log::debug!("resizing window to {w}x{h}");
    let was_fullscreen = std::mem::take(&mut state.fullscreen);
    state.window_size = (w, h);
    let size = iced::Size::new(w, h);
    iced::window::latest().and_then(move |id| {
        let resize = iced::window::resize(id, size);
        if was_fullscreen {
            iced::window::set_mode(id, iced::window::Mode::Windowed).chain(resize)
        } else {
            resize
        }
    })
}

/// Kick off a preview (dry-run) of every selected cleaner: measures real
/// sizes/paths without deleting anything or invoking any mutating command.
fn request_preview(state: &mut CleanSysGui) -> Task<Message> {
    if state.previewing || state.is_running {
        return Task::none();
    }

    let selected = state.selected_indices();
    if selected.is_empty() {
        state.push_log("No items selected. Please select at least one cleaner.".to_string());
        return Task::none();
    }

    state.previewing = true;
    cleansys_core::engine::skip::set_skipped(state.board.skipped_paths());
    state.preview_results.clear();
    state.operations_total = selected.len();
    state.operations_completed = 0;
    state.push_log(format!(
        "\u{1f50d} Previewing {} cleaner(s)\u{2026}",
        selected.len()
    ));

    let mut tasks = Vec::with_capacity(selected.len());
    for (cat_idx, item_idx) in selected {
        let Some(item) = state
            .categories
            .get(cat_idx)
            .and_then(|c| c.items.get(item_idx))
        else {
            continue;
        };
        let function = item.function.clone();

        tasks.push(Task::perform(
            blocking(move || function(RunOptions::preview().with_skips())),
            move |result| {
                Message::PreviewFinished(cat_idx, item_idx, result.map_err(|e| e.to_string()))
            },
        ));
    }

    Task::batch(tasks)
}

/// `Esc`: close the dialog on top (in the order they are drawn), else stop the scan,
/// else clear the search. A running clean is cancelled from its own button, never by Esc.
fn escape(state: &mut CleanSysGui) -> Task<Message> {
    if state.needs_password {
        return update(state, Message::PasswordCancel);
    }
    if state.needs_admin_notice {
        return update(state, Message::AdminNoticeAcknowledged);
    }
    if state.confirm_run_pending {
        return update(state, Message::CancelRunRequest);
    }
    if state.schedule_open {
        return if state.schedule_editing {
            update(state, Message::ScheduleBack)
        } else {
            update(state, Message::CloseSchedule)
        };
    }
    if let Some(p) = state.machines.as_mut() {
        if p.pending.is_some() {
            p.cancel();
            return Task::none();
        }
        return update(state, Message::CloseMachines);
    }
    if let Some(b) = state.usage.as_mut() {
        if b.pending.is_some() {
            b.cancel_delete();
            return Task::none();
        }
        return update(state, Message::CloseUsage);
    }
    if state.overview_open {
        return update(state, Message::CloseOverview);
    }
    if state.settings_open {
        return update(state, Message::CloseSettings);
    }
    if state.preview_open {
        return update(state, Message::ClosePreview);
    }
    if state.board.is_scanning() {
        return update(state, Message::StopScan);
    }
    if !state.search.is_empty() {
        return update(state, Message::ClearSearch);
    }
    Task::none()
}

/// A key in the disk usage browser; ignored when it is closed or covered by a dialog.
fn usage_key(state: &mut CleanSysGui, k: crate::keys::UsageKey) -> Task<Message> {
    use crate::keys::UsageKey as K;
    if state.needs_password || state.confirm_run_pending || state.schedule_open {
        return Task::none();
    }
    let Some(b) = state.usage.as_mut() else {
        return Task::none();
    };
    if b.pending.is_some() {
        return match k {
            K::Enter | K::Yes => update(state, Message::UsageConfirm),
            K::No => update(state, Message::UsageCancel),
            K::TogglePermanent => update(state, Message::UsageTogglePermanent),
            _ => Task::none(),
        };
    }
    match k {
        K::Up | K::Down => {
            b.move_cursor(if k == K::Up { -1 } else { 1 });
            let len = b.children().len();
            #[allow(clippy::cast_precision_loss)] // a row index, far below 2^24
            let y = if len > 1 {
                b.cursor as f32 / (len - 1) as f32
            } else {
                0.0
            };
            iced::widget::operation::snap_to(
                crate::view::USAGE_LIST_ID,
                iced::widget::scrollable::RelativeOffset { x: 0.0, y },
            )
        }
        K::Enter => {
            b.descend();
            Task::none()
        }
        K::Back => {
            b.ascend();
            Task::none()
        }
        K::Delete if !state.usage_deleting => {
            b.request_delete();
            Task::none()
        }
        _ => Task::none(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::CleanSysGui;

    fn usage_state(dir: &std::path::Path) -> CleanSysGui {
        let mut state = CleanSysGui::new();
        state.usage = Some(cleansys_core::engine::usage::Browser::open(
            dir.to_path_buf(),
        ));
        for _ in 0..2000 {
            let _ = update(&mut state, Message::AnimationTick);
            if !state.usage.as_ref().unwrap().measuring() {
                return state;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("measuring never finished");
    }

    #[test]
    fn escape_closes_the_top_dialog_first_then_stops_the_scan_then_clears_search() {
        let mut state = CleanSysGui::new();
        state.search = "gradle".into();
        state.overview_open = true;
        state.settings_open = true;
        let _ = update(&mut state, Message::Escape);
        assert!(
            !state.overview_open && state.settings_open,
            "the one drawn on top"
        );
        let _ = update(&mut state, Message::Escape);
        assert!(!state.settings_open);
        let _ = update(&mut state, Message::ScanAll);
        if state.board.is_scanning() {
            let _ = update(&mut state, Message::Escape);
            assert!(!state.board.is_scanning(), "then the scan stops");
            assert_eq!(state.search, "gradle", "the search is kept meanwhile");
        }
        let _ = update(&mut state, Message::Escape);
        assert!(state.search.is_empty(), "last, the search is cleared");
        let _ = update(&mut state, Message::Escape); // nothing left: harmless
    }

    #[test]
    fn escape_in_the_schedule_editor_goes_back_to_the_list_first() {
        let mut state = CleanSysGui::new();
        state.schedule_open = true;
        state.schedule_editing = true;
        let _ = update(&mut state, Message::Escape);
        // Back to the list — or closed, when there are no schedules to list.
        assert!(!state.schedule_editing);
        if state.schedule_open {
            let _ = update(&mut state, Message::Escape);
        }
        assert!(!state.schedule_open);
    }

    #[test]
    fn usage_keys_move_open_go_up_and_delete_with_confirmation() {
        use crate::keys::UsageKey as K;
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("big")).unwrap();
        std::fs::write(d.path().join("big/f"), vec![0u8; 90_000]).unwrap();
        std::fs::write(d.path().join("small"), vec![0u8; 1_000]).unwrap();
        let mut state = usage_state(d.path());
        // Keys with the browser closed do nothing.
        let mut closed = CleanSysGui::new();
        let _ = update(&mut closed, Message::UsageKey(K::Delete));
        assert!(closed.usage.is_none());

        let _ = update(&mut state, Message::UsageKey(K::Down));
        assert_eq!(state.usage.as_ref().unwrap().cursor, 1);
        let _ = update(&mut state, Message::UsageKey(K::Up));
        assert_eq!(state.usage.as_ref().unwrap().cursor, 0);
        let _ = update(&mut state, Message::UsageKey(K::Enter));
        assert!(state.usage.as_ref().unwrap().path.ends_with("big"));
        let _ = update(&mut state, Message::UsageKey(K::Back));
        assert_eq!(state.usage.as_ref().unwrap().path, d.path());

        // ⌦ asks; n cancels; Esc cancels the question before it closes the browser.
        let _ = update(&mut state, Message::UsageKey(K::Delete));
        assert!(state.usage.as_ref().unwrap().pending.is_some());
        let _ = update(&mut state, Message::UsageKey(K::No));
        assert!(state.usage.as_ref().unwrap().pending.is_none());
        let _ = update(&mut state, Message::UsageKey(K::Delete));
        let _ = update(&mut state, Message::Escape);
        assert!(state.usage.as_ref().is_some_and(|b| b.pending.is_none()));
        // Arrows don't move while a delete is asked; p switches to permanent; y confirms.
        let _ = update(&mut state, Message::UsageKey(K::Delete));
        let _ = update(&mut state, Message::UsageKey(K::Down));
        assert_eq!(state.usage.as_ref().unwrap().cursor, 0);
        if cleansys_core::engine::trash::TRASH_SUPPORTED {
            let _ = update(&mut state, Message::UsageKey(K::TogglePermanent));
        }
        assert_eq!(
            state.usage.as_ref().unwrap().pending.as_ref().unwrap().mode,
            cleansys_core::engine::trash::Mode::Permanent
        );
        let _ = update(&mut state, Message::UsageKey(K::Yes));
        assert!(
            state.usage_deleting,
            "confirmed: the delete runs on a worker"
        );
        // Esc doesn't close the browser while it deletes.
        let _ = update(&mut state, Message::Escape);
        assert!(state.usage.is_some());
    }

    #[test]
    fn the_machines_screen_scans_confirms_before_cleaning_and_escape_unwinds_it() {
        let mut demo = cleansys_fleet::demo::demo();
        assert!(demo.settle());
        let mut state = CleanSysGui::new();
        state.machines = Some(demo.take_panel());
        assert!(state.is_animating(), "live while open");
        let ask = |state: &CleanSysGui| state.machines.as_ref().unwrap().pending.clone();
        // Poll the state's own panel (the demo's was handed over).
        let wait = |state: &CleanSysGui, ok: &dyn Fn(&cleansys_fleet::panel::Panel) -> bool| {
            let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while std::time::Instant::now() < end && !ok(state.machines.as_ref().unwrap()) {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            assert!(ok(state.machines.as_ref().unwrap()), "timed out");
        };

        let _ = update(&mut state, Message::MachinesRefresh);
        let _ = update(&mut state, Message::MachinesSelect(1));
        assert_eq!(state.machines.as_ref().unwrap().cursor, 1);
        let _ = update(&mut state, Message::MachinesSelect(99));
        assert_eq!(
            state.machines.as_ref().unwrap().cursor,
            1,
            "out of range is ignored"
        );

        // A scan deletes nothing.
        let _ = update(&mut state, Message::MachinesScan);
        // Another machine can finish first; wait for the cleanable laptop itself to be idle.
        wait(&state, &|p| {
            p.snapshot().machines.iter().any(|m| {
                m.name == "laptop"
                    && m.busy.is_none()
                    && matches!(
                        &m.last,
                        Some((
                            cleansys_fleet::client::Kind::Scan,
                            cleansys_fleet::client::Outcome::Report(_)
                        ))
                    )
            })
        });
        assert_eq!(
            demo.laptop.cleans.load(std::sync::atomic::Ordering::SeqCst),
            0
        );

        // Clean asks first; Esc cancels the question before it closes the screen.
        let _ = update(&mut state, Message::MachinesClean);
        assert_eq!(ask(&state).unwrap().machines, ["laptop"]);
        let _ = update(&mut state, Message::Escape);
        assert!(ask(&state).is_none() && state.machines.is_some());
        assert_eq!(
            demo.laptop.cleans.load(std::sync::atomic::Ordering::SeqCst),
            0
        );

        // Yes: it runs on the laptop only.
        let _ = update(&mut state, Message::MachinesClean);
        let _ = update(&mut state, Message::MachinesConfirm);
        wait(&state, &|p| p.totals().1 > 0);
        assert_eq!(
            demo.laptop.cleans.load(std::sync::atomic::Ordering::SeqCst),
            1
        );
        assert_eq!(demo.nas.cleans.load(std::sync::atomic::Ordering::SeqCst), 0);
        let _ = update(&mut state, Message::MachinesCancel); // nothing pending: harmless

        // Esc closes the screen, and nothing keeps ticking once it is closed.
        let _ = update(&mut state, Message::Escape);
        assert!(state.machines.is_none() && !state.is_animating());
        let _ = update(&mut state, Message::MachinesScan); // closed: ignored
        let _ = update(&mut state, Message::OpenMachines);
        assert!(state.machines.is_some());
        let _ = update(&mut state, Message::CloseMachines);
        assert!(state.machines.is_none());
    }

    #[test]
    fn simple_toggles_and_text_fields_change_exactly_their_own_state() {
        let mut state = CleanSysGui::new();
        let _ = update(&mut state, Message::SearchChanged("gradle".into()));
        assert_eq!(state.search, "gradle");
        let _ = update(&mut state, Message::ClearSearch);
        assert!(state.search.is_empty());
        let (hide, apps, confirm, log) = (
            state.hide_empty,
            state.detect_apps,
            state.confirm_before_run,
            state.show_log,
        );
        let _ = update(&mut state, Message::ToggleHideEmpty);
        let _ = update(&mut state, Message::ToggleDetectApps);
        let _ = update(&mut state, Message::ToggleConfirm);
        let _ = update(&mut state, Message::ToggleLog);
        assert_eq!(
            (
                state.hide_empty,
                state.detect_apps,
                state.confirm_before_run,
                state.show_log
            ),
            (!hide, !apps, !confirm, !log)
        );
        for m in [
            Message::ToggleHideEmpty,
            Message::ToggleDetectApps,
            Message::ToggleConfirm,
            Message::ToggleLog,
        ] {
            let _ = update(&mut state, m);
        }
        assert_eq!(
            (
                state.hide_empty,
                state.detect_apps,
                state.confirm_before_run,
                state.show_log
            ),
            (hide, apps, confirm, log),
            "twice is back"
        );
        let _ = update(&mut state, Message::NewRootChanged("/a".into()));
        let _ = update(&mut state, Message::NewDeepRootChanged("/b".into()));
        let _ = update(&mut state, Message::NewExcludeChanged("*/keep".into()));
        assert_eq!(
            (
                state.new_root.as_str(),
                state.new_deep_root.as_str(),
                state.new_exclude.as_str()
            ),
            ("/a", "/b", "*/keep")
        );
        let _ = update(&mut state, Message::ScanStopped);
    }

    #[test]
    fn folders_and_exclusions_are_added_removed_and_bad_input_is_explained() {
        let d = tempfile::tempdir().unwrap();
        let here = d.path().display().to_string();
        let find = |v: &[String]| v.iter().position(|r| *r == here);
        let mut state = CleanSysGui::new();
        let say = |state: &CleanSysGui| state.settings_message.clone();

        // A folder that exists is added and the field cleared. (Adding the first one also
        // writes out the default folders that were implied.)
        let _ = update(&mut state, Message::NewRootChanged(here.clone()));
        let _ = update(&mut state, Message::AddRoot);
        assert_eq!(say(&state), "Folder added.");
        assert!(state.new_root.is_empty());
        let at = find(&state.engine_cfg.scan_roots).expect("the folder was added");
        // A missing one says why and adds nothing.
        let count = state.engine_cfg.scan_roots.len();
        let _ = update(
            &mut state,
            Message::NewRootChanged("/no/such/folder/anywhere".into()),
        );
        let _ = update(&mut state, Message::AddRoot);
        assert_ne!(say(&state), "Folder added.");
        assert_eq!(state.engine_cfg.scan_roots.len(), count);
        let _ = update(&mut state, Message::RemoveRoot(at));
        assert_eq!(say(&state), "Folder removed.");
        assert!(find(&state.engine_cfg.scan_roots).is_none());
        let _ = update(&mut state, Message::RemoveRoot(9999));
        assert_ne!(say(&state), "Folder removed.");

        let _ = update(&mut state, Message::NewDeepRootChanged(here.clone()));
        let _ = update(&mut state, Message::AddDeepRoot);
        assert_eq!(say(&state), "Deep clean folder added.");
        let deep = find(&state.engine_cfg.deep_roots).expect("the deep folder was added");
        let _ = update(&mut state, Message::RemoveDeepRoot(deep));
        assert_eq!(say(&state), "Deep clean folder removed.");
        assert!(find(&state.engine_cfg.deep_roots).is_none());
        let _ = update(&mut state, Message::RemoveDeepRoot(9999));
        assert_ne!(say(&state), "Deep clean folder removed.");

        let ex = state.engine_cfg.exclude.len();
        let _ = update(&mut state, Message::NewExcludeChanged("*/keep".into()));
        let _ = update(&mut state, Message::AddExclude);
        assert_eq!(say(&state), "Pattern added.");
        assert_eq!(state.engine_cfg.exclude.len(), ex + 1);
        let _ = update(&mut state, Message::RemoveExclude(ex));
        assert_eq!(say(&state), "Pattern removed.");
        let _ = update(&mut state, Message::RemoveExclude(9999));
        assert_ne!(say(&state), "Pattern removed.");
    }

    #[test]
    fn overview_opens_and_closes() {
        let mut state = CleanSysGui::new();
        let _ = update(&mut state, Message::OpenOverview);
        assert!(state.overview_open);
        let _ = update(&mut state, Message::CloseOverview);
        assert!(!state.overview_open);
    }

    #[test]
    fn disk_usage_is_picked_up_on_the_tick_and_browses_down_and_up() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("sub")).unwrap();
        std::fs::write(d.path().join("sub/inner"), vec![0u8; 80_000]).unwrap();
        std::fs::write(d.path().join("loose"), vec![0u8; 5_000]).unwrap();
        let mut state = usage_state(d.path());
        assert!(state.is_animating() || !state.usage.as_ref().unwrap().measuring());
        let b = state.usage.as_ref().unwrap();
        let sub = b.children().iter().position(|c| c.is_dir).unwrap();
        let _ = update(&mut state, Message::UsageOpen(sub));
        assert!(state.usage.as_ref().unwrap().path.ends_with("sub"));
        assert!(state.is_animating(), "a finer measurement is running");
        let _ = update(&mut state, Message::UsageUp);
        assert_eq!(state.usage.as_ref().unwrap().path, d.path());
        let _ = update(&mut state, Message::CloseUsage);
        assert!(state.usage.is_none());
    }

    #[test]
    fn disk_usage_delete_asks_first_runs_off_the_ui_thread_and_reports() {
        use cleansys_core::engine::trash::Mode;
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("victim"), vec![0u8; 40_000]).unwrap();
        let mut state = usage_state(d.path());
        let _ = update(&mut state, Message::UsageDelete(0));
        assert!(
            state.usage.as_ref().unwrap().pending.is_some(),
            "asks first"
        );
        let _ = update(&mut state, Message::UsageCancel);
        assert!(state.usage.as_ref().unwrap().pending.is_none());
        assert!(d.path().join("victim").exists());

        let _ = update(&mut state, Message::UsageDelete(0));
        // Permanent: a test never touches the real trash.
        if cleansys_core::engine::trash::TRASH_SUPPORTED {
            let _ = update(&mut state, Message::UsageTogglePermanent);
        }
        let p = state.usage.as_ref().unwrap().pending.clone().unwrap();
        assert_eq!(p.mode, Mode::Permanent);
        let _ = update(&mut state, Message::UsageConfirm);
        assert!(state.usage_deleting, "the delete runs on a worker");
        assert!(state.usage.as_ref().unwrap().pending.is_none());
        // Closing waits until the delete has reported.
        let _ = update(&mut state, Message::CloseUsage);
        assert!(state.usage.is_some());
        // What the worker reports back:
        let _ = update(&mut state, Message::UsageDeleted(p, Ok(())));
        assert!(!state.usage_deleting);
        let b = state.usage.as_ref().unwrap();
        assert!(b.children().is_empty(), "gone from the list");
        assert!(b.message.as_deref().unwrap().starts_with("Deleted"));
    }

    #[test]
    fn a_locked_out_account_is_reported_as_such_not_as_a_wrong_password() {
        let mut state = CleanSysGui::new();
        state.needs_password = true;
        let why = cleansys_core::AuthFailure::LockedOut.message();
        let _ = update(&mut state, Message::AuthenticationResult(Err(why.clone())));
        assert!(state.needs_password, "the dialog stays open");
        assert_eq!(state.password_error.as_deref(), Some(why.as_str()));
        assert!(!why.contains("Incorrect password"));
    }

    #[test]
    fn toggle_item_flips_selection() {
        let mut state = CleanSysGui::new();
        assert!(!state.categories[0].items[0].selected);

        let _ = update(&mut state, Message::ToggleItem(0, 0));
        assert!(state.categories[0].items[0].selected);

        let _ = update(&mut state, Message::ToggleItem(0, 0));
        assert!(!state.categories[0].items[0].selected);
    }

    #[test]
    fn expand_toggles_and_entry_toggle_flips_the_skip_set() {
        let mut state = CleanSysGui::new();
        let _ = update(&mut state, Message::ToggleExpand(0, 0));
        assert_eq!(state.expanded, vec![(0, 0)]);
        let _ = update(&mut state, Message::ToggleExpand(0, 0));
        assert_eq!(state.expanded, [] as [(usize, usize); 0]);

        assert!(state.board.entry_selected("/x/y"));
        let _ = update(&mut state, Message::ToggleEntry("/x/y".into()));
        assert!(!state.board.entry_selected("/x/y"));
        let _ = update(&mut state, Message::ToggleEntry("/x/y".into()));
        assert!(state.board.entry_selected("/x/y"));
    }

    #[test]
    fn min_age_unchanged_is_a_no_op() {
        let mut state = CleanSysGui::new();
        let same = state.min_age_days;
        let _ = update(&mut state, Message::SetMinAge(same));
        assert_eq!(state.min_age_days, same);
    }

    fn noop_item(state: &mut CleanSysGui) {
        // Never run a real cleaner from a unit test.
        state.categories[0].items[0].function =
            cleansys_core::cleaner_fn(|_| Ok(cleansys_core::CleaningResult::new()));
        state.categories[0].items[0].selected = true;
    }

    #[test]
    fn settings_dialog_opens_closes_and_switches_tabs() {
        use crate::state::SettingsTab;
        let mut state = CleanSysGui::new();
        let _ = update(&mut state, Message::OpenSettings(SettingsTab::About));
        assert!(state.settings_open && state.settings_tab == SettingsTab::About);
        let _ = update(
            &mut state,
            Message::SettingsTabSelected(SettingsTab::Settings),
        );
        assert_eq!(state.settings_tab, SettingsTab::Settings);
        let _ = update(&mut state, Message::CloseSettings);
        assert!(!state.settings_open);
    }

    #[test]
    fn settings_dialog_does_not_open_while_cleaning() {
        use crate::state::SettingsTab;
        let mut state = CleanSysGui::new();
        state.is_running = true;
        let _ = update(&mut state, Message::OpenSettings(SettingsTab::Settings));
        assert!(!state.settings_open);
    }

    #[test]
    fn folders_and_patterns_are_validated_added_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_string_lossy().into_owned();
        let mut state = CleanSysGui::new();
        state.engine_cfg.scan_roots = vec!["/work/a".into()];
        state.engine_cfg.exclude.clear();

        let _ = update(
            &mut state,
            Message::NewRootChanged("/not/a/real/dir".into()),
        );
        let _ = update(&mut state, Message::AddRoot);
        assert_eq!(state.engine_cfg.scan_roots.len(), 1);
        assert_ne!(state.settings_message, "");

        let _ = update(&mut state, Message::NewRootChanged(path.clone()));
        let _ = update(&mut state, Message::AddRoot);
        assert_eq!(
            state.engine_cfg.scan_roots,
            vec!["/work/a".to_string(), path]
        );
        assert!(state.new_root.is_empty(), "field clears after adding");
        let _ = update(&mut state, Message::RemoveRoot(0));
        assert_eq!(state.engine_cfg.scan_roots.len(), 1);

        let _ = update(&mut state, Message::NewExcludeChanged("~/keep/**".into()));
        let _ = update(&mut state, Message::AddExclude);
        assert_eq!(state.engine_cfg.exclude, vec!["~/keep/**".to_string()]);
        let _ = update(&mut state, Message::NewExcludeChanged("[".into()));
        let _ = update(&mut state, Message::AddExclude);
        assert_eq!(state.engine_cfg.exclude.len(), 1, "invalid glob refused");
        let _ = update(&mut state, Message::RemoveExclude(0));
        assert_eq!(state.engine_cfg.exclude, [] as [std::string::String; 0]);
    }

    #[test]
    fn scan_depth_changes_the_working_config() {
        let mut state = CleanSysGui::new();
        state.engine_cfg.max_depth = 6;
        let _ = update(&mut state, Message::SetMaxDepth(8));
        assert_eq!(state.engine_cfg.max_depth, 8);
    }

    #[test]
    fn ask_before_cleaning_controls_the_confirmation_dialog() {
        let mut state = CleanSysGui::new();
        noop_item(&mut state);
        assert!(state.confirm_before_run, "on by default");
        let _ = update(&mut state, Message::RequestRun);
        assert!(state.confirm_run_pending && !state.is_running);

        // Switch it off: Run goes straight to cleaning.
        let mut state = CleanSysGui::new();
        noop_item(&mut state);
        let _ = update(&mut state, Message::ToggleConfirm);
        assert!(!state.confirm_before_run);
        let _ = update(&mut state, Message::RequestRun);
        assert!(!state.confirm_run_pending);
        assert!(state.is_running);
    }

    #[test]
    fn preferences_round_trip_through_current_settings() {
        let mut state = CleanSysGui::new();
        state.hide_empty = false;
        state.confirm_before_run = false;
        state.detect_apps = false;
        let s = state.current_settings();
        assert!(!s.hide_empty() && !s.confirm_before_run() && !s.detect_app_caches());
    }

    #[test]
    fn window_presets_scale_and_reset_update_the_tracked_size() {
        use crate::window::{DEFAULT_SIZE, GROW_FACTOR, MIN_SIZE, WindowPreset};
        let mut state = CleanSysGui::new();
        let _ = update(&mut state, Message::WindowPreset(WindowPreset::Compact));
        assert_eq!(state.window_size, WindowPreset::Compact.size());
        let before = state.window_size;
        let _ = update(&mut state, Message::WindowScale(GROW_FACTOR));
        assert!(state.window_size.0 > before.0 && state.window_size.1 > before.1);
        // Shrinking far below the minimum stops at the minimum.
        for _ in 0..30 {
            let _ = update(&mut state, Message::WindowScale(1.0 / GROW_FACTOR));
        }
        assert_eq!(state.window_size, MIN_SIZE);
        let _ = update(&mut state, Message::WindowReset);
        assert_eq!(state.window_size, DEFAULT_SIZE);
    }

    #[test]
    fn fullscreen_toggles_and_resizing_leaves_it() {
        use crate::window::WindowPreset;
        let mut state = CleanSysGui::new();
        assert!(!state.fullscreen);
        let _ = update(&mut state, Message::ToggleFullscreen);
        assert!(state.fullscreen);
        let _ = update(&mut state, Message::ToggleFullscreen);
        assert!(!state.fullscreen);
        let _ = update(&mut state, Message::ToggleFullscreen);
        let _ = update(&mut state, Message::WindowPreset(WindowPreset::Medium));
        assert!(!state.fullscreen, "picking a size leaves full screen");
    }

    #[test]
    fn resize_events_track_the_size_and_save_only_real_changes() {
        let mut state = CleanSysGui::new();
        state.saved_window_size = Some((1180, 780));
        let _ = update(&mut state, Message::WindowResized(1180.0, 780.0));
        assert!(!state.window_dirty, "same as saved: nothing to write");
        let _ = update(&mut state, Message::WindowResized(900.4, 700.0));
        assert_eq!(state.window_size, (900.4, 700.0));
        assert!(state.window_dirty);
        let _ = update(&mut state, Message::SaveWindowSize);
        assert!(!state.window_dirty);
        assert_eq!(state.saved_window_size, Some((900, 700)));
        // The persisted settings carry it.
        assert_eq!(state.current_settings().window_size, Some((900, 700)));
    }

    #[test]
    fn full_screen_size_is_never_saved() {
        let mut state = CleanSysGui::new();
        state.saved_window_size = Some((1180, 780));
        let _ = update(&mut state, Message::ToggleFullscreen);
        let _ = update(&mut state, Message::WindowResized(2560.0, 1440.0));
        let _ = update(&mut state, Message::SaveWindowSize);
        assert_eq!(state.saved_window_size, Some((1180, 780)));
    }

    #[test]
    fn animation_ticks_advance_and_only_run_while_something_is_in_progress() {
        let mut state = CleanSysGui::new();
        assert!(!state.is_animating(), "an idle window needs no animation");
        let before = state.anim_tick;
        let _ = update(&mut state, Message::AnimationTick);
        assert_eq!(state.anim_tick, before.wrapping_add(1));
        state.anim_tick = u32::MAX;
        let _ = update(&mut state, Message::AnimationTick);
        assert_eq!(state.anim_tick, 0, "wraps instead of overflowing");

        state.is_running = true;
        assert!(state.is_animating());
        state.is_running = false;
        state.previewing = true;
        assert!(state.is_animating());
        state.previewing = false;
        state.board.start(3);
        assert!(state.is_animating(), "scanning animates too");
    }

    #[test]
    fn dragging_the_activity_panel_edge_up_makes_it_taller_and_down_shorter() {
        use crate::state::{LOG_DEFAULT_HEIGHT, LOG_MIN_HEIGHT};
        let mut state = CleanSysGui::new();
        state.window_size = (1180.0, 780.0);
        assert_eq!(state.log_height, LOG_DEFAULT_HEIGHT);

        let _ = update(&mut state, Message::LogDragStart);
        assert!(state.log_drag.is_some());
        // The first move only records where the cursor is.
        let _ = update(&mut state, Message::LogDragMoved(500.0));
        assert_eq!(state.log_height, LOG_DEFAULT_HEIGHT);
        // 80 px up: taller by 80.
        let _ = update(&mut state, Message::LogDragMoved(420.0));
        assert_eq!(state.log_height, LOG_DEFAULT_HEIGHT + 80.0);
        // Far down: stops at the minimum.
        let _ = update(&mut state, Message::LogDragMoved(900.0));
        assert_eq!(state.log_height, LOG_MIN_HEIGHT);
        // Far up: stops at 70% of the window.
        let _ = update(&mut state, Message::LogDragMoved(-5000.0));
        assert_eq!(state.log_height, (780.0f32 * 0.7).round());

        let _ = update(&mut state, Message::LogDragEnd);
        assert!(state.log_drag.is_none());
        // Moves after the release are ignored.
        let h = state.log_height;
        let _ = update(&mut state, Message::LogDragMoved(0.0));
        assert_eq!(state.log_height, h);
        // ...and the height is part of the persisted settings.
        assert_eq!(state.current_settings().log_height, Some(h as u32));
    }

    #[test]
    fn a_release_without_a_drag_is_a_no_op() {
        let mut state = CleanSysGui::new();
        let h = state.log_height;
        let _ = update(&mut state, Message::LogDragEnd);
        assert_eq!(state.log_height, h);
    }

    #[test]
    fn clear_log_empties_the_activity_log() {
        let mut state = CleanSysGui::new();
        state.push_log("something happened");
        assert_ne!(state.logs, [] as [std::string::String; 0]);
        let _ = update(&mut state, Message::ClearLog);
        assert_eq!(state.logs, [] as [std::string::String; 0]);
    }

    fn first_index(state: &CleanSysGui, root: bool) -> usize {
        state
            .categories
            .iter()
            .position(|c| crate::view::scope_is_root_category(c) == root)
            .expect("a category of that kind")
    }

    #[test]
    fn authenticating_with_sudo_does_not_turn_the_badge_to_root_for_good() {
        // Regression: after the sudo dialog succeeded the app set `is_root = true`, so the
        // header kept saying ROOT even when the user switched back to the user cleaners.
        let mut state = CleanSysGui::new();
        state.is_root = false;
        let user = first_index(&state, false);
        let root = first_index(&state, true);
        state.active_tab = root;
        assert!(
            crate::view::scope_is_root(&state),
            "ROOT while a system category is open"
        );

        let _ = update(&mut state, Message::AuthenticationResult(Ok(())));
        assert!(
            state.sudo_ok && !state.is_root,
            "authenticated, but the process is not root"
        );
        assert!(state.can_run_root());

        let _ = update(&mut state, Message::SwitchCategoryTab(user));
        assert!(
            !crate::view::scope_is_root(&state),
            "back on a user category the badge must say USER"
        );
        let _ = update(&mut state, Message::SwitchCategoryTab(root));
        assert!(crate::view::scope_is_root(&state));
    }

    #[test]
    fn badge_follows_the_open_category_and_the_search_box() {
        let mut state = CleanSysGui::new();
        state.is_root = false;
        let user = first_index(&state, false);
        let root = first_index(&state, true);
        state.active_tab = user;
        assert!(!crate::view::scope_is_root(&state));
        state.active_tab = root;
        assert!(crate::view::scope_is_root(&state));
        // A search spans every category, so it is not "the root section".
        state.search = "log".into();
        assert!(!crate::view::scope_is_root(&state));
        // A process that really runs as root always says ROOT.
        state.is_root = true;
        state.active_tab = user;
        assert!(crate::view::scope_is_root(&state));
    }

    #[test]
    fn selecting_root_cleaners_asks_for_sudo_until_authenticated() {
        let mut state = CleanSysGui::new();
        state.is_root = false;
        let root = first_index(&state, true);
        let item = state.categories[root]
            .items
            .iter()
            .position(|i| i.requires_root)
            .expect("a root cleaner");
        state.categories[root].items[item].selected = true;
        assert!(state.selection_needs_root());
        let _ = update(
            &mut state,
            Message::AuthenticationResult(Err("Incorrect password. Please try again.".into())),
        );
        assert!(
            !state.sudo_ok && state.selection_needs_root(),
            "a wrong password changes nothing"
        );
        let _ = update(&mut state, Message::AuthenticationResult(Ok(())));
        assert!(!state.selection_needs_root());
    }

    #[test]
    fn open_url_refuses_anything_but_web_links() {
        let mut state = CleanSysGui::new();
        let _ = update(&mut state, Message::OpenUrl("file:///etc/passwd".into()));
        assert!(state.settings_message.contains("Could not open"));
    }

    #[test]
    fn toggle_item_out_of_range_is_a_no_op() {
        let mut state = CleanSysGui::new();
        // Should not panic.
        let _ = update(&mut state, Message::ToggleItem(99, 99));
    }

    #[test]
    fn select_all_and_deselect_all_category() {
        let mut state = CleanSysGui::new();
        let _ = update(&mut state, Message::SelectAllCategory(0));
        assert!(state.categories[0].items.iter().all(|i| i.selected));

        let _ = update(&mut state, Message::DeselectAllCategory(0));
        assert!(state.categories[0].items.iter().all(|i| !i.selected));
    }

    #[test]
    fn starts_with_nothing_ticked() {
        let state = CleanSysGui::new();
        assert!(
            state
                .categories
                .iter()
                .all(|c| c.items.iter().all(|i| !i.selected))
        );
    }

    #[test]
    fn scan_all_unticks_every_cleaner() {
        let mut state = CleanSysGui::new();
        for category in &mut state.categories {
            for item in &mut category.items {
                item.selected = true;
            }
        }
        let _ = update(&mut state, Message::ScanAll);
        stop_scan(&mut state);
        assert!(
            state
                .categories
                .iter()
                .all(|c| c.items.iter().all(|i| !i.selected))
        );
    }

    #[test]
    fn deselect_all_everywhere_clears_every_category() {
        let mut state = CleanSysGui::new();
        for category in &mut state.categories {
            for item in &mut category.items {
                item.selected = true;
            }
        }

        let _ = update(&mut state, Message::DeselectAllEverywhere);
        assert!(
            state
                .categories
                .iter()
                .all(|c| c.items.iter().all(|i| !i.selected))
        );
    }

    #[test]
    fn switch_category_tab_updates_active_tab() {
        let mut state = CleanSysGui::new();
        assert_eq!(state.active_tab, 0);
        let _ = update(&mut state, Message::SwitchCategoryTab(1));
        assert_eq!(state.active_tab, 1);
    }

    #[test]
    fn switch_category_tab_ignores_out_of_range_index() {
        let mut state = CleanSysGui::new();
        let _ = update(&mut state, Message::SwitchCategoryTab(99));
        assert_eq!(state.active_tab, 0);
    }

    #[test]
    fn theme_changed_updates_theme_index() {
        let mut state = CleanSysGui::new();
        let target = cleansys_core::theme_index_by_name("Nord");
        let _ = update(&mut state, Message::ThemeChanged(target));
        assert_eq!(state.theme_index, target);
        assert_eq!(state.current_theme_name(), "Nord");
    }

    #[test]
    fn picking_a_theme_beyond_the_curated_set_works() {
        let mut state = CleanSysGui::new();
        let pip = cleansys_core::theme_index_by_name("Pip Boy");
        assert!(pip >= cleansys_core::CURATED_THEME_COUNT);
        let _ = update(&mut state, Message::ThemeChanged(pip));
        assert!(!state.follow_system);
        assert_eq!(state.theme_index, pip);
        let _ = crate::theme::iced_theme_for(state.theme_index);
    }

    #[test]
    fn theme_changed_to_system_follows_and_picking_preset_stops() {
        let mut state = CleanSysGui::new();
        let _ = update(
            &mut state,
            Message::ThemeChanged(cleansys_core::theme_count()),
        );
        assert!(state.follow_system);
        assert!(state.theme_index < cleansys_core::theme_count());
        let nord = cleansys_core::theme_index_by_name("Nord");
        let _ = update(&mut state, Message::ThemeChanged(nord));
        assert!(!state.follow_system);
        assert_eq!(state.theme_index, nord);
    }

    #[test]
    fn system_tick_only_changes_theme_when_following() {
        let mut state = CleanSysGui::new();
        state.follow_system = false;
        state.theme_index = 9;
        let _ = update(&mut state, Message::SystemThemeTick);
        assert_eq!(state.theme_index, 9);
        state.follow_system = true;
        let _ = update(&mut state, Message::SystemThemeTick);
        assert_eq!(
            state.theme_index,
            cleansys_core::current_system_theme_index()
        );
    }

    #[test]
    fn theme_changed_ignores_out_of_range_index() {
        let mut state = CleanSysGui::new();
        let before = state.theme_index;
        let _ = update(&mut state, Message::ThemeChanged(999_999));
        assert_eq!(state.theme_index, before);
    }

    #[test]
    fn clear_log_empties_logs() {
        let mut state = CleanSysGui::new();
        state.push_log("hello");
        let _ = update(&mut state, Message::ClearLog);
        assert_eq!(state.logs, [] as [std::string::String; 0]);
    }

    #[test]
    fn request_run_with_nothing_selected_logs_message_and_does_not_confirm() {
        let mut state = CleanSysGui::new();
        let _ = update(&mut state, Message::RequestRun);
        assert!(!state.confirm_run_pending);
        assert!(!state.is_running);
        assert!(state.logs.iter().any(|l| l.contains("No items selected")));
    }

    #[test]
    fn request_run_with_selection_shows_confirmation_dialog() {
        let mut state = CleanSysGui::new();
        state.categories[0].items[0].selected = true;
        let _ = update(&mut state, Message::RequestRun);
        assert!(state.confirm_run_pending);
        assert!(!state.is_running);
    }

    #[test]
    fn cancel_run_request_hides_confirmation_dialog() {
        let mut state = CleanSysGui::new();
        state.categories[0].items[0].selected = true;
        let _ = update(&mut state, Message::RequestRun);
        let _ = update(&mut state, Message::CancelRunRequest);
        assert!(!state.confirm_run_pending);
        assert!(!state.is_running);
    }

    #[test]
    fn confirm_run_with_user_only_selection_starts_immediately() {
        let mut state = CleanSysGui::new();
        state.categories[0].items[0].selected = true;
        let _ = update(&mut state, Message::RequestRun);
        let _ = update(&mut state, Message::ConfirmRun);

        assert!(!state.confirm_run_pending);
        assert!(state.is_running);
        assert!(!state.needs_password);
        assert!(matches!(
            state.categories[0].items[0].status,
            Some(Status::Running)
        ));
    }

    fn first_root_required_item(state: &CleanSysGui) -> (usize, usize) {
        for (ci, category) in state.categories.iter().enumerate() {
            for (ii, item) in category.items.iter().enumerate() {
                if item.requires_root {
                    return (ci, ii);
                }
            }
        }
        panic!("expected at least one root-requiring cleaner on this platform");
    }

    #[test]
    fn confirm_run_with_root_item_shows_elevation_ui_when_not_root() {
        let mut state = CleanSysGui::new();
        state.is_root = false;
        let (ci, ii) = first_root_required_item(&state);
        state.categories[ci].items[ii].selected = true;

        let _ = update(&mut state, Message::ConfirmRun);

        assert!(!state.is_running);
        if state.supports_sudo_prompt() {
            assert!(state.needs_password);
        } else {
            assert!(state.needs_admin_notice);
        }
        assert_eq!(state.pending_root_ops, vec![(ci, ii)]);
    }

    #[test]
    fn confirm_run_with_root_item_runs_immediately_when_already_root() {
        let mut state = CleanSysGui::new();
        state.is_root = true;
        let (ci, ii) = first_root_required_item(&state);
        state.categories[ci].items[ii].selected = true;

        let _ = update(&mut state, Message::ConfirmRun);

        assert!(!state.needs_password);
        assert!(state.is_running);
    }

    #[test]
    fn admin_notice_acknowledged_clears_notice_and_pending_ops() {
        let mut state = CleanSysGui::new();
        state.needs_admin_notice = true;
        state.pending_root_ops = vec![(1, 0)];

        let _ = update(&mut state, Message::AdminNoticeAcknowledged);

        assert!(!state.needs_admin_notice);
        assert_eq!(state.pending_root_ops, [] as [(usize, usize); 0]);
    }

    #[test]
    fn password_cancel_clears_dialog_state() {
        let mut state = CleanSysGui::new();
        state.needs_password = true;
        state.password_input = "secret".to_string();
        state.password_error = Some("nope".to_string());
        state.pending_root_ops = vec![(1, 0)];

        let _ = update(&mut state, Message::PasswordCancel);

        assert!(!state.needs_password);
        assert_eq!(state.password_input, "");
        assert!(state.password_error.is_none());
        assert_eq!(state.pending_root_ops, [] as [(usize, usize); 0]);
    }

    #[test]
    fn password_changed_updates_input() {
        let mut state = CleanSysGui::new();
        let _ = update(&mut state, Message::PasswordChanged("hunter2".to_string()));
        assert_eq!(state.password_input, "hunter2");
    }

    #[test]
    fn authentication_failure_sets_error_and_clears_input() {
        let mut state = CleanSysGui::new();
        state.needs_password = true;
        state.password_input = "wrong".to_string();
        let _ = update(
            &mut state,
            Message::AuthenticationResult(Err("Incorrect password. Please try again.".into())),
        );

        assert!(state.password_error.is_some());
        assert_eq!(state.password_input, "");
        assert!(state.needs_password);
    }

    #[test]
    fn authentication_success_hides_dialog_and_remembers_sudo_without_becoming_root() {
        let mut state = CleanSysGui::new();
        state.needs_password = true;
        state.is_root = false;
        let (ci, ii) = first_root_required_item(&state);
        state.pending_root_ops = vec![(ci, ii)];
        state.categories[ci].items[ii].selected = true;
        // Never run a real (root) cleaner from a unit test.
        state.categories[ci].items[ii].function =
            cleansys_core::cleaner_fn(|_| Ok(cleansys_core::CleaningResult::new()));

        let _ = update(&mut state, Message::AuthenticationResult(Ok(())));

        assert!(!state.needs_password);
        assert!(state.sudo_ok, "the session is authenticated");
        assert!(!state.is_root, "the process itself is still not root");
        assert!(state.is_running);
    }

    #[test]
    fn operation_finished_success_updates_item_and_totals() {
        let mut state = CleanSysGui::new();
        state.categories[0].items[0].status = Some(Status::Running);
        state.is_running = true;
        state.operations_total = 1;

        let mut result = cleansys_core::CleaningResult::new();
        result.add_item(cleansys_core::CleanedItem::file(
            std::path::PathBuf::from("/tmp/foo"),
            2048,
            "test",
        ));
        let _ = update(&mut state, Message::OperationFinished(0, 0, Ok(result)));

        assert_eq!(state.total_bytes_cleaned, 2048);
        assert!(matches!(
            state.categories[0].items[0].status,
            Some(Status::Success(_))
        ));
        assert!(state.categories[0].items[0].last_result.is_some());
        // No other items are pending/running, so the run should be marked done.
        assert!(!state.is_running);
        assert_eq!(state.operations_completed, 1);
    }

    #[test]
    fn operation_finished_error_updates_item_status() {
        let mut state = CleanSysGui::new();
        state.categories[0].items[0].status = Some(Status::Running);
        state.is_running = true;

        let _ = update(
            &mut state,
            Message::OperationFinished(0, 0, Err("boom".to_string())),
        );

        assert!(matches!(
            state.categories[0].items[0].status,
            Some(Status::Error(ref msg)) if msg == "boom"
        ));
        assert!(!state.is_running);
    }

    #[test]
    fn operation_finished_keeps_running_while_others_pending() {
        let mut state = CleanSysGui::new();
        state.categories[0].items[0].status = Some(Status::Running);
        state.categories[0].items[1].status = Some(Status::Pending);
        state.is_running = true;

        let mut result = cleansys_core::CleaningResult::new();
        result.add_item(cleansys_core::CleanedItem::file(
            std::path::PathBuf::from("/tmp/foo"),
            10,
            "test",
        ));
        let _ = update(&mut state, Message::OperationFinished(0, 0, Ok(result)));

        // Another item is still pending, so the overall run isn't finished yet.
        assert!(state.is_running);
    }

    #[test]
    fn request_preview_with_nothing_selected_logs_message() {
        let mut state = CleanSysGui::new();
        let _ = update(&mut state, Message::RequestPreview);
        assert!(!state.previewing);
        assert!(state.logs.iter().any(|l| l.contains("No items selected")));
    }

    #[test]
    fn request_preview_with_selection_starts_previewing() {
        let mut state = CleanSysGui::new();
        state.categories[0].items[0].selected = true;
        let _ = update(&mut state, Message::RequestPreview);
        assert!(state.previewing);
        assert_eq!(state.operations_total, 1);
        // Preview never touches item status/is_running.
        assert!(!state.is_running);
    }

    #[test]
    fn preview_finished_records_result_and_closes_when_done() {
        let mut state = CleanSysGui::new();
        state.previewing = true;
        state.operations_total = 1;
        state.operations_completed = 0;

        let mut result = cleansys_core::CleaningResult::new();
        result.add_item(cleansys_core::CleanedItem::file(
            std::path::PathBuf::from("/tmp/preview"),
            100,
            "test",
        ));
        let _ = update(&mut state, Message::PreviewFinished(0, 0, Ok(result)));

        assert!(!state.previewing);
        assert!(state.preview_open);
        assert_eq!(state.preview_results.len(), 1);
    }

    #[test]
    fn close_preview_clears_results() {
        let mut state = CleanSysGui::new();
        state.preview_open = true;
        state
            .preview_results
            .push(("test".to_string(), cleansys_core::CleaningResult::new()));
        let _ = update(&mut state, Message::ClosePreview);
        assert!(!state.preview_open);
        assert!(state.preview_results.is_empty());
    }

    #[test]
    fn select_recommended_ticks_only_safe_user_land() {
        let mut state = CleanSysGui::new();
        // CI containers often run as root, which would (correctly) include root cleaners.
        state.is_root = false;
        let _ = update(&mut state, Message::SelectRecommended);
        assert!(state.selected_count() > 0);
        assert!(
            state
                .categories
                .iter()
                .flat_map(|c| &c.items)
                .filter(|i| i.selected)
                .all(|i| i.risk == cleansys_core::Risk::Safe && !i.requires_root)
        );
    }

    #[test]
    fn schedule_dialog_edits_draft_and_clamps() {
        use cleansys_core::engine::schedule::{Frequency, Scope};
        let mut state = CleanSysGui::new();
        let _ = update(&mut state, Message::OpenSchedule);
        assert!(state.schedule_open);
        let _ = update(&mut state, Message::ScheduleFrequency(Frequency::Monthly));
        let _ = update(&mut state, Message::ScheduleHour(99));
        let _ = update(&mut state, Message::ScheduleDayOfMonth(40));
        let _ = update(&mut state, Message::ScheduleScope(Scope::Extended));
        assert_eq!(state.schedule_draft.frequency, Frequency::Monthly);
        assert_eq!(state.schedule_draft.hour, 23);
        assert_eq!(state.schedule_draft.day_of_month, 28);
        let _ = update(&mut state, Message::CloseSchedule);
        assert!(!state.schedule_open);
    }

    fn sched_row(id: &str, enabled: bool) -> cleansys_core::engine::schedule::Row {
        use cleansys_core::engine::schedule::{Row, Schedule, State};
        Row {
            schedule: Schedule {
                id: id.into(),
                enabled,
                ..Schedule::default()
            },
            state: if enabled {
                State::Active("cron")
            } else {
                State::Paused
            },
            last_run: None,
        }
    }

    #[test]
    fn schedule_list_new_edit_and_back() {
        let mut state = CleanSysGui::new();
        state.schedule_open = true;
        state.schedule_rows = vec![sched_row("default", true), sched_row("2", false)];

        let _ = update(&mut state, Message::ScheduleNew);
        assert!(state.schedule_editing);
        assert_eq!(state.schedule_draft.id, "3", "an id no other schedule uses");
        assert!(state.schedule_draft.enabled);

        let _ = update(&mut state, Message::ScheduleEdit("2".into()));
        assert_eq!(state.schedule_draft.id, "2");
        assert!(
            !state.schedule_draft.enabled,
            "paused stays paused when edited"
        );
        assert!(state.schedule_installed.is_none());

        let _ = update(&mut state, Message::ScheduleEdit("default".into()));
        assert_eq!(state.schedule_installed.as_deref(), Some("cron"));

        // An unknown id changes nothing.
        let _ = update(&mut state, Message::ScheduleEdit("ghost".into()));
        assert_eq!(state.schedule_draft.id, "default");

        // Back returns to the list; Close leaves the dialog.
        let _ = update(&mut state, Message::ScheduleBack);
        assert!(state.schedule_open && !state.schedule_editing);
        let _ = update(&mut state, Message::ScheduleEdit("2".into()));
        let _ = update(&mut state, Message::CloseSchedule);
        assert!(!state.schedule_open && !state.schedule_editing);
    }

    #[test]
    fn schedule_delete_arms_first_and_new_selection_disarms() {
        let mut state = CleanSysGui::new();
        state.schedule_open = true;
        state.schedule_rows = vec![sched_row("default", true), sched_row("2", false)];
        let _ = update(&mut state, Message::ScheduleDelete("2".into()));
        assert_eq!(state.schedule_confirm_delete.as_deref(), Some("2"));
        assert_eq!(
            state.schedule_rows.len(),
            2,
            "the first press deletes nothing"
        );
        assert!(state.schedule_message.contains("Confirm"));
        // Pressing delete for another schedule re-arms for that one instead of deleting.
        let _ = update(&mut state, Message::ScheduleDelete("default".into()));
        assert_eq!(state.schedule_confirm_delete.as_deref(), Some("default"));
        // Editing something disarms.
        let _ = update(&mut state, Message::ScheduleEdit("2".into()));
        assert!(state.schedule_confirm_delete.is_none());
    }

    #[test]
    fn schedule_interval_is_clamped_to_1_59() {
        use cleansys_core::engine::schedule::Frequency;
        let mut state = CleanSysGui::new();
        let _ = update(&mut state, Message::ScheduleFrequency(Frequency::Minutes));
        let _ = update(&mut state, Message::ScheduleInterval(0));
        assert_eq!(state.schedule_draft.interval_minutes, 1);
        let _ = update(&mut state, Message::ScheduleInterval(200));
        assert_eq!(state.schedule_draft.interval_minutes, 59);
        let _ = update(&mut state, Message::ScheduleInterval(10));
        assert_eq!(state.schedule_draft.describe(), "Every 10 minutes");
    }

    #[test]
    fn selected_scope_without_selection_refuses_to_install() {
        use cleansys_core::engine::schedule::Scope;
        let mut state = CleanSysGui::new();
        for c in &mut state.categories {
            for i in &mut c.items {
                i.selected = false;
            }
        }
        state.schedule_draft.scope = Scope::Selected;
        let _ = update(&mut state, Message::ScheduleApply);
        assert!(state.schedule_installed.is_none());
        assert!(state.schedule_message.contains("needs ticked"));
    }

    /// A state with two cheap fake cleaners (no real disk scan).
    fn tiny_state() -> CleanSysGui {
        let item = |id: &str| cleansys_core::CleanerItem {
            id: id.into(),
            risk: cleansys_core::Risk::Safe,
            name: id.into(),
            description: "d".into(),
            requires_root: false,
            selected: false,
            function: cleansys_core::cleaner_fn(|_| Ok(cleansys_core::CleaningResult::new())),
            bytes_cleaned: 0,
            last_result: None,
            status: None,
        };
        let mut state = CleanSysGui::new();
        state.categories = vec![cleansys_core::CleanerCategory {
            name: "User Land Cleaners".into(),
            description: "u".into(),
            items: vec![item("one"), item("two")],
        }];
        state.board = cleansys_core::ScanBoard::new(&state.categories);
        state.disabled_cleaners.clear();
        state
    }

    #[test]
    fn a_new_scan_clears_the_previous_clean_result() {
        let mut state = tiny_state();
        state.total_bytes_cleaned = 2048;
        state.operations_total = 2;
        state.operations_completed = 2;
        state.categories[0].items[0].bytes_cleaned = 2048;
        let _ = start_scan(&mut state);
        assert_eq!(state.total_bytes_cleaned, 0);
        assert_eq!(state.operations_total, 0);
        assert_eq!(state.categories[0].items[0].bytes_cleaned, 0);
    }

    #[test]
    fn when_the_last_cleaner_finishes_the_sizes_are_measured_again() {
        let mut state = tiny_state();
        // A finished first scan: item 0 shows a big size.
        let _ = start_scan(&mut state);
        let first = state.scan_gen;
        let big = |b| cleansys_core::ScanInfo {
            bytes: b,
            items: 1,
            ..Default::default()
        };
        let _ = update(
            &mut state,
            Message::ScanItemFinished(first, 0, 0, big(6_000_000)),
        );
        let _ = update(&mut state, Message::ScanItemFinished(first, 0, 1, big(1)));
        assert_eq!(state.board.get(0, 0).map(|s| s.bytes), Some(6_000_000));

        // Run item 0; two operations are pending, the second still running.
        state.is_running = true;
        state.categories[0].items[0].status = Some(Status::Running);
        state.categories[0].items[1].status = Some(Status::Running);
        let done = || Ok(cleansys_core::CleaningResult::new());
        let _ = update(&mut state, Message::OperationFinished(0, 0, done()));
        assert!(
            state.is_running,
            "one cleaner is still running: no rescan yet"
        );
        assert_eq!(state.scan_gen, first);

        let _ = update(&mut state, Message::OperationFinished(0, 1, done()));
        assert!(!state.is_running);
        assert_ne!(state.scan_gen, first, "a new scan generation started");
        assert!(state.board.is_scanning(), "sizes are being measured again");
        assert!(
            state.board.get(0, 0).is_none(),
            "the old size is gone until the new measurement arrives"
        );
        // The new measurement replaces the stale 6 MB figure.
        let now = state.scan_gen;
        let _ = update(&mut state, Message::ScanItemFinished(now, 0, 0, big(0)));
        let _ = update(&mut state, Message::ScanItemFinished(now, 0, 1, big(1)));
        assert_eq!(state.board.get(0, 0).map(|s| s.bytes), Some(0));
        assert!(state.board.complete());
    }

    #[test]
    fn starting_a_clean_stops_the_scan_and_late_results_are_dropped() {
        let mut state = tiny_state();
        let _ = start_scan(&mut state);
        let gen_ = state.scan_gen;
        assert!(state.board.is_scanning());
        state.categories[0].items[0].selected = true;
        let _ = update(&mut state, Message::RequestRun);
        let _ = update(&mut state, Message::ConfirmRun);
        assert!(state.is_running, "the clean did not wait for the scan");
        assert!(!state.board.is_scanning() && state.board.was_interrupted());
        assert!(state.scan_handle.is_none());
        // A result of the stopped scan arriving now is ignored.
        let info = cleansys_core::ScanInfo {
            bytes: 9,
            ..Default::default()
        };
        let _ = update(&mut state, Message::ScanItemFinished(gen_, 0, 1, info));
        assert!(state.board.get(0, 1).is_none());
    }

    #[test]
    fn results_of_a_replaced_scan_are_ignored() {
        let mut state = tiny_state();
        let _ = start_scan(&mut state);
        let old = state.scan_gen;
        let _ = start_scan(&mut state);
        assert_ne!(old, state.scan_gen);
        let info = cleansys_core::ScanInfo {
            bytes: 7,
            ..Default::default()
        };
        let _ = update(&mut state, Message::ScanItemFinished(old, 0, 0, info));
        assert!(state.board.get(0, 0).is_none());
    }

    #[test]
    fn scan_toggle_opts_a_cleaner_out_and_back_in_without_a_new_scan() {
        let mut state = tiny_state();
        let _ = start_scan(&mut state);
        let gen_ = state.scan_gen;
        let total = state.board.total;
        let _ = update(&mut state, Message::ToggleScan(0, 1));
        assert_eq!(state.disabled_cleaners, vec!["two".to_string()]);
        assert!(state.board.is_off(0, 1));
        assert_eq!(
            (state.scan_gen, state.board.total),
            (gen_, total),
            "no new scan"
        );
        let _ = update(&mut state, Message::ToggleScan(0, 1));
        assert!(state.disabled_cleaners.is_empty() && !state.board.is_off(0, 1));
        assert_eq!(state.scan_gen, gen_, "still no new scan");
        assert!(state.board.is_measuring(0, 1), "measured again on its own");
        assert_eq!(state.extra_scans.len(), 1);
    }

    #[test]
    fn category_scan_toggle_switches_every_cleaner_of_the_category() {
        let mut state = tiny_state();
        let _ = update(&mut state, Message::ToggleCategoryScan(0));
        assert_eq!(
            state.disabled_cleaners.len(),
            state.categories[0].items.len()
        );
        assert!(state.board.category_off(&state.categories, 0));
        let gen_ = state.scan_gen;
        let _ = update(&mut state, Message::ToggleCategoryScan(0));
        assert!(state.disabled_cleaners.is_empty());
        assert!(!state.board.category_off(&state.categories, 0));
        assert_eq!(state.scan_gen, gen_, "no new scan");
        let _ = update(&mut state, Message::ToggleCategoryScan(99));
    }

    #[test]
    fn stop_scan_message_stops_the_scan_and_keeps_results() {
        let mut state = tiny_state();
        let _ = start_scan(&mut state);
        let _ = update(&mut state, Message::StopScan);
        assert!(!state.board.is_scanning() && state.board.was_interrupted());
        assert!(state.scan_handle.is_none());
    }

    #[test]
    fn all_entry_lists_every_cleaner_of_its_side_and_ticks_them() {
        let mut state = tiny_state();
        let _ = update(&mut state, Message::SwitchAllTab(false));
        assert_eq!(state.active_all, Some(false));
        assert_eq!(state.visible_items(), vec![(0, 0), (0, 1)]);
        let _ = update(&mut state, Message::SelectAllScope(false, true));
        assert!(state.categories[0].items.iter().all(|i| i.selected));
        let _ = update(&mut state, Message::SelectAllScope(false, false));
        assert!(state.categories[0].items.iter().all(|i| !i.selected));
        // Picking a normal category leaves "All" mode.
        let _ = update(&mut state, Message::SwitchCategoryTab(0));
        assert_eq!(state.active_all, None);
    }
}
