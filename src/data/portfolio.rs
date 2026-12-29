//! Accounts: what an address holds and has made on an exchange, in one
//! shape whatever the exchange (the app's portfolio widgets' data).
//!
//! Ferris carries public market data; an account's is asked of its exchange
//! directly, from the user's machine, so each exchange's rate limit is the
//! user's own there rather than one backend's for everybody. Only public
//! data is read: an address is all an exchange that publishes its accounts
//! needs, and no key or signature is held or sent.
//!
//! The parts, each of which changes for its own reasons:
//!
//! - [`model`]: what an account is said to hold and have made
//!   ([`MarginAccount`] with its [`Position`]s, [`Balances`],
//!   [`Performance`]), which widgets show and no exchange's wire format
//!   leaks into;
//! - [`account`]: which account ([`Account`]: an address on a venue), as
//!   widgets save it;
//! - [`source`]: what an exchange's integration implements to report its
//!   accounts ([`AccountSource`]): how its addresses read, and one shared
//!   request per report;
//! - [`combine`]: several accounts' reports as one
//!   ([`Performance::combined`], [`MarginAccount::combined`],
//!   [`Balances::combined`], [`Fills::combined`]), for a widget that shows
//!   accounts together whichever venues they are on, and for a venue whose
//!   address holds several accounts;
//! - [`history`]: an account's trades brought up to date by those since the
//!   newest known, for an exchange that can be asked for them;
//! - [`Portfolio`] (here): the sources by venue, which is all a widget
//!   asks. It never names an exchange.
//!
//! Adding an exchange: its integration (`src/data/<exchange>.rs`, built
//! from the [`net`](super::net) parts with its own
//! [`RateBudget`](super::net::RateBudget)) implements [`AccountSource`]
//! from its wire shapes, and [`DataServices`](super::DataServices) lists it
//! among the portfolio's sources. No widget changes: the venue shows up in
//! their settings, and a report it does not make reads as not reported.
//! Hyperliquid's ([`super::hyperliquid`]) is the first, Lighter's
//! ([`super::lighter`]) the second, TxFlow's ([`super::txflow`]) the
//! third; GMX's ([`super::gmx`]) and Phoenix's ([`super::phoenix`]) report
//! positions and orders alone.

mod account;
mod combine;
mod history;
mod model;
mod source;

use std::{rc::Rc, time::Duration};

pub use account::{Account, AddressError, evm_address, short_address, solana_address};
pub(in crate::data) use history::{joined, since};
pub use model::{
    Balance, Balances, Direction, Fees, Fill, Fills, Leverage, Link, LinkKind, Links,
    MarginAccount, MarginMode, MarketNames, Performance, Period, Point, Position, Prices, Scope,
    Staking, TradeSide, VaultShare, Vaults, Window,
};
pub use source::{ALERT_REFRESH, AccountSource};

use super::{
    net::{ApiError, QuerySpec, Urgency, Watch},
    trading::OpenOrders,
};

/// Why a report of an account cannot be watched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    /// No source reports the account's venue (a save from a build that
    /// knew more exchanges).
    UnknownVenue,
    /// The venue does not make this report.
    NotReported,
}

/// Whether `address` is one of `source`'s, as it writes them. A saved one may
/// have come with a layout somebody shared, and would be put in a request.
fn is_address(source: &dyn AccountSource, address: &str) -> bool {
    source
        .parse_address(address)
        .is_ok_and(|parsed| parsed == address)
}

/// The app's account sources, by venue. Cloning is cheap and shares them.
#[derive(Clone)]
pub struct Portfolio(Rc<[Rc<dyn AccountSource>]>);

impl Portfolio {
    /// The portfolio of `sources`, in the order widgets offer their venues.
    pub fn new(sources: impl IntoIterator<Item = Rc<dyn AccountSource>>) -> Self {
        Self(sources.into_iter().collect())
    }

    /// Every source, in the order widgets offer their venues.
    pub fn sources(&self) -> &[Rc<dyn AccountSource>] {
        &self.0
    }

    /// The source of `venue`'s accounts.
    pub fn source(&self, venue: &str) -> Option<&Rc<dyn AccountSource>> {
        self.0.iter().find(|source| source.venue() == venue)
    }

    /// The account `input` names on `venue`, its address as the venue's
    /// source writes it; why not, when `input` is no address there.
    pub fn account(&self, venue: &str, input: &str) -> Result<Account, AddressError> {
        let source = self.source(venue).ok_or(AddressError::UNKNOWN_VENUE)?;
        Ok(Account {
            venue: source.venue().to_owned(),
            address: source.parse_address(input)?,
        })
    }

    /// Watches `account`'s margin trading: its standing and its open
    /// positions. Every watcher of one account shares one request.
    pub fn watch_margin(&self, account: &Account) -> Result<Watch<MarginAccount>, Unavailable> {
        self.watch(account, |source, address| source.margin_query(address))
    }

    /// How often the margin of each of `accounts` accounts of `venue` is
    /// asked for while somebody is alerted about them.
    pub fn alert_every(&self, venue: &str, accounts: usize) -> Duration {
        self.source(venue)
            .map_or(ALERT_REFRESH, |source| source.alert_every(accounts))
    }

    /// [`Self::watch_margin`], asked for again every `interval` or sooner.
    pub fn watch_margin_every(
        &self,
        account: &Account,
        interval: Duration,
    ) -> Result<Watch<MarginAccount>, Unavailable> {
        self.watch(account, |source, address| {
            Some(source.margin_query(address)?.refresh_every(interval))
        })
    }

    /// `account`'s trades from `since_ms` (Unix milliseconds) on, asked for
    /// now, as urgently as `urgency` says
    /// ([`AccountSource::fills_since_query`]); `None` where its venue does
    /// not say them, or could not.
    pub async fn fills_since(
        &self,
        account: &Account,
        since_ms: u64,
        urgency: Urgency,
    ) -> Option<Rc<Fills>> {
        let source = self
            .source(&account.venue)
            .filter(|source| is_address(source.as_ref(), &account.address))?;
        let spec = source.fills_since_query(&account.address, since_ms)?;
        source.queries().get(spec.urgency(urgency)).await.ok()
    }

    /// Watches `account`'s open positions on the exchanges others run on its
    /// venue ([`AccountSource::builder_margin_query`]).
    pub fn watch_builder_margin(
        &self,
        account: &Account,
    ) -> Result<Watch<MarginAccount>, Unavailable> {
        self.watch(account, |source, address| {
            source.builder_margin_query(address)
        })
    }

    /// Whether `account`'s venue has exchanges others run, whose positions
    /// [`Self::watch_builder_margin`] watches.
    pub fn has_builder_markets(&self, account: &Account) -> bool {
        self.source(&account.venue)
            .is_some_and(|source| source.builder_margin_query(&account.address).is_some())
    }

    /// Watches `account`'s open orders as anybody may see them
    /// ([`AccountSource::open_orders_query`]).
    pub fn watch_open_orders(&self, account: &Account) -> Result<Watch<OpenOrders>, Unavailable> {
        self.watch(account, |source, address| source.open_orders_query(address))
    }

    /// Whether `account`'s venue tells anybody its open orders
    /// ([`Self::watch_open_orders`]).
    pub fn reports_open_orders(&self, account: &Account) -> bool {
        self.source(&account.venue)
            .is_some_and(|source| source.open_orders_query(&account.address).is_some())
    }

    /// Watches what the markets `account`'s venue names by a code are
    /// called: one request for the venue, however many accounts watch it.
    pub fn watch_market_names(&self, account: &Account) -> Result<Watch<MarketNames>, Unavailable> {
        self.watch(account, |source, _| source.market_names_query())
    }

    /// Whether `venue` calls `instrument` by a code
    /// ([`AccountSource::is_market_code`]).
    pub fn is_market_code(&self, venue: &str, instrument: &str) -> bool {
        self.source(venue)
            .is_some_and(|source| source.is_market_code(instrument))
    }

    /// What there is to say of `instrument` of `venue`
    /// ([`AccountSource::market_note`]).
    pub fn market_note(&self, venue: &str, instrument: &str) -> Option<&'static str> {
        self.source(venue)?.market_note(instrument)
    }

    /// Whether `instrument` of `venue` is traded on an exchange somebody
    /// else runs there, which trading does not reach.
    pub fn is_builder_market(&self, venue: &str, instrument: &str) -> bool {
        self.source(venue)
            .is_some_and(|source| source.is_builder_market(instrument))
    }

    /// Watches the assets `account` holds.
    pub fn watch_balances(&self, account: &Account) -> Result<Watch<Balances>, Unavailable> {
        self.watch(account, |source, address| source.balances_query(address))
    }

    /// Watches what `account` was worth and made over time.
    pub fn watch_performance(&self, account: &Account) -> Result<Watch<Performance>, Unavailable> {
        self.watch(account, |source, address| source.performance_query(address))
    }

    /// Watches what the assets of `account`'s venue are worth: one request
    /// for the venue, however many accounts watch it.
    pub fn watch_prices(&self, account: &Account) -> Result<Watch<Prices>, Unavailable> {
        self.watch(account, |source, _| source.prices_query())
    }

    /// Watches what `account` has staked.
    pub fn watch_staking(&self, account: &Account) -> Result<Watch<Staking>, Unavailable> {
        self.watch(account, |source, address| source.staking_query(address))
    }

    /// Watches the vaults `account` has a share of.
    pub fn watch_vaults(&self, account: &Account) -> Result<Watch<Vaults>, Unavailable> {
        self.watch(account, |source, address| source.vaults_query(address))
    }

    /// Watches what `account` pays to trade.
    pub fn watch_fees(&self, account: &Account) -> Result<Watch<Fees>, Unavailable> {
        self.watch(account, |source, address| source.fees_query(address))
    }

    /// Watches the numbers `account`'s address goes by in its venue's public
    /// trades ([`AccountSource::numbers_query`]).
    pub fn watch_numbers(&self, account: &Account) -> Result<Watch<Vec<u64>>, Unavailable> {
        self.watch(account, |source, address| source.numbers_query(address))
    }

    /// Watches the accounts linked to `account`
    /// ([`AccountSource::links_query`]).
    pub fn watch_links(&self, account: &Account) -> Result<Watch<Links>, Unavailable> {
        self.watch(account, |source, address| source.links_query(address))
    }

    /// Whose the account `number` of `venue` is, asked at once: what a press
    /// on it waits for. `None` when it is no wallet's.
    pub async fn owner(&self, venue: &str, number: u64) -> Result<Option<Account>, ApiError> {
        let asked = self
            .source(venue)
            .and_then(|source| Some((source, source.owner_query(number)?)));
        let Some((source, spec)) = asked else {
            return Err(ApiError::invalid_request(
                "this exchange's accounts are not available",
            ));
        };
        let owner = source.queries().get(spec).await?;
        Ok(owner.as_ref().as_ref().map(|address| Account {
            venue: venue.to_owned(),
            address: address.clone(),
        }))
    }

    /// Watches `account`'s latest trades.
    pub fn watch_fills(&self, account: &Account) -> Result<Watch<Fills>, Unavailable> {
        self.watch(account, |source, address| source.fills_query(address))
    }

    /// Watches the request `spec` makes of `account`'s source, in that
    /// source's hub.
    fn watch<T: 'static>(
        &self,
        account: &Account,
        spec: impl FnOnce(&dyn AccountSource, &str) -> Option<QuerySpec<T>>,
    ) -> Result<Watch<T>, Unavailable> {
        let source = self
            .source(&account.venue)
            .ok_or(Unavailable::UnknownVenue)?;
        if !is_address(source.as_ref(), &account.address) {
            return Err(Unavailable::NotReported);
        }
        let spec = spec(source.as_ref(), &account.address).ok_or(Unavailable::NotReported)?;
        Ok(source.queries().watch(spec))
    }
}
