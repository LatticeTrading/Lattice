//! What an exchange asks a position to keep ([`Tiers`]), and the price at
//! which one that keeps no more is liquidated ([`Tiers::isolated`],
//! [`Tiers::cross`]): the arithmetic of every widget that says a liquidation
//! price of a position nobody holds yet.
//!
//! - It is for linear contracts: worth their size times their price, in the
//!   currency they are margined in.
//! - A position worth `V` must keep `V · m − D`, with `m` the maintenance
//!   rate of the tier `V` is in and `D` that tier's deduction, which makes the
//!   sum rise without a step where one tier ends and the next begins:
//!   `D` starts at 0 and grows at each tier by its lower bound times the rise
//!   in `m`.
//! - With entry `E`, size `N` and margin `M` it is liquidated where what is
//!   left of `M` is no more than that:
//!   - long: `(N·E − M − D) / (N·(1 − m))`;
//!   - short: `(N·E + M + D) / (N·(1 + m))`.
//! - The tiers are walked from the one the position is entered in, the way the
//!   price goes against it, to the first price that liquidates it. A
//!   deduction an exchange does not have (its rate is the whole position's)
//!   makes a step, which liquidates a short right where a tier begins.
//! - A cross position's margin is what the account's cross margin is worth
//!   less what its other positions must keep: what it can lose.
//! - Checked on 2026-12-27 against the exchanges' own figures of live
//!   positions: Hyperliquid's to a millionth on 108 of 108 cross positions of
//!   73 accounts taken at regular places in its leaderboard, Lighter's to
//!   four ten-thousandths on every short of its largest account, whose
//!   prices moved between two requests.
//! - What closing costs is not counted: an exchange that holds it back
//!   liquidates a little sooner.
//!
//! A price that is not certain is none: whoever asks gets why instead
//! ([`Unliquidated`]).

use crate::data::portfolio::Direction;

/// What a position worth from [`Self::from`] on must keep.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tier {
    /// The worth it begins at, in the quote currency.
    pub from: f64,
    /// The most leverage a position in it may be opened with.
    pub max_leverage: Option<f64>,
    /// The share of its worth a position must keep, as a fraction.
    pub maintenance_rate: f64,
    /// What that comes to less, in the quote currency.
    pub deduction: f64,
}

/// A contract's tiers, each up to where the next begins. Never empty.
#[derive(Clone, Debug, PartialEq)]
pub struct Tiers {
    tiers: Vec<Tier>,
    /// The most a position may be worth, where the exchange says it.
    to: Option<f64>,
}

/// Why there is no liquidation price.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Unliquidated {
    /// What was asked is no position: a figure that is not above zero.
    Unreadable,
    /// A position worth this much may be opened with this much leverage at
    /// most.
    TooMuchLeverage(f64),
    /// A position may not be worth this much: the most it may be.
    TooLarge(f64),
    /// The account has less free than the position asks for.
    TooLittleMargin,
    /// It would be liquidated as it is opened.
    AtOnce,
    /// Its margin covers it however far the price goes.
    Never,
}

impl Unliquidated {
    /// Why, in a sentence.
    pub fn sentence(self) -> String {
        let whole = |figure: f64| crate::format::grouped(figure, 0);
        match self {
            Self::Unreadable => "Enter a price, a size and a leverage above zero.".to_owned(),
            Self::TooMuchLeverage(most) => format!(
                "At this size the most leverage is {}x.",
                crate::format::quantity(most)
            ),
            Self::TooLarge(most) => format!("A position may be worth {} at most.", whole(most)),
            Self::TooLittleMargin => "The account has too little free margin for this.".to_owned(),
            Self::AtOnce => "It would be liquidated as it is opened.".to_owned(),
            Self::Never => "None: its margin covers it at any price.".to_owned(),
        }
    }
}

/// A position to be opened.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Opening {
    pub direction: Direction,
    /// The price it is entered at.
    pub entry: f64,
    /// How much of what is traded.
    pub size: f64,
    pub leverage: f64,
}

impl Tiers {
    /// The tiers `listed`, whose positions may be worth `to` at most.
    /// `None` when they are not tiers: none at all, not from 0 up, or a rate
    /// that is no share of a position's worth.
    pub fn new(listed: Vec<Tier>, to: Option<f64>) -> Option<Self> {
        let sound = |tier: &Tier| {
            tier.maintenance_rate > 0.0
                && tier.maintenance_rate < 1.0
                && tier.deduction.is_finite()
                && tier.deduction >= 0.0
                && tier.max_leverage.is_none_or(|most| most >= 1.0)
        };
        let rises = listed.windows(2).all(|pair| pair[0].from < pair[1].from);
        let starts = listed.first().is_some_and(|tier| tier.from == 0.0);
        let ends = to.is_none_or(|to| listed.last().is_some_and(|last| to > last.from));
        (starts && rises && ends && listed.iter().all(sound)).then_some(Self { tiers: listed, to })
    }

    /// Tiers that begin at the worths, with the most leverage and the
    /// maintenance rate, `listed`, whose deductions are worked out.
    pub fn stepped(listed: impl IntoIterator<Item = (f64, f64, f64)>) -> Option<Self> {
        let mut tiers: Vec<Tier> = Vec::new();
        for (from, max_leverage, maintenance_rate) in listed {
            let deduction = tiers.last().map_or(0.0, |last| {
                last.deduction + from * (maintenance_rate - last.maintenance_rate)
            });
            tiers.push(Tier {
                from,
                max_leverage: Some(max_leverage),
                maintenance_rate,
                deduction,
            });
        }
        Self::new(tiers, None)
    }

    /// The place of the tier a position worth `worth` is in.
    fn place(&self, worth: f64) -> usize {
        let after = self.tiers.iter().rposition(|tier| tier.from <= worth);
        after.unwrap_or(0)
    }

    /// Where `opening` is liquidated with a margin of its own: what it is
    /// worth over its leverage.
    pub fn isolated(&self, opening: Opening) -> Result<f64, Unliquidated> {
        let margin = self.margin_of(&opening)?;
        self.liquidated(&opening, margin)
    }

    /// Where `opening` is liquidated on an account whose cross margin could
    /// lose `surplus` before its other positions are.
    pub fn cross(&self, opening: Opening, surplus: f64) -> Result<f64, Unliquidated> {
        let margin = self.margin_of(&opening)?;
        if !surplus.is_finite() || surplus < margin {
            return Err(Unliquidated::TooLittleMargin);
        }
        self.liquidated(&opening, surplus)
    }

    /// The margin `opening` asks for, if it may be opened.
    fn margin_of(&self, opening: &Opening) -> Result<f64, Unliquidated> {
        let Opening {
            entry,
            size,
            leverage,
            ..
        } = *opening;
        let sound = |figure: f64| figure.is_finite() && figure > 0.0;
        if !(sound(entry) && sound(size) && sound(leverage) && sound(entry * size)) {
            return Err(Unliquidated::Unreadable);
        }
        let worth = entry * size;
        if let Some(most) = self.to.filter(|most| worth > *most) {
            return Err(Unliquidated::TooLarge(most));
        }
        let most = self.tiers[self.place(worth)].max_leverage;
        // A leverage is rarely the float it is written as.
        match most.filter(|most| leverage > most * (1.0 + 1e-9)) {
            Some(most) => Err(Unliquidated::TooMuchLeverage(most)),
            None => Ok(worth / leverage),
        }
    }

    /// The first price that leaves `opening` no more of `margin` than it
    /// must keep.
    fn liquidated(&self, opening: &Opening, margin: f64) -> Result<f64, Unliquidated> {
        let Opening {
            direction,
            entry,
            size,
            ..
        } = *opening;
        let worth = entry * size;
        let start = self.place(worth);
        let kept = |tier: &Tier, worth: f64| worth * tier.maintenance_rate - tier.deduction;
        if margin <= kept(&self.tiers[start], worth) {
            return Err(Unliquidated::AtOnce);
        }
        match direction {
            Direction::Long => {
                for tier in self.tiers[..=start].iter().rev() {
                    let at = (worth - margin - tier.deduction) / (1.0 - tier.maintenance_rate);
                    if at > tier.from {
                        return Ok(at / size);
                    }
                }
                Err(Unliquidated::Never)
            }
            Direction::Short => {
                for (place, tier) in self.tiers.iter().enumerate().skip(start) {
                    // Entered here from the tier before: a step may be more
                    // than is left.
                    if place > start && margin + worth - tier.from <= kept(tier, tier.from) {
                        return Ok(tier.from / size);
                    }
                    let at = (worth + margin + tier.deduction) / (1.0 + tier.maintenance_rate);
                    let end = self.tiers.get(place + 1).map(|next| next.from);
                    if end.is_none_or(|end| at < end) {
                        return Ok(at / size);
                    }
                }
                unreachable!("the last tier has no end")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hyperliquid's BTC on 2026-12-27.
    fn hyperliquid() -> Tiers {
        Tiers::stepped([(0.0, 40.0, 0.0125), (150_000_000.0, 20.0, 0.025)]).unwrap()
    }

    fn opening(direction: Direction, entry: f64, size: f64, leverage: f64) -> Opening {
        Opening {
            direction,
            entry,
            size,
            leverage,
        }
    }

    fn cents(price: Result<f64, Unliquidated>) -> f64 {
        (price.unwrap() * 100.0).round() / 100.0
    }

    #[test]
    fn one_btc_at_20x_isolated_on_hyperliquid() {
        let at = |direction| cents(hyperliquid().isolated(opening(direction, 49_000.0, 1.0, 20.0)));
        assert_eq!(at(Direction::Long), 47_139.24);
        assert_eq!(at(Direction::Short), 50_814.81);
    }

    #[test]
    fn a_cross_position_matches_what_hyperliquid_reported() {
        // The short of 0xecb63caa…2b00 on 2026-12-27, opened anew at its
        // mark: its account's equity less what its other positions kept.
        let (size, mark) = (338.234_15, 49_351.0);
        let others = 2_722_633.295_005 - size * mark * 0.0125;
        let surplus = 29_660_241.888_835 - others;
        let short = opening(Direction::Short, mark, size, 20.0);
        let at = hyperliquid().cross(short, surplus).unwrap();
        assert!((at / 128_009.661_536_010_6 - 1.0).abs() < 1e-9, "{at}");
    }

    #[test]
    fn the_tier_at_the_result_is_the_one_that_counts() {
        let tiers = hyperliquid();
        assert_eq!(tiers.tiers[1].deduction, 1_875_000.0);
        // Entered at $147M, a short is liquidated in the second tier; a long
        // of $245M in the first or the second.
        for (direction, size, leverage) in [
            (Direction::Short, 3_000.0, 10.0),
            (Direction::Long, 5_000.0, 2.0),
            (Direction::Long, 5_000.0, 20.0),
        ] {
            let entry = 49_000.0;
            let at = tiers
                .isolated(opening(direction, entry, size, leverage))
                .unwrap();
            // What is left there is what must be kept there.
            let way = if direction == Direction::Long {
                1.0
            } else {
                -1.0
            };
            let left = entry * size / leverage + way * size * (at - entry);
            let worth = at * size;
            let kept = if worth < 150_000_000.0 {
                worth * 0.0125
            } else {
                150_000_000.0 * 0.0125 + (worth - 150_000_000.0) * 0.025
            };
            assert!(
                (left - kept).abs() < 1.0,
                "{direction:?} {at}: {left} {kept}"
            );
        }
    }

    #[test]
    fn a_rate_of_the_whole_position_steps_where_a_tier_begins() {
        // Half the rate of each bracket, with no deduction.
        let tier = |from, maintenance_rate| Tier {
            from,
            max_leverage: None,
            maintenance_rate,
            deduction: 0.0,
        };
        let tiers = Tiers::new(vec![tier(0.0, 0.01), tier(4_000.0, 0.2)], None).unwrap();
        // 500 of margin on 3,900: at 4,000 there are 400 left and 800 asked.
        let at = tiers.isolated(opening(Direction::Short, 39.0, 100.0, 7.8));
        assert_eq!(cents(at), 40.0);
        // One in the upper bracket is gone in it, or falls out of it first.
        let at = tiers.isolated(opening(Direction::Long, 41.0, 100.0, 4.6));
        assert_eq!(cents(at), 40.11);
        let at = tiers.isolated(opening(Direction::Long, 41.0, 100.0, 4.1));
        assert_eq!(cents(at), 31.31);
        let at = tiers.isolated(opening(Direction::Long, 41.0, 100.0, 2.0));
        assert_eq!(cents(at), 20.71);
    }

    #[test]
    fn where_there_is_no_price_there_is_why() {
        let tiers = hyperliquid();
        let long =
            |entry, size, leverage| tiers.isolated(opening(Direction::Long, entry, size, leverage));
        assert_eq!(long(49_000.0, 1.0, 1.0), Err(Unliquidated::Never));
        assert_eq!(
            long(49_000.0, 1.0, 41.0),
            Err(Unliquidated::TooMuchLeverage(40.0))
        );
        assert_eq!(
            long(49_000.0, 4_000.0, 40.0),
            Err(Unliquidated::TooMuchLeverage(20.0))
        );
        assert!(long(49_000.0, 1.0, 40.0).is_ok());
        for (entry, size, leverage) in [
            (0.0, 1.0, 1.0),
            (1.0, 0.0, 1.0),
            (1.0, 1.0, 0.0),
            (f64::NAN, 1.0, 1.0),
            (f64::MAX, 2.0, 1.0),
        ] {
            assert_eq!(long(entry, size, leverage), Err(Unliquidated::Unreadable));
        }
        let long = opening(Direction::Long, 49_000.0, 1.0, 20.0);
        assert_eq!(
            tiers.cross(long, 2_000.0),
            Err(Unliquidated::TooLittleMargin)
        );
        assert_eq!(
            tiers.cross(long, f64::NAN),
            Err(Unliquidated::TooLittleMargin)
        );
        // More cross margin, further away; enough of it, never.
        assert!(tiers.cross(long, 5_000.0).unwrap() < tiers.isolated(long).unwrap());
        assert_eq!(tiers.cross(long, 60_000.0), Err(Unliquidated::Never));

        let flat = |to, rate| {
            let tier = Tier {
                from: 0.0,
                max_leverage: None,
                maintenance_rate: rate,
                deduction: 0.0,
            };
            Tiers::new(vec![tier], to)
        };
        let small = flat(Some(1_000.0), 0.1).unwrap();
        assert_eq!(small.isolated(long), Err(Unliquidated::TooLarge(1_000.0)));
        // Without a listed most leverage, 20x on a rate of 10% is gone at
        // once.
        assert_eq!(
            flat(None, 0.1).unwrap().isolated(long),
            Err(Unliquidated::AtOnce)
        );
    }

    #[test]
    fn what_are_no_tiers_are_none() {
        assert_eq!(Tiers::stepped([]), None);
        assert_eq!(Tiers::stepped([(5.0, 20.0, 0.01)]), None);
        assert_eq!(Tiers::stepped([(0.0, 20.0, 0.0)]), None);
        assert_eq!(Tiers::stepped([(0.0, 20.0, 1.0)]), None);
        assert_eq!(
            Tiers::stepped([(0.0, 20.0, 0.01), (9.0, 10.0, 0.02), (9.0, 5.0, 0.04)]),
            None
        );
        let tier = hyperliquid().tiers[0];
        assert_eq!(Tiers::new(vec![tier], Some(0.0)), None);
    }
}
