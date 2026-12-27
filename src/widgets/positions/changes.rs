//! What a followed wallet did between two reports of its positions, with no
//! signal, clock or exchange in it, so it is tested as plain functions:
//! which positions were opened, added to, reduced, closed or turned round
//! ([`Tracker`]), and what is told of it ([`notice`]).

use std::collections::BTreeMap;

use super::settings::Notify;
use crate::{
    data::portfolio::{Direction, Fill, Position},
    format,
    notify::{Level, Notice},
};

/// Who a notification of the widget's says it is from.
const ORIGIN: &str = "Positions";
/// The share of a position a change has to come to: what is less is told
/// once it has added up to that.
const LEAST: f64 = 0.1;
/// How many changes a notification says besides the largest.
const BESIDES: usize = 3;

/// What was done to a position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Did {
    Opened,
    Added,
    Reduced,
    Closed,
    /// Closed, and opened the other way.
    Flipped,
}

/// One thing a wallet did.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Change {
    pub did: Did,
    pub instrument: String,
    /// Which way the position faces, or faced when it was closed.
    pub direction: Direction,
    /// How much was opened, added, taken off or closed (the most that was
    /// held since it was last told); how much is held the other way now, of
    /// one that was turned round.
    pub size: f64,
    /// What that is worth, when its exchange gave a price.
    pub worth: Option<f64>,
    /// What was traded for it is worth: the largest change is told first,
    /// and it has to be worth what is asked for. More than [`Self::worth`]
    /// for one that was turned round.
    traded: Option<f64>,
}

impl Change {
    /// Whether it is of the position `fill` traded. Hyperliquid and Lighter
    /// name both alike; TxFlow a trade by its coin (`BTC`) and a position by
    /// its pair (`BTC-USDC`).
    fn is_of(&self, fill: &Fill) -> bool {
        let rest = self.instrument.strip_prefix(&fill.instrument);
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
    }

    /// Whether a liquidation among `fills`, those from `since_ms` on, is how
    /// it was closed.
    fn liquidated(&self, fills: &[Fill], since_ms: f64) -> bool {
        let closed_by =
            |fill: &Fill| fill.liquidated && fill.time_ms >= since_ms && self.is_of(fill);
        self.did == Did::Closed && fills.iter().any(closed_by)
    }

    /// `opened long 420 ETH`: what its wallet did, in words.
    fn line(&self, liquidated: bool) -> String {
        let facing = self.direction.label().to_lowercase();
        let amount = format!("{} {}", format::quantity(self.size), self.instrument);
        match self.did {
            Did::Closed if liquidated => format!("was liquidated: {facing} {amount}"),
            Did::Opened => format!("opened {facing} {amount}"),
            Did::Added => format!("added {amount} to its {facing}"),
            Did::Reduced => format!("reduced its {facing} by {amount}"),
            Did::Closed => format!("closed its {facing} of {amount}"),
            Did::Flipped => format!("flipped to {facing} {amount}"),
        }
    }
}

/// What is known of a position between two reports.
#[derive(Clone, Copy, Debug)]
struct Known {
    /// How much was held when it was last told, or first seen, or since a
    /// change that is not asked for.
    told: f64,
    /// The most that was held since it was last told: what closes is judged
    /// by that, since a large position is taken down, and liquidated, in
    /// parts.
    peak: f64,
    /// What one of it is priced at.
    price: Option<f64>,
    /// It was opened, or first seen, worth too little to tell, which is told
    /// once it has grown to be worth it.
    untold: bool,
    /// It was told and what is left is worth too little: growing again by
    /// what is worth telling is told as an opening, where additions are not
    /// asked for.
    left: bool,
}

/// The positions one instrument is held in, the long and the short.
type Sides<T> = [Option<T>; 2];

const DIRECTIONS: [Direction; 2] = [Direction::Long, Direction::Short];

/// The positions of one wallet as one kind of report last said them.
#[derive(Debug, Default)]
pub(super) struct Tracker {
    /// `None` until a report was read: the first says where the wallet
    /// stands, which is nothing it did.
    held: Option<BTreeMap<String, Sides<Known>>>,
}

/// How much is held and at what price, by instrument: what an address's
/// accounts on one exchange hold of one the same way is one position.
fn sizes(positions: &[Position]) -> BTreeMap<String, Sides<(f64, Option<f64>)>> {
    let mut sizes: BTreeMap<String, Sides<(f64, Option<f64>)>> = BTreeMap::new();
    for position in positions.iter().filter(|position| position.size > 0.0) {
        let at = usize::from(position.direction == Direction::Short);
        let price = position
            .mark_price
            .or_else(|| Some(position.value? / position.size))
            .or(position.entry_price);
        let sides = sizes.entry(position.instrument.clone()).or_default();
        let (size, known) = sides[at].unwrap_or_default();
        sides[at] = Some((size + position.size, known.or(price)));
    }
    sizes
}

impl Tracker {
    /// Takes `positions` as the wallet's report says them now, and answers
    /// with what it did since the report before that `notify` asks for and
    /// that is worth `least` dollars or more (or whose worth is not known),
    /// the largest first. A change too small to tell is kept, and told once
    /// it has added up.
    pub fn read(&mut self, positions: &[Position], notify: Notify, least: f64) -> Vec<Change> {
        let now = sizes(positions);
        let known = |(size, price): (f64, Option<f64>), untold| Known {
            told: size,
            peak: size,
            price,
            untold,
            left: false,
        };
        let large = |worth: Option<f64>| worth.is_none_or(|worth| worth >= least);
        // Where additions are not asked for, a position too small to tell is
        // as good as none: it is told once it is large.
        let quiet = |size: f64, price: Option<f64>| {
            notify == Notify::OpenAndClose && !large(price.map(|price| size * price))
        };
        let Some(before) = self.held.take() else {
            let stand = |sides: Sides<(f64, Option<f64>)>| {
                sides.map(|side| side.map(|side| known(side, quiet(side.0, side.1))))
            };
            let held = now.into_iter().map(|(name, sides)| (name, stand(sides)));
            self.held = Some(held.collect());
            return Vec::new();
        };
        let wants = |did: Did| match notify {
            Notify::Off => false,
            Notify::OpenAndClose => !matches!(did, Did::Added | Did::Reduced),
            Notify::EveryChange => true,
        };
        let mut changes = Vec::new();
        let mut held = BTreeMap::new();
        let mut names: Vec<&String> = before.keys().chain(now.keys()).collect();
        names.sort_unstable();
        names.dedup();
        for name in names {
            let was = before.get(name).copied().unwrap_or_default();
            let is = now.get(name).copied().unwrap_or_default();
            let mut keeps: Sides<Known> = [None, None];
            let mut tell = |did, at: usize, size, worth, traded| {
                let told = wants(did) && large(traded);
                if told {
                    changes.push(Change {
                        did,
                        instrument: name.clone(),
                        direction: DIRECTIONS[at],
                        size,
                        worth,
                        traded,
                    });
                }
                told
            };
            let turned = (0..2).find_map(|from| match (was[from], was[1 - from], is[from]) {
                (Some(was), None, None) => Some((was, 1 - from, is[1 - from]?)),
                _ => None,
            });
            if let Some((was, to, (size, price))) = turned {
                let worth = price.map(|price| size * price);
                let closed = was.price.map(|price| was.peak * price);
                let traded = worth.zip(closed).map(|(worth, closed)| worth + closed);
                let told = tell(Did::Flipped, to, size, worth, traded);
                keeps[to] = Some(known((size, price), wants(Did::Flipped) && !told));
            } else {
                for at in 0..2 {
                    keeps[at] = match (was[at], is[at]) {
                        (None, None) => None,
                        (None, Some((size, price))) => {
                            let worth = price.map(|price| size * price);
                            let told = tell(Did::Opened, at, size, worth, worth);
                            Some(known((size, price), !told))
                        }
                        (Some(was), None) => {
                            let worth = was.price.map(|price| was.peak * price);
                            tell(Did::Closed, at, was.peak, worth, worth);
                            None
                        }
                        (Some(was), Some((size, price))) => {
                            let by = size - was.told;
                            let now = Known {
                                price,
                                peak: was.peak.max(size),
                                left: was.left || (!was.untold && quiet(size, price)),
                                ..was
                            };
                            // To a millionth: what a float makes of a tenth.
                            let small = by.abs() / was.told < LEAST - 1e-6;
                            let worth = |size: f64| price.map(|price| size * price);
                            let (did, by, traded) = match by > 0.0 {
                                true if was.untold => (Did::Opened, size, size),
                                true if now.left => (Did::Opened, size, by),
                                true => (Did::Added, by, by),
                                false => (Did::Reduced, -by, -by),
                            };
                            if small {
                                Some(now)
                            } else if tell(did, at, by, worth(by), worth(traded)) {
                                Some(known((size, price), false))
                            } else if !wants(did) || (was.untold && did == Did::Reduced) {
                                // Nothing that will be told: it counts from
                                // here, but for what closes.
                                Some(Known { told: size, ..now })
                            } else {
                                Some(now)
                            }
                        }
                    };
                }
            }
            if keeps.iter().any(Option::is_some) {
                held.insert(name.clone(), keeps);
            }
        }
        self.held = Some(held);
        changes.sort_by(|a, b| {
            let size = |change: &Change| change.traded.unwrap_or(f64::NEG_INFINITY);
            size(b).total_cmp(&size(a))
        });
        changes
    }
}

/// The first letter of `line` as a sentence has it.
fn capital(line: &str) -> String {
    let mut letters = line.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// What the wallet called `who` did on `venue` between two reports, as one notification: the largest of `changes`, which are in that
/// order, then the rest in short. One closed by a liquidation among `fills`
/// from `since_ms` on says so; without the fills (`None`: they could not be
/// read) a close says that it was not checked for. `None` of no changes.
pub(super) fn notice(
    who: &str,
    venue: &str,
    changes: &[Change],
    fills: Option<&[Fill]>,
    since_ms: f64,
) -> Option<Notice> {
    let (first, rest) = changes.split_first()?;
    let liquidated = |change: &Change| change.liquidated(fills.unwrap_or_default(), since_ms);
    let line = first.line(liquidated(first));
    let mut body = format!("{who} {line}");
    if let Some(worth) = first.worth {
        body.push_str(&format!(", worth {}", format::compact_usd(worth)));
    }
    body.push_str(&format!(", on {venue}."));
    if !rest.is_empty() {
        let mut also: Vec<String> = rest
            .iter()
            .take(BESIDES)
            .map(|change| {
                let line = change.line(liquidated(change));
                change.worth.map_or_else(
                    || line.clone(),
                    |worth| format!("{line} ({})", format::compact_usd(worth)),
                )
            })
            .collect();
        if rest.len() > BESIDES {
            also.push(format!("{} more", rest.len() - BESIDES));
        }
        body.push_str(&format!(" Also {}.", also.join("; ")));
    }
    if fills.is_none() && changes.iter().any(|change| change.did == Did::Closed) {
        body.push_str(" Could not check for liquidation.");
    }
    let level = if changes.iter().any(liquidated) {
        Level::Warning
    } else {
        Level::Info
    };
    let title = capital(line.strip_prefix("was ").unwrap_or(&line));
    Some(Notice::new(level, title).body(body).origin(ORIGIN))
}
