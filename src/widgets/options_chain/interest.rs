//! What the Options Chain's open interest view shows of a chain
//! ([`Interest`]): what is open, or was traded, at each strike, and what
//! the plot draws of it ([`figure`]).

use std::collections::BTreeMap;

use super::{
    board::expiry_of,
    settings::{BarMeasure, BarUnit, OptionsChainSettings},
};
use crate::{
    data::ferris::options::{OptionContract, OptionSide, OptionsChain},
    format, theme,
    widgets::common::xy_plot::{Axis, Bars, Ends, Figure, Layer, Marker, Scale},
};

/// The strikes that show until the wheel zooms: from this much of the
/// forward to that much.
const SHOWS: (f64, f64) = (0.5, 2.0);

/// One strike's calls and puts; none where no contract said.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Strike {
    pub strike: f64,
    pub calls: Option<f64>,
    pub puts: Option<f64>,
}

impl Strike {
    fn both(&self) -> f64 {
        self.calls.unwrap_or(0.0) + self.puts.unwrap_or(0.0)
    }
}

/// What amounts are in.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum Amount {
    #[default]
    Dollars,
    Coins(String),
}

impl Amount {
    /// `1,240 BTC`, `$61.21M`.
    pub fn text(&self, amount: f64) -> String {
        match self {
            Self::Dollars => format::compact_usd(amount),
            Self::Coins(coin) if amount.abs() >= 100.0 => {
                format!("{} {coin}", format::grouped(amount, 0))
            }
            Self::Coins(coin) => format!("{} {coin}", format::quantity(amount)),
        }
    }
}

/// A chain by strike, of one expiry or of all of them.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Interest {
    /// By strike, the lowest first.
    pub strikes: Vec<Strike>,
    pub amount: Amount,
    pub measure: BarMeasure,
    /// Every expiry's added up.
    pub all: bool,
    /// The expiry's forward, or the index of all of them.
    pub price: Option<f64>,
    /// None of all expiries: it is each one's own.
    pub max_pain: Option<f64>,
    /// How many contracts did not say theirs: they are in no sum.
    pub unknown: usize,
    /// What it is of: the chain and the expiry.
    pub of: String,
}

impl Interest {
    /// What `settings` show of `chain`.
    pub fn of(chain: &OptionsChain, settings: &OptionsChainSettings) -> Self {
        let all = settings.all_expiries();
        let expiry = expiry_of(chain, settings.expiry()).filter(|_| !all);
        let measure = settings.measure();
        let (amount, per_coin) = match settings.unit() {
            BarUnit::Coin => (Amount::Coins(chain.coin.clone()), Some(1.0)),
            BarUnit::Dollars => (Amount::Dollars, chain.index_price),
        };
        // Strikes are above zero: their bits are in their order.
        let mut strikes: BTreeMap<u64, Strike> = BTreeMap::new();
        let mut unknown = 0;
        let shown = |contract: &&OptionContract| {
            all || expiry.is_some_and(|expiry| expiry.expiry_ms == contract.expiry_ms)
        };
        for contract in chain.contracts.iter().filter(shown) {
            let coins = match measure {
                BarMeasure::OpenInterest => contract.open_interest,
                BarMeasure::Volume => contract.volume,
            };
            let row = strikes
                .entry(contract.strike.to_bits())
                .or_insert_with(|| Strike {
                    strike: contract.strike,
                    ..Strike::default()
                });
            let Some(coins) = coins.zip(per_coin).map(|(coins, price)| coins * price) else {
                unknown += 1;
                continue;
            };
            let side = match contract.side {
                OptionSide::Call => &mut row.calls,
                OptionSide::Put => &mut row.puts,
            };
            *side = Some(side.unwrap_or(0.0) + coins);
        }
        let of = expiry.map_or(0, |expiry| expiry.expiry_ms as u64);
        Self {
            strikes: strikes.into_values().collect(),
            amount,
            measure,
            all,
            price: if all {
                chain.index_price
            } else {
                expiry.and_then(|expiry| expiry.forward)
            },
            max_pain: expiry.and_then(|expiry| expiry.max_pain),
            unknown,
            of: format!("{}:{}:{of}", chain.venue.id(), chain.underlying),
        }
    }

    /// All the calls and all the puts.
    pub fn sums(&self) -> (f64, f64) {
        let of = |side: fn(&Strike) -> Option<f64>| self.strikes.iter().filter_map(side).sum();
        (of(|strike| strike.calls), of(|strike| strike.puts))
    }

    /// The puts for each call; none without a call.
    pub fn put_call(&self) -> Option<f64> {
        let (calls, puts) = self.sums();
        (calls > 0.0).then(|| puts / calls)
    }

    /// Whether there is anything to draw.
    pub fn is_empty(&self) -> bool {
        let (calls, puts) = self.sums();
        calls + puts <= 0.0
    }

    /// What is at the strikes under and over the ones `shown`.
    pub fn beyond(&self, (from, to): (f64, f64)) -> (f64, f64) {
        let sum = |out: &dyn Fn(f64) -> bool| {
            let past = self.strikes.iter().filter(|strike| out(strike.strike));
            past.map(Strike::both).sum::<f64>()
        };
        (sum(&|strike| strike < from), sum(&|strike| strike > to))
    }

    /// What the plot's edges say of those.
    pub fn edges(&self, shown: (f64, f64)) -> [String; 2] {
        let (below, above) = self.beyond(shown);
        let said = |amount: f64, side: &str| {
            let text = || format!("{} {side}", self.amount.text(amount));
            (amount > 0.0).then(text).unwrap_or_default()
        };
        [said(below, "below"), said(above, "above")]
    }

    /// What the plot says with nothing on it.
    pub fn nothing(&self) -> String {
        let what = match self.measure {
            BarMeasure::OpenInterest => "open interest",
            BarMeasure::Volume => "volume",
        };
        let contracts = self.strikes.len();
        if contracts > 0 && self.strikes.iter().all(|s| s.calls.or(s.puts).is_none()) {
            return match self.amount {
                Amount::Coins(_) => format!("The venue did not give its {what}"),
                Amount::Dollars => format!("The venue did not give its {what}, or no index price"),
            };
        }
        if self.all {
            format!("No {what} at any expiry")
        } else {
            format!("No {what} at this expiry")
        }
    }
}

/// The plot of `interest`: a strike's calls up and its puts down.
pub(super) fn figure(interest: &Interest) -> Figure {
    let bars = |side: fn(&Strike) -> Option<f64>, ink| {
        let points = interest.strikes.iter();
        Layer::Bars(Bars {
            points: points.map(|row| (row.strike, side(row))).collect(),
            ink,
        })
    };
    let layers = if interest.is_empty() {
        Vec::new()
    } else {
        vec![
            bars(|strike| strike.calls, theme::POSITIVE),
            bars(|strike| strike.puts.map(|puts| -puts), theme::NEGATIVE),
        ]
    };
    let name = if interest.all { "Index" } else { "Forward" };
    let marker = |name: &str, at: f64, ink| Marker {
        x: at,
        label: format!("{name} {}", price_text(at)),
        ink,
    };
    let price = interest.price.map(|at| marker(name, at, theme::ACCENT));
    let pain = interest
        .max_pain
        .map(|at| marker("Max pain", at, theme::WARNING));
    let ends = interest.price.map_or(Ends::Fit, |price| {
        Ends::Fixed(price * SHOWS.0, price * SHOWS.1)
    });
    Figure {
        across: Axis {
            name: "Strike",
            scale: Scale::Linear,
            ends,
            written: format::quantity,
        },
        up: Axis {
            name: match interest.measure {
                BarMeasure::OpenInterest => "OI",
                BarMeasure::Volume => "Volume",
            },
            scale: Scale::Linear,
            ends: Ends::Fit,
            // Puts are down, not below nothing.
            written: match interest.amount {
                Amount::Dollars => |amount| format::compact_usd(amount.abs()),
                Amount::Coins(_) => |amount| coins_text(amount.abs()),
            },
        },
        layers,
        markers: price.into_iter().chain(pain).collect(),
        corners: None,
        grid: true,
    }
}

/// Coins on the axis: `4,000`, and in short once that is too wide (`2.50M`).
fn coins_text(amount: f64) -> String {
    if amount >= 100_000.0 {
        format::compact_count(amount)
    } else {
        format::quantity(amount)
    }
}

/// A forward, or a strike, as it is written: `49,493.6`, `52,000`.
pub(super) fn price_text(price: f64) -> String {
    if price.fract() == 0.0 {
        format::quantity(price)
    } else {
        format::grouped(price, format::price_places(price))
    }
}
