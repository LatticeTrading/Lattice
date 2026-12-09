//! The Funding Arb Finder's arithmetic, apart from where its figures come
//! from: perpetuals' annualised funding ([`Leg`]) grouped by base asset,
//! the two venues each asset is best held long and short on, and what the
//! pair pays a year before and after costs ([`opportunities`]).
//!
//! Every rate here is a percentage a year (simple, not compounded), as the
//! API restates a funding rate whatever interval its venue pays it on, so
//! an hourly venue and an eight-hourly one compare as they are.

use std::collections::BTreeMap;

use crate::data::ferris::market_stats::Decimal;

/// One perpetual's funding at one venue: a side a pair can be made of.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Leg {
    /// The exchange id, lower case.
    pub exchange: String,
    /// The id the catalog issued the market, which its statistics share.
    pub market_id: String,
    /// The display pair (`BTC/USDT`).
    pub symbol: String,
    pub base: String,
    /// Its funding a year in percent, exactly as the API sent it.
    pub annualized: Decimal,
    /// That as a number: what the pairs are made by.
    pub apr: f64,
    /// Its mark price, when its venue serves one.
    pub mark: Option<f64>,
    /// How often its venue pays funding (`8h`).
    pub interval: String,
    /// Whether the funding is older than its venue's freshness window.
    pub stale: bool,
}

/// What holding a pair costs: both legs opened and closed once, spread
/// over how long the pair is held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Cost {
    /// The round trip of both legs, in basis points of the position.
    pub fee_bps: u16,
    /// How many days the pair is held.
    pub hold_days: u16,
}

impl Cost {
    /// The cost as a percentage a year: the fee once per holding period.
    pub fn annualized(self) -> f64 {
        f64::from(self.fee_bps) / 100.0 * 365.0 / f64::from(self.hold_days.max(1))
    }
}

/// One base asset's best pair: long where funding is lowest, short where
/// it is highest, on two different venues.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Opportunity {
    /// The base asset, upper case.
    pub asset: String,
    pub long: Leg,
    pub short: Leg,
    /// The short leg's funding less the long leg's, in percent a year.
    pub spread: f64,
    /// The spread less the cost ([`Cost::annualized`]).
    pub net: f64,
    /// How far the short venue's mark price is above the long venue's, in
    /// basis points of the long venue's; none while either is unknown.
    pub gap_bps: Option<f64>,
    /// How many venues list the asset with usable funding.
    pub venues: usize,
}

impl Opportunity {
    /// What tells its row apart: its asset and its two markets, so a row
    /// whose venues change is made again.
    pub fn key(&self) -> String {
        format!(
            "{}\n{}\n{}\n{}\n{}",
            self.asset,
            self.long.exchange,
            self.long.market_id,
            self.short.exchange,
            self.short.market_id
        )
    }
}

/// A base asset as pairs are grouped by it: trimmed, upper case.
pub(super) fn asset_of(base: &str) -> String {
    base.trim().to_ascii_uppercase()
}

/// How far `short`'s mark price is above `long`'s, in basis points of
/// `long`'s; none while either is unknown or `long`'s is not positive.
pub(super) fn gap_bps(long: Option<f64>, short: Option<f64>) -> Option<f64> {
    let (long, short) = (long?, short?);
    (long.is_finite() && short.is_finite() && long > 0.0).then(|| (short - long) / long * 10_000.0)
}

/// The best pair of every base asset of `legs` that two venues or more
/// list, net of `cost`, the best net first (ties by asset name).
///
/// A venue with several perpetuals of an asset offers its lowest to go
/// long and its highest to go short; a pair is never both on one venue. A
/// leg whose rate is no number is left out.
pub(super) fn opportunities(legs: &[Leg], cost: Cost) -> Vec<Opportunity> {
    let mut groups: BTreeMap<String, Vec<&Leg>> = BTreeMap::new();
    for leg in legs.iter().filter(|leg| leg.apr.is_finite()) {
        groups.entry(asset_of(&leg.base)).or_default().push(leg);
    }
    let drag = cost.annualized();
    let mut found: Vec<Opportunity> = groups
        .into_iter()
        .filter_map(|(asset, legs)| best_pair(asset, &legs, drag))
        .collect();
    found.sort_by(|a, b| b.net.total_cmp(&a.net).then_with(|| a.asset.cmp(&b.asset)));
    found
}

/// `asset`'s widest pair among `legs` (all of that asset), `drag` percent
/// a year off its spread; none while fewer than two venues list it.
fn best_pair(asset: String, legs: &[&Leg], drag: f64) -> Option<Opportunity> {
    // Each venue's lowest and highest funding, in the order venues appear.
    let mut venues: Vec<(&str, &Leg, &Leg)> = Vec::new();
    for &leg in legs {
        match venues.iter_mut().find(|venue| venue.0 == leg.exchange) {
            Some(venue) => {
                if leg.apr < venue.1.apr {
                    venue.1 = leg;
                }
                if leg.apr > venue.2.apr {
                    venue.2 = leg;
                }
            }
            None => venues.push((&leg.exchange, leg, leg)),
        }
    }
    if venues.len() < 2 {
        return None;
    }
    let mut best: Option<(&Leg, &Leg)> = None;
    for &(long_venue, lowest, _) in &venues {
        for &(short_venue, _, highest) in &venues {
            if long_venue == short_venue {
                continue;
            }
            let wider =
                best.is_none_or(|(long, short)| highest.apr - lowest.apr > short.apr - long.apr);
            if wider {
                best = Some((lowest, highest));
            }
        }
    }
    let (long, short) = best?;
    let spread = short.apr - long.apr;
    Some(Opportunity {
        asset,
        spread,
        net: spread - drag,
        gap_bps: gap_bps(long.mark, short.mark),
        venues: venues.len(),
        long: long.clone(),
        short: short.clone(),
    })
}
