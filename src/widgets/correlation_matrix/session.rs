//! The Correlation Matrix's session ([`CorrelationSession`]): a lease on
//! each market's candles, and the matrix worked out of them (the widget's
//! data, described in the parent module).

use std::{cell::Cell, rc::Rc};

use nsh_core::{prelude::*, time::unix_ms};

use super::{
    correlation::{self, Return},
    settings::{CorrelationSettings, Figure, Refused},
};
use crate::{
    data::{
        Keyed, SessionScope,
        ferris::{CandleFeed, Ferris, MarketKey, Timeframe},
    },
    widgets::common::correlation::Comovement,
};

/// How a market's candles stand.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Standing {
    /// Its history has not answered yet.
    Loading,
    /// It has returns in the window.
    Ready,
    /// Its history answered (or failed) with no bar in the window.
    Unavailable,
}

/// The matrix as last worked out: the markets it is of, how each one's
/// candles stand, and every pair's figure.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Matrix {
    /// The markets, in the settings' order.
    keys: Vec<MarketKey>,
    standing: Vec<Standing>,
    /// A row of figures per market, row by row.
    cells: Vec<Comovement>,
    /// What they are figures of.
    pub figure: Figure,
}

impl Matrix {
    /// The matrix of `figure` of `series`, a market's returns each, in
    /// `keys`' order.
    pub fn of(
        keys: Vec<MarketKey>,
        standing: Vec<Standing>,
        series: &[Vec<Return>],
        figure: Figure,
    ) -> Self {
        Self {
            keys,
            standing,
            cells: correlation::matrix(series, figure),
            figure,
        }
    }

    /// Where `market` is in it, if it is one of its markets.
    fn position(&self, market: &MarketKey) -> Option<usize> {
        self.keys.iter().position(|key| key == market)
    }

    /// The figure of the two markets `row` and `column` name; none while
    /// it was not worked out of both (the settings changed a moment ago).
    /// Found by the markets, not by where they are listed, so a matrix of
    /// other markets still gives the pairs it has while the next one is
    /// worked out.
    pub fn cell(&self, row: &MarketKey, column: &MarketKey) -> Option<Comovement> {
        let (row, column) = (self.position(row)?, self.position(column)?);
        self.cells.get(row * self.keys.len() + column).copied()
    }

    /// How `market`'s candles stand; none while it is not one of its
    /// markets.
    pub fn standing(&self, market: &MarketKey) -> Option<Standing> {
        self.standing.get(self.position(market)?).copied()
    }
}

/// The candle leases, one per market at the timeframe compared.
type Feeds = Keyed<(MarketKey, Timeframe), CandleFeed>;

/// The matrix of `figure` of what `feeds` hold now: every market's returns over the
/// `bars` bars up to the newest one any of them has closed by `now` (Unix
/// seconds), so every pair is compared over the same stretch of time.
fn matrix_of(feeds: &Feeds, timeframe: Timeframe, bars: u16, figure: Figure, now: f64) -> Matrix {
    let step = timeframe.seconds() as i64;
    feeds.with(|held| {
        let newest = held
            .iter()
            .filter_map(|(_, feed)| {
                feed.with_candles(|candles| correlation::newest_closed(candles, step, now))
            })
            .max();
        let series: Vec<Vec<Return>> = held
            .iter()
            .map(|(_, feed)| {
                newest.map_or_else(Vec::new, |newest| {
                    let from = newest - (i64::from(bars) - 1) * step;
                    feed.with_candles(|candles| correlation::returns(candles, step, from..=newest))
                })
            })
            .collect();
        let standing = held
            .iter()
            .zip(&series)
            .map(|((_, feed), returns)| {
                if !returns.is_empty() {
                    Standing::Ready
                } else if feed.loading() {
                    Standing::Loading
                } else {
                    Standing::Unavailable
                }
            })
            .collect();
        let keys = held.iter().map(|((key, _), _)| key.clone()).collect();
        Matrix::of(keys, standing, &series, figure)
    })
}

/// A Correlation Matrix's session state: the matrix its view shows, and
/// what it says of the last change to its markets (its feeds live in the
/// effects `new` starts).
pub(crate) struct CorrelationSession {
    pub(super) matrix: Signal<Matrix>,
    /// Why the last change to the markets was not made, until the next
    /// one: the widget's own strip says it, whether its matrix or its
    /// settings panel asked.
    pub(super) refusal: Signal<Option<Refused>>,
}

impl CorrelationSession {
    /// A matrix following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        settings: Signal<CorrelationSettings>,
    ) -> Self {
        let matrix = signal(Matrix::default());
        let feeds: Rc<Feeds> = Rc::default();
        // Bars arrived, or the settings changed, since the matrix was last
        // worked out; `wake` is bumped when it is set, so a visible widget
        // schedules a frame.
        let dirty = Rc::new(Cell::new(true));
        let wake = signal(0_u64);
        let mark: Rc<dyn Fn()> = {
            let (dirty, wakes) = (dirty.clone(), Cell::new(0_u64));
            Rc::new(move || {
                if !dirty.replace(true) {
                    wakes.set(wakes.get().wrapping_add(1));
                    wake.try_set(wakes.get());
                }
            })
        };

        // A lease per market at the timeframe compared: one already held
        // is kept, and the rest are let go once the new ones are held. A
        // feed tells of each change from the socket's callback, where the
        // matrix is only marked.
        let wanted = computed(move || settings.with(CorrelationSettings::markets));
        let timeframe = computed(move || settings.with(CorrelationSettings::timeframe));
        {
            let (feeds, mark) = (feeds.clone(), mark.clone());
            effect(move || {
                let (markets, timeframe) = (wanted.get(), timeframe.get());
                untracked(|| {
                    feeds.follow(
                        markets
                            .iter()
                            .map(|market| ((market.identity(), timeframe), market)),
                        |_, _| true,
                        |market| {
                            let mark = mark.clone();
                            ferris.candles(market, timeframe, move || mark())
                        },
                    );
                });
                mark();
            });
        }
        // Another lookback or figure is another matrix of the same bars.
        let bars = computed(move || settings.with(CorrelationSettings::bars));
        let figure = computed(move || settings.with(CorrelationSettings::figure));
        {
            let mark = mark.clone();
            effect(move || {
                bars.get();
                figure.get();
                mark();
            });
        }

        // While it shows, the matrix is worked out a frame after a mark, at
        // most once a frame; a hidden one keeps its leases and works
        // nothing out.
        scope.while_visible(move || {
            let (feeds, dirty) = (feeds.clone(), dirty.clone());
            effect(move || {
                wake.get();
                if !dirty.get() {
                    return;
                }
                let (feeds, dirty) = (feeds.clone(), dirty.clone());
                spawn(async move {
                    next_frame().await;
                    if !dirty.replace(false) {
                        return;
                    }
                    let next = matrix_of(
                        &feeds,
                        timeframe.get_untracked(),
                        bars.get_untracked(),
                        figure.get_untracked(),
                        unix_ms() / 1_000.0,
                    );
                    // The forming bar is left out, so most changes of a
                    // feed leave the matrix as it was.
                    if matrix.with_untracked(|shown| *shown != next) {
                        matrix.try_set(next);
                    }
                });
            });
        });

        Self {
            matrix,
            refusal: signal(None),
        }
    }
}
