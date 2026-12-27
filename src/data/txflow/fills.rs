//! A user's latest trades ([`Info::UserFills`](super::Info)), as TxFlow
//! writes them and as the portfolio reads them ([`Fills`]).
//!
//! - The reply is a page, newest first (`{ "data": [...], "hasMore" }`);
//!   the latest [`FILLS_LIMIT`], the most TxFlow returns at once, are held.
//!   Each row is one fill of one order against one other: TxFlow does not
//!   add an order's fills together.
//! - An account's newest [`FIRST_PAGE`] are asked for first, which a moment
//!   brings, then all of them if there are more. After that a refresh asks
//!   for those since the newest known and joins them to what is held
//!   ([`joined`]). A reply is capped at the newest of what is asked for, so
//!   one that is full is all there is to hold.
//! - `side` is `B` (bid: a buy) or `A` (ask: a sell); whether it took
//!   liquidity is `tradeSide` (`Taker`, `Maker`), not `crossed`, which
//!   TxFlow leaves `null`.
//! - `dir` is only the side (`Buy`, `Sell`, `Liquidation: Sell`), so what
//!   the trade did is read from the position it started from
//!   (`startPosition`): `Open Long`, `Close Short`, `Long > Short` for one
//!   that turned it round, as Hyperliquid says it; a liquidation keeps
//!   TxFlow's `Liquidation` in front.
//! - A trade that only opens or adds to a position closed nothing, which
//!   reads as no closed profit and loss at all.
//! - A fill with no price, size or time is left out.

use std::{cell::Cell, rc::Rc};

use serde::Deserialize;

use super::{Api, Info, TxFlow, info::FILLS_LIMIT};
use crate::data::{
    net::{ApiError, Figure, Pace, QuerySpec, Urgency, WeakQueries},
    portfolio::{Fill, Fills, TradeSide, joined, since},
};

/// How many trades are asked for first of an account with none to show.
const FIRST_PAGE: u32 = 100;

/// The reply to [`Info::UserFills`](super::Info): one page.
#[derive(Debug, Deserialize)]
pub(super) struct UserFills {
    #[serde(default)]
    data: Vec<UserFill>,
    /// Whether there are older ones.
    #[serde(default, rename = "hasMore")]
    pub(super) has_more: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UserFill {
    coin: String,
    px: Option<Figure>,
    sz: Option<Figure>,
    side: String,
    time: Option<f64>,
    dir: Option<String>,
    start_position: Option<Figure>,
    closed_pnl: Option<Figure>,
    fee: Option<Figure>,
    fee_token: Option<String>,
    trade_side: Option<String>,
    tid: Option<u64>,
    hash: Option<String>,
}

/// What a trade of `size` on `side` did to a position of `start` (signed:
/// above zero long), in Hyperliquid's words.
fn action(side: TradeSide, start: f64, size: f64) -> &'static str {
    let end = match side {
        TradeSide::Buy => start + size,
        TradeSide::Sell => start - size,
    };
    match (start, side) {
        (start, TradeSide::Buy) if start >= 0.0 => "Open Long",
        (start, TradeSide::Sell) if start <= 0.0 => "Open Short",
        (_, TradeSide::Buy) if end > 0.0 => "Short > Long",
        (_, TradeSide::Sell) if end < 0.0 => "Long > Short",
        (_, TradeSide::Buy) => "Close Short",
        (_, TradeSide::Sell) => "Close Long",
    }
}

impl UserFill {
    fn fill(self) -> Option<Fill> {
        let (Figure(price), Figure(size), time_ms) = (self.px?, self.sz?, self.time?);
        let side = match self.side.as_str() {
            "B" => TradeSide::Buy,
            "A" => TradeSide::Sell,
            _ => return None,
        };
        let start = self.start_position.map(|Figure(start)| start);
        let did = start.map(|start| action(side, start, size));
        let liquidation = self
            .dir
            .as_deref()
            .is_some_and(|dir| dir.starts_with("Liquidation"));
        let action = match did {
            Some(did) if liquidation => Some(format!("Liquidation: {did}")),
            Some(did) => Some(did.to_owned()),
            None => self.dir,
        };
        let opens = did.is_some_and(|did| did.starts_with("Open"));
        Some(Fill {
            id: self.tid.map_or_else(
                || format!("{}@{time_ms}", self.hash.unwrap_or_default()),
                |tid| tid.to_string(),
            ),
            time_ms,
            instrument: self.coin,
            side,
            action,
            price,
            size,
            fee: self.fee.map(|Figure(fee)| fee),
            fee_asset: self.fee_token.filter(|token| !token.is_empty()),
            closed_pnl: self.closed_pnl.map(|Figure(pnl)| pnl).filter(|_| !opens),
            taker: self.trade_side.as_deref().and_then(|role| match role {
                "Taker" => Some(true),
                "Maker" => Some(false),
                _ => None,
            }),
            liquidated: liquidation,
        })
    }
}

impl From<UserFills> for Fills {
    fn from(UserFills { data, .. }: UserFills) -> Self {
        let mut fills: Vec<Fill> = data.into_iter().filter_map(UserFill::fill).collect();
        fills.sort_by(|a, b| b.time_ms.total_cmp(&a.time_ms));
        Self(fills)
    }
}

/// One account's history, as its request fetches it.
#[derive(Clone)]
struct History {
    api: Api,
    queries: WeakQueries,
    user: String,
    /// The time of the newest trade a reply that left none out has reached.
    known: Rc<Cell<Option<f64>>>,
}

impl History {
    /// The request for the newest `limit` trades, or those of them since
    /// `start_time_ms`.
    fn request(&self, limit: u32, start_time_ms: Option<u64>) -> Info {
        Info::UserFills {
            user: self.user.clone(),
            limit,
            start_time_ms,
        }
    }

    /// The request for all of them, whose key the history goes by.
    fn whole(&self) -> Info {
        self.request(FILLS_LIMIT, None)
    }

    /// The latest trades, with what is held taken in.
    async fn latest(self, pace: Pace) -> Result<Fills, ApiError> {
        let key = self.whole().key();
        let held = || self.queries.upgrade()?.cached::<Fills>(&key);
        let mut reply: UserFills = match (self.known.get(), held()) {
            (Some(known), Some(_)) => {
                let new = self.request(FILLS_LIMIT, Some(since(known)));
                self.api.info(&new, &pace).await?
            }
            (_, None) => {
                self.api
                    .info(&self.request(FIRST_PAGE, None), &pace)
                    .await?
            }
            // A part of it came, and the rest did not.
            (None, Some(_)) => self.api.info(&self.whole(), &pace).await?,
        };
        if held().is_none() && reply.has_more {
            if let Some(queries) = self.queries.upgrade() {
                queries.supply_part(&key, Fills::from(reply));
            }
            reply = self.api.info(&self.whole(), &pace).await?;
        }
        let Fills(reply) = reply.into();
        // An answer from a copy that is behind takes nothing back.
        let newest = reply.first().map(|fill| fill.time_ms);
        if newest > self.known.get() {
            self.known.set(newest);
        }
        let held = held().unwrap_or_default();
        Ok(Fills(joined(&held.0, reply, FILLS_LIMIT as usize)))
    }
}

impl TxFlow {
    /// The request for `user`'s latest trades: all of them once, then what
    /// is new.
    pub(super) fn history_query(&self, user: &str) -> QuerySpec<Fills> {
        let history = History {
            api: self.api.clone(),
            queries: self.queries.downgrade(),
            user: user.to_owned(),
            known: Rc::default(),
        };
        QuerySpec::paced(history.whole().key(), move |pace| {
            history.clone().latest(pace)
        })
        .urgency(Urgency::History)
    }

    /// The request for `user`'s trades from `since_ms` on, kept nowhere.
    pub(super) fn fills_since(&self, user: &str, since_ms: u64) -> QuerySpec<Fills> {
        let api = self.api.clone();
        let request = Info::UserFills {
            user: user.to_owned(),
            limit: FILLS_LIMIT,
            start_time_ms: Some(since_ms),
        };
        QuerySpec::paced(request.key(), move |pace| {
            let (api, request) = (api.clone(), request.clone());
            async move { Ok(api.info::<UserFills>(&request, &pace).await?.into()) }
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn fills_read_newest_first_with_what_they_did_and_closed() {
        // As TxFlow wrote them (checked live 2026-11-19), with a liquidation
        // and what is no trade added.
        let reply: UserFills = serde_json::from_value(json!({
            "data": [
                { "coin": "NIL", "symbol": "NIL-USDC", "px": "0.05069", "sz": "40", "side": "B",
                  "time": 1_795_087_836_840_u64, "startPosition": "-62910", "dir": "Buy",
                  "reduceOnly": false, "closedPnl": "0.023350923070339480297760244",
                  "hash": "0x71b2", "oid": 397_980_548_957_u64, "crossed": null, "fee": "0",
                  "tid": 384_213_274_000_004_u64, "feeToken": "USDC", "twapId": null,
                  "tradeSide": "Maker", "marginMode": "Cross", "leverage": 10,
                  "instrumentId": 201, "instrumentType": "perps", "marketType": "perps" },
                { "coin": "BTC", "px": "65010.5", "sz": "0.01", "side": "B",
                  "time": 1_795_087_000_000_u64, "startPosition": "0", "dir": "Buy",
                  "closedPnl": "0", "fee": "0.02", "tid": 987_654, "feeToken": "USDC",
                  "tradeSide": "Taker" },
                { "coin": "ETH", "px": "3000", "sz": "2", "side": "A",
                  "time": 1_795_086_000_000_u64, "startPosition": "1.5",
                  "dir": "Liquidation: Sell", "closedPnl": "-120.5", "fee": "1.2",
                  "tid": 5, "feeToken": "USDC", "tradeSide": "Taker" },
                { "coin": "SOL", "px": "150", "sz": "1", "side": "X", "time": 1 },
                { "coin": "SOL", "px": "150", "side": "B", "time": 2 }
            ],
            "hasMore": true,
            "total": 2000
        }))
        .expect("TxFlow's reply reads");
        let Fills(fills) = reply.into();
        assert_eq!(fills.len(), 3, "what is no trade is left out");
        let (nil, btc, eth) = (&fills[0], &fills[1], &fills[2]);

        assert_eq!(nil.instrument, "NIL");
        assert_eq!(nil.id, "384213274000004");
        assert_eq!(
            (nil.side, nil.action.as_deref()),
            (TradeSide::Buy, Some("Close Short"))
        );
        assert!((nil.closed_pnl.unwrap() - 0.023_350_923).abs() < 1e-9);
        assert_eq!((nil.fee, nil.taker), (Some(0.0), Some(false)));
        assert_eq!(nil.fee_asset.as_deref(), Some("USDC"));

        // An opening trade closed nothing.
        assert_eq!(btc.action.as_deref(), Some("Open Long"));
        assert_eq!((btc.closed_pnl, btc.taker), (None, Some(true)));

        // A liquidation that turned the long round.
        assert_eq!(eth.action.as_deref(), Some("Liquidation: Long > Short"));
        assert_eq!(eth.closed_pnl, Some(-120.5));
        assert_eq!(
            [nil, btc, eth].map(|fill| fill.liquidated),
            [false, false, true]
        );
    }

    #[test]
    fn what_a_trade_did_is_read_from_where_it_started() {
        use TradeSide::{Buy, Sell};
        assert_eq!(action(Buy, 0.0, 1.0), "Open Long");
        assert_eq!(action(Buy, 2.0, 1.0), "Open Long");
        assert_eq!(action(Sell, 0.0, 1.0), "Open Short");
        assert_eq!(action(Sell, -2.0, 1.0), "Open Short");
        assert_eq!(action(Sell, 2.0, 1.0), "Close Long");
        assert_eq!(action(Sell, 2.0, 2.0), "Close Long");
        assert_eq!(action(Buy, -2.0, 2.0), "Close Short");
        assert_eq!(action(Sell, 1.0, 3.0), "Long > Short");
        assert_eq!(action(Buy, -1.0, 3.0), "Short > Long");
    }

    #[test]
    fn a_fill_without_its_start_says_what_txflow_says() {
        let reply: UserFills = serde_json::from_value(json!({
            "data": [{ "coin": "BTC", "px": "1", "sz": "1", "side": "A", "time": 1,
                       "dir": "Sell", "closedPnl": "0", "hash": "0xab" }]
        }))
        .unwrap();
        let Fills(fills) = reply.into();
        assert_eq!(fills[0].action.as_deref(), Some("Sell"));
        assert_eq!(fills[0].closed_pnl, Some(0.0));
        assert_eq!(fills[0].id, "0xab@1");
        assert_eq!(fills[0].taker, None);
    }
}
