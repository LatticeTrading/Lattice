//! What a market order costs against the mid price, by its size
//! (`POST /v1/fetchImpact`): Ferris reads each market's order book and says,
//! for a few sizes in dollars, how far from mid a buy and a sell would fill
//! on average, before fees.
//!
//! - One request names up to [`MOST`] markets, each as `fetchOrderBook` does
//!   ([`RestTarget`]), and the reply answers them in the same order. Ferris
//!   keeps a market's answer for [`REFRESH`].
//! - A size that does not fit in the book Ferris sees has no figure, and
//!   that is an answer ([`Depth::TooThin`]). A book that could not be read is
//!   another ([`Depth::Unknown`]), and so is anything the reply says that is
//!   no cost: what is not known never reads as free.
//! - A venue whose books take long (Lighter's, up to 25 seconds the first
//!   time) holds up the whole reply, so a request is best of one exchange. A
//!   market it did not wait for says so ([`Impact::late`]), and the next
//!   request has it.
//! - A size between two of the reply's costs what the next larger one does.

use std::time::Duration;

use serde_json::{Value, json};

use super::{Ferris, Operation, RestTarget, reply};
use crate::data::net::{ApiError, QuerySpec, Subject, canonical_json};

/// The most markets one request may name.
pub const MOST: usize = 50;
/// How long an answer is good for: what Ferris keeps one.
pub const REFRESH: Duration = Duration::from_secs(120);
/// How long a request may take: Ferris reads a book of every market it does
/// not have, three of some.
const TIMEOUT: Duration = Duration::from_secs(30);
/// How long a reply is shared: a market that came late is asked for again
/// long before [`REFRESH`], which Ferris answers the rest of from memory.
const SHARED: Duration = Duration::from_secs(5);
/// What Ferris says of a book it did not wait for any longer.
const LATE: &str = "Order book did not arrive in time";

/// What a market's book says of an order of one size.
#[derive(Clone, Debug, PartialEq)]
pub enum Depth {
    /// Buying it and selling it again costs this against mid, in basis
    /// points.
    Costs(f64),
    /// It does not fit in the book, on one side at least.
    TooThin,
    /// Why there is no saying.
    Unknown(String),
}

/// What one market's book says, by size.
#[derive(Clone, Debug, PartialEq)]
pub struct Impact {
    /// The sizes asked of the book, in dollars, smallest first, and what it
    /// says of each; or why it says nothing.
    depths: Result<Vec<(f64, Depth)>, String>,
    /// The exchange did not answer: the book is an older one.
    pub stale: bool,
    /// When Ferris read the book (Unix milliseconds), when it says.
    pub fetched_at_ms: Option<f64>,
    /// The book had not come when Ferris answered: it will have it soon.
    pub late: bool,
}

impl Impact {
    /// What buying and selling `usd` dollars' worth costs, as the next size
    /// from there up does.
    pub fn round_trip(&self, usd: f64) -> Depth {
        match &self.depths {
            Err(why) => Depth::Unknown(why.clone()),
            Ok(depths) => depths.iter().find(|(size, _)| *size >= usd).map_or_else(
                || Depth::Unknown("no figure for an order this large".to_owned()),
                |(_, depth)| depth.clone(),
            ),
        }
    }

    fn read(answer: &Value, sizes: &[Option<f64>]) -> Self {
        let side = |name: &str| {
            let figures = answer.get(name)?.as_array()?;
            (figures.len() == sizes.len()).then_some(figures)
        };
        let depths = match (side("buyBps"), side("sellBps")) {
            (Some(buys), Some(sells)) => {
                let mut depths: Vec<(f64, Depth)> = sizes
                    .iter()
                    .zip(buys.iter().zip(sells))
                    .filter_map(|(size, (buy, sell))| Some(((*size)?, depth(buy, sell))))
                    .collect();
                depths.sort_by(|a, b| a.0.total_cmp(&b.0));
                Ok(depths)
            }
            _ => Err(reply::string(answer, "error")
                .unwrap_or_else(|| "order book unavailable".to_owned())),
        };
        Self {
            late: depths.as_ref().is_err_and(|why| why == LATE),
            depths,
            stale: reply::stale(answer),
            fetched_at_ms: reply::number(answer, "fetchedAt"),
        }
    }
}

/// What a reply's figures for buying and selling one size say together.
fn depth(buy: &Value, sell: &Value) -> Depth {
    if buy.is_null() || sell.is_null() {
        return Depth::TooThin;
    }
    let bps = |figure: &Value| figure.as_f64().filter(|bps| bps.is_finite() && *bps >= 0.0);
    match (bps(buy), bps(sell)) {
        (Some(buy), Some(sell)) => Depth::Costs(buy + sell),
        _ => Depth::Unknown("the slippage could not be read".to_owned()),
    }
}

/// The answers in `payload` to a request that named `markets`, in its order.
pub(crate) fn read(payload: &Value, markets: &[RestTarget]) -> Result<Vec<Impact>, ApiError> {
    let list = |name: &str| payload.get(name).and_then(Value::as_array);
    let (Some(sizes), Some(answers)) = (list("sizesUsd"), list("markets")) else {
        return Err(ApiError::invalid_response(
            "the slippage reply has no markets",
        ));
    };
    let answers_each = answers.len() == markets.len()
        && answers
            .iter()
            .zip(markets)
            .all(|(answer, market)| answer["exchange"] == market.exchange.as_str());
    if !answers_each {
        return Err(ApiError::invalid_response(
            "the slippage reply is of other markets",
        ));
    }
    let sizes: Vec<Option<f64>> = sizes
        .iter()
        .map(|size| size.as_f64().filter(|size| *size > 0.0))
        .collect();
    Ok(answers
        .iter()
        .map(|answer| Impact::read(answer, &sizes))
        .collect())
}

impl Ferris {
    /// What orders of `markets` cost ([`MOST`] at most), answered in their
    /// order: one request shared by whoever asks for the same markets in the
    /// same order.
    pub fn impact_query(&self, markets: Vec<RestTarget>) -> QuerySpec<Vec<Impact>> {
        let body = json!({
            "markets": markets
                .iter()
                .map(|market| json!({
                    "exchange": market.exchange,
                    "symbol": market.symbol,
                    "params": market.params,
                }))
                .collect::<Vec<_>>(),
        });
        let mut exchanges = markets.iter().map(|market| market.exchange.as_str());
        let first = exchanges.next().unwrap_or_default();
        // One exchange's, or nobody's.
        let exchange = if exchanges.all(|exchange| exchange == first) {
            first.to_owned()
        } else {
            String::new()
        };
        let name = match markets.as_slice() {
            [one] => one.symbol.clone(),
            several => format!("{} markets", several.len()),
        };
        self.post_query(
            format!("ferris:fetchImpact:{}", canonical_json(&body)),
            Operation::FetchImpact,
            &body,
            TIMEOUT,
            REFRESH,
            move |payload: Value| read(&payload, &markets),
        )
        .fresh_for(SHARED)
        .subject(Subject {
            exchange,
            name,
            detail: "Slippage by order size".to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Map;

    use super::*;

    fn target(exchange: &str, symbol: &str) -> RestTarget {
        RestTarget {
            exchange: exchange.to_owned(),
            symbol: symbol.to_owned(),
            params: Map::new(),
        }
    }

    /// The contract's example.
    fn example() -> Value {
        json!({
            "sizesUsd": [1000, 5000, 10000, 25000, 50000, 100000],
            "markets": [
                {
                    "exchange": "hyperliquid", "symbol": "BTC/USDC:USDC", "mid": 87500.5,
                    "buyBps": [0.1, 0.1, 0.1, 0.2, 0.3, 0.6],
                    "sellBps": [0.1, 0.1, 0.1, 0.2, 0.4, null],
                    "source": "Hyperliquid", "sourceUrl": "https://api.hyperliquid.xyz/info",
                    "fetchedAt": 1_798_344_600_000_u64, "stale": false, "error": null,
                },
                {
                    "exchange": "nado", "symbol": "WET/USDT0:USDT0", "mid": null,
                    "buyBps": null, "sellBps": null, "source": "Nado", "sourceUrl": null,
                    "fetchedAt": null, "stale": false, "error": "Order book unavailable",
                },
            ],
        })
    }

    fn asked() -> [RestTarget; 2] {
        [
            target("hyperliquid", "BTC/USDC:USDC"),
            target("nado", "WET/USDT0:USDT0"),
        ]
    }

    #[test]
    fn a_size_costs_both_ways_and_one_that_does_not_fit_has_no_cost() {
        let answers = read(&example(), &asked()).unwrap();
        let [btc, wet] = answers.as_slice() else {
            panic!("two answers");
        };
        let Depth::Costs(bps) = btc.round_trip(50_000.0) else {
            panic!("it fits");
        };
        assert!((bps - 0.7).abs() < 1e-9);
        assert_eq!(btc.fetched_at_ms, Some(1_798_344_600_000.0));
        assert_eq!(wet.fetched_at_ms, None);
        // Between two sizes it costs what the larger one does.
        assert_eq!(btc.round_trip(30_000.0), btc.round_trip(50_000.0));
        assert_eq!(btc.round_trip(10_000.0), Depth::Costs(0.2));
        // One side is enough for it not to fit; past the last size nobody
        // said.
        assert_eq!(btc.round_trip(100_000.0), Depth::TooThin);
        assert!(matches!(btc.round_trip(200_000.0), Depth::Unknown(_)));
        // No book is not a thin one.
        assert_eq!(
            wet.round_trip(1_000.0),
            Depth::Unknown("Order book unavailable".to_owned())
        );
    }

    #[test]
    fn what_is_no_cost_is_unknown_and_never_free() {
        let of = |buys: Value, sells: Value| {
            let mut reply = example();
            reply["markets"][0]["buyBps"] = buys;
            reply["markets"][0]["sellBps"] = sells;
            read(&reply, &asked()).unwrap()[0].round_trip(1_000.0)
        };
        let good = json!([0, 0, 0, 0, 0, 0]);
        assert_eq!(of(good.clone(), good.clone()), Depth::Costs(0.0));
        for damaged in [
            json!([-1, 0, 0, 0, 0, 0]),
            json!(["0", 0, 0, 0, 0, 0]),
            // Which size is missing nobody knows.
            json!([0, 0, 0]),
            json!([]),
            json!(null),
        ] {
            let depth = of(damaged.clone(), good.clone());
            assert!(matches!(depth, Depth::Unknown(_)), "{damaged}: {depth:?}");
        }
    }

    #[test]
    fn a_book_that_came_late_is_told_from_one_that_is_not_there() {
        let mut reply = example();
        reply["markets"][1]["error"] = json!("Order book did not arrive in time");
        let late: Vec<bool> = read(&reply, &asked())
            .unwrap()
            .iter()
            .map(|impact| impact.late)
            .collect();
        assert_eq!(late, [false, true]);
        assert!(!read(&example(), &asked()).unwrap()[1].late);
    }

    #[test]
    fn a_reply_of_other_markets_is_none() {
        let mut swapped = asked();
        swapped.reverse();
        assert!(read(&example(), &swapped).is_err());
        assert!(read(&example(), &asked()[..1]).is_err());
        assert!(read(&json!([]), &asked()).is_err());
    }
}
