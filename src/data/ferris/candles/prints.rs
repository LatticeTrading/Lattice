//! Candles made of a market's trades, for a feed no candle stream fills
//! ([`Live`](super::Live)): seconds an exchange has no candles of, and the
//! bar forming on one that publishes candles but does not stream them
//! (Lighter).
//!
//! A print goes in the bar its time is in: it reaches the high or the low,
//! adds to the volume, and is the open or the close while none came earlier
//! or later, for the prints a snapshot or a cut brings come after newer
//! ones. A bar nothing traded in does not exist.
//!
//! Where the exchange has candles, its own are the ones kept: what it says
//! of a bar replaces what the prints made of it, and only prints after that
//! are added to the bar still forming. They are asked for again once each
//! bar closes and once the trades are back after a cut ([`Prints::due`]).

use std::collections::VecDeque;

use super::{Candle, State, Timeframe};

/// The bars whose first and last print are remembered: what comes late is
/// not older.
const EDGES: usize = 1_000;

/// When the prints a bar's open and its close are from printed.
#[derive(Clone, Copy, Debug)]
struct Edge {
    time: f64,
    first: f64,
    last: f64,
}

/// What a feed made of trades knows of its bars.
#[derive(Debug, Default)]
pub(super) struct Prints {
    /// The newest bar the exchange gave, by its open, and until when it says
    /// what traded in it.
    given: Option<(f64, f64)>,
    /// The newest bars' edges, oldest first.
    edges: VecDeque<Edge>,
    /// The exchange has something newer to say than it was last asked.
    pub(super) due: bool,
    /// Trades were cut since it was last asked: a bar may lack some.
    pub(super) missed: bool,
}

impl Prints {
    /// Whether what printed at `at`, in the bar that opened at `time`, is
    /// told already by what the exchange gave.
    fn told(&self, time: f64, at: f64) -> bool {
        self.given
            .is_some_and(|(bar, until)| time < bar || (time == bar && at <= until))
    }

    /// The exchange gave its bars up to the one that opened at `newest`, and
    /// says what traded until `until`; `whole`: there are no more.
    pub(super) fn given(&mut self, newest: Option<f64>, until: f64, whole: bool) {
        if let Some(newest) = newest {
            self.given = Some((newest, until));
            self.edges.retain(|edge| edge.time > newest);
        }
        self.due = !whole;
        self.missed &= !whole;
    }

    /// The bar whose prints are added to after what the exchange gave of it.
    pub(super) fn resumes(&self) -> Option<f64> {
        self.given.map(|(bar, _)| bar)
    }

    /// The edges of the bar that opened at `time`, which is there already.
    fn edge(&mut self, time: f64) -> &mut Edge {
        let at = self.edges.partition_point(|edge| edge.time < time);
        if self.edges.get(at).is_none_or(|edge| edge.time != time) {
            // Its open is the exchange's, and so is its close until a print
            // after it; one forgotten keeps both.
            let last = match self.given {
                Some((bar, until)) if bar == time => until,
                _ => f64::INFINITY,
            };
            let first = f64::NEG_INFINITY;
            self.edges.insert(at, Edge { time, first, last });
        }
        &mut self.edges[at]
    }
}

impl State {
    /// Puts a print of `amount` at `price`, printed at `at` (Unix seconds),
    /// in its bar. True when a bar changed.
    pub(super) fn print(&mut self, timeframe: Timeframe, at: f64, price: f64, amount: f64) -> bool {
        let time = timeframe.opens(at);
        if !(price.is_finite() && price > 0.0 && at.is_finite()) || self.prints.told(time, at) {
            return false;
        }
        let index = self.candles.partition_point(|bar| bar.time < time);
        match self.candles.get_mut(index) {
            Some(bar) if bar.time == time => {
                bar.high = bar.high.max(price);
                bar.low = bar.low.min(price);
                bar.volume = bar.volume.map(|volume| volume + amount);
                let edge = self.prints.edge(time);
                if at < edge.first {
                    (edge.first, bar.open) = (at, price);
                }
                if at >= edge.last {
                    (edge.last, bar.close) = (at, price);
                }
            }
            _ => {
                let edges = &mut self.prints.edges;
                let place = edges.partition_point(|edge| edge.time < time);
                let (first, last) = (at, at);
                edges.insert(place, Edge { time, first, last });
                // One in front of them all moves no bar from the newest.
                self.appended += u64::from(index > 0 || self.candles.is_empty());
                self.candles.insert(
                    index,
                    Candle {
                        time,
                        open: price,
                        high: price,
                        low: price,
                        close: price,
                        volume: Some(amount),
                    },
                );
                self.trim();
            }
        }
        let extra = self.prints.edges.len().saturating_sub(EDGES);
        self.prints.edges.drain(..extra);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(state: &State) -> Vec<(f64, f64, f64, f64, f64, Option<f64>)> {
        let bars = state.candles.iter();
        bars.map(|bar| (bar.time, bar.open, bar.high, bar.low, bar.close, bar.volume))
            .collect()
    }

    #[test]
    fn prints_make_the_bars_they_are_in_whatever_order_they_come_in() {
        let five = Timeframe::parse("5s").expect("five seconds");
        let mut state = State::default();
        // The stream spoke first, then the snapshot of what was before.
        for (at, price) in [(103.0, 12.0), (111.5, 15.0), (100.0, 10.0), (101.0, 9.0)] {
            assert!(state.print(five, at, price, 2.0));
        }
        // Nothing traded from 105 to 110, so there is no bar of it.
        assert_eq!(
            shown(&state),
            [
                (100.0, 10.0, 12.0, 9.0, 12.0, Some(6.0)),
                (110.0, 15.0, 15.0, 15.0, 15.0, Some(2.0)),
            ]
        );
        assert_eq!(state.appended, 2);
        assert!(!state.print(five, 112.0, f64::NAN, 1.0));
        assert!(!state.print(five, 112.0, 0.0, 1.0));
        // One before them all moves none of them from the newest.
        assert!(state.print(five, 96.0, 8.0, 1.0));
        assert_eq!((state.appended, state.candles.len()), (2, 3));
    }

    #[test]
    fn the_exchanges_candle_is_the_one_kept_and_later_prints_go_on_from_it() {
        let minute = Timeframe::M1;
        let given = |time: f64, close: f64| Candle {
            time,
            open: 10.0,
            high: 20.0,
            low: 5.0,
            close,
            volume: Some(100.0),
        };
        let mut state = State {
            by_trades: true,
            ..State::default()
        };
        // The end of a minute the app did not see begin.
        state.print(minute, 110.0, 11.0, 1.0);
        state.fill(vec![given(60.0, 11.0), given(120.0, 12.0)], true);
        state.prints.given(Some(120.0), 130.0, true);
        // Told already, by the bar before and by the forming one.
        assert!(!state.print(minute, 115.0, 30.0, 1.0));
        assert!(!state.print(minute, 130.0, 30.0, 1.0));
        assert!(state.print(minute, 131.0, 21.0, 1.5));
        assert_eq!(
            shown(&state),
            [
                (60.0, 10.0, 20.0, 5.0, 11.0, Some(100.0)),
                (120.0, 10.0, 21.0, 5.0, 21.0, Some(101.5)),
            ]
        );
        // The next minute is the prints' alone, until the exchange gives it,
        // however much less it says traded.
        assert!(state.print(minute, 185.0, 22.0, 500.0));
        assert_eq!(state.candles[2].open, 22.0);
        state.fill(vec![given(120.0, 21.0), given(180.0, 23.0)], true);
        assert_eq!(state.candles[1], given(120.0, 21.0));
        assert_eq!(state.candles[2], given(180.0, 23.0));
    }
}
