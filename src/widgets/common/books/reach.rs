//! How far a book reaches where its exchange streams few levels
//! ([`Coarser`]). Hyperliquid's live book has 20 a side, a few hundredths of
//! a percent on BTC, but it also comes in levels grouped to four, three or
//! two significant figures ([`Figures`]), 20 of those a side. A widget says
//! what it needs of a book ([`Wants`]), the grouped ones that give it are
//! followed beside the fine one, and the fine one goes on in them where it
//! ends ([`OrderBook::continued`]): its best prices, its mid price and its
//! spread stay as exact as they were.
//!
//! What a widget needs is worked out again as the price moves. So that
//! nothing is subscribed and let go again and again about a power of ten,
//! where a group becomes ten times as wide, a grouping is taken up only
//! where it would do a little to either side of the price too ([`choose`]),
//! and one held is kept until the fine book reaches well past what is needed
//! ([`Fine::reaches`]).

use std::rc::Rc;

use crate::data::{
    Keyed,
    ferris::{Ferris, Figures, MarketKey, MarketSelection, OrderBook, OrderBookFeed, Venue},
};

/// How many levels a side a grouped book has.
const LEVELS: f64 = 20.0;
/// How far the price may move, as a share of it, without a grouping just
/// taken up being the wrong one.
const MARGIN: f64 = 0.02;
/// How much further than needed the fine book reaches before the grouped
/// ones beside it are let go.
const PLENTY: f64 = 1.5;

/// A book as its exchange streams it live, to say what else is needed of it.
pub(crate) struct Fine<'a> {
    book: &'a OrderBook,
    mid: f64,
    /// The groupings followed beside it now.
    held: Vec<Figures>,
}

impl Fine<'_> {
    /// Whether both of its sides reach `share` of the mid price away from it.
    fn reaches(&self, share: f64) -> bool {
        let margin = if self.held.is_empty() { 1.0 } else { PLENTY };
        let needed = self.mid * share * margin;
        let last = |side: &[_]| {
            side.last()
                .map(|level: &crate::data::ferris::BookLevel| level.price)
        };
        let sides = [last(&self.book.bids), last(&self.book.asks)];
        sides
            .into_iter()
            .all(|last| last.is_some_and(|last| (last - self.mid).abs() >= needed))
    }

    /// The first of `options` that `fits` at the mid price, and unless it is
    /// held already, a little to either side of it.
    fn choose(
        &self,
        options: [Figures; 3],
        fits: impl Fn(Figures, f64) -> bool,
    ) -> Option<Figures> {
        options.into_iter().find(|figures| {
            let near = [1.0 - MARGIN, 1.0 + MARGIN];
            fits(*figures, self.mid)
                && (self.held.contains(figures)
                    || near.into_iter().all(|by| fits(*figures, self.mid * by)))
        })
    }
}

/// The groupings a widget needs beside a fine book.
pub(crate) type Wants = Rc<dyn Fn(&Fine) -> Vec<Figures>>;

/// None: the fine book is enough.
pub(crate) fn fine_alone() -> Wants {
    Rc::new(|_| Vec::new())
}

/// What shows levels merged into groups of `step`, `depth` of them a side,
/// needs: the coarsest grouping no coarser than that. Raw prices, and as few
/// levels as the fine book has, need none.
pub(crate) fn grouped_by(step: f64, depth: usize) -> Wants {
    Rc::new(move |fine| {
        let has = fine.book.bids.len().max(fine.book.asks.len());
        if step <= 0.0 || depth <= has {
            return Vec::new();
        }
        let fits = |figures: Figures, mid| figures.step(mid) <= step * (1.0 + 1e-9);
        let coarsest = [Figures::Two, Figures::Three, Figures::Four];
        fine.choose(coarsest, fits).into_iter().collect()
    })
}

/// What adds up the levels within each of `shares` of the mid price needs:
/// four figures where they cover it, else three.
pub(crate) fn within(shares: Vec<f64>) -> Wants {
    Rc::new(move |fine| {
        let mut wanted = Vec::new();
        for share in &shares {
            if fine.reaches(*share) {
                continue;
            }
            // The first group is the one the price is in, so a whole step of
            // them may be behind it.
            let covers = |figures: Figures, mid| {
                figures == Figures::Four && figures.step(mid) * (LEVELS - 1.0) >= mid * share
            };
            let figures = fine.choose(Figures::ALL, covers);
            wanted.push(figures.unwrap_or(Figures::Three));
        }
        wanted
    })
}

/// What follows a move of the price by `share` of it needs: the finest
/// grouping that reaches twice as far, else two figures.
pub(crate) fn past_a_move(share: f64) -> Wants {
    Rc::new(move |fine| {
        let share = share.abs() * 2.0;
        if fine.reaches(share) {
            return Vec::new();
        }
        let covers = |figures: Figures, mid| figures.step(mid) * LEVELS >= mid * share;
        let figures = fine.choose(Figures::ALL, covers);
        vec![figures.unwrap_or(Figures::Two)]
    })
}

/// The grouped books a widget follows beside the fine ones it draws.
pub(crate) struct Coarser {
    ferris: Ferris,
    /// Told of every change of theirs.
    mark: Rc<dyn Fn()>,
    held: Keyed<(MarketKey, Figures), OrderBookFeed>,
}

impl Coarser {
    pub fn new(ferris: Ferris, mark: Rc<dyn Fn()>) -> Self {
        Self {
            ferris,
            mark,
            held: Keyed::default(),
        }
    }

    /// `books`, each the newest fine book of its market, with those that
    /// stream few levels continued in the grouped ones `wants` says they
    /// need, as far as those have come. The ones no longer needed are let go.
    pub fn continued(
        &self,
        books: Vec<(&MarketSelection, Option<Rc<OrderBook>>)>,
        wants: &Wants,
    ) -> Vec<Option<Rc<OrderBook>>> {
        let mut wanted: Vec<((MarketKey, Figures), &MarketSelection)> = Vec::new();
        // The place among `books` of each that is continued, and its key.
        let mut kept: Vec<(usize, MarketKey)> = Vec::new();
        for (at, (market, book)) in books.iter().enumerate() {
            if !Venue::of(&market.exchange).book_figures {
                continue;
            }
            let Some((book, mid)) = book.as_deref().and_then(|b| Some((b, b.midpoint()?))) else {
                continue;
            };
            let key = market.identity();
            let held = self.held.with(|held| {
                let own = held.iter().filter(|((market, _), _)| *market == key);
                own.map(|((_, figures), _)| *figures).collect()
            });
            for figures in wants(&Fine { book, mid, held }) {
                let one = (key.clone(), figures);
                if !wanted.iter().any(|(known, _)| *known == one) {
                    wanted.push((one, market));
                }
            }
            kept.push((at, key));
        }
        self.held.follow(
            wanted
                .into_iter()
                .map(|((key, figures), market)| ((key, figures), (figures, market))),
            |_, _| true,
            |(figures, market)| {
                let mark = self.mark.clone();
                self.ferris
                    .grouped_order_book(market, *figures, move || mark())
            },
        );
        let mut books: Vec<_> = books.into_iter().map(|(_, book)| book).collect();
        for (at, key) in kept {
            for figures in Figures::ALL {
                let coarse = self.held.with(|held| {
                    let mut held = held.iter();
                    held.find(|((market, of), _)| *market == key && *of == figures)
                        .and_then(|(_, feed)| feed.book())
                });
                if let (Some(book), Some(coarse)) = (&mut books[at], coarse) {
                    *book = Rc::new(book.continued(&coarse, figures));
                }
            }
        }
        books
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `wants` of a book about `mid` whose sides reach `reach` away from
    /// it, with `held` followed already.
    fn wanted(wants: &Wants, mid: f64, reach: f64, held: &[Figures]) -> Vec<Figures> {
        let bids: Vec<_> = (0..20)
            .map(|at| (mid - reach * f64::from(at + 1) / 20.0, 1.0))
            .collect();
        let asks: Vec<_> = bids
            .iter()
            .map(|(price, _)| (2.0 * mid - price, 1.0))
            .collect();
        let book = OrderBook::of(&bids, &asks, 0.0);
        wants(&Fine {
            book: &book,
            mid: book.midpoint().unwrap(),
            held: held.to_vec(),
        })
    }

    use Figures::{Four, Three, Two};

    #[test]
    fn a_grouping_is_the_coarsest_book_no_coarser_than_it() {
        let of = |step: f64, mid: f64| wanted(&grouped_by(step, 200), mid, mid * 4e-4, &[]);
        // BTC and ETH, as the contract has them.
        assert_eq!(of(10.0, 49_300.0), [Four]);
        assert_eq!(of(100.0, 49_300.0), [Three]);
        assert_eq!(of(1.0, 1_891.0), [Four]);
        assert_eq!(of(10.0, 1_891.0), [Three]);
        assert_eq!(of(100.0, 1_891.0), [Two]);
        // Raw prices, a grouping finer than four figures, and a depth the
        // fine book has.
        assert_eq!(of(0.0, 49_300.0), []);
        assert_eq!(of(1.0, 49_300.0), []);
        assert_eq!(wanted(&grouped_by(10.0, 20), 49_300.0, 20.0, &[]), []);
    }

    #[test]
    fn a_band_asks_only_for_what_the_fine_book_lacks() {
        let within = |shares: &[f64]| within(shares.to_vec());
        // BTC: every band takes three figures.
        let bands = [0.005, 0.01, 0.02];
        assert_eq!(wanted(&within(&bands), 49_300.0, 20.0, &[]), [Three; 3]);
        // At 13,000 four of them reach 1.4%.
        assert_eq!(
            wanted(&within(&bands), 13_000.0, 5.0, &[]),
            [Four, Four, Three]
        );
        // A coin whose own 20 levels reach the band.
        assert_eq!(wanted(&within(&[0.005]), 100.0, 0.6, &[]), []);
        // Followed already, the grouped one is kept until the fine one
        // reaches well past it.
        assert_eq!(wanted(&within(&[0.005]), 100.0, 0.6, &[Four]), [Four]);
        assert_eq!(wanted(&within(&[0.005]), 100.0, 0.8, &[Four]), []);
    }

    #[test]
    fn a_grouping_does_not_flip_at_a_power_of_ten() {
        // Under 10,000 a group of four figures is 1 wide and over it 10: a
        // tenth as far. Neither is let go until the price is clear of it.
        let band = within(vec![0.01]);
        let of = |mid: f64, held: &[Figures]| wanted(&band, mid, 4.0, held);
        assert_eq!(of(10_050.0, &[]), [Three]);
        assert_eq!(of(10_050.0, &[Three]), [Three]);
        assert_eq!(of(10_050.0, &[Four]), [Four]);
        assert_eq!(of(9_990.0, &[Four]), [Three]);
        assert_eq!(of(10_300.0, &[Three]), [Four]);

        let grouped = grouped_by(10.0, 200);
        let of = |mid: f64, held: &[Figures]| wanted(&grouped, mid, 4.0, held);
        assert_eq!(of(99_900.0, &[]), []);
        assert_eq!(of(99_900.0, &[Four]), [Four]);
        assert_eq!(of(100_100.0, &[Four]), []);
    }

    #[test]
    fn a_move_takes_the_finest_book_that_reaches_twice_as_far() {
        let of = |share: f64| wanted(&past_a_move(share), 49_300.0, 20.0, &[]);
        assert_eq!(of(-0.001), [Four]);
        assert_eq!(of(-0.015), [Three]);
        assert_eq!(of(0.05), [Two]);
        // Two figures are the coarsest there is, however far it goes.
        assert_eq!(of(0.5), [Two]);
        assert_eq!(of(0.0001), []);
    }
}
