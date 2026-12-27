//! What a move to a pinned price would set off on one exchange, by the
//! positions followed there and its order book as it is now ([`run`]).
//!
//! 1. The positions liquidated between the mark and the pinned price are
//!    added up.
//! 2. That size is filled against the bids from the pinned price down (the
//!    asks from it up, for a rise). The last level it reaches is the next
//!    price.
//! 3. The positions liquidated between the two prices follow, against what
//!    the book has left, until nothing new is liquidated or the book ends.
//!
//! Past an exchange's finest levels the book may come grouped by price
//! ([`BookLevel::width`]). What a group holds is taken to be spread evenly
//! over its prices: the one the pinned price falls in counts for the part past
//! it, and one that is not used up is reached as far as it was.
//!
//! Nothing is guessed at: where the loaded book ends the effect is unknown
//! from there, and what the wallets that are not followed hold is left out.

use super::tally::Exit;
use crate::data::{ferris::BookLevel, portfolio::Direction};

/// How far apart two prices are that are the same one: what working a price
/// out of a percentage takes off or adds to it.
const SAME: f64 = 1e-9;

/// An exchange's order book, on the side a cascade eats into.
#[derive(Clone, Copy, Debug)]
pub(super) enum Book<'a> {
    /// It is on its way.
    Waiting,
    /// There is none to have.
    Missing,
    /// It trades against a pool, which has none.
    Pool,
    /// Its levels, from the best price outward.
    Levels(&'a [BookLevel]),
}

/// Positions forced out together, and what closing them does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Round {
    /// What they are worth at the mark.
    pub value: f64,
    /// How far closing them moves the price; none where that is not known.
    pub reached: Option<f64>,
}

/// Where a cascade ends, and why.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum End {
    /// Nothing more is liquidated.
    Stops,
    /// The loaded book is used up at this price: what follows is not known.
    BookEnds(f64),
    /// The loaded book ends at this price, before the pinned one.
    ShortOfPin(f64),
    /// Its book is on its way.
    Waiting,
    /// There is no book to fill against.
    NoBook,
    /// Its pool takes them, and its price stays where it is.
    Pool,
}

/// What a move to a price sets off on one exchange.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Cascade {
    /// The price moved to.
    pub pin: f64,
    /// Each forced out by the one before it; none where the move itself
    /// forces nobody out.
    pub rounds: Vec<Round>,
    pub end: End,
    /// How many of the side's positions are forced out, the nearest first.
    pub taken: usize,
    /// It was filled against levels grouped by price, so where it gets to is
    /// an estimate.
    pub estimated: bool,
}

/// What a move from `mark` to `pin` sets off among `exits`, the positions it
/// liquidates on the way with the nearest first, against `book`.
pub(super) fn run(
    direction: Direction,
    exits: &[Exit],
    mark: f64,
    pin: f64,
    book: Book,
) -> Cascade {
    // Whether a price moving to `to` gets as far as `price`.
    let passes = |price: f64, to: f64| match direction {
        Direction::Long => price >= to * (1.0 - SAME),
        Direction::Short => price <= to * (1.0 + SAME),
    };
    let mut taken = 0;
    // The size of the positions not taken yet that a move to `to` takes.
    let mut take = |to: f64| {
        let from = taken;
        while exits.get(taken).is_some_and(|exit| passes(exit.price, to)) {
            taken += 1;
        }
        exits[from..taken].iter().map(|exit| exit.size).sum::<f64>()
    };
    let mut rounds = Vec::new();
    let mut estimated = false;
    let mut size = take(pin);
    let mut push = |size: f64, reached: Option<f64>| {
        rounds.push(Round {
            value: size * mark,
            reached,
        });
    };
    let end = 'end: {
        if size <= 0.0 {
            break 'end End::Stops;
        }
        let levels = match book {
            Book::Waiting => {
                push(size, None);
                break 'end End::Waiting;
            }
            Book::Pool => {
                push(size, None);
                break 'end End::Pool;
            }
            Book::Levels(levels) if !levels.is_empty() => levels,
            Book::Missing | Book::Levels(_) => {
                push(size, None);
                break 'end End::NoBook;
            }
        };
        let last = levels[levels.len() - 1].price;
        if !passes(pin, last) {
            push(size, None);
            break 'end End::ShortOfPin(last);
        }
        // A move to the pinned price has been through the levels before it,
        // and the part before it of a group it is in.
        let mut levels = levels.iter().filter(|level| passes(pin, level.price));
        // The level reached last: what it has left of what it had, and the
        // prices it goes from and to.
        let (mut left, mut had, mut from, mut to) = (0.0, 1.0, pin, pin);
        loop {
            let mut open = size;
            while open > left {
                open -= left;
                let Some(level) = levels.next() else {
                    push(size, None);
                    break 'end End::BookEnds(last);
                };
                to = level.price;
                let whole = match direction {
                    Direction::Long => to + level.width,
                    Direction::Short => to - level.width,
                };
                from = if passes(whole, pin) { pin } else { whole };
                let part = if level.width > 0.0 {
                    ((from - to).abs() / level.width).min(1.0)
                } else {
                    1.0
                };
                estimated |= level.width > 0.0;
                had = level.amount * part;
                left = had;
            }
            left -= open;
            // Reached whole, unless it is a group with something left.
            let share = if had > 0.0 { 1.0 - left / had } else { 1.0 };
            let at = if from == to {
                to
            } else {
                from + (to - from) * share
            };
            push(size, Some(at));
            size = take(at);
            if size <= 0.0 {
                break 'end End::Stops;
            }
        }
    };
    Cascade {
        pin,
        rounds,
        end,
        taken,
        estimated,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Positions of these prices and sizes, the nearest first.
    fn exits(held: &[(f64, f64)]) -> Vec<Exit> {
        let exit = |(price, size): &(f64, f64)| Exit {
            price: *price,
            size: *size,
            step: None,
        };
        held.iter().map(exit).collect()
    }

    fn levels(rows: &[(f64, f64)]) -> Vec<BookLevel> {
        crate::widgets::common::books::testing::side(rows)
    }

    /// Each round's size and the price it reaches.
    fn rounds(cascade: &Cascade) -> Vec<(f64, Option<f64>)> {
        let sized = |round: &Round| ((round.value * 1e6).round() / 1e8, round.reached);
        cascade.rounds.iter().map(sized).collect()
    }

    /// What a fall from 100 to `pin` does to longs, and that a rise as far
    /// does the same to shorts, everything mirrored about 100.
    fn both_ways(
        held: &[(f64, f64)],
        book: &[(f64, f64)],
        pin: f64,
        wanted: &[(f64, Option<f64>)],
        end: End,
        taken: usize,
    ) {
        let turn = |price: f64| 200.0 - price;
        let turned = |rows: &[(f64, f64)]| -> Vec<(f64, f64)> {
            rows.iter()
                .map(|(price, size)| (turn(*price), *size))
                .collect()
        };
        for up in [false, true] {
            let (direction, held, book, pin) = if up {
                (Direction::Short, turned(held), turned(book), turn(pin))
            } else {
                (Direction::Long, held.to_vec(), book.to_vec(), pin)
            };
            let at = |price: f64| if up { turn(price) } else { price };
            let book = levels(&book);
            let made = run(direction, &exits(&held), 100.0, pin, Book::Levels(&book));
            let wanted: Vec<_> = wanted
                .iter()
                .map(|(size, reached)| (*size, reached.map(at)))
                .collect();
            assert_eq!(rounds(&made), wanted, "{direction:?}");
            let end = match end {
                End::BookEnds(price) => End::BookEnds(at(price)),
                End::ShortOfPin(price) => End::ShortOfPin(at(price)),
                other => other,
            };
            assert_eq!((made.end, made.taken), (end, taken), "{direction:?}");
            assert!((made.pin - pin).abs() < 1e-9);
        }
    }

    const BOOK: [(f64, f64); 6] = [
        (99.5, 50.0),
        (98.0, 4.0),
        (97.5, 3.0),
        (97.0, 3.0),
        (96.5, 5.0),
        (96.0, 5.0),
    ];

    #[test]
    fn what_is_forced_out_can_force_out_more() {
        // Six are sold from 98 down: four there and two at 97.5, which is
        // where two more go. The one left at 97.5 and one at 97 take them,
        // and nobody else is as near.
        both_ways(
            &[(99.0, 2.0), (98.0, 4.0), (97.6, 2.0), (96.0, 9.0)],
            &BOOK,
            98.0,
            &[(6.0, Some(97.5)), (2.0, Some(97.0))],
            End::Stops,
            3,
        );
    }

    #[test]
    fn a_book_deep_enough_stops_it_at_once() {
        // The bid at 99.5 is not counted: the price has fallen past it.
        both_ways(
            &[(98.5, 4.0), (97.9, 3.0)],
            &BOOK,
            98.0,
            &[(4.0, Some(98.0))],
            End::Stops,
            1,
        );
        // Nobody is liquidated on the way: no book is needed.
        both_ways(&[(97.0, 3.0)], &[], 98.0, &[], End::Stops, 0);
    }

    #[test]
    fn past_the_end_of_the_book_nothing_is_said() {
        // The second round is more than the rest of the book. The position
        // at 95 stays out of it: how far the price goes is not known.
        both_ways(
            &[(98.0, 6.0), (97.5, 40.0), (96.0, 1.0), (95.0, 1.0)],
            &BOOK,
            98.0,
            &[(6.0, Some(97.5)), (40.0, None)],
            End::BookEnds(96.0),
            2,
        );
        // Already the first one.
        both_ways(
            &[(98.0, 21.0)],
            &BOOK,
            98.0,
            &[(21.0, None)],
            End::BookEnds(96.0),
            1,
        );
        // Exactly the whole of it is still in the book.
        both_ways(
            &[(98.0, 20.0)],
            &BOOK,
            98.0,
            &[(20.0, Some(96.0))],
            End::Stops,
            1,
        );
        // Pinned past the book: only who the move itself forces out.
        both_ways(
            &[(98.0, 6.0), (90.0, 1.0)],
            &BOOK,
            95.0,
            &[(6.0, None)],
            End::ShortOfPin(96.0),
            1,
        );
    }

    #[test]
    fn without_a_book_only_the_move_itself_counts() {
        let held = exits(&[(98.0, 6.0), (90.0, 1.0)]);
        for (book, end) in [
            (Book::Waiting, End::Waiting),
            (Book::Missing, End::NoBook),
            (Book::Pool, End::Pool),
            (Book::Levels(&[]), End::NoBook),
        ] {
            let made = run(Direction::Long, &held, 100.0, 95.0, book);
            assert_eq!(rounds(&made), [(6.0, None)]);
            assert_eq!((made.end, made.taken), (end, 1));
        }
    }

    #[test]
    fn a_group_the_price_is_in_counts_for_its_part() {
        // One group of 10 coins holds 97 to 99, one of 4 holds 95 to 97.
        for up in [false, true] {
            let at = |price: f64| if up { 200.0 - price } else { price };
            let (direction, book) = if up {
                (
                    Direction::Short,
                    levels(&[(at(97.0), 10.0), (at(95.0), 4.0)]),
                )
            } else {
                (Direction::Long, levels(&[(97.0, 10.0), (95.0, 4.0)]))
            };
            let mut book = book;
            for level in &mut book {
                level.width = 2.0;
            }
            let run = |held: &[(f64, f64)]| {
                let held: Vec<_> = held.iter().map(|(p, size)| (at(*p), *size)).collect();
                run(
                    direction,
                    &exits(&held),
                    100.0,
                    at(98.0),
                    Book::Levels(&book),
                )
            };
            let near = |reached: Option<f64>, wanted: f64| {
                let reached = reached.expect("it is in the book");
                assert!((reached - at(wanted)).abs() < 1e-9, "{reached}, {wanted}");
            };
            // Half of it is past the pinned price: five coins, of which two
            // are taken, two fifths of the way to 97.
            let made = run(&[(98.5, 2.0), (97.0, 1.0)]);
            assert!(made.estimated);
            near(made.rounds[0].reached, 97.6);
            assert_eq!((made.rounds.len(), made.end), (1, End::Stops));
            // A position there is next, and starts where the first ended.
            let made = run(&[(98.5, 2.0), (97.8, 4.0)]);
            near(made.rounds[1].reached, 96.5);
            // More than the five and the four is past the end.
            let made = run(&[(98.5, 9.5)]);
            assert_eq!(made.end, End::BookEnds(at(95.0)));
        }
    }
}
