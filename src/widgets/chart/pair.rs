//! Two markets as one series: their ratio, their spread or the premium of one
//! over the other ([`SecondAs`]), as candles.
//!
//! [`Legs`] are both markets' candles at one timeframe, each a [`Source`] of
//! its own, matched by when their bars open. A bar either lacks is left out.
//! Opens and closes are exact. Within a bar nobody can tell from candles which
//! prices the two had at one moment, so a high is made of both highs and a low
//! of both lows, widened to hold the open and the close: the header says that
//! wicks are approximate. What traded in one market is not what traded in the
//! other, so there is no volume.
//!
//! [`Quotes`] are both markets' live mid prices ([`Ferris::price_pair`]), for
//! ticks and seconds: each time either moves is a point, or goes in the bar of
//! its second. They have no history, and their wicks are exact.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use super::{
    session::{Source, Standing, Status},
    settings::{Interval, SecondAs},
};
use crate::data::ferris::{Candle, Ferris, MarketSelection, PricePairFeed, Timeframe, added_after};

/// The points or bars made of live prices that are kept.
const MAX_QUOTES: usize = 25_000;

/// `first` and `second` (oldest first) made into one bar where both have one,
/// in place of what `into` held.
pub(super) fn combine(first: &[Candle], second: &[Candle], how: SecondAs, into: &mut Vec<Candle>) {
    into.clear();
    let mut rest = second.iter().peekable();
    into.extend(first.iter().filter_map(|a| {
        while rest.next_if(|b| b.time < a.time).is_some() {}
        let b = rest.next_if(|b| b.time == a.time)?;
        let (open, close) = (how.of(a.open, b.open)?, how.of(a.close, b.close)?);
        let high = how.of(a.high, b.high).unwrap_or(open);
        let low = how.of(a.low, b.low).unwrap_or(open);
        Some(Candle {
            time: a.time,
            open,
            high: high.max(open).max(close),
            low: low.min(open).min(close),
            close,
            volume: None,
        })
    }));
}

/// Both markets' candles, and the ones made of them.
pub(super) struct Legs {
    legs: [Source; 2],
    how: SecondAs,
    step: f64,
    made: RefCell<Made>,
}

/// The bars made, and how many were added after the newest so far.
#[derive(Default)]
struct Made {
    /// Either market's changed since.
    stale: bool,
    bars: Vec<Candle>,
    /// The bars made before, whose room is used again.
    before: Vec<Candle>,
    appended: u64,
}

impl Legs {
    /// The bars of `markets` at `timeframe` made into one as `how` says, each
    /// market's in fast mode if `fast`; `on_change` hears each change of
    /// either.
    pub fn open(
        ferris: &Ferris,
        markets: [&MarketSelection; 2],
        how: SecondAs,
        timeframe: Timeframe,
        fast: bool,
        on_change: Rc<dyn Fn()>,
    ) -> Rc<Self> {
        Rc::new_cyclic(|weak: &Weak<Self>| {
            let heard: Rc<dyn Fn()> = {
                let weak = weak.clone();
                Rc::new(move || {
                    if let Some(legs) = weak.upgrade() {
                        legs.made.borrow_mut().stale = true;
                    }
                    on_change();
                })
            };
            let interval = Interval::Candles(timeframe);
            Self {
                legs: markets
                    .map(|market| Source::single(ferris, market, interval, fast, heard.clone())),
                how,
                step: timeframe.seconds(),
                made: RefCell::new(Made {
                    stale: true,
                    ..Made::default()
                }),
            }
        })
    }

    pub fn legs(&self) -> &[Source; 2] {
        &self.legs
    }

    fn refresh(&self) {
        // Not while somebody reads them, who then finds nothing changed.
        if !self.made.borrow().stale {
            return;
        }
        let mut made = self.made.borrow_mut();
        let Made {
            stale,
            bars,
            before,
            appended,
        } = &mut *made;
        *stale = false;
        std::mem::swap(bars, before);
        let [first, second] = &self.legs;
        first.with_bars(|first| {
            second.with_bars(|second| combine(first, second, self.how, bars));
        });
        *appended += added_after(before, bars);
    }

    /// The bars made, oldest first.
    pub fn with_bars<R>(&self, f: impl FnOnce(&[Candle]) -> R) -> R {
        self.refresh();
        f(&self.made.borrow().bars)
    }

    pub fn appended(&self) -> u64 {
        self.refresh();
        self.made.borrow().appended
    }

    /// Wants `slots` more bars before the oldest made: each market's from
    /// there on.
    pub fn want_older(&self, slots: usize) {
        let oldest = self.with_bars(|bars| bars.first().map(|bar| bar.time));
        let since = oldest
            .filter(|_| slots > 0)
            .map(|oldest| oldest - slots as f64 * self.step);
        for feed in self.legs.iter().filter_map(Source::candles) {
            feed.want_since(since);
        }
    }

    /// The worse of what the two markets' candles are, and which market's
    /// that is where the other's are not the same.
    pub fn status(&self, empty: bool) -> Standing {
        let each = self.legs.each_ref().map(|leg| {
            let empty = leg.with_bars(<[Candle]>::is_empty);
            leg.status(empty).status
        });
        worse(each, empty)
    }
}

/// What a pair says whose markets' candles are `each`, with (`empty`) or
/// without bars of its own.
pub(super) fn worse(each: [Status; 2], empty: bool) -> Standing {
    let [first, second] = each;
    let (status, leg) = if first.severity() >= second.severity() {
        (first, 0)
    } else {
        (second, 1)
    };
    match status {
        Status::Ready if empty => Status::NothingInCommon.into(),
        _ => Standing {
            status,
            leg: (first != second).then_some(leg),
        },
    }
}

/// Points, or bars of seconds, of two markets' live mid prices.
pub(super) struct Quotes {
    feed: RefCell<Option<PricePairFeed>>,
    how: SecondAs,
    /// A bar's length; none for a point each time either price moves.
    timeframe: Option<Timeframe>,
    bars: RefCell<Vec<Candle>>,
    /// How many of the feed's samples were taken in, by its count.
    taken: Cell<u64>,
    appended: Cell<u64>,
}

impl Quotes {
    /// Those of `markets` from now on, as `how` says; `on_change` hears each
    /// change after it is taken in, whether or not the chart shows.
    pub fn open(
        ferris: &Ferris,
        markets: [&MarketSelection; 2],
        how: SecondAs,
        timeframe: Option<Timeframe>,
        on_change: Rc<dyn Fn()>,
    ) -> Rc<Self> {
        let quotes = Rc::new(Self {
            feed: RefCell::new(None),
            how,
            timeframe,
            bars: RefCell::default(),
            taken: Cell::new(0),
            appended: Cell::new(0),
        });
        let weak = Rc::downgrade(&quotes);
        let [first, second] = markets;
        let feed = ferris.price_pair(first, second, move || {
            if let Some(quotes) = weak.upgrade() {
                quotes.take();
            }
            on_change();
        });
        *quotes.feed.borrow_mut() = Some(feed);
        quotes.take();
        quotes
    }

    /// Takes in the samples made since the last call.
    fn take(&self) {
        let feed = self.feed.borrow();
        let Some(feed) = feed.as_ref() else {
            return;
        };
        feed.with_samples(|samples, made| {
            let first = made - samples.len() as u64;
            let known = self.taken.replace(made).saturating_sub(first) as usize;
            let mut bars = self.bars.borrow_mut();
            for sample in samples.iter().skip(known) {
                if let Some(price) = self.how.of(sample.primary, sample.secondary)
                    && add(&mut bars, self.timeframe, sample.time, price)
                {
                    self.appended.set(self.appended.get() + 1);
                }
            }
            let extra = bars.len().saturating_sub(MAX_QUOTES);
            bars.drain(..extra);
        });
    }

    pub fn timeframe(&self) -> Option<Timeframe> {
        self.timeframe
    }

    pub fn with_bars<R>(&self, f: impl FnOnce(&[Candle]) -> R) -> R {
        f(&self.bars.borrow())
    }

    pub fn appended(&self) -> u64 {
        self.appended.get()
    }

    pub fn failed(&self) -> bool {
        let feed = self.feed.borrow();
        feed.as_ref().is_some_and(PricePairFeed::failed)
    }
}

/// Adds `price` at `at` (Unix seconds, no earlier than the one before) to
/// `bars`: to the newest where it is in that bar of `timeframe`. True when it
/// is a new one.
fn add(bars: &mut Vec<Candle>, timeframe: Option<Timeframe>, at: f64, price: f64) -> bool {
    let time = timeframe.map_or(at, |timeframe| timeframe.opens(at));
    match bars.last_mut() {
        Some(bar) if timeframe.is_some() && bar.time == time => {
            bar.high = bar.high.max(price);
            bar.low = bar.low.min(price);
            bar.close = price;
            false
        }
        _ => {
            bars.push(Candle {
                time,
                open: price,
                high: price,
                low: price,
                close: price,
                volume: None,
            });
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(time: f64, open: f64, high: f64, low: f64, close: f64) -> Candle {
        Candle {
            time,
            open,
            high,
            low,
            close,
            volume: Some(5.0),
        }
    }

    fn made(first: &[Candle], second: &[Candle], how: SecondAs) -> Vec<Candle> {
        let mut into = Vec::new();
        combine(first, second, how, &mut into);
        into
    }

    #[test]
    fn bars_both_markets_have_are_made_into_one() {
        let first = [
            bar(0.0, 10.0, 12.0, 8.0, 11.0),
            bar(60.0, 11.0, 14.0, 11.0, 12.0),
            bar(120.0, 12.0, 12.0, 12.0, 12.0),
        ];
        let second = [
            bar(60.0, 4.0, 7.0, 2.0, 5.0),
            bar(120.0, 5.0, 5.0, 5.0, 0.0),
            bar(180.0, 5.0, 5.0, 5.0, 5.0),
        ];
        let one = |open, high, low, close| Candle {
            volume: None,
            ..bar(60.0, open, high, low, close)
        };
        // 14 / 7 is under the open: the wick holds the open. The bar at 120
        // has no ratio at its close, the others are one market's alone.
        assert_eq!(
            made(&first, &second, SecondAs::Ratio),
            [one(2.75, 2.75, 2.4, 2.4)]
        );
        let spread = made(&first, &second, SecondAs::Spread);
        assert_eq!(spread[0], one(7.0, 7.0, 7.0, 7.0));
        assert_eq!((spread.len(), spread[1].close), (2, 12.0));
        let premium = made(&first, &second, SecondAs::Premium);
        assert_eq!(premium.len(), 1);
        assert!((premium[0].open - 175.0).abs() < 1e-9);
        assert!((premium[0].low - 140.0).abs() < 1e-9);
    }

    #[test]
    fn the_worse_market_says_how_it_is_and_which_it_is() {
        use Status::{CatchingUp, LastRun, LoadingHistory, NothingInCommon, Ready, Unavailable};
        let of = |first, second, empty| {
            let standing = worse([first, second], empty);
            (standing.status, standing.leg)
        };
        assert_eq!(of(Ready, Ready, false), (Ready, None));
        assert_eq!(of(Ready, CatchingUp, false), (CatchingUp, Some(1)));
        assert_eq!(of(LoadingHistory, Ready, true), (LoadingHistory, Some(0)));
        assert_eq!(
            of(LoadingHistory, Unavailable, true),
            (Unavailable, Some(1))
        );
        assert_eq!(of(LastRun, CatchingUp, false), (LastRun, Some(0)));
        // Both the same is nobody's in particular.
        assert_eq!(
            of(LoadingHistory, LoadingHistory, true),
            (LoadingHistory, None)
        );
        assert_eq!(of(Ready, Ready, true), (NothingInCommon, None));
    }

    #[test]
    fn live_prices_make_points_or_the_bars_of_their_seconds() {
        let mut points = Vec::new();
        assert!(add(&mut points, None, 1.2, 3.0) && add(&mut points, None, 1.3, 4.0));
        assert_eq!((points.len(), points[1].time), (2, 1.3));
        let five = Timeframe::parse("5s");
        let mut bars = Vec::new();
        assert!(add(&mut bars, five, 11.2, 3.0));
        assert!(!add(&mut bars, five, 12.0, 5.0));
        assert!(!add(&mut bars, five, 14.9, 4.0));
        assert!(add(&mut bars, five, 21.0, 4.5));
        assert_eq!(
            (bars[0].time, bars[0].open, bars[0].high, bars[0].close),
            (10.0, 3.0, 5.0, 4.0)
        );
        assert_eq!(bars[1].time, 20.0);
    }
}
