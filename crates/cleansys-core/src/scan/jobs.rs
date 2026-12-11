//! The scans a front-end keeps running over one [`ScanBoard`]: the main scan, and
//! cleaners switched back on that are measured on their own next to it.
//!
//! The TUI and the web UI drive their board through this, so starting, stopping,
//! switching cleaners on/off and picking up results work the same in both. (The GUI
//! delivers results as iced tasks instead of a channel and only shares the board.)

use std::collections::HashSet;
use std::sync::mpsc::{TryRecvError, channel};

use super::{ScanBoard, ScanJob, disabled_positions, spawn_scan_filtered};
use crate::model::CleanerCategory;

/// What one [`ScanJobs::drain`] picked up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Drained {
    /// At least one result was recorded.
    pub changed: bool,
    /// The main scan delivered its last result.
    pub finished: bool,
}

/// The running scans of one board.
#[derive(Debug, Default)]
pub struct ScanJobs {
    main: Option<ScanJob>,
    extra: Vec<ScanJob>,
}

impl ScanJobs {
    /// Replace any running scan with a fresh one of every cleaner not in `disabled`.
    /// Every scan starts with nothing ticked, so the user picks from the fresh sizes.
    pub fn begin(
        &mut self,
        board: &mut ScanBoard,
        categories: &mut [CleanerCategory],
        disabled: &[String],
    ) {
        self.stop(board);
        crate::scope::set_all_selected(categories, false, true);
        *board = ScanBoard::new(categories);
        let off = disabled_positions(categories, disabled);
        let (tx, rx) = channel();
        let handle = spawn_scan_filtered(
            categories,
            |ci, ii, _| !off.contains(&(ci, ii)),
            move |ci, ii, info| tx.send((ci, ii, info)).is_ok(),
        );
        board.start_with(handle.total, off);
        self.main = Some((handle, rx));
    }

    /// Stop every scan; what was measured so far stays on the board (so a clean can
    /// start at once without waiting for the slow cleaners).
    pub fn stop(&mut self, board: &mut ScanBoard) {
        if let Some((h, _)) = self.main.take() {
            h.cancel();
        }
        for (h, _) in self.extra.drain(..) {
            h.cancel();
        }
        board.cancel();
    }

    /// The main scan is still delivering results.
    pub fn main_running(&self) -> bool {
        self.main.is_some()
    }

    /// Single-cleaner measurements still running.
    pub fn extra_count(&self) -> usize {
        self.extra.len()
    }

    /// Nothing is running.
    pub fn is_idle(&self) -> bool {
        self.main.is_none() && self.extra.is_empty()
    }

    /// Measure just these cleaners next to any running scan (their results land on the
    /// board through [`Self::drain`]).
    pub fn measure_alone(&mut self, categories: &[CleanerCategory], cleaners: &[(usize, usize)]) {
        if cleaners.is_empty() {
            return;
        }
        let want: HashSet<(usize, usize)> = cleaners.iter().copied().collect();
        let (tx, rx) = channel();
        let handle = spawn_scan_filtered(
            categories,
            |ci, ii, _| want.contains(&(ci, ii)),
            move |ci, ii, info| tx.send((ci, ii, info)).is_ok(),
        );
        self.extra.push((handle, rx));
    }

    /// Switch scanning on/off for `cleaners` **without a new scan**. Switched-off ones are
    /// unticked and drop their size; switched-on ones are measured on their own unless
    /// `measure` is false (a clean is running: everything is measured again after it).
    pub fn switch(
        &mut self,
        board: &mut ScanBoard,
        categories: &mut [CleanerCategory],
        cleaners: &[(usize, usize)],
        on: bool,
        measure: bool,
    ) {
        if !on {
            for &(c, i) in cleaners {
                if let Some(it) = categories.get_mut(c).and_then(|cat| cat.items.get_mut(i)) {
                    it.selected = false;
                }
            }
            if board.switch_off(cleaners) > 0 && !board.is_scanning() {
                // That was the last cleaner the scan waited for.
                self.main = None;
            }
            return;
        }
        let todo = board.switch_on(cleaners);
        if measure {
            self.measure_alone(categories, &todo);
        }
    }

    /// Record every result that has arrived (call on each tick / request). Finished jobs
    /// are dropped.
    pub fn drain(&mut self, board: &mut ScanBoard, categories: &[CleanerCategory]) -> Drained {
        let mut out = Drained::default();
        if let Some((_, rx)) = &self.main {
            while let Ok((ci, ii, info)) = rx.try_recv() {
                out.finished |= board.record_synced(categories, ci, ii, info);
                out.changed = true;
            }
        }
        if out.finished {
            self.main = None;
        }
        self.extra.retain(|(_, rx)| {
            loop {
                match rx.try_recv() {
                    Ok((ci, ii, info)) => {
                        board.record_synced(categories, ci, ii, info);
                        out.changed = true;
                    }
                    Err(TryRecvError::Empty) => break true,
                    Err(TryRecvError::Disconnected) => break false,
                }
            }
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Risk;
    use crate::cleaners::cleaned_item::{CleanedItem, CleaningResult, cleaner_fn};
    use crate::model::CleanerItem;
    use std::path::PathBuf;

    fn item(id: &str, bytes: u64) -> CleanerItem {
        CleanerItem {
            id: id.into(),
            risk: Risk::Safe,
            name: id.into(),
            description: String::new(),
            requires_root: false,
            selected: true,
            function: cleaner_fn(move |_| {
                let mut r = CleaningResult::new();
                r.add_item(CleanedItem::file(
                    PathBuf::from(format!("/j/{bytes}")),
                    bytes,
                    "t",
                ));
                Ok(r)
            }),
            bytes_cleaned: 0,
            last_result: None,
            status: None,
        }
    }

    fn cats() -> Vec<CleanerCategory> {
        vec![CleanerCategory {
            name: "A".into(),
            description: String::new(),
            items: vec![item("a", 10), item("b", 20), item("c", 30)],
        }]
    }

    fn drain_until_idle(jobs: &mut ScanJobs, board: &mut ScanBoard, c: &[CleanerCategory]) -> bool {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut finished = false;
        while !jobs.is_idle() {
            assert!(std::time::Instant::now() < deadline, "scan never finished");
            finished |= jobs.drain(board, c).finished;
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        finished
    }

    #[test]
    fn begin_unticks_skips_disabled_and_finishes() {
        let mut c = cats();
        let mut board = ScanBoard::new(&c);
        let mut jobs = ScanJobs::default();
        jobs.begin(&mut board, &mut c, &["b".to_string()]);
        assert!(
            c[0].items.iter().all(|i| !i.selected),
            "a scan starts unticked"
        );
        assert!(jobs.main_running());
        assert_eq!(board.total, 2, "the disabled cleaner is not scanned");
        assert!(drain_until_idle(&mut jobs, &mut board, &c));
        assert!(board.complete());
        assert_eq!(board.total_bytes(), 40);
        assert!(board.is_off(0, 1));
    }

    #[test]
    fn stop_keeps_results_and_cancels() {
        let mut c = cats();
        let mut board = ScanBoard::new(&c);
        let mut jobs = ScanJobs::default();
        jobs.begin(&mut board, &mut c, &[]);
        jobs.stop(&mut board);
        assert!(jobs.is_idle());
        assert!(!board.is_scanning());
        // Nothing more arrives after a stop.
        assert_eq!(jobs.drain(&mut board, &c), Drained::default());
    }

    #[test]
    fn switching_off_and_back_on_measures_only_that_cleaner() {
        let mut c = cats();
        let mut board = ScanBoard::new(&c);
        let mut jobs = ScanJobs::default();
        jobs.begin(&mut board, &mut c, &[]);
        drain_until_idle(&mut jobs, &mut board, &c);
        c[0].items[2].selected = true;
        jobs.switch(&mut board, &mut c, &[(0, 2)], false, true);
        assert!(!c[0].items[2].selected, "switching off unticks");
        assert!(board.get(0, 2).is_none(), "and drops the size");
        assert!(jobs.is_idle(), "no new scan");
        jobs.switch(&mut board, &mut c, &[(0, 2)], true, true);
        assert_eq!(jobs.extra_count(), 1);
        assert!(
            !drain_until_idle(&mut jobs, &mut board, &c),
            "not the main scan"
        );
        assert_eq!(board.get(0, 2).map(|s| s.bytes), Some(30));
    }

    #[test]
    fn switching_on_during_a_clean_waits() {
        let mut c = cats();
        let mut board = ScanBoard::new(&c);
        let mut jobs = ScanJobs::default();
        jobs.switch(&mut board, &mut c, &[(0, 0)], false, true);
        jobs.switch(&mut board, &mut c, &[(0, 0)], true, false);
        assert!(jobs.is_idle(), "measured again after the clean instead");
        assert!(!board.is_off(0, 0));
    }

    #[test]
    fn switching_off_the_last_awaited_cleaner_ends_the_main_scan() {
        let mut c = cats();
        let mut board = ScanBoard::new(&c);
        let mut jobs = ScanJobs::default();
        // Only `c` is scanned; its result is not drained yet, so the board waits on it.
        jobs.begin(&mut board, &mut c, &["a".into(), "b".into()]);
        assert!(board.is_scanning() && jobs.main_running());
        jobs.switch(&mut board, &mut c, &[(0, 2)], false, true);
        assert!(!board.is_scanning());
        assert!(!jobs.main_running());
    }
}
