//! What a scan found, summed up for a dashboard: per category, per risk, the biggest
//! cleaners and the category → risk flows. The TUI dashboard (`D`), the GUI's Overview
//! and the web `/dashboard` all draw this one summary.

use super::ScanBoard;
use crate::Risk;
use crate::model::{CleanerCategory, ROOT_SUFFIX};

/// How many of the biggest cleaners [`Overview::top`] keeps.
pub const OVERVIEW_TOP: usize = 12;

/// Reclaimable space of the last scan, summed up several ways.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Overview {
    /// Reclaimable bytes per category, biggest first (empty ones dropped; a root half
    /// is named like its user-land half).
    pub by_category: Vec<(String, u64)>,
    /// Reclaimable bytes per risk level: safe, moderate, caution.
    pub by_risk: [u64; 3],
    /// The biggest cleaners `(name, bytes)`, biggest first (at most [`OVERVIEW_TOP`]).
    pub top: Vec<(String, u64)>,
    /// Reclaimable bytes per `(category, risk index)` flow.
    pub flows: Vec<(String, usize, u64)>,
    /// Everything reclaimable.
    pub total: u64,
}

/// Index of a risk level in [`Overview::by_risk`].
pub fn risk_index(r: Risk) -> usize {
    match r {
        Risk::Safe => 0,
        Risk::Moderate => 1,
        Risk::Caution => 2,
    }
}

/// Display names of the three risk levels, in [`Overview::by_risk`] order.
pub const RISK_NAMES: [&str; 3] = ["Safe", "Moderate", "Caution"];

impl Overview {
    /// Sum up what `board` measured for `categories`.
    pub fn new(categories: &[CleanerCategory], board: &ScanBoard) -> Self {
        let mut d = Self::default();
        let mut all: Vec<(String, u64)> = Vec::new();
        for (ci, cat) in categories.iter().enumerate() {
            let mut sum = 0;
            let mut per_risk = [0u64; 3];
            for (ii, item) in cat.items.iter().enumerate() {
                let Some(info) = board.get(ci, ii) else {
                    continue;
                };
                if info.bytes == 0 {
                    continue;
                }
                sum += info.bytes;
                let ri = risk_index(item.risk);
                d.by_risk[ri] += info.bytes;
                per_risk[ri] += info.bytes;
                all.push((item.name.clone(), info.bytes));
            }
            if sum > 0 {
                let name = cat.name.trim_end_matches(ROOT_SUFFIX).to_string();
                for (ri, b) in per_risk.iter().enumerate().filter(|(_, b)| **b > 0) {
                    d.flows.push((name.clone(), ri, *b));
                }
                // A category split into user-land and root halves is one bar.
                match d.by_category.iter_mut().find(|(n, _)| *n == name) {
                    Some((_, b)) => *b += sum,
                    None => d.by_category.push((name, sum)),
                }
            }
        }
        d.by_category.sort_by_key(|(_, b)| std::cmp::Reverse(*b));
        all.sort_by_key(|(_, b)| std::cmp::Reverse(*b));
        d.total = all.iter().map(|(_, b)| b).sum();
        all.truncate(OVERVIEW_TOP);
        d.top = all;
        d
    }

    /// Nothing reclaimable was found (or nothing measured yet).
    pub fn is_empty(&self) -> bool {
        self.total == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cleaners::cleaned_item::{CleaningResult, cleaner_fn};
    use crate::model::CleanerItem;
    use crate::scan::ScanInfo;

    fn item(name: &str, risk: Risk) -> CleanerItem {
        CleanerItem {
            id: name.into(),
            risk,
            name: name.into(),
            description: String::new(),
            requires_root: false,
            selected: false,
            function: cleaner_fn(|_| Ok(CleaningResult::new())),
            bytes_cleaned: 0,
            last_result: None,
            status: None,
        }
    }

    fn sized(bytes: u64) -> ScanInfo {
        ScanInfo {
            bytes,
            ..ScanInfo::default()
        }
    }

    #[test]
    fn sums_per_category_risk_and_top_and_merges_root_halves() {
        let cats = vec![
            CleanerCategory {
                name: "Dev".into(),
                description: String::new(),
                items: vec![
                    item("a", Risk::Safe),
                    item("b", Risk::Caution),
                    item("e", Risk::Safe),
                ],
            },
            CleanerCategory {
                name: format!("Dev{ROOT_SUFFIX}"),
                description: String::new(),
                items: vec![item("r", Risk::Moderate)],
            },
            CleanerCategory {
                name: "Empty".into(),
                description: String::new(),
                items: vec![item("z", Risk::Safe)],
            },
        ];
        let mut board = ScanBoard::new(&cats);
        board.start(5);
        board.record(0, 0, sized(100));
        board.record(0, 1, sized(50));
        board.record(0, 2, sized(0));
        board.record(1, 0, sized(30));
        board.record(2, 0, sized(0));
        let o = Overview::new(&cats, &board);
        assert_eq!(o.total, 180);
        assert_eq!(
            o.by_category,
            vec![("Dev".to_string(), 180)],
            "halves merged, empty dropped"
        );
        assert_eq!(o.by_risk, [100, 30, 50]);
        assert_eq!(o.top[0], ("a".to_string(), 100));
        assert_eq!(o.top.len(), 3, "empty cleaners are not listed");
        assert!(o.flows.contains(&("Dev".to_string(), 1, 30)));
        assert!(!o.is_empty());
        assert!(Overview::new(&cats, &ScanBoard::new(&cats)).is_empty());
    }
}
