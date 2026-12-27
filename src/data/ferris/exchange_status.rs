//! Whether each exchange is trading, and which coins cannot be moved to or
//! from it, by its own word through Ferris.
//!
//! - `GET /v1/exchange-status` ([`Ferris::exchange_status_query`]): every
//!   exchange Ferris serves, whether or not it publishes a status. Ferris
//!   answers from what it holds, so a watched request is asked again every
//!   minute.
//!
//! An exchange that publishes nothing is [`Trading::Unpublished`], which is
//! never read as well: nobody knows. A reply is read exchange by exchange, and
//! only one without a list of them fails.

use std::{collections::HashSet, rc::Rc, time::Duration};

use serde_json::Value;

use super::{
    Ferris,
    reply::{number, stale, string},
};
use crate::data::net::{ApiError, QuerySpec, Subject};

const REFRESH: Duration = Duration::from_secs(60);

/// How an exchange says it is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trading {
    Normal,
    /// Some of it: orders can only be cancelled, or the like.
    Limited,
    Maintenance,
    /// It publishes a status, which could not be read.
    Unknown,
    /// It publishes none.
    Unpublished,
}

/// A coin that cannot be moved over a network, one way or both.
#[derive(Clone, Debug, PartialEq)]
pub struct Halted {
    pub asset: String,
    pub network: Option<String>,
    /// Whether deposits work, and withdrawals.
    pub deposit: bool,
    pub withdraw: bool,
}

/// What of an exchange's coins cannot be moved.
#[derive(Clone, Debug, PartialEq)]
pub struct Transfers {
    /// They are as they last were: the exchange did not answer.
    pub stale: bool,
    pub halted: Vec<Halted>,
}

impl Transfers {
    /// How many coins cannot be moved over some network.
    pub fn coins(&self) -> usize {
        let coins: HashSet<&str> = self
            .halted
            .iter()
            .map(|halted| halted.asset.as_str())
            .collect();
        coins.len()
    }
}

/// How one exchange is doing.
#[derive(Clone, Debug, PartialEq)]
pub struct ExchangeStatus {
    /// Ferris's id of it.
    pub exchange: String,
    pub trading: Trading,
    /// What the exchange says about it.
    pub message: Option<String>,
    /// Since when, in Unix milliseconds; `None` when it was so before Ferris
    /// first asked.
    pub since: Option<f64>,
    /// When Ferris last read it.
    pub checked_at: Option<f64>,
    /// When its markets last had figures.
    pub last_data_at: Option<f64>,
    /// `None` for an exchange that publishes none without a key.
    pub transfers: Option<Transfers>,
}

impl ExchangeStatus {
    fn read(value: &Value) -> Option<Self> {
        let flag = |value: &Value, name: &str| value.get(name).and_then(Value::as_bool);
        let reported = flag(value, "reported").unwrap_or(false);
        let state = value.get("state").and_then(Value::as_str);
        let halted = |halted: &Value| {
            let halted = Halted {
                asset: string(halted, "asset")?,
                network: string(halted, "network"),
                deposit: flag(halted, "deposit").unwrap_or(true),
                withdraw: flag(halted, "withdraw").unwrap_or(true),
            };
            (!(halted.deposit && halted.withdraw)).then_some(halted)
        };
        let transfers = value.get("transfers").and_then(|transfers| {
            let listed = transfers.get("halted")?.as_array()?;
            Some(Transfers {
                stale: stale(transfers),
                halted: listed.iter().filter_map(halted).collect(),
            })
        });
        Some(Self {
            exchange: string(value, "exchange")?,
            trading: match state {
                _ if !reported => Trading::Unpublished,
                Some("normal") => Trading::Normal,
                Some("limited") => Trading::Limited,
                Some("maintenance") => Trading::Maintenance,
                _ => Trading::Unknown,
            },
            message: string(value, "message"),
            since: number(value, "since"),
            checked_at: number(value, "checkedAt"),
            last_data_at: number(value, "lastDataAt"),
            transfers,
        })
    }
}

/// How every exchange is doing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExchangeStatuses(pub Vec<Rc<ExchangeStatus>>);

impl ExchangeStatuses {
    /// The exchanges in `reply`; an error when it lists none.
    pub fn read(reply: &Value) -> Result<Self, ApiError> {
        let listed = reply.get("exchanges").and_then(Value::as_array);
        let listed =
            listed.ok_or_else(|| ApiError::invalid_response("the reply has no exchanges"))?;
        let read = listed.iter().filter_map(ExchangeStatus::read);
        Ok(Self(read.map(Rc::new).collect()))
    }
}

impl Ferris {
    /// How every exchange is doing: one request shared by everything showing
    /// it.
    pub fn exchange_status_query(&self) -> QuerySpec<ExchangeStatuses> {
        let path = Ok("/v1/exchange-status".to_owned());
        self.get_query("ferris:exchange-status", path, ExchangeStatuses::read)
            .refresh_every(REFRESH)
            .keep_equal()
            .subject(Subject {
                exchange: String::new(),
                name: "Exchange status".to_owned(),
                detail: "Whether each exchange trades, and its halted transfers".to_owned(),
            })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn an_exchange_that_publishes_nothing_is_never_read_as_well() {
        let exchange = |state: &str, reported: Value| json!({ "exchange": "bybit", "state": state, "reported": reported });
        let reply = json!({ "exchanges": [
            exchange("normal", json!(true)),
            exchange("normal", json!(false)),
            exchange("normal", json!(null)),
            exchange("limited", json!(true)),
            exchange("on fire", json!(true)),
            { "state": "normal", "reported": true },
        ] });
        let states: Vec<Trading> = ExchangeStatuses::read(&reply)
            .unwrap()
            .0
            .iter()
            .map(|exchange| exchange.trading)
            .collect();
        assert_eq!(
            states,
            [
                Trading::Normal,
                Trading::Unpublished,
                Trading::Unpublished,
                Trading::Limited,
                Trading::Unknown
            ]
        );
        assert!(ExchangeStatuses::read(&json!({})).is_err());
    }

    #[test]
    fn a_coin_halted_on_two_networks_is_one_coin() {
        let halted = |asset: &str, deposit: bool, withdraw: bool| json!({ "asset": asset, "network": "TON", "deposit": deposit, "withdraw": withdraw });
        let reply = json!({
            "exchange": "kucoin", "state": "normal", "reported": true,
            "transfers": { "stale": true, "halted": [
                halted("USDT", true, false), halted("USDT", false, false),
                halted("CRO", false, true), halted("BTC", true, true),
            ] },
        });
        let transfers = ExchangeStatus::read(&reply).unwrap().transfers.unwrap();
        assert_eq!((transfers.coins(), transfers.halted.len()), (2, 3));
        assert!(transfers.stale);
        let none = json!({ "exchange": "bybit", "transfers": null });
        assert_eq!(ExchangeStatus::read(&none).unwrap().transfers, None);
    }
}
