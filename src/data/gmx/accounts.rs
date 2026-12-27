//! GMX's accounts as the portfolio asks for them ([`AccountSource`]): how
//! an address reads, and one shared request per report.
//!
//! - An account is an address: `0x` and forty hexadecimal digits, written
//!   in lower case so one account is one request however it was typed.
//! - Its positions and its open orders are refetched every minute
//!   ([`REFRESH`]) while watched, at one request each. The first report
//!   takes two more, what the markets are ([`super::markets`]), and an order
//!   that closes a part of a position one, the positions it is a part of.
//! - Nothing else is reported: the widgets that show it say so.

use std::time::Duration;

use super::{
    Gmx,
    markets::directory_of,
    orders::{self, Order},
    positions::{self, OpenPosition},
};
use crate::data::{
    net::{Queries, QuerySpec, Subject},
    portfolio::{
        ALERT_REFRESH, AccountSource, AddressError, Balances, MarginAccount, Performance,
        evm_address, short_address,
    },
    trading::OpenOrders,
};

/// The venue's id: the exchange id GMX's name and logo are filed under.
pub(super) const VENUE: &str = "gmx";

/// How often a report is asked for again while it is watched.
const REFRESH: Duration = Duration::from_secs(60);

/// What the connection panel calls a request about `address`.
fn subject(address: &str, detail: &str) -> Subject {
    Subject {
        exchange: VENUE.to_owned(),
        name: short_address(address),
        detail: detail.to_owned(),
    }
}

fn positions_path(address: &str) -> String {
    format!("/v1/positions?address={address}")
}

impl AccountSource for Gmx {
    fn venue(&self) -> &'static str {
        VENUE
    }

    fn name(&self) -> &'static str {
        "GMX"
    }

    fn address_hint(&self) -> &'static str {
        "0x… account address"
    }

    fn parse_address(&self, input: &str) -> Result<String, AddressError> {
        const INVALID: AddressError =
            AddressError("Enter the account's address: 0x followed by 40 hexadecimal characters.");
        evm_address(input).ok_or(INVALID)
    }

    fn queries(&self) -> &Queries {
        &self.queries
    }

    fn margin_query(&self, address: &str) -> Option<QuerySpec<MarginAccount>> {
        let (api, hub) = (self.api.clone(), self.queries.downgrade());
        let path = positions_path(address);
        let query = QuerySpec::paced(format!("margin {address}"), move |pace| {
            let (api, hub, path) = (api.clone(), hub.clone(), path.clone());
            async move {
                let open: Vec<OpenPosition> = api.get(&path, &pace).await?;
                let markets = open.iter().map(|position| position.market_address.as_str());
                let directory = directory_of(&api, &hub, &pace, markets).await?;
                positions::margin(&open, &directory)
            }
        });
        Some(
            query
                .refresh_every(REFRESH)
                .subject(subject(address, "Positions")),
        )
    }

    /// Three seconds an account: twenty of the sixty requests a minute.
    fn alert_every(&self, accounts: usize) -> Duration {
        const EACH: Duration = Duration::from_secs(3);
        ALERT_REFRESH.max(EACH * u32::try_from(accounts).unwrap_or(u32::MAX))
    }

    fn open_orders_query(&self, address: &str) -> Option<QuerySpec<OpenOrders>> {
        let (api, hub) = (self.api.clone(), self.queries.downgrade());
        let path = format!("/v1/orders?address={address}");
        let held = positions_path(address);
        let query = QuerySpec::paced(format!("orders {address}"), move |pace| {
            let (api, hub, path, held) = (api.clone(), hub.clone(), path.clone(), held.clone());
            async move {
                let open: Vec<Order> = api.get(&path, &pace).await?;
                let markets = open.iter().filter_map(Order::market);
                let directory = directory_of(&api, &hub, &pace, markets).await?;
                let positions: Vec<OpenPosition> = match open.iter().any(Order::closes_a_part) {
                    true => api.get(&held, &pace).await?,
                    false => Vec::new(),
                };
                orders::listed(open, &directory, &positions)
            }
        });
        Some(
            query
                .refresh_every(REFRESH)
                .subject(subject(address, "Open orders")),
        )
    }

    fn balances_query(&self, _address: &str) -> Option<QuerySpec<Balances>> {
        None
    }

    fn performance_query(&self, _address: &str) -> Option<QuerySpec<Performance>> {
        None
    }
}
