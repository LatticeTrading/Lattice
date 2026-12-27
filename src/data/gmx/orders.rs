//! An address's open orders as GMX writes them (`/v1/orders`), and as
//! trading lists them.
//!
//! - An order's prices are those GMX's contracts keep: US dollars times
//!   10^30 for the smallest unit of the index token, so one whole token's
//!   is 10^(30 - its decimals) apart.
//! - An order is for US dollars of a position. One that opens buys that much
//!   at the price it waits for; one that closes takes that much of what the
//!   position was entered at, so its size is by the position's entry price.
//! - GMX closes the whole of a position by an order for more than any could
//!   be ([`WHOLE_USD`]).
//! - An order between tokens (a swap) is no market's: it is listed as what
//!   it sells.

use serde::Deserialize;

use super::{
    markets::{Directory, Market},
    positions::OpenPosition,
    usd,
};
use crate::data::{
    net::{ApiError, Figure},
    trading::{Exits, OpenOrder, OpenOrders, Side},
};

/// What an order for the whole of a position is above, in US dollars: it is
/// written as the largest number there is.
const WHOLE_USD: f64 = 1e40;
/// How many times the price waited for the worst price an order may trade at
/// can be before it means that any will do: written as nothing, or as the
/// largest number there is.
const ANY_PRICE: f64 = 100.0;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Order {
    key: String,
    market_address: String,
    initial_collateral_token_address: String,
    initial_collateral_delta_amount: Option<Figure>,
    order_type: u8,
    is_long: bool,
    size_delta_usd: Figure,
    trigger_price: Option<Figure>,
    acceptable_price: Option<Figure>,
    /// In Unix seconds.
    updated_at_time: Option<Figure>,
}

/// What an order does, by the number GMX's contracts give its type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Does {
    Swaps,
    Opens,
    Closes,
}

impl Order {
    /// What it does, what that is called, and whether it waits for a
    /// trigger past which it trades at what there is.
    fn kind(&self) -> Result<(Does, &'static str, bool), ApiError> {
        Ok(match self.order_type {
            0 => (Does::Swaps, "Market Swap", false),
            1 => (Does::Swaps, "Limit Swap", false),
            2 => (Does::Opens, "Market", false),
            3 => (Does::Opens, "Limit", false),
            4 => (Does::Closes, "Market", false),
            5 => (Does::Closes, "Take Profit", true),
            6 => (Does::Closes, "Stop Loss", true),
            7 => (Does::Closes, "Liquidation", false),
            8 => (Does::Opens, "Stop Market", true),
            other => {
                return Err(ApiError::invalid_response(format!(
                    "GMX has an order of an unknown type ({other})"
                )));
            }
        })
    }

    /// The market it is in, unless it is between tokens.
    pub(super) fn market(&self) -> Option<&str> {
        (self.order_type > 1).then_some(self.market_address.as_str())
    }

    /// Whether its size takes the position it closes to tell.
    pub(super) fn closes_a_part(&self) -> bool {
        matches!(self.kind(), Ok((Does::Closes, ..))) && !self.whole()
    }

    fn whole(&self) -> bool {
        usd(self.size_delta_usd) > WHOLE_USD
    }

    /// Whether `position` is the one it closes.
    fn is_of(&self, position: &OpenPosition) -> bool {
        let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        same(&position.market_address, &self.market_address)
            && same(
                &position.collateral_token_address,
                &self.initial_collateral_token_address,
            )
            && position.is_long == self.is_long
    }

    fn listed(
        &self,
        directory: &Directory,
        positions: &[OpenPosition],
    ) -> Result<OpenOrder, ApiError> {
        let (does, kind, waits) = self.kind()?;
        if does == Does::Swaps {
            return Ok(self.swap(directory, kind));
        }
        let market = directory.known(&self.market_address)?;
        let trigger = self
            .trigger_price
            .map(|figure| price(figure, market))
            .filter(|price| *price > 0.0);
        let bound = self.acceptable_price.map(|figure| price(figure, market));
        let bound = bound.filter(|bound| {
            let from = trigger.unwrap_or(f64::INFINITY);
            *bound > from / ANY_PRICE && *bound < from * ANY_PRICE
        });
        let closes = does == Does::Closes;
        let whole = closes && self.whole();
        let worth = usd(self.size_delta_usd);
        let size = match closes {
            _ if whole => None,
            true => positions
                .iter()
                .find(|position| self.is_of(position))
                .map(|position| {
                    let held = usd(position.size_in_usd);
                    worth.min(held) / (usd(position.entry_price) * market.multiple)
                }),
            false => trigger.map(|price| worth / price),
        };
        Ok(OpenOrder {
            id: self.key.clone(),
            instrument: market.name.clone(),
            side: match self.is_long != closes {
                true => Side::Buy,
                false => Side::Sell,
            },
            price: if waits { bound } else { trigger },
            size,
            reduce_only: closes,
            kind: kind.to_owned(),
            trigger_price: trigger.filter(|_| waits),
            exits: Exits::default(),
            whole_position: whole,
        })
    }

    /// An order that sells one token for another. What it asks for it is
    /// left out: GMX says it in terms of both.
    fn swap(&self, directory: &Directory, kind: &str) -> OpenOrder {
        let sold = directory.token(&self.initial_collateral_token_address);
        OpenOrder {
            id: self.key.clone(),
            instrument: sold.map_or("Tokens", |token| &token.symbol).to_owned(),
            side: Side::Sell,
            price: None,
            size: sold
                .zip(self.initial_collateral_delta_amount)
                .map(|(token, Figure(amount))| amount / 10_f64.powi(token.decimals)),
            reduce_only: false,
            kind: kind.to_owned(),
            trigger_price: None,
            exits: Exits::default(),
            whole_position: false,
        }
    }
}

/// An order's price of what `market` is called after, in US dollars.
fn price(Figure(price): Figure, market: &Market) -> f64 {
    price / 10_f64.powi(30 - market.decimals) * market.multiple
}

/// `orders` as trading lists them, the newest first; `positions` are what
/// the ones that close a part of one are measured by.
pub(super) fn listed(
    mut orders: Vec<Order>,
    directory: &Directory,
    positions: &[OpenPosition],
) -> Result<OpenOrders, ApiError> {
    let at = |order: &Order| order.updated_at_time.map_or(0.0, |Figure(at)| at);
    orders.sort_by(|a, b| at(b).total_cmp(&at(a)));
    let listed = orders
        .iter()
        .map(|order| order.listed(directory, positions))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(OpenOrders(listed))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{
        super::{
            markets::tests::{BTC, ETH, PEPE, USDC, WETH, directory},
            positions::tests::short,
        },
        *,
    };

    const MOST: &str =
        "115792089237316195423570985008687907853269984665640564039457584007913129639935";

    /// The two exits of a BTC short of
    /// `0x95465e180697879cdD127b210C4830a16E3f96e4`, as GMX answered on
    /// 2026-12-27.
    fn exit(order_type: u8, trigger: &str, bound: &str, at: &str) -> Value {
        json!({
            "key": format!("0x{order_type}"),
            "marketAddress": BTC,
            "initialCollateralTokenAddress": USDC,
            "initialCollateralDeltaAmount": "116998889472",
            "orderType": order_type,
            "sizeDeltaUsd": MOST,
            "triggerPrice": trigger,
            "acceptablePrice": bound,
            "updatedAtTime": at,
            "isLong": false,
            "isFrozen": false,
        })
    }

    fn read(orders: Value) -> Vec<OpenOrder> {
        let orders: Vec<Order> = serde_json::from_value(orders).unwrap();
        let positions: Vec<OpenPosition> = serde_json::from_value(json!([short()])).unwrap();
        listed(orders, &directory(), &positions).unwrap().0
    }

    #[test]
    fn exits_of_a_whole_position_wait_at_their_triggers() {
        let read = read(json!([
            exit(
                5,
                "440000000000000000000000000",
                "441496000000000000000000000",
                "1798128886"
            ),
            exit(
                6,
                "555000000000000000000000000",
                "1157920892373161954235709850086879078532699846656405640394575840079131",
                "1798128898"
            ),
        ]));
        let [stop, profit] = &read[..] else {
            panic!("two orders");
        };
        // The newest first.
        assert_eq!(
            (stop.kind.as_str(), profit.kind.as_str()),
            ("Stop Loss", "Take Profit")
        );
        for order in [stop, profit] {
            assert_eq!(order.instrument, "BTC/USD [BTC-USDC]");
            assert_eq!(order.side, Side::Buy);
            assert!(order.whole_position && order.reduce_only);
            assert_eq!(order.size, None);
        }
        assert_eq!(stop.trigger_price.map(f64::round), Some(55_500.0));
        // Any price will do for it, which is no price.
        assert_eq!(stop.price, None);
        assert_eq!(profit.trigger_price.map(f64::round), Some(44_000.0));
        assert_eq!(profit.price.map(f64::round), Some(44_150.0));
    }

    #[test]
    fn an_order_that_opens_is_sized_at_its_price_and_one_that_closes_at_the_entry() {
        let order = |order_type: u8, market: &str, collateral: &str, usd: &str, trigger: &str| {
            json!({
                "key": "0x", "marketAddress": market, "orderType": order_type,
                "initialCollateralTokenAddress": collateral,
                "initialCollateralDeltaAmount": "20000000000", "isLong": order_type == 3,
                "sizeDeltaUsd": usd, "triggerPrice": trigger, "acceptablePrice": MOST,
            })
        };
        let read = read(json!([
            // $3,000 at 1,500 a token; $2 at 0.004 a thousand.
            order(
                3,
                ETH,
                USDC,
                "3000000000000000000000000000000000",
                "1500000000000000"
            ),
            order(3, PEPE, USDC, "2000000000000000000000000000000", "4000000"),
            // A tenth of the recorded short, of all its margin tokens the
            // one it has.
            order(
                5,
                ETH,
                WETH,
                "274003631980427626177387123979331729",
                "1500000000000000"
            ),
            order(
                5,
                ETH,
                USDC,
                "274003631980427626177387123979331729",
                "1500000000000000"
            ),
        ]));
        let [limit, thousands, part, stray] = &read[..] else {
            panic!("four orders");
        };
        let near = |read: Option<f64>, expected: f64| {
            assert!(
                (read.unwrap() - expected).abs() < 1e-6,
                "{read:?} {expected}"
            );
        };
        assert_eq!((limit.side, limit.trigger_price), (Side::Buy, None));
        assert_eq!(limit.kind, "Limit");
        near(limit.price, 1_500.0);
        near(limit.size, 2.0);
        near(thousands.price, 0.004);
        near(thousands.size, 500.0);
        assert_eq!((part.side, part.whole_position), (Side::Buy, false));
        near(part.size, 79.990_983_798);
        // No position says what it is a part of.
        assert_eq!(stray.size, None);
    }

    #[test]
    fn a_swap_is_what_it_sells() {
        let mut swap = exit(1, "0", "0", "1");
        swap["marketAddress"] = json!("0x0000000000000000000000000000000000000000");
        let read = read(json!([swap]));
        assert_eq!(read[0].instrument, "USDC");
        assert_eq!(read[0].kind, "Limit Swap");
        assert_eq!(
            (read[0].side, read[0].size),
            (Side::Sell, Some(116_998.889_472))
        );
        assert!(!read[0].reduce_only);
    }
}
