//! What the Risk Monitor works out, with no signal, clock or exchange in
//! it, so it is tested as plain functions:
//!
//! - how far a position's mark is from its liquidation price, in percent of
//!   the mark ([`distance`]), which way it faces counted;
//! - the band that puts it in ([`Band`], [`Thresholds`]);
//! - when a position crosses into a tighter band ([`Tracker`]): once per
//!   crossing, and again only after it has moved back out;
//! - where an account stands ([`Health`], [`health`]): the margin it uses,
//!   how many times its equity its positions are worth, and what is left
//!   free.

use std::{collections::HashMap, hash::Hash};

use crate::data::portfolio::{Direction, MarginAccount, Position};

/// How far past a band's threshold a position has to move back out before
/// it has left the band for what [`Tracker`] tells: a twentieth of the
/// threshold, so a price that hovers at a threshold tells one crossing.
pub(super) const REARM: f64 = 1.05;

/// How near its liquidation a position is, the tightest last: a band is
/// tighter than those before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Band {
    /// Further away than the warning threshold.
    Safe,
    /// Within the warning threshold.
    Warn,
    /// Within the danger threshold.
    Danger,
}

impl Band {
    /// What a row's tag calls it; a safe one has no tag.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Safe => "",
            Self::Warn => "Warn",
            Self::Danger => "Danger",
        }
    }
}

/// The distances the bands start at, in percent of the mark price. The
/// danger one is never above the warning one (the settings see to it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Thresholds {
    pub warn: f64,
    pub danger: f64,
}

impl Thresholds {
    /// The band of a position `distance` percent from its liquidation: a
    /// threshold itself is inside its band.
    pub fn band(self, distance: f64) -> Band {
        if distance <= self.danger {
            Band::Danger
        } else if distance <= self.warn {
            Band::Warn
        } else {
            Band::Safe
        }
    }

    /// The distance `band` starts at; the safe one has no end.
    fn limit(self, band: Band) -> f64 {
        match band {
            Band::Safe => f64::INFINITY,
            Band::Warn => self.warn,
            Band::Danger => self.danger,
        }
    }

    /// The band a position held in `held` is held in at `distance`: any
    /// tighter band at once, a looser one only once it is clear of the
    /// held band's threshold by [`REARM`].
    fn held(self, held: Option<Band>, distance: f64) -> Band {
        let band = self.band(distance);
        match held {
            Some(held) if band < held && distance <= self.limit(held) * REARM => held,
            _ => band,
        }
    }
}

/// How far a position facing `direction` is from being liquidated, in
/// percent of its mark price: `|mark - liquidation| / mark * 100`, measured
/// the way the position loses (a long is liquidated below its mark, a short
/// above it), so one whose mark is at or past its liquidation price is at
/// zero. `None` without a mark or a liquidation price above zero: an
/// exchange that reports none, or a position its account's margin covers at
/// any price.
pub(super) fn distance(
    direction: Direction,
    mark: Option<f64>,
    liquidation: Option<f64>,
) -> Option<f64> {
    let sound = |price: f64| (price.is_finite() && price > 0.0).then_some(price);
    let (mark, liquidation) = (mark.and_then(sound)?, liquidation.and_then(sound)?);
    let room = match direction {
        Direction::Long => mark - liquidation,
        Direction::Short => liquidation - mark,
    };
    Some(room.max(0.0) / mark * 100.0)
}

/// The positions that crossed into a tighter band, told once each.
///
/// It is read every time the distances are made again ([`Self::read`]). A
/// position is told when the band it is held in becomes tighter than the
/// one it was held in at the reading before, so one that stays in a band is
/// told once however many readings it stays for. It is armed again once it
/// has moved back out, past the band's threshold by [`REARM`]. What is seen
/// for the first time is where it starts from, not a crossing; so is every
/// position after the thresholds change.
#[derive(Debug)]
pub(super) struct Tracker<K> {
    /// The thresholds the bands held were read with.
    limits: Option<Thresholds>,
    /// The band each position is held in, by what tells it apart.
    held: HashMap<K, Band>,
}

impl<K> Default for Tracker<K> {
    fn default() -> Self {
        Self {
            limits: None,
            held: HashMap::new(),
        }
    }
}

impl<K: Clone + Eq + Hash> Tracker<K> {
    /// Takes the `distances` of the positions as they stand now, by what
    /// tells each apart, and answers with those that crossed into a tighter
    /// band since the reading before, each with the band it is in now. A
    /// position with no distance, or no longer among them, is forgotten.
    pub fn read(
        &mut self,
        limits: Thresholds,
        distances: impl IntoIterator<Item = (K, Option<f64>)>,
    ) -> Vec<(K, Band)> {
        if self.limits != Some(limits) {
            // Other thresholds: where each stands now is where it starts.
            self.held.clear();
            self.limits = Some(limits);
        }
        let mut next = HashMap::with_capacity(self.held.len());
        let mut crossed = Vec::new();
        for (key, distance) in distances {
            let Some(distance) = distance else {
                continue;
            };
            let before = self.held.get(&key).copied();
            let now = limits.held(before, distance);
            if before.is_some_and(|before| now > before) {
                crossed.push((key.clone(), now));
            }
            next.insert(key, now);
        }
        self.held = next;
        crossed
    }

    /// Forgets every position: the next reading is where each starts from.
    pub fn clear(&mut self) {
        self.limits = None;
        self.held.clear();
    }
}

/// Where an account's margin trading stands. A figure its exchange does not
/// report, and that cannot be made of what it does, is `None`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Health {
    /// What the account is worth: its collateral with its positions'
    /// unrealized profit and loss.
    pub equity: Option<f64>,
    /// The margin its open positions hold.
    pub margin_used: Option<f64>,
    /// [`Self::margin_used`] over [`Self::equity`], as a fraction.
    pub margin_share: Option<f64>,
    /// What its open positions are worth together, long and short alike.
    pub notional: Option<f64>,
    /// Its effective leverage: [`Self::notional`] over [`Self::equity`].
    pub leverage: Option<f64>,
    /// Its free collateral: what backs no position.
    pub free: Option<f64>,
}

impl Health {
    /// Whether the exchange said anything of the account's margin at all.
    pub fn reported(&self) -> bool {
        self.equity.is_some() || self.margin_used.is_some() || self.free.is_some()
    }
}

/// The sum of `figures` when every one of them is there, and there is one.
fn sum_of_all(figures: impl IntoIterator<Item = Option<f64>>) -> Option<f64> {
    let mut sum = None::<f64>;
    for figure in figures {
        sum = Some(sum.unwrap_or(0.0) + figure?);
    }
    sum
}

/// Where the account `margin` reports stands, its positions valued as
/// `priced` has them: the report's own ([`MarginAccount::positions`]), or
/// each as it stands at a price heard since
/// ([`Position::priced_at`]), in the report's order.
///
/// - The notional is what `priced` are worth together (each its value, or
///   its size at its mark), and the report's own total where one of them
///   says neither. An account with nothing open has none: zero.
/// - The equity is the report's, moved by what the positions have made or
///   lost between the report and `priced`.
/// - The effective leverage is the notional over the equity, while there
///   is equity to measure against.
/// - The margin used is the report's, or without one what the positions
///   say they hold together, when each says.
/// - The free collateral is what the exchange says can be taken out, or
///   without that the equity less the margin used, never below zero.
pub(super) fn health(margin: &MarginAccount, priced: &[Position]) -> Health {
    let worth = |position: &Position| {
        position
            .value
            .or_else(|| Some(position.size * position.mark_price?))
            .map(f64::abs)
    };
    let notional = if priced.is_empty() {
        Some(margin.position_value.unwrap_or(0.0))
    } else {
        sum_of_all(priced.iter().map(worth)).or(margin.position_value)
    };
    // What the positions made since the report, of those that say both.
    let drift: f64 = margin
        .positions
        .iter()
        .zip(priced)
        .filter_map(|(reported, priced)| Some(priced.unrealized_pnl? - reported.unrealized_pnl?))
        .sum();
    let equity = margin.equity.map(|equity| equity + drift);
    let margin_used = margin
        .margin_used
        .or_else(|| sum_of_all(priced.iter().map(|position| position.margin_used)));
    let over_equity = |figure: Option<f64>| {
        let (figure, equity) = (figure?, equity?);
        (equity > 0.0).then(|| figure / equity)
    };
    let free = margin.withdrawable.or_else(|| {
        let (equity, used) = (equity?, margin_used?);
        Some((equity - used).max(0.0))
    });
    Health {
        equity,
        margin_used,
        margin_share: over_equity(margin_used),
        notional,
        leverage: over_equity(notional),
        free,
    }
}
