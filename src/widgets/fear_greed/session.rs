//! The Fear & Greed Index's session ([`FearGreedSession`]): the index as
//! Ferris has it, the series plotted of its history, and its plot (the
//! widget's data, described in the parent module), with how the view
//! writes a reading.

use std::{cell::RefCell, rc::Rc};

use nsh_core::prelude::*;

use super::settings::{FearGreedSettings, Range};
use crate::{
    data::{
        SessionScope,
        ferris::{
            Candle, Ferris,
            fear_greed::{FearGreed, HIGHEST, LOWEST, Reading, SOURCE},
        },
        net::Watch,
    },
    shell::clock::{self, ClockPrefs},
    widgets::common::{
        Shared,
        figures::{NONE, Sign},
        plot::{self, FIT_ROOM, Mode, Plot, Viewport},
        request::{Standing, Words},
    },
};

/// The slots a plot with nothing to draw yet looks at.
const UNFITTED: f64 = 100.0;
/// A day, in milliseconds.
const DAY_MS: f64 = 86_400_000.0;
/// The value the plot's line is colored about: the middle of the scale,
/// greed above it and fear below.
pub(super) const MIDDLE: f64 = 50.0;
/// The values at the plot's bottom and top: the whole scale and a tenth of
/// it past each end, which puts a round value on every line of the plot's
/// grid (10, 30, 50, 70, 90).
pub(super) const PLOT_LOW: f64 = LOWEST - 10.0;
pub(super) const PLOT_HIGH: f64 = HIGHEST + 10.0;

/// What the plot says in its middle while it has no point.
pub(super) const LOADING: &str = "Loading the index...";
pub(super) const UNAVAILABLE: &str = "The index is unavailable.";
pub(super) const EMPTY: &str = "The index has no history to plot.";
/// What the gauge says under a reading it does not have: while the index
/// loads, when it is unavailable, and when it came without one.
pub(super) const NO_READING: [&str; 3] = ["Loading...", "Unavailable", "No reading"];
/// The words the strip over the widget says how the index stands in.
pub(super) const WORDS: Words = Words::about(SOURCE);

/// A value of the index as it is written: a whole number, never `-0` (the
/// crosshair's tag reads values just under the scale's bottom).
pub(super) fn value_text(value: f64) -> String {
    let whole = value.round();
    format!("{:.0}", if whole == 0.0 { 0.0 } else { whole })
}

/// A value on the plot's axis: nothing for one off the scale (the plot
/// shows a little past each end of it).
pub(super) fn axis_text(value: f64) -> String {
    let value = value.round();
    if (LOWEST..=HIGHEST).contains(&value) {
        value_text(value)
    } else {
        String::new()
    }
}

/// The day of `reading`, which is a UTC day whatever the clock is set to
/// (`Dec 18 2026`).
pub(super) fn day_of(reading: &Reading) -> String {
    clock::format_date(
        (reading.time_ms / 1000.0).floor() as i64,
        ClockPrefs::default(),
    )
}

/// What the strip says of `index`: the latest reading's day and when the
/// next is due on the clock `prefs` sets (`Dec 18 2026 · Next Dec 19
/// 00:00`).
pub(super) fn dated(index: &FearGreed, prefs: ClockPrefs) -> String {
    let Some(current) = &index.current else {
        return String::new();
    };
    let day = day_of(current);
    match index.next_update_at_ms {
        Some(next) => {
            let due = clock::format_day_time((next / 1000.0).floor() as i64, prefs);
            format!("{day} · Next {due}")
        }
        None => day,
    }
}

/// An earlier reading the latest is compared to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Earlier {
    Yesterday,
    LastWeek,
    LastMonth,
}

impl Earlier {
    /// Every one, nearest first.
    pub const ALL: [Self; 3] = [Self::Yesterday, Self::LastWeek, Self::LastMonth];

    /// What the gauge calls it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Yesterday => "Yesterday",
            Self::LastWeek => "Last Week",
            Self::LastMonth => "Last Month",
        }
    }

    /// What ids name it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Yesterday => "yesterday",
            Self::LastWeek => "last-week",
            Self::LastMonth => "last-month",
        }
    }

    /// The reading of `index` it names; none where the history does not
    /// reach.
    pub fn of(self, index: &FearGreed) -> Option<Reading> {
        match self {
            Self::Yesterday => index.yesterday,
            Self::LastWeek => index.last_week,
            Self::LastMonth => index.last_month,
        }
    }
}

/// What `range` plots of `history`: a bar of one value a reading, oldest
/// first, counted back from the latest reading (so a history that stopped
/// still fills its range). A day alternative.me skipped has no bar: the
/// line runs straight on to the next reading.
pub(super) fn bars_of(history: &[Reading], range: Range) -> Vec<Candle> {
    let Some(latest) = history.last() else {
        return Vec::new();
    };
    let from = range
        .days()
        .map_or(f64::NEG_INFINITY, |days| latest.time_ms - days * DAY_MS);
    plot::bars_of(
        history
            .iter()
            .filter(|reading| reading.time_ms >= from)
            .map(|reading| (reading.time_ms, reading.value)),
    )
}

/// The reading the bar `bar` plots.
pub(super) fn reading_of(bar: &Candle) -> Reading {
    Reading {
        time_ms: bar.time * 1000.0,
        value: bar.close,
    }
}

/// What the plot fits besides its bars so that it shows [`PLOT_LOW`] to
/// [`PLOT_HIGH`] whatever they are: that range less the room the plot adds
/// around what it fits.
pub(super) fn fitted_scale() -> (f64, f64) {
    let span = (PLOT_HIGH - PLOT_LOW) / (1.0 + 2.0 * FIT_ROOM);
    let room = span * FIT_ROOM;
    (PLOT_LOW + room, PLOT_HIGH - room)
}

/// How far the index moved over the range plotted.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Moved {
    /// In points of the index, signed (`+6`, `-12`, `0`).
    pub change: String,
    pub sign: Sign,
}

impl Moved {
    /// How far `bars`, the series plotted, moved from its first reading to
    /// its last; a dash with fewer than two.
    pub fn of(bars: &[Candle]) -> Self {
        let moved = match (bars.first(), bars.last()) {
            (Some(first), Some(last)) if bars.len() > 1 => Some((last.close - first.close).round()),
            _ => None,
        };
        match moved {
            Some(points) if points > 0.0 => Self {
                change: format!("+{points:.0}"),
                sign: Sign::Up,
            },
            Some(points) if points < 0.0 => Self {
                change: format!("{points:.0}"),
                sign: Sign::Down,
            },
            Some(_) => Self {
                change: "0".to_owned(),
                sign: Sign::Flat,
            },
            None => Self {
                change: NONE.to_owned(),
                sign: Sign::Flat,
            },
        }
    }
}

/// The series the plot last started over for, and how it stood then.
#[derive(Clone, PartialEq)]
struct Fitted {
    range: Range,
    /// How many points it had.
    points: usize,
    /// How many times the user had moved the viewport.
    moves: u64,
}

/// A Fear & Greed Index's session state: the index, its plot, and what its
/// view says of it.
pub(crate) struct FearGreedSession {
    /// The index as it last came, whatever came after.
    pub(super) index: Memo<Option<Shared<FearGreed>>>,
    /// How it stands.
    pub(super) standing: Memo<Standing>,
    /// Its plot. Where it looks starts over, on the whole range, when
    /// another range is plotted, and follows the range as it grows until
    /// the user moves it.
    pub(super) plot: Rc<Plot>,
    /// The series plotted, updated while the history shows.
    pub(super) bars: Signal<Shared<Vec<Candle>>>,
    /// How far it moved over the range, updated with it.
    pub(super) moved: Signal<Moved>,
    /// What the plot says in its middle while it has no point.
    pub(super) status: Signal<&'static str>,
    /// The watch, which lives as long as the widget is in the workspace.
    _watch: Watch<FearGreed>,
}

impl FearGreedSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        settings: Signal<FearGreedSettings>,
    ) -> Self {
        // One request, whatever the settings: every widget showing the
        // index shares it, and every range is cut from its reply.
        let watch = scope.run(|| ferris.watch_fear_greed());
        let feed = watch.state();
        let index = computed(move || feed.with(|state| state.data.clone()).map(Shared));
        let standing =
            computed(move || Standing::read(Some(feed), |index: &FearGreed| index.stale));
        let range = computed(move || settings.with(FearGreedSettings::range));
        let charted = computed(move || settings.with(|settings| settings.show().chart()));

        let plot = Plot::new(Mode::Signed, UNFITTED);
        let bars = signal(Shared::new(Vec::new()));
        let moved = signal(Moved::of(&[]));
        let status = signal(LOADING);
        let fitted: Rc<RefCell<Option<Fitted>>> = Rc::default();
        {
            let plot = plot.clone();
            scope.while_visible(move || {
                // New data, another range, or the history shown again: the
                // plot draws again.
                {
                    let plot = plot.clone();
                    effect(move || {
                        index.with(|_| ());
                        standing.with(|_| ());
                        range.get();
                        charted.get();
                        plot.mark();
                    });
                }
                let (drawn, fitted) = (plot.clone(), fitted.clone());
                plot.drive(move || {
                    // Nothing is drawn while the gauge shows alone.
                    if !charted.get_untracked() {
                        return;
                    }
                    let plot = &drawn;
                    let range = range.get_untracked();
                    let (index, standing) = untracked(|| (index.get(), standing.get()));
                    let series = index
                        .as_ref()
                        .map_or_else(Vec::new, |index| bars_of(&index.0.history, range));
                    // Another range starts over on the whole of it; the
                    // same one grown is followed until the user looks
                    // elsewhere.
                    let refit = match &*fitted.borrow() {
                        None => true,
                        Some(last) => {
                            last.range != range
                                || (last.points != series.len() && last.moves == plot.moves())
                        }
                    };
                    if refit {
                        *fitted.borrow_mut() = Some(Fitted {
                            range,
                            points: series.len(),
                            moves: plot.moves(),
                        });
                        plot.viewport
                            .set(Viewport::showing(series.len().max(2) as f64));
                    }
                    // The whole scale shows, whatever the readings are:
                    // the bands stay where they are from range to range.
                    let (held, scene) =
                        plot.frame_with(&series, None, 0, Mode::Signed, |_, _, _| {
                            Some(fitted_scale())
                        });
                    // Greed above the middle, fear below.
                    let scene = scene.with_baseline(MIDDLE);
                    batch(|| {
                        plot.show(held, scene);
                        moved.try_set(Moved::of(&series));
                        status.try_set(
                            standing.said(!series.is_empty(), [LOADING, UNAVAILABLE, EMPTY]),
                        );
                        let same = bars.with_untracked(|shown| *shown.0 == series);
                        if !same {
                            bars.try_set(Shared::new(series));
                        }
                    });
                });
            });
        }

        Self {
            index,
            standing,
            plot,
            bars,
            moved,
            status,
            _watch: watch,
        }
    }
}
