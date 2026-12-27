//! What a wallet holds on Phoenix as Phoenix writes it
//! (`/v1/trader/state/{address}`), and as the portfolio and trading read it.
//!
//! - The wallet's sub-accounts come together. The first (0) margins its
//!   positions together; each other holds an isolated one, and is margined
//!   and liquidated on its own. They read as one account
//!   ([`MarginAccount::combined`]), whose margin ratio is that of the one
//!   nearest liquidation.
//! - A margin figure is `{ value, decimals, ui }`, where the documentation
//!   says text: either is read ([`Amount`]).
//! - A size is in the market's base lots, signed: below zero is short. What
//!   it was entered for is in quote lots with the other sign, so the two
//!   together are what closing it would make.
//! - A liquidation price of -1 says there is none: the margin covers the
//!   position at any price.
//! - An exit waits on its position, or on the order it was placed with. It
//!   is for a share of the position, for a size, or for all of it.
//! - A position's leverage is not said: Phoenix has no such setting.

use std::collections::HashMap;

use serde::Deserialize;

use super::markets::{Directory, Market, QUOTE_LOTS};
use crate::data::{
    net::{ApiError, Figure},
    portfolio::{Direction, MarginAccount, Position},
    trading::{Exits, OpenOrder, OpenOrders, Side},
};

/// The reply.
#[derive(Clone, Debug, Deserialize)]
pub(super) struct State {
    snapshot: Snapshot,
}

#[derive(Clone, Debug, Deserialize)]
struct Snapshot {
    subaccounts: Vec<SubAccount>,
}

/// One sub-account. Phoenix leaves out the lists that are empty.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubAccount {
    subaccount_index: u32,
    /// `None` when Phoenix could not work it out.
    margin: Option<Margin>,
    #[serde(default)]
    positions: Vec<Held>,
    #[serde(default)]
    orders: Vec<MarketOrders>,
    /// The exits by market; a position's are said with it too.
    #[serde(default)]
    triggers: Vec<Triggers>,
}

/// A figure of the margin, in US dollars.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(untagged)]
enum Amount {
    Parts { ui: Figure },
    Plain(Figure),
}

impl Amount {
    fn usd(self) -> f64 {
        match self {
            Self::Parts { ui: Figure(usd) } | Self::Plain(Figure(usd)) => usd,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Margin {
    /// What backs the positions.
    effective_collateral: Option<Amount>,
    portfolio_value: Option<Amount>,
    withdrawable_quote_collateral: Option<Amount>,
    unrealized_pnl: Option<Amount>,
    accumulated_funding: Option<Amount>,
    initial_margin: Option<Amount>,
    maintenance_margin: Option<Amount>,
    #[serde(default)]
    positions: HashMap<String, PositionMargin>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PositionMargin {
    /// Below zero for a short.
    position_value: Option<Amount>,
    position_initial_margin: Option<Amount>,
    liquidation_price: Option<Amount>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Held {
    base_position_lots: Figure,
    entry_price_usd: Option<Figure>,
    virtual_quote_position_lots: Option<Figure>,
    #[serde(flatten)]
    exits: Triggers,
}

/// The exits on one market.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Triggers {
    symbol: String,
    #[serde(default)]
    take_profit_triggers: Vec<Exit>,
    #[serde(default)]
    stop_loss_triggers: Vec<Exit>,
    #[serde(default)]
    conditional_take_profit_triggers: Vec<Exit>,
    #[serde(default)]
    conditional_stop_loss_triggers: Vec<Exit>,
}

#[derive(Clone, Debug, Deserialize)]
struct Exit {
    #[serde(
        alias = "takeProfitId",
        alias = "stopLossId",
        alias = "conditionalTakeProfitId",
        alias = "conditionalStopLossId"
    )]
    id: String,
    trigger: Trigger,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Trigger {
    trigger_price_ticks: Figure,
    execution_price_ticks: Option<Figure>,
    side: BookSide,
    /// `ioc` or `limit`.
    kind: String,
    /// 0 for one of no size of its own.
    max_size_lots: Option<Figure>,
    filled_size_lots: Option<Figure>,
    #[serde(default)]
    use_percent: bool,
    percent: Option<Figure>,
    /// The order it waits for, for one placed with an order.
    attached_order_sequence_number: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
enum BookSide {
    Bid,
    Ask,
}

impl From<BookSide> for Side {
    fn from(side: BookSide) -> Self {
        match side {
            BookSide::Bid => Self::Buy,
            BookSide::Ask => Self::Sell,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
struct MarketOrders {
    symbol: String,
    orders: Vec<Resting>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Resting {
    order_sequence_number: String,
    side: BookSide,
    order_type: String,
    price_usd: Option<Figure>,
    size_remaining_lots: Option<Figure>,
    #[serde(default)]
    reduce_only: bool,
}

impl State {
    /// The markets it names.
    pub(super) fn markets(&self) -> impl Iterator<Item = &str> {
        self.snapshot.subaccounts.iter().flat_map(|account| {
            let held = account.positions.iter().map(|held| &held.exits.symbol);
            let ordered = account.orders.iter().map(|orders| &orders.symbol);
            let waiting = account.triggers.iter().map(|exits| &exits.symbol);
            held.chain(ordered).chain(waiting).map(String::as_str)
        })
    }

    /// Its sub-accounts as one margin account.
    pub(super) fn margin(&self, directory: &Directory) -> Result<MarginAccount, ApiError> {
        let parts = self
            .snapshot
            .subaccounts
            .iter()
            .map(|account| account.margin(directory))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(match parts.is_empty() {
            // A wallet with no account has nothing open, and says so.
            true => MarginAccount {
                unrealized_pnl: Some(0.0),
                position_value: Some(0.0),
                funding: Some(0.0),
                ..MarginAccount::default()
            },
            false => MarginAccount::combined(&parts),
        })
    }

    /// Its open orders and exits. Phoenix does not say when each was
    /// placed: they are listed as it lists them.
    pub(super) fn open_orders(&self, directory: &Directory) -> Result<OpenOrders, ApiError> {
        let mut listed = Vec::new();
        for account in &self.snapshot.subaccounts {
            account.list(directory, &mut listed)?;
        }
        Ok(OpenOrders(listed))
    }
}

impl SubAccount {
    fn margin(&self, directory: &Directory) -> Result<MarginAccount, ApiError> {
        let positions = self
            .positions
            .iter()
            .filter(|held| held.base_position_lots.0 != 0.0)
            .map(|held| {
                let symbol = &held.exits.symbol;
                let margin = self.margin.as_ref();
                let margin = margin.and_then(|margin| margin.positions.get(symbol));
                Ok(held.read(directory.known(symbol)?, margin))
            })
            .collect::<Result<Vec<_>, ApiError>>()?;
        let figure = |read: fn(&Margin) -> Option<Amount>| {
            self.margin.as_ref().and_then(read).map(Amount::usd)
        };
        Ok(MarginAccount {
            time_ms: None,
            asked_at_ms: None,
            equity: figure(|margin| margin.portfolio_value),
            unrealized_pnl: figure(|margin| margin.unrealized_pnl),
            position_value: positions.iter().map(|position| position.value).sum(),
            margin_used: figure(|margin| margin.initial_margin),
            maintenance_margin: figure(|margin| margin.maintenance_margin),
            withdrawable: figure(|margin| margin.withdrawable_quote_collateral),
            cross_equity: figure(|margin| margin.effective_collateral),
            funding: figure(|margin| margin.accumulated_funding),
            nearest_margin_ratio: None,
            positions,
        })
    }

    /// Adds its orders to `listed`, then its exits but for those that wait
    /// for one of the orders, which are said with it.
    fn list(&self, directory: &Directory, listed: &mut Vec<OpenOrder>) -> Result<(), ApiError> {
        // Every exit once: a position's come with it and by market.
        let mut exits: Vec<(&str, &Exit, bool)> = Vec::new();
        let held = self.positions.iter().map(|held| &held.exits);
        for market in held.chain(&self.triggers) {
            for (exit, takes_profit) in market.all() {
                let known = |(symbol, other, _): &(&str, &Exit, bool)| {
                    *symbol == market.symbol && other.id == exit.id
                };
                if !exits.iter().any(known) {
                    exits.push((&market.symbol, exit, takes_profit));
                }
            }
        }
        for orders in &self.orders {
            let market = directory.known(&orders.symbol)?;
            for order in &orders.orders {
                let mut own = Exits::default();
                exits.retain(|(symbol, exit, takes_profit)| {
                    let waits = *symbol == orders.symbol && exit.waits_for(order);
                    if waits {
                        let price = Some(exit.trigger.trigger_price_ticks.0 * market.tick);
                        match takes_profit {
                            true => own.take_profit = price,
                            false => own.stop_loss = price,
                        }
                    }
                    !waits
                });
                listed.push(OpenOrder {
                    id: self.id(&orders.symbol, &order.order_sequence_number),
                    instrument: orders.symbol.clone(),
                    side: order.side.into(),
                    price: order.price_usd.map(|Figure(price)| price),
                    size: order.size_remaining_lots.map(|lots| lots.0 / market.lots),
                    reduce_only: order.reduce_only,
                    kind: match order.order_type.to_ascii_lowercase().as_str() {
                        "limit" => "Limit".to_owned(),
                        _ => order.order_type.clone(),
                    },
                    trigger_price: None,
                    exits: own,
                    whole_position: false,
                });
            }
        }
        for (symbol, exit, takes_profit) in exits {
            let held = self
                .positions
                .iter()
                .find(|held| held.exits.symbol == symbol);
            let market = directory.known(symbol)?;
            let id = self.id(symbol, &exit.id);
            listed.push(exit.read(id, symbol, market, held, takes_profit));
        }
        Ok(())
    }

    /// An id no other sub-account or market has.
    fn id(&self, symbol: &str, id: &str) -> String {
        format!("{}-{symbol}-{id}", self.subaccount_index)
    }
}

impl Held {
    fn read(&self, market: Market, margin: Option<&PositionMargin>) -> Position {
        let Figure(lots) = self.base_position_lots;
        let size = lots.abs() / market.lots;
        let figure =
            |read: fn(&PositionMargin) -> Option<Amount>| margin.and_then(read).map(Amount::usd);
        let worth = figure(|margin| margin.position_value);
        Position {
            instrument: self.exits.symbol.clone(),
            direction: match lots > 0.0 {
                true => Direction::Long,
                false => Direction::Short,
            },
            size,
            entry_price: self.entry_price_usd.map(|Figure(price)| price),
            mark_price: worth.map(|worth| worth.abs() / size),
            value: worth.map(f64::abs),
            unrealized_pnl: worth
                .zip(self.virtual_quote_position_lots)
                .map(|(worth, Figure(lots))| worth + lots / QUOTE_LOTS),
            return_on_equity: None,
            liquidation_price: figure(|margin| margin.liquidation_price)
                .filter(|price| *price > 0.0),
            margin_used: figure(|margin| margin.position_initial_margin),
            leverage: None,
        }
    }
}

impl Triggers {
    /// Each exit, and whether it takes a profit.
    fn all(&self) -> impl Iterator<Item = (&Exit, bool)> {
        let profits = self.take_profit_triggers.iter();
        let losses = self.stop_loss_triggers.iter();
        profits
            .chain(&self.conditional_take_profit_triggers)
            .map(|exit| (exit, true))
            .chain(
                losses
                    .chain(&self.conditional_stop_loss_triggers)
                    .map(|exit| (exit, false)),
            )
    }
}

impl Exit {
    fn waits_for(&self, order: &Resting) -> bool {
        self.trigger.attached_order_sequence_number.as_ref() == Some(&order.order_sequence_number)
    }

    /// The exit as an order that waits, on the position `held` in `market`.
    fn read(
        &self,
        id: String,
        symbol: &str,
        market: Market,
        held: Option<&Held>,
        takes_profit: bool,
    ) -> OpenOrder {
        let trigger = &self.trigger;
        let figure = |figure: Option<Figure>| figure.map_or(0.0, |Figure(figure)| figure);
        // A share of the position, a size, or, with neither, all of it.
        let (size, whole) = if trigger.use_percent {
            let share = trigger.percent.map(|Figure(percent)| percent / 100.0);
            let size = held
                .zip(share)
                .map(|(held, share)| held.base_position_lots.0.abs() * share / market.lots);
            (size, share.is_some_and(|share| share >= 1.0))
        } else {
            let most = figure(trigger.max_size_lots);
            let left = (most - figure(trigger.filled_size_lots)) / market.lots;
            (Some(left), most == 0.0)
        };
        let limit = trigger.kind == "limit";
        OpenOrder {
            id,
            instrument: symbol.to_owned(),
            side: trigger.side.into(),
            price: trigger
                .execution_price_ticks
                .map(|Figure(ticks)| ticks * market.tick)
                .filter(|price| *price > 0.0),
            size: size.filter(|_| !whole),
            reduce_only: true,
            kind: match (takes_profit, limit) {
                (true, false) => "Take Profit Market",
                (true, true) => "Take Profit Limit",
                (false, false) => "Stop Market",
                (false, true) => "Stop Limit",
            }
            .to_owned(),
            trigger_price: Some(trigger.trigger_price_ticks.0 * market.tick),
            exits: Exits::default(),
            whole_position: whole,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::{data::phoenix::markets::ListedMarket, widgets::common::accounts::testing};

    fn directory() -> Directory {
        let markets: Vec<ListedMarket> = serde_json::from_value(json!([
            { "symbol": "BTC", "tickSize": 100, "baseLotsDecimals": 4 },
            { "symbol": "HYPE", "tickSize": 10, "baseLotsDecimals": 2 },
        ]))
        .unwrap();
        markets.into()
    }

    fn state(value: Value) -> State {
        serde_json::from_value(value).unwrap()
    }

    fn near(read: Option<f64>, expected: f64) {
        let read = read.expect("it is reported");
        assert!((read - expected).abs() < 1e-6, "{read} is not {expected}");
    }

    #[test]
    fn a_wallets_sub_accounts_are_one_account() {
        let account = state(testing::phoenix_state())
            .margin(&directory())
            .unwrap();
        near(account.equity, 720.538_896);
        near(account.unrealized_pnl, 5.599_84);
        near(account.position_value, 7_131.104_4);
        near(account.margin_used, 327.827_265);
        near(account.maintenance_margin, 163.913_632);
        near(account.withdrawable, 390.480_351);
        // Each is liquidated on its own: the ratio of the one nearest it.
        near(account.margin_ratio(), 64.213_862 / 223.976_11);

        let [long, short] = &account.positions[..] else {
            panic!("two positions");
        };
        assert_eq!(
            (long.instrument.as_str(), long.direction),
            ("BTC", Direction::Long)
        );
        near(Some(long.size), 0.1033);
        near(long.entry_price, 49_658.0);
        near(long.mark_price, 49_730.0);
        near(long.unrealized_pnl, 7.4376);
        near(long.liquidation_price, 48_163.0);
        near(long.margin_used, 128.427_725);
        assert_eq!(
            (short.instrument.as_str(), short.direction),
            ("HYPE", Direction::Short)
        );
        near(Some(short.size), 28.79);
        near(short.mark_price, 69.26);
        near(short.value, 1_993.995_4);
        near(short.unrealized_pnl, -1.837_76);
    }

    #[test]
    fn what_phoenix_does_not_say_stays_unsaid() {
        let mut reply = testing::phoenix_state();
        let long = "/snapshot/subaccounts/1/margin";
        // -1, as the documentation writes it and as Phoenix does.
        for none in [
            json!("-1"),
            json!({ "value": -1, "decimals": 0, "ui": "-1" }),
        ] {
            reply.pointer_mut(long).unwrap()["positions"]["BTC"]["liquidationPrice"] = none;
            let account = state(reply.clone()).margin(&directory()).unwrap();
            assert_eq!(account.positions[0].liquidation_price, None);
            assert!(account.equity.is_some());
        }
        // A margin it could not work out is in no sum.
        *reply.pointer_mut(long).unwrap() = Value::Null;
        let account = state(reply).margin(&directory()).unwrap();
        assert_eq!((account.equity, account.position_value), (None, None));
        near(Some(account.positions[0].size), 0.1033);
        assert_eq!(account.positions[0].value, None);

        // A wallet with no account there, and a market nobody lists.
        let empty = state(json!({ "snapshot": { "subaccounts": [] } }));
        let account = empty.margin(&directory()).unwrap();
        assert_eq!((account.equity, account.position_value), (None, Some(0.0)));
        let held = state(testing::phoenix_state());
        assert!(held.margin(&Directory::default()).is_err());
    }

    #[test]
    fn exits_are_listed_once_and_those_of_an_order_with_it() {
        let mut reply = testing::phoenix_state();
        let listed = state(reply.clone()).open_orders(&directory()).unwrap().0;
        let [profit, stop] = &listed[..] else {
            panic!("two exits: {listed:?}");
        };
        assert_eq!(
            (profit.kind.as_str(), profit.side),
            ("Take Profit Market", Side::Sell)
        );
        near(profit.trigger_price, 50_500.0);
        near(profit.price, 45_450.0);
        assert!(profit.whole_position && profit.size.is_none());
        assert_eq!((stop.kind.as_str(), stop.side), ("Stop Market", Side::Buy));
        near(stop.trigger_price, 73.5);

        // A resting order as the documentation writes one, with the exit
        // waiting for it and another of a part of the position.
        let account = reply.pointer_mut("/snapshot/subaccounts/1").unwrap();
        account["orders"] = json!([{ "symbol": "BTC", "orders": [{
            "orderSequenceNumber": "77", "side": "bid", "orderType": "limit",
            "priceTicks": "48000", "priceUsd": "48000", "sizeRemainingLots": "500",
            "initialSizeLots": "1000", "reduceOnly": false, "status": "open"
        }] }]);
        let exits = &mut account["triggers"][0]["conditionalTakeProfitTriggers"];
        let mut waiting = exits[0].clone();
        waiting["conditionalTakeProfitId"] = json!("ctp-1-2-gt");
        waiting["trigger"]["attachedOrderSequenceNumber"] = json!("77");
        let mut part = exits[0].clone();
        part["conditionalTakeProfitId"] = json!("ctp-1-3-gt");
        part["trigger"]["usePercent"] = json!(false);
        part["trigger"]["maxSizeLots"] = json!("300");
        part["trigger"]["filledSizeLots"] = json!("100");
        exits.as_array_mut().unwrap().extend([waiting, part]);

        let listed = state(reply).open_orders(&directory()).unwrap().0;
        assert_eq!(listed.len(), 4, "{listed:?}");
        assert_eq!(
            (listed[0].kind.as_str(), listed[0].side),
            ("Limit", Side::Buy)
        );
        near(listed[0].price, 48_000.0);
        near(listed[0].size, 0.05);
        near(listed[0].exits.take_profit, 50_500.0);
        assert!(!listed[2].whole_position);
        near(listed[2].size, 0.02);
    }
}
