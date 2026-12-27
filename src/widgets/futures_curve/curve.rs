//! The Futures Curve's figures, read out of the statistics by plain
//! functions: what a basis is a year ([`annualised`]), the contracts of a
//! coin and the lines they are on ([`Curve::of`]).

use std::{collections::BTreeMap, rc::Rc};

use super::settings::Margin;
use crate::{
    data::ferris::{
        Product, StatsFieldName, expires_at,
        market_stats::{FieldState, StatsMarket},
        universe::FeedSnap,
    },
    exchanges,
    widgets::common::table::Rows,
};

/// A day, in milliseconds, and the days of a year.
const DAY_MS: f64 = 86_400_000.0;
const YEAR: f64 = 365.0;

/// How far `mark` is from `index`, as a fraction of it.
pub(super) fn basis(mark: f64, index: f64) -> Option<f64> {
    let basis = mark / index - 1.0;
    (index > 0.0 && mark > 0.0 && basis.is_finite()).then_some(basis)
}

/// `basis` a year, for a contract with `days` left: simple, not compounded.
pub(super) fn annualised(basis: f64, days: f64) -> Option<f64> {
    let yearly = basis * YEAR / days;
    (days > 0.0 && yearly.is_finite()).then_some(yearly)
}

/// Which contracts are on one line: an exchange's of one margin type.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Series {
    pub exchange: String,
    /// `USDT-M`, or `COIN-M` for what settles in the coin itself.
    pub margin: String,
}

impl Series {
    fn of(market: &StatsMarket) -> Self {
        let settle = market.settle.as_deref().unwrap_or(&market.quote);
        Self {
            exchange: market.exchange.trim().to_ascii_lowercase(),
            margin: if settle.eq_ignore_ascii_case(&market.base) {
                COIN_MARGINED.to_owned()
            } else {
                format!("{}-M", settle.to_ascii_uppercase())
            },
        }
    }

    /// Whether it settles in the coin.
    pub fn inverse(&self) -> bool {
        self.margin == COIN_MARGINED
    }

    /// `Binance USDT-M`.
    pub fn name(&self) -> String {
        format!(
            "{} {}",
            exchanges::display_name(&self.exchange),
            self.margin
        )
    }
}

const COIN_MARGINED: &str = "COIN-M";

/// A dated future.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Contract {
    /// Which of [`Curve::lines`] it is on.
    pub(super) line: usize,
    pub exchange: String,
    /// What its exchange calls it.
    pub name: String,
    /// Its catalog id.
    pub market_id: String,
    /// When it expires, in Unix milliseconds, and how many days are left.
    pub expiry: f64,
    pub days: f64,
    pub basis: Option<f64>,
    pub annualised: Option<f64>,
    /// What traded of it in 24 hours, in dollars.
    pub volume: Option<f64>,
    /// A figure of it is older than its exchange's are meant to be.
    pub stale: bool,
}

impl Contract {
    /// `Binance BTCUSDT_270326`.
    pub fn title(&self) -> String {
        format!("{} {}", exchanges::display_name(&self.exchange), self.name)
    }

    /// Whether nothing was traded of it in 24 hours: not one whose exchange
    /// does not say.
    pub fn untraded(&self) -> bool {
        self.volume == Some(0.0)
    }
}

/// One line of the plot.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Line {
    pub series: Series,
    /// Which of the exchanges with dated futures its is, which has a color
    /// of its own whichever coin shows.
    pub venue: usize,
    /// What the same coin's perpetual pays there a year; none where there is
    /// no such perpetual, or it is not known.
    pub funding: Option<f64>,
}

/// A coin with dated futures.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Coin {
    pub base: String,
    pub contracts: usize,
    /// What traded of them in 24 hours, in dollars, as far as it is known.
    pub volume: f64,
}

/// What the settings ask of the statistics.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Asked {
    pub asset: String,
    pub margin: Margin,
}

/// What the widget shows of the statistics.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Curve {
    /// The coin's contracts, the first to expire first.
    pub(super) contracts: Vec<Contract>,
    pub(super) lines: Vec<Line>,
    /// Every coin with dated futures, the most traded first.
    pub(super) coins: Vec<Coin>,
    /// The coin's futures whose day of expiry is not known, by name.
    pub(super) undated: Vec<String>,
}

impl Rows for Curve {
    type Row = Contract;

    fn rows(&self) -> &[Contract] {
        &self.contracts
    }
}

/// A price of `market`, and whether it is stale.
fn price(
    snap: &FeedSnap,
    market: &StatsMarket,
    field: StatsFieldName,
    now: f64,
) -> Option<(f64, bool)> {
    let stale = match snap.effective(market, field, now) {
        FieldState::Available => false,
        FieldState::Stale => true,
        _ => return None,
    };
    let amount = market.fields.price(field)?.value.as_ref()?;
    let amount = amount.amount.as_str().trim().parse::<f64>().ok()?;
    Some((amount, stale))
}

/// What `market`'s perpetual pays in funding a year, as a fraction.
fn yearly_funding(snap: &FeedSnap, market: &StatsMarket, now: f64) -> Option<f64> {
    let state = snap.effective(market, StatsFieldName::Funding, now);
    if !matches!(state, FieldState::Available | FieldState::Stale) {
        return None;
    }
    let funding = market
        .fields
        .funding(StatsFieldName::Funding)?
        .value
        .as_ref()?;
    let percent = funding.equivalents.as_ref()?.annualized_percent.as_ref()?;
    let percent = percent.as_str().trim().parse::<f64>().ok()?;
    percent.is_finite().then_some(percent / 100.0)
}

impl Curve {
    /// What `snaps` say, at `now` (Unix milliseconds), of what is `asked`.
    /// `venues` are the exchanges with dated futures.
    pub fn of(snaps: &[Rc<FeedSnap>], venues: &[String], asked: &Asked, now: f64) -> Self {
        let named = |product: Product| {
            snaps
                .iter()
                .filter(move |snap| snap.scope.partition.product == product)
                .filter_map(|snap| Some((snap, snap.snapshot.as_ref()?)))
                .flat_map(|(snap, snapshot)| {
                    let markets = snapshot.markets.iter().filter(|market| market.active);
                    markets.map(move |market| (snap, market))
                })
        };
        let of_coin = |market: &StatsMarket| market.base.eq_ignore_ascii_case(&asked.asset);
        let mut curve = Self::default();
        let mut coins: BTreeMap<String, Coin> = BTreeMap::new();
        let mut lines: BTreeMap<Series, Line> = BTreeMap::new();
        let mut found = Vec::new();
        for (snap, market) in named(Product::Future) {
            let series = Series::of(market);
            if !asked.margin.takes(series.inverse()) {
                continue;
            }
            let name = market
                .exchange_market_id
                .as_deref()
                .unwrap_or(&market.symbol);
            let Some(expiry) = expires_at(name, market.expiry) else {
                // A perpetual its exchange files as a future is none that
                // lacks a day.
                if of_coin(market) && has_month_code(name) {
                    let exchange = exchanges::display_name(&series.exchange);
                    curve.undated.push(format!("{exchange} {name}"));
                }
                continue;
            };
            let days = (expiry - now) / DAY_MS;
            if days <= 0.0 {
                continue;
            }
            let volume = snap.dollar_volume(market, now);
            let base = market.base.trim().to_ascii_uppercase();
            let coin = coins.entry(base.clone()).or_insert_with(|| Coin {
                base,
                contracts: 0,
                volume: 0.0,
            });
            coin.contracts += 1;
            coin.volume += volume.unwrap_or(0.0);
            if !of_coin(market) {
                continue;
            }
            let mark = price(snap, market, StatsFieldName::MarkPrice, now);
            let index = price(snap, market, StatsFieldName::IndexPrice, now);
            let basis = mark
                .zip(index)
                .and_then(|((mark, _), (index, _))| basis(mark, index));
            lines.entry(series.clone()).or_insert_with(|| Line {
                venue: venues
                    .iter()
                    .position(|venue| *venue == series.exchange)
                    .unwrap_or(venues.len()),
                series: series.clone(),
                funding: None,
            });
            found.push((
                series.clone(),
                Contract {
                    line: 0,
                    exchange: series.exchange,
                    name: name.to_owned(),
                    market_id: market.market_id.clone(),
                    expiry,
                    days,
                    basis,
                    annualised: basis.and_then(|basis| annualised(basis, days)),
                    volume,
                    stale: [mark, index].into_iter().flatten().any(|(_, stale)| stale),
                },
            ));
        }
        // Of several perpetuals of one margin type, the most traded one's.
        let mut most: BTreeMap<Series, f64> = BTreeMap::new();
        for (snap, market) in named(Product::Perp) {
            if !of_coin(market) {
                continue;
            }
            let series = Series::of(market);
            let Some(line) = lines.get_mut(&series) else {
                continue;
            };
            let volume = snap.dollar_volume(market, now).unwrap_or(0.0);
            if most.get(&series).is_none_or(|most| volume > *most) {
                line.funding = yearly_funding(snap, market, now);
                most.insert(series, volume);
            }
        }

        curve.contracts = found
            .into_iter()
            .map(|(series, contract)| Contract {
                line: lines.keys().position(|line| *line == series).unwrap_or(0),
                ..contract
            })
            .collect();
        curve.contracts.sort_by(|a, b| {
            let by_expiry = a.expiry.total_cmp(&b.expiry);
            by_expiry.then(a.line.cmp(&b.line))
        });
        curve.lines = lines.into_values().collect();
        curve.coins = coins.into_values().collect();
        // A sort that keeps the names' order where nothing is known.
        curve.coins.sort_by(|a, b| b.volume.total_cmp(&a.volume));
        curve.undated.sort();
        curve
    }
}

/// Whether `name` ends in a month's code and a year, as a dated future with
/// no day in its name does (`XBTMH27`).
fn has_month_code(name: &str) -> bool {
    let mut end = name.bytes().rev();
    let digits = end.by_ref().take(2).filter(u8::is_ascii_digit).count();
    let code = end.next().map(|code| code.to_ascii_uppercase());
    digits == 2 && code.is_some_and(|code| b"FGHJKMNQUVXZ".contains(&code))
}
