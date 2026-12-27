//! What an exchange's integration implements to report its accounts.

use std::time::Duration;

use super::{
    AddressError, Balances, Fees, Fills, Links, MarginAccount, MarketNames, Performance, Prices,
    Staking, Vaults,
};
use crate::data::{
    net::{Queries, QuerySpec},
    trading::OpenOrders,
};

/// How often the margin of an account somebody is alerted about is asked
/// for, unless its venue cannot afford that ([`AccountSource::alert_every`]).
pub const ALERT_REFRESH: Duration = Duration::from_secs(60);

/// One venue's accounts: how its addresses read, and the shared request
/// behind each report.
///
/// A report is a [`QuerySpec`] in the source's own hub, so however many
/// widgets watch one account there is one request for it, refetched on the
/// interval the source picks for it (what its rate limit affords), and the
/// connection panel lists it under the source's heading. The spec's fetch
/// asks the venue and turns its reply into the neutral shape
/// ([`super::model`]); whether that takes one request or several is the
/// source's business. `None` is a report the venue does not make.
pub trait AccountSource {
    /// The venue's id (`hyperliquid`), which accounts are saved under and
    /// its name and logo are filed under.
    fn venue(&self) -> &'static str;

    /// The venue's name for people.
    fn name(&self) -> &'static str;

    /// What an address of the venue looks like, shown in an empty address
    /// field (`0x… address`).
    fn address_hint(&self) -> &'static str;

    /// What was typed as an address of the venue, written the one way
    /// every request and key uses (so two spellings share one request);
    /// why not, when it is none.
    fn parse_address(&self, input: &str) -> Result<String, AddressError>;

    /// The hub its reports are watched in.
    fn queries(&self) -> &Queries;

    /// `address`'s margin trading: its standing and its open positions.
    fn margin_query(&self, address: &str) -> Option<QuerySpec<MarginAccount>>;

    /// How often [`Self::margin_query`]'s report is asked for of each of
    /// `accounts` accounts that somebody is alerted about.
    fn alert_every(&self, _accounts: usize) -> Duration {
        ALERT_REFRESH
    }

    /// `address`'s open positions on the exchanges others run on the venue
    /// (Hyperliquid's builders). A report of its own beside
    /// [`Self::margin_query`]'s, and of the positions alone: each of those
    /// exchanges has a margin account of its own, and trading reaches none.
    fn builder_margin_query(&self, _address: &str) -> Option<QuerySpec<MarginAccount>> {
        None
    }

    /// `address`'s open orders, for whoever only watches it: every one the
    /// venue has, on others' exchanges too. What trading shows of the
    /// connected account is asked for by trading itself
    /// ([`TradingVenue::open_orders_query`](crate::data::trading::TradingVenue::open_orders_query)).
    /// `None` also where the venue tells them to the account alone: an
    /// empty list would say that it has none.
    fn open_orders_query(&self, _address: &str) -> Option<QuerySpec<OpenOrders>> {
        None
    }

    /// What people call the markets the venue names by a code: one request
    /// for the venue, not per address.
    fn market_names_query(&self) -> Option<QuerySpec<MarketNames>> {
        None
    }

    /// Whether the venue calls `instrument` by a code that says nothing to
    /// people, which [`Self::market_names_query`] tells the name of.
    fn is_market_code(&self, _instrument: &str) -> bool {
        false
    }

    /// What there is to say of `instrument` to somebody who may not know what
    /// kind of market it is.
    fn market_note(&self, _instrument: &str) -> Option<&'static str> {
        None
    }

    /// Whether `instrument` is a market of an exchange somebody else runs on
    /// the venue, which the venue's trading does not reach.
    fn is_builder_market(&self, _instrument: &str) -> bool {
        false
    }

    /// The assets `address` holds.
    fn balances_query(&self, address: &str) -> Option<QuerySpec<Balances>>;

    /// What `address` was worth and made over time.
    fn performance_query(&self, address: &str) -> Option<QuerySpec<Performance>>;

    /// What the venue's assets are worth now: one request for the venue,
    /// not per address.
    fn prices_query(&self) -> Option<QuerySpec<Prices>> {
        None
    }

    /// What `address` has staked.
    fn staking_query(&self, _address: &str) -> Option<QuerySpec<Staking>> {
        None
    }

    /// The vaults `address` has a share of.
    fn vaults_query(&self, _address: &str) -> Option<QuerySpec<Vaults>> {
        None
    }

    /// What `address` pays to trade.
    fn fees_query(&self, _address: &str) -> Option<QuerySpec<Fees>> {
        None
    }

    /// The numbers `address`'s accounts go by in the venue's public trades,
    /// for a venue whose trades name an account by its number
    /// ([`Party::Account`](crate::data::ferris::Party::Account)): asked once,
    /// since an account stays its owner's.
    fn numbers_query(&self, _address: &str) -> Option<QuerySpec<Vec<u64>>> {
        None
    }

    /// The address that owns the account `number`, for such a venue; an
    /// answer of `None` is an account that is no wallet's.
    fn owner_query(&self, _number: u64) -> Option<QuerySpec<Option<String>>> {
        None
    }

    /// The accounts linked to `address`, for a venue where an owner's
    /// accounts are addresses of their own: its master, its sub-accounts and
    /// the agents it approved. Asked for by the wallet's card alone.
    fn links_query(&self, _address: &str) -> Option<QuerySpec<Links>> {
        None
    }

    /// `address`'s trades from `since_ms` (Unix milliseconds) on, older ones
    /// among them where the venue can only be asked for the latest: for what
    /// just happened, once.
    fn fills_since_query(&self, _address: &str, _since_ms: u64) -> Option<QuerySpec<Fills>> {
        None
    }

    /// `address`'s latest trades.
    fn fills_query(&self, _address: &str) -> Option<QuerySpec<Fills>> {
        None
    }
}
