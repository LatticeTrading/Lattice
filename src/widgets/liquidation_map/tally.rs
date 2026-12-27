//! What the Liquidation Map draws, worked out of the positions of the
//! exchanges it shows ([`Stack`], [`Map`]).
//!
//! A position is placed by how far its liquidation price is from the mark of
//! its own exchange, as a fraction of it, so the exchanges' bars stand on
//! each other although their marks differ by a little. Longs are liquidated
//! below the mark and shorts above it. One whose price the mark has passed
//! since it was read goes at the next tick: it is in the step beside the
//! mark.
//!
//! Every dollar the exchange's positions are worth is in one place
//! ([`Side`]): a step, beyond the range, without a liquidation price, not
//! read, or in what the reply left out. So they add up to all that is
//! followed.

use std::collections::HashSet;

use super::settings::Range;
use crate::data::{
    ferris::census::{CensusPosition, Coverage, Liquidation, Positions},
    portfolio::{Direction, short_address},
};

/// How many of a step's wallets are named.
const LARGEST: usize = 3;

/// A wallet with a position in a step.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Wallet {
    pub address: Option<String>,
    /// What it is called without a name of the user's: its public name, else
    /// its address in short or its account's number.
    pub called: String,
    /// What its position is worth.
    pub value: f64,
}

/// The positions liquidated within one step of the price.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Step {
    pub value: f64,
    /// How many wallets hold them.
    pub wallets: usize,
    /// The largest of them, largest first.
    pub largest: Vec<Wallet>,
}

/// A position with a liquidation price.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Exit {
    pub price: f64,
    /// In coins.
    pub size: f64,
    /// The step it is in; none beyond the range.
    pub step: Option<usize>,
}

/// The longs, or the shorts, of one exchange, in dollars.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Side {
    /// From the mark outward.
    pub steps: Vec<Step>,
    /// Those with a liquidation price, on the map or beyond it, the first one
    /// the price comes to first.
    pub exits: Vec<Exit>,
    /// Liquidated further away than the map reaches.
    pub beyond: f64,
    /// What the exchange says has no liquidation price.
    pub without: f64,
    /// Whose liquidation price Ferris did not read.
    pub unread: f64,
    /// The small ones the reply left out.
    pub rest: f64,
}

impl Side {
    /// All that is followed.
    pub fn total(&self) -> f64 {
        self.mapped() + self.beyond + self.without + self.unread + self.rest
    }

    /// What the first `count` of [`Self::exits`] are worth in each step, at
    /// `mark`.
    pub fn taken(&self, count: usize, mark: f64) -> Vec<f64> {
        let mut steps = vec![0.0; self.steps.len()];
        for exit in &self.exits[..count.min(self.exits.len())] {
            if let Some(step) = exit.step {
                steps[step] += exit.size * mark;
            }
        }
        steps
    }

    /// What the steps add up to.
    pub fn mapped(&self) -> f64 {
        self.steps.iter().map(|step| step.value).sum()
    }
}

/// One exchange's bars.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Stack {
    pub exchange: &'static str,
    /// What the exchange marks the market at.
    pub mark: f64,
    pub coverage: Coverage,
    pub long: Side,
    pub short: Side,
    /// Whether a whole account backs one of those with a liquidation price.
    pub cross: bool,
}

fn wallet(held: &CensusPosition, value: f64) -> Wallet {
    let address = held.address.as_deref().map(short_address);
    let number = held.account_id.map(|number| format!("Account {number}"));
    let called = held.name.clone().or(address).or(number);
    Wallet {
        address: held.address.clone(),
        called: called.unwrap_or_else(|| "Unnamed account".to_owned()),
        value,
    }
}

impl Stack {
    /// The bars of `positions` on `exchange`, marked at `mark`, over `range`.
    pub fn of(exchange: &'static str, positions: &Positions, mark: f64, range: Range) -> Self {
        let empty = |rest: f64| {
            let held: Vec<Vec<&CensusPosition>> = vec![Vec::new(); range.steps()];
            let side = Side {
                rest,
                ..Side::default()
            };
            (side, held)
        };
        let mut long = empty(positions.rest.long);
        let mut short = empty(positions.rest.short);
        for held in &positions.positions {
            let value = held.size.abs() * mark;
            let is_long = held.size > 0.0;
            let (side, steps) = if is_long { &mut long } else { &mut short };
            match held.liquidation {
                Liquidation::None => side.without += value,
                Liquidation::NotRead => side.unread += value,
                Liquidation::At(price) => {
                    let step = step_of(away(is_long, mark, price), range);
                    side.exits.push(Exit {
                        price,
                        size: held.size.abs(),
                        step,
                    });
                    match step {
                        Some(step) => steps[step].push(held),
                        None => side.beyond += value,
                    }
                }
            }
        }
        let made = |(side, steps): (Side, Vec<Vec<&CensusPosition>>)| Side {
            steps: steps
                .into_iter()
                .map(|mut held| {
                    held.sort_by(|a, b| b.size.abs().total_cmp(&a.size.abs()));
                    let own: HashSet<_> = held
                        .iter()
                        .map(|held| (&held.address, held.account_id))
                        .collect();
                    let worth = |held: &CensusPosition| held.size.abs() * mark;
                    Step {
                        value: held.iter().map(|held| worth(held)).sum(),
                        wallets: own.len(),
                        largest: held
                            .iter()
                            .take(LARGEST)
                            .map(|held| wallet(held, worth(held)))
                            .collect(),
                    }
                })
                .collect(),
            ..side
        };
        long.0.exits.sort_by(|a, b| b.price.total_cmp(&a.price));
        short.0.exits.sort_by(|a, b| a.price.total_cmp(&b.price));
        Self {
            exchange,
            mark,
            coverage: positions.coverage,
            long: made(long),
            short: made(short),
            cross: positions.positions.iter().any(|held| {
                held.cross == Some(true) && matches!(held.liquidation, Liquidation::At(_))
            }),
        }
    }

    pub fn side(&self, direction: Direction) -> &Side {
        match direction {
            Direction::Long => &self.long,
            Direction::Short => &self.short,
        }
    }
}

/// How far a position is from being liquidated at `price`, as a fraction of
/// `mark`: none once the mark is past it.
fn away(long: bool, mark: f64, price: f64) -> f64 {
    let room = if long { mark - price } else { price - mark };
    (room / mark).max(0.0)
}

/// The step `away` from the mark; none beyond `range`.
fn step_of(away: f64, range: Range) -> Option<usize> {
    /// What dividing takes off a round figure: 2% away starts the step from
    /// 2%, and does not end the one before.
    const ROUNDS: f64 = 1e-9;
    let steps = away / range.reach() * range.steps() as f64 + ROUNDS;
    let last = range.steps() - 1;
    (steps <= range.steps() as f64 + 2.0 * ROUNDS).then(|| (steps as usize).min(last))
}

/// A move of the price the user pinned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Pin {
    /// Whom it liquidates: longs as it falls, shorts as it rises.
    pub direction: Direction,
    /// How far it goes, as a fraction of the mark: below zero for a fall.
    pub moved: f64,
}

/// A liquidation price of the connected wallet's own.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Mine {
    pub exchange: &'static str,
    pub direction: Direction,
    pub price: f64,
    /// The mark its exchange measures it against.
    pub mark: f64,
}

/// The whole map: every exchange's bars, on the first one's price.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Map {
    pub range: Range,
    /// From the bottom of the stack up.
    pub stacks: Vec<Stack>,
    pub mine: Vec<Mine>,
}

/// A step of the map: which way what it holds is liquidated, and how many
/// steps from the mark it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Place {
    pub direction: Direction,
    pub step: usize,
}

impl Map {
    /// What the axis is marked at: the first exchange's mark.
    pub fn mark(&self) -> Option<f64> {
        self.stacks.first().map(|stack| stack.mark)
    }

    /// What every exchange has at `place`.
    pub fn height(&self, place: Place) -> f64 {
        let stacks = self.stacks.iter();
        stacks
            .map(|stack| stack.side(place.direction).steps[place.step].value)
            .sum()
    }

    /// Everything liquidated from the mark through `place`.
    pub fn running(&self, place: Place) -> f64 {
        let steps = 0..=place.step;
        steps.map(|step| self.height(Place { step, ..place })).sum()
    }

    /// The fractions of the mark `place` lies between, the nearer one first:
    /// below zero for longs.
    pub fn between(&self, place: Place) -> (f64, f64) {
        let width = self.range.reach() / self.range.steps() as f64;
        let sign = match place.direction {
            Direction::Long => -1.0,
            Direction::Short => 1.0,
        };
        let at = |step: usize| sign * width * step as f64;
        (at(place.step), at(place.step + 1))
    }

    /// The move through the whole of `place`, which is what a press on it pins.
    pub fn pin(&self, place: Place) -> Pin {
        Pin {
            direction: place.direction,
            moved: self.between(place).1,
        }
    }

    /// The place `price` on the axis is in.
    pub fn at(&self, price: f64) -> Option<Place> {
        let moved = price / self.mark()? - 1.0;
        Some(Place {
            direction: if moved < 0.0 {
                Direction::Long
            } else {
                Direction::Short
            },
            step: step_of(moved.abs(), self.range)?,
        })
    }

    /// Where `price` on an exchange marked at `mark` is on the axis: as far
    /// from its mark, in percent, as there.
    pub fn moved(&self, price: f64, mark: f64) -> Option<f64> {
        Some(self.mark()? * price / mark)
    }
}
