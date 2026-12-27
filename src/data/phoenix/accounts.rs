//! Phoenix's accounts as the portfolio asks for them ([`AccountSource`]):
//! how an address reads, and its reports.
//!
//! - An account is a Solana wallet's address, in base 58, where a letter's
//!   case tells two addresses apart: it is kept as it was typed.
//! - One request says all of a wallet ([`State`]): a query of its own in
//!   the hub, which each report's fetch asks the hub for and which is asked
//!   of Phoenix again once it is [`STATE_FRESH`] old. The first report takes
//!   one more, what the markets are ([`super::markets`]).
//! - The margin and the open orders are refetched every minute
//!   ([`REFRESH`]) while watched.
//! - Nothing else is reported: the widgets that show it say so.

use std::{rc::Rc, time::Duration};

use super::{
    Phoenix,
    markets::{Directory, directory_of},
    state::State,
};
use crate::data::{
    net::{ApiError, Queries, QuerySpec, Subject},
    portfolio::{
        ALERT_REFRESH, AccountSource, AddressError, Balances, MarginAccount, Performance,
        short_address, solana_address,
    },
    trading::OpenOrders,
};

/// The venue's id: Ferris's, which Phoenix's name and logo are filed under
/// and its markets are listed as.
pub(super) const VENUE: &str = "phoenix";

/// How often a report is asked for again while it is watched.
const REFRESH: Duration = Duration::from_secs(60);
/// How old a wallet's state may be and still be what a report is read from:
/// the reports of one refresh, which start within moments of each other,
/// share one request.
const STATE_FRESH: Duration = Duration::from_secs(10);

/// What the connection panel calls a request about `address`.
fn subject(address: &str, detail: &str) -> Subject {
    Subject {
        exchange: VENUE.to_owned(),
        name: short_address(address),
        detail: detail.to_owned(),
    }
}

impl Phoenix {
    /// The request for `address`'s state, which every report of it is read
    /// from.
    fn state_query(&self, address: &str) -> QuerySpec<State> {
        let api = self.api.clone();
        let path = format!("/v1/trader/state/{address}");
        QuerySpec::paced(format!("state {address}"), move |pace| {
            let (api, path) = (api.clone(), path.clone());
            async move { api.get(&path, &pace).await }
        })
        .fresh_for(STATE_FRESH)
        .subject(subject(address, "Accounts"))
    }

    /// The report of `address` that `read` makes of its state, keyed `name`
    /// and called `detail` in the connection panel.
    fn report<T: 'static>(
        &self,
        address: &str,
        name: &str,
        detail: &str,
        read: fn(&State, &Directory) -> Result<T, ApiError>,
    ) -> QuerySpec<T> {
        let (api, hub) = (self.api.clone(), self.queries.downgrade());
        let state = Rc::new(self.state_query(address));
        QuerySpec::paced(format!("{name} {address}"), move |pace| {
            let (api, hub, state) = (api.clone(), hub.clone(), state.clone());
            async move {
                let queries = hub
                    .upgrade()
                    .ok_or_else(|| ApiError::network("the data services shut down"))?;
                let state = queries.get_at(QuerySpec::clone(&state), &pace).await?;
                let directory = directory_of(&api, &hub, &pace, state.markets()).await?;
                read(&state, &directory)
            }
        })
        .refresh_every(REFRESH)
        .subject(subject(address, detail))
    }
}

impl AccountSource for Phoenix {
    fn venue(&self) -> &'static str {
        VENUE
    }

    fn name(&self) -> &'static str {
        "Phoenix"
    }

    fn address_hint(&self) -> &'static str {
        "Solana wallet address"
    }

    fn parse_address(&self, input: &str) -> Result<String, AddressError> {
        const INVALID: AddressError = AddressError(
            "Enter the wallet's Solana address: 32 to 44 letters and digits, its capitals as they are.",
        );
        solana_address(input).ok_or(INVALID)
    }

    fn queries(&self) -> &Queries {
        &self.queries
    }

    fn margin_query(&self, address: &str) -> Option<QuerySpec<MarginAccount>> {
        Some(self.report(address, "margin", "Positions", State::margin))
    }

    /// Three seconds an account: twenty of the sixty requests a minute.
    fn alert_every(&self, accounts: usize) -> Duration {
        const EACH: Duration = Duration::from_secs(3);
        ALERT_REFRESH.max(EACH * u32::try_from(accounts).unwrap_or(u32::MAX))
    }

    fn open_orders_query(&self, address: &str) -> Option<QuerySpec<OpenOrders>> {
        Some(self.report(address, "orders", "Open orders", State::open_orders))
    }

    fn balances_query(&self, _address: &str) -> Option<QuerySpec<Balances>> {
        None
    }

    fn performance_query(&self, _address: &str) -> Option<QuerySpec<Performance>> {
        None
    }
}
