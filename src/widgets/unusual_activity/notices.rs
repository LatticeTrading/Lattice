//! What the Unusual Activity tells the user of: a row once, when it comes to
//! be as many times its usual as the settings name ([`Teller`]).
//!
//! A row told of is not told of again while it is unusual at all: its times
//! go up and down around the number named from one minute to the next. Once it
//! is no longer among the unusual, it is new when it comes back.

use std::collections::HashSet;

use super::{
    settings::Filter,
    view::{times_text, usual_text, what},
};
use crate::{
    data::ferris::unusual::{Deviation, Measure, Unusual},
    exchanges,
    notify::{Level, Notice},
};

/// Who a notification says it is from.
const ORIGIN: &str = "Unusual Activity";
/// The most notifications a round of the recorder makes, which is a minute.
const MOST: usize = 3;

/// What was told of.
#[derive(Default)]
pub(super) struct Teller {
    /// What the rows were read by; none until any were.
    by: Option<(Filter, f64)>,
    /// The round last read.
    round: Option<f64>,
    told: HashSet<(String, Measure)>,
}

impl Teller {
    /// Nothing is to be told: what is there when it is again is not new.
    pub fn rest(&mut self) {
        *self = Self::default();
    }

    /// Takes a round of the recorder's, and gives what there is to tell of
    /// the rows `filter` lets through that are `from` times their usual or
    /// more. The first round, and one read by another filter or another
    /// number, tells nothing: what it has was there before.
    pub fn read(&mut self, unusual: &Unusual, filter: &Filter, from: f64) -> Vec<Notice> {
        let by = Some((filter.clone(), from));
        let first = self.by != by;
        if !first && unusual.recorded_at.is_some() && unusual.recorded_at == self.round {
            return Vec::new();
        }
        (self.by, self.round) = (by, unusual.recorded_at);

        let still: HashSet<_> = unusual.rows.iter().map(Deviation::key).collect();
        self.told.retain(|key| still.contains(key));
        // The rows are the furthest first.
        let over = unusual
            .rows
            .iter()
            .filter(|row| row.times >= from && filter.takes(row));
        let new: Vec<&Deviation> = over.filter(|row| self.told.insert(row.key())).collect();
        if first {
            return Vec::new();
        }
        let more = new.len().saturating_sub(MOST);
        let told = new.into_iter().take(MOST).enumerate();
        told.map(|(at, row)| notice(row, if at + 1 == MOST { more } else { 0 }))
            .collect()
    }
}

/// What is told of `row`, and that `more` came with it. The title is the market
/// alone: beside who says it there is room for little more.
fn notice(row: &Deviation, more: usize) -> Notice {
    let mut body = format!(
        "{} on {}, {} its usual large move{}.",
        what(row),
        exchanges::display_name(&row.exchange),
        times_text(row.times),
        usual_text(row).map_or_else(String::new, |usual| format!(" of {usual}")),
    );
    if more > 0 {
        body.push_str(&format!(" And {more} more."));
    }
    Notice::new(Level::Warning, row.symbol.clone())
        .body(body)
        .origin(ORIGIN)
}
