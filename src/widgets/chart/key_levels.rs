//! Key levels and sessions, which a chart's settings turn on
//! (`keyLevels`): prices many watch because they were the last day's,
//! week's or month's, and the hours big markets open at.
//!
//! - Levels ([`levels`]): the high and the low of the last UTC day (`PDH`,
//!   `PDL`), week (`PWH`, `PWL`) and month (`PMH`, `PML`), and the opens of
//!   the current ones (`DO`, `WO`, `MO`), each a line from where the current
//!   period began. They come from the market's daily candles, which are
//!   leased while the setting is on ([`KeyLevels`]), so a one-minute chart
//!   has the month's too. Those of two markets made into one are made of both
//!   ([`super::pair`]). A period's show on bars shorter than it. The
//!   current periods are the ones the chart's newest bar is in. A period
//!   the daily candles hold only in part, or not at all, has no level: its
//!   high would be another one's.
//! - Sessions ([`sessions::opens`]): on bars of an hour or less.
//!
//! [`placed`] is both on the plot, for [`marks::layer`]. While the daily
//! candles are on their way there is no level; the chart says when there
//! are none to be had ([`KeyLevels::missing`]).

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use nsh_core::prelude::*;

use super::{
    ChartSettings,
    indicators::{DAY, Period},
    marks::{self, Level, Placed},
    session::{ChartSession, Source},
    sessions,
    settings::Interval,
};
use crate::data::ferris::{Candle, Ferris, Timeframe};

/// The nearest two sessions' lines are to each other, in points.
const APART: f64 = 40.0;
/// The longest bars sessions are marked on, in seconds.
const LONGEST: f64 = 3_600.0;

/// The periods, with what their last high, their last low and their current
/// open are called and the least days one lasts.
const PERIODS: [(Period, [&str; 3], f64); 3] = [
    (Period::Day, ["PDH", "PDL", "DO"], 1.0),
    (Period::Week, ["PWH", "PWL", "WO"], 7.0),
    (Period::Month, ["PMH", "PML", "MO"], 28.0),
];

/// The levels at `now` (Unix seconds) of the market whose daily candles are
/// `days` (oldest first), for bars of `step` seconds (0 for ticks).
pub(super) fn levels(days: &[Candle], now: f64, step: f64) -> Vec<Level> {
    let Some(oldest) = days.first() else {
        return Vec::new();
    };
    let mut levels = Vec::new();
    for (period, [high, low, open], least) in PERIODS {
        if step >= least * DAY {
            continue;
        }
        let from = period.start(now);
        let before = period.start(from - DAY);
        // The candles that opened from `start` until `end`, where the
        // oldest day held is no later than its first.
        let held = |start: f64, end: f64| {
            let place = |time: f64| days.partition_point(|day| day.time < time);
            if oldest.time <= start {
                &days[place(start)..place(end)]
            } else {
                &[]
            }
        };
        let reach = held(before, from)
            .iter()
            .map(|day| (day.high, day.low))
            .reduce(|(high, low), (highest, lowest)| (high.max(highest), low.min(lowest)));
        let mut mark = |name, price| levels.push(Level { name, price, from });
        if let Some((highest, lowest)) = reach {
            mark(high, highest);
            mark(low, lowest);
        }
        // Its first day may not have arrived yet, and another's open is not
        // the period's.
        if let Some(first) = held(from, from + DAY).first() {
            mark(open, first.open);
        }
    }
    levels
}

/// A chart's daily candles and the levels they give, while its settings
/// mark them.
pub(super) struct KeyLevels {
    pub levels: Signal<Vec<Level>>,
    /// There are no daily candles to be had.
    pub missing: Signal<bool>,
    days: Rc<RefCell<Option<Source>>>,
    settings: Signal<ChartSettings>,
    /// The candles changed since the levels were worked out, and what else
    /// those were worked out for: the day, and the bars' length.
    stale: Rc<Cell<bool>>,
    worked: Cell<Option<(f64, f64)>>,
}

impl KeyLevels {
    /// Those of the chart with `settings`, whose plot `mark` marks: called
    /// when a daily candle changes.
    pub fn new(ferris: Ferris, settings: Signal<ChartSettings>, mark: Rc<dyn Fn()>) -> Rc<Self> {
        let days: Rc<RefCell<Option<Source>>> = Rc::default();
        let stale = Rc::new(Cell::new(true));
        let charted = computed(move || {
            settings.with(|settings| settings.key_levels().then(|| settings.charted()))
        });
        {
            let (days, stale) = (days.clone(), stale.clone());
            effect(move || {
                let charted = charted.get();
                let changed: Rc<dyn Fn()> = {
                    let (stale, mark) = (stale.clone(), mark.clone());
                    Rc::new(move || {
                        stale.set(true);
                        mark();
                    })
                };
                untracked(|| {
                    let day = Interval::Candles(Timeframe::D1);
                    let next = charted.map(|charted| {
                        Source::open(&ferris, &charted, day, false, changed.clone())
                    });
                    let previous = days.replace(next);
                    drop(previous);
                    changed();
                });
            });
        }
        Rc::new(Self {
            levels: signal(Vec::new()),
            missing: signal(false),
            days,
            settings,
            stale,
            worked: Cell::new(None),
        })
    }

    /// Works the levels out again if a daily candle, the day or the bars'
    /// length changed since it last did, the chart's newest bar having
    /// opened at `newest`. Called with each of the chart's scenes.
    pub fn follow(&self, newest: Option<f64>) {
        let days = self.days.borrow();
        let Some(days) = days.as_ref() else {
            self.levels.try_set(Vec::new());
            self.missing.try_set(false);
            return;
        };
        let step = self.settings.with_untracked(step);
        let day = newest.map(|time| Period::Day.start(time));
        let now = day.map(|day| (day, step));
        if self.stale.replace(false) || self.worked.replace(now) != now {
            self.worked.set(now);
            // The app's last run's are not the market now.
            let ready = !days.loading() && !days.of_last_run();
            let levels = day
                .filter(|_| ready)
                .map(|day| days.with_bars(|days| levels(days, day, step)));
            self.levels.try_set(levels.unwrap_or_default());
            self.missing.try_set(days.lacks_history());
        }
    }
}

/// How long a bar of the chart with `settings` lasts, in seconds: no time
/// for ticks.
fn step(settings: &ChartSettings) -> f64 {
    match settings.interval() {
        Interval::Tick => 0.0,
        Interval::Candles(timeframe) => timeframe.seconds(),
    }
}

/// The levels and the sessions of the chart of `session` on its plot as it
/// looks now; none while its settings (`saved`) do not mark them, or there
/// is no bar.
pub(super) fn placed(
    session: &Rc<ChartSession>,
    saved: Memo<ChartSettings>,
) -> Memo<Option<Placed>> {
    let session = session.clone();
    let step = computed(move || saved.with(|saved| saved.key_levels().then(|| step(saved))));
    computed(move || {
        let step = step.get()?;
        let (scene, levels) = (session.plot.scene.get(), session.key_levels.levels);
        let scene = &scene.0;
        let placed = session.with_times(|times| {
            let ends = (
                times.time_at(scene.slot_at(0.0))?,
                times.time_at(scene.slot_at(f64::from(scene.width)))?,
            );
            // Where no two days are far enough apart, none is asked for.
            let far = f64::from(scene.width) / APART * DAY >= ends.1 - ends.0;
            let opens = if step <= LONGEST && far {
                sessions::opens(ends.0, ends.1).to_vec()
            } else {
                Vec::new()
            };
            levels.with(|levels| Some(marks::place(scene, times, levels, &opens, APART)))
        });
        placed.flatten()
    })
}
