//! The bar lengths the charts offer: the usual ones ([`STANDARD`]) and the
//! user's own ([`CustomIntervals`]), one list for the whole app, which the
//! shell restores from the settings and provides, and which saves itself
//! whenever it changes. A new one is there on every chart at once.

use nsh_core::prelude::*;

use crate::{
    data::ferris::{Timeframe, Unit},
    storage,
};

/// The ones every chart offers, shortest first.
pub(crate) const STANDARD: [Timeframe; 18] = [
    Timeframe::new(1, Unit::Second),
    Timeframe::new(5, Unit::Second),
    Timeframe::new(15, Unit::Second),
    Timeframe::new(30, Unit::Second),
    Timeframe::M1,
    Timeframe::new(3, Unit::Minute),
    Timeframe::M5,
    Timeframe::M15,
    Timeframe::new(30, Unit::Minute),
    Timeframe::H1,
    Timeframe::new(2, Unit::Hour),
    Timeframe::H4,
    Timeframe::new(8, Unit::Hour),
    Timeframe::new(12, Unit::Hour),
    Timeframe::D1,
    Timeframe::new(3, Unit::Day),
    Timeframe::W1,
    Timeframe::new(1, Unit::Month),
];

/// The most of the user's own that are kept.
pub(crate) const MOST_CUSTOM: usize = 12;

/// The user's own bar lengths, in the order they were added.
#[derive(Clone, Copy)]
pub(crate) struct CustomIntervals(Signal<Vec<Timeframe>>);

impl CustomIntervals {
    /// The saved ones, provided to everything under the current owner (the
    /// shell).
    pub(crate) fn provide() -> Self {
        let intervals = Self::restore();
        provide_context(intervals);
        intervals
    }

    /// The ones provided above; where none are (a widget on its own), the
    /// saved ones.
    pub(crate) fn get() -> Self {
        use_context::<Self>().unwrap_or_else(Self::restore)
    }

    fn restore() -> Self {
        Self(signal(read(&storage::load_settings().custom_intervals)))
    }

    /// The ones there are (tracked).
    pub(crate) fn list(self) -> Vec<Timeframe> {
        self.0.get()
    }

    /// Adds `timeframe`, unless it is there already or is one of
    /// [`STANDARD`]. False, and nothing added, when there is no room for it.
    pub(crate) fn add(self, timeframe: Timeframe) -> bool {
        let mut intervals = self.0.get_untracked();
        if STANDARD.contains(&timeframe) || intervals.contains(&timeframe) {
            return true;
        }
        if intervals.len() >= MOST_CUSTOM {
            return false;
        }
        intervals.push(timeframe);
        self.save(intervals);
        true
    }

    pub(crate) fn remove(self, timeframe: Timeframe) {
        let mut intervals = self.0.get_untracked();
        intervals.retain(|kept| *kept != timeframe);
        self.save(intervals);
    }

    fn save(self, intervals: Vec<Timeframe>) {
        let mut settings = storage::load_settings();
        settings.custom_intervals = intervals.iter().map(Timeframe::to_string).collect();
        if let Err(error) = storage::save_settings(&settings) {
            log::warn!("Lattice: unable to save settings: {error}");
        }
        self.0.set(intervals);
    }
}

/// The ones `saved` names, each once: what is no bar length, or a standard
/// one, is left out.
fn read(saved: &[String]) -> Vec<Timeframe> {
    let mut intervals = Vec::new();
    for timeframe in saved.iter().filter_map(|name| Timeframe::parse(name)) {
        if !STANDARD.contains(&timeframe) && !intervals.contains(&timeframe) {
            intervals.push(timeframe);
        }
    }
    intervals.truncate(MOST_CUSTOM);
    intervals
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_ones_are_read_once_each_and_never_more_than_are_kept() {
        let saved = ["45m", "1M", "soon", "45m", "2M", "60m", "10s"].map(str::to_owned);
        let read_back: Vec<String> = read(&saved).iter().map(Timeframe::to_string).collect();
        assert_eq!(read_back, ["45m", "2M", "10s"]);
        let many: Vec<String> = (31..60).map(|minutes| format!("{minutes}m")).collect();
        assert_eq!(read(&many).len(), MOST_CUSTOM);
    }
}
