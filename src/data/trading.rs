//! Trading: placing and cancelling orders for the connected wallet's
//! account, in one shape whatever the exchange (the trading widgets' data,
//! as [`portfolio`](super::portfolio) is the account widgets').
//!
//! The parts, each of which changes for its own reasons:
//!
//! - [`model`]: what an order, an open order and an instrument are, which
//!   widgets show and no exchange's wire format leaks into;
//! - [`venue`]: what an exchange's integration implements to be traded on
//!   ([`TradingVenue`]): what it trades, an account's open orders, how an
//!   account allows trading there, and placing and cancelling, with what it
//!   may leave out;
//! - [`Trading`] (here): the venues by id, and where the connected account
//!   stands with each ([`Access`]). It is all a widget asks; it never
//!   names an exchange.
//!
//! Whose orders: the account of the connected wallet
//! ([`Wallet`](super::Wallet)), and no other. Each venue is enabled for it
//! on its own ([`Trading::enable`]), which is where the wallet is asked to
//! sign. What a venue holds afterwards (Hyperliquid: an agent's key;
//! Lighter: an API key of its own kind) it
//! also keeps on this device, so trading stays enabled between runs: when
//! an account connects, each venue that kept something for it takes it up
//! again once the exchange says it still holds ([`Access::Resuming`]), and
//! the wallet is not asked. An exchange that does not answer then (the app
//! started offline, or in a minute whose requests are spent) is asked again
//! until it does ([`Access::Unanswered`]). Only that question is asked
//! again, and nothing trades before it is answered. Another account in the wallet, or none, locks
//! every venue and has each let go of what it held in memory: nothing
//! allowed by one account ever trades for another. [`Trading::disable`]
//! forgets it for good.
//!
//! An account is followed live with [`Trading::follow`]: while the hold is
//! kept, what the watches here read of it is brought as it changes by the
//! venue's stream, and what happens to it is said as it happens.
//!
//! Adding an exchange: its integration (`src/data/<exchange>.rs`)
//! implements [`TradingVenue`] from its wire shapes, as it implements
//! [`AccountSource`](super::portfolio::AccountSource) to report accounts,
//! and [`DataServices`](super::DataServices) lists it among trading's
//! venues. No widget changes: the venue shows up in their Exchange select.
//! Hyperliquid's ([`super::hyperliquid`]) is the first and Lighter's
//! ([`super::lighter`]) the second. [`paper`] (tests only) is another
//! that is no exchange, with only what a venue must have: the widgets that trade are run over it too, so that nothing above
//! a venue comes to count on what one exchange's integration does.

mod model;
#[cfg(test)]
pub(crate) mod paper;
mod venue;

use std::{cell::RefCell, rc::Rc, time::Duration};

use nsh_core::prelude::*;

pub use model::{
    Access, AccountEvent, CancelRequest, Exits, Instrument, Instruments, MARKET_SLIPPAGE,
    OpenOrder, OpenOrders, OrderKind, OrderRequest, Placed, Side, Surplus, TimeInForce,
};
pub(in crate::data) use venue::Pressed;
pub use venue::{Doing, DoingEach, Following, Hears, Holds, TradingVenue};

use super::{
    Wallet,
    net::{ApiError, ErrorKind, QuerySpec, TaskHandle, Watch},
    portfolio::{Account, Leverage, MarginAccount, Unavailable},
};

/// How long after an exchange did not say whether trading is still enabled
/// it is asked again, and twice as long each time up to the longest.
const ASK_AGAIN: Duration = Duration::from_secs(1);
const ASK_AGAIN_MAX: Duration = Duration::from_secs(30);

/// The app's trading venues, and where the connected account stands with
/// each. Cloning is cheap and shares them.
#[derive(Clone)]
pub struct Trading(Rc<Inner>);

struct Inner {
    wallet: Wallet,
    /// In the order widgets offer them.
    desks: Vec<Desk>,
}

/// One venue, as the connected account stands with it.
struct Desk {
    venue: Rc<dyn TradingVenue>,
    access: Signal<Access>,
    /// The enabling, while the wallet's user is asked, or the resuming,
    /// while the venue is.
    enabling: RefCell<Option<TaskHandle>>,
}

/// `error`, with a refusal of `venue`'s for asking too much of it said as
/// what it means for an act: polls go on by themselves later, and an act
/// does not.
fn told_why(venue: &str, mut error: ApiError) -> ApiError {
    if error.status == Some(429) {
        error.message = format!(
            "{venue} refused it: too much was asked of it from this connection in the last \
             minute. It will not be sent again by itself."
        );
    }
    error
}

/// `doing`, with why it failed as an act is told ([`told_why`]).
fn told<T: 'static>(venue: &'static str, doing: Doing<T>) -> Doing<T> {
    Box::pin(async move { doing.await.map_err(|error| told_why(venue, error)) })
}

/// Whether `error` says nothing of what was asked: there was no answer, or
/// the exchange had none to give just then (its request limit, a fault).
fn may_answer_later(error: &ApiError) -> bool {
    match error.kind {
        ErrorKind::Network | ErrorKind::Timeout => true,
        ErrorKind::Api => error
            .status
            .is_some_and(|status| status == 429 || status >= 500),
        ErrorKind::InvalidRequest | ErrorKind::InvalidResponse | ErrorKind::Internal => false,
    }
}

/// Waits before `venue`, which left a question without an answer (`error`),
/// is asked it again: for `wait`, or until it is heard from when it said
/// nothing at all meanwhile, having been heard from `seen` times before.
/// One that answers others and not this is only waited for, as is one that
/// refused.
async fn unanswered(venue: &Rc<dyn TradingVenue>, error: &ApiError, seen: u64, wait: Duration) {
    let hub = venue.queries();
    if error.status.is_some() || hub.answers() != seen {
        timer(wait).await;
        return;
    }
    // Not at each answer of one that comes and goes.
    let least = wait / 4;
    timer(least).await;
    tokio::select! {
        () = timer(wait - least) => {}
        () = hub.answered_since(seen) => {}
    }
}

/// An answer that is why nothing was sent.
fn refuse<T: 'static>(why: &'static str) -> Doing<T> {
    Box::pin(async move { Err(ApiError::invalid_request(why)) })
}

impl Trading {
    /// Trading on `venues` for `wallet`'s account, under the current owner
    /// (the shell). Nothing is asked of a venue until something watches it.
    pub(crate) fn new(
        wallet: Wallet,
        venues: impl IntoIterator<Item = Rc<dyn TradingVenue>>,
    ) -> Self {
        let desks = venues
            .into_iter()
            .map(|venue| Desk {
                venue,
                access: signal(Access::default()),
                enabling: RefCell::new(None),
            })
            .collect();
        let trading = Self(Rc::new(Inner { wallet, desks }));
        // Whose account it is: what one allowed is not another's.
        let owner = {
            let wallet = trading.0.wallet.clone();
            computed(move || wallet.account().map(|account| account.address))
        };
        let this = trading.clone();
        effect(move || {
            let owner = owner.get();
            untracked(|| {
                this.lock();
                if owner.is_some() {
                    this.resume();
                }
            });
        });
        trading
    }

    /// Every venue, in the order widgets offer them.
    pub fn venues(&self) -> impl Iterator<Item = &Rc<dyn TradingVenue>> {
        self.0.desks.iter().map(|desk| &desk.venue)
    }

    /// The venue whose id is `venue`.
    pub fn venue(&self, venue: &str) -> Option<&Rc<dyn TradingVenue>> {
        self.desk(venue).map(|desk| &desk.venue)
    }

    /// The connected wallet's account on `venue`, as the portfolio names
    /// one (tracked); `None` while no wallet is connected. Its address is
    /// the wallet's as the exchanges that settle on Ethereum write one
    /// (`0x` and forty hexadecimal digits, in lower case:
    /// [`evm_address`](super::portfolio::evm_address)), which is what tells
    /// a watched account to be the wallet's own.
    pub fn account(&self, venue: &str) -> Option<Account> {
        let connected = self.0.wallet.account()?;
        Some(Account {
            venue: venue.to_owned(),
            address: connected.address_text(),
        })
    }

    /// Where the connected account stands with `venue` (tracked); locked
    /// for a venue there is none of.
    pub fn access(&self, venue: &str) -> Access {
        self.desk(venue)
            .map_or_else(Access::default, |desk| desk.access.get())
    }

    /// Has the connected account allow trading on `venue`: its wallet asks
    /// its user, unless what an earlier run kept still holds. Does nothing
    /// while that is already being asked.
    pub fn enable(&self, venue: &str) {
        let Some(desk) = self.desk(venue) else {
            return;
        };
        if matches!(
            desk.access.get_untracked(),
            Access::Enabling | Access::Resuming
        ) {
            return;
        }
        let Some(signer) = self.0.wallet.signer() else {
            desk.access
                .set(Access::Failed("Connect a wallet first.".to_owned()));
            return;
        };
        desk.access.set(Access::Enabling);
        let (enabling, access) = (desk.venue.enable(signer), desk.access);
        let task = TaskHandle::spawn(async move {
            let made = match enabling.await {
                Ok(()) => Access::Ready,
                Err(error) => Access::Failed(error.message),
            };
            access.try_set(made);
        });
        *desk.enabling.borrow_mut() = Some(task);
    }

    /// Stops trading on `venue` for the connected account: what allowed
    /// it is forgotten, here and on this device. While the account is
    /// still being asked to allow it, only the asking stops: what an
    /// earlier run kept is not what was being cancelled.
    pub fn disable(&self, venue: &str) {
        let Some(desk) = self.desk(venue) else {
            return;
        };
        let asking = desk.access.get_untracked() == Access::Enabling;
        desk.close();
        if !asking && let Some(account) = self.0.wallet.connected() {
            desk.venue.disable(&account.address_text());
        }
    }

    /// Follows `account` live on its venue while the hold is kept: `hears`
    /// is told what happens to it, and what the watches below read of it is
    /// brought up to date as it changes.
    pub fn follow(
        &self,
        account: &Account,
        hears: impl Fn(&AccountEvent) + 'static,
    ) -> Result<Following, Unavailable> {
        self.venue(&account.venue)
            .ok_or(Unavailable::UnknownVenue)?
            .follow(&account.address, Rc::new(hears))
            .ok_or(Unavailable::NotReported)
    }

    /// Watches what `venue` trades.
    pub fn watch_instruments(&self, venue: &str) -> Result<Watch<Instruments>, Unavailable> {
        self.watch(venue, |venue| venue.instruments_query())
    }

    /// Watches `account`'s open orders on its venue. Every watcher of one
    /// account shares one request.
    pub fn watch_open_orders(&self, account: &Account) -> Result<Watch<OpenOrders>, Unavailable> {
        self.watch(&account.venue, |venue| {
            venue.open_orders_query(&account.address)
        })
    }

    /// Watches what `account` has to trade with on its venue: its margin
    /// account, as often as trading needs it. Every watcher of one
    /// account shares one request, the portfolio's widgets too.
    pub fn watch_margin(&self, account: &Account) -> Result<Watch<MarginAccount>, Unavailable> {
        let venue = self
            .venue(&account.venue)
            .ok_or(Unavailable::UnknownVenue)?;
        let spec = venue
            .margin_query(&account.address)
            .ok_or(Unavailable::NotReported)?;
        Ok(venue.queries().watch(spec))
    }

    /// Watches how `account` is set to trade `instrument` on its venue: its
    /// leverage and its margin mode there (`None`: the venue has none for
    /// that instrument).
    pub fn watch_leverage(
        &self,
        account: &Account,
        instrument: &str,
    ) -> Result<Watch<Option<Leverage>>, Unavailable> {
        let venue = self
            .venue(&account.venue)
            .ok_or(Unavailable::UnknownVenue)?;
        let spec = venue
            .leverage_query(&account.address, instrument)
            .ok_or(Unavailable::NotReported)?;
        Ok(venue.queries().watch(spec))
    }

    /// Watches what the cross margin of `account` can lose before its
    /// positions are liquidated ([`TradingVenue::surplus_query`]).
    pub fn watch_surplus(&self, account: &Account) -> Result<Watch<Surplus>, Unavailable> {
        let venue = self
            .venue(&account.venue)
            .ok_or(Unavailable::UnknownVenue)?;
        let spec = venue
            .surplus_query(&account.address)
            .ok_or(Unavailable::NotReported)?;
        Ok(venue.queries().watch(spec))
    }

    /// The price nearest `price` that a limit order for `instrument` may
    /// have on `venue`.
    pub fn nearest_price(&self, venue: &str, instrument: &Instrument, price: f64) -> Option<f64> {
        self.venue(venue)?.nearest_price(instrument, price)
    }

    /// Places `order` on `venue` for the connected account.
    pub fn place(&self, venue: &str, order: OrderRequest) -> Doing<Placed> {
        match self.acting(venue) {
            Ok((venue, address)) => told(venue.name(), venue.place(&address, order)),
            Err(why) => refuse(why),
        }
    }

    /// Cancels an open order of the connected account on `venue`.
    pub fn cancel(&self, venue: &str, cancel: CancelRequest) -> Doing<()> {
        match self.acting(venue) {
            Ok((venue, address)) => told(venue.name(), venue.cancel(&address, cancel)),
            Err(why) => refuse(why),
        }
    }

    /// Cancels `cancels`, open orders of `account`: at once where its venue
    /// can, one after another otherwise. What became of each, in their
    /// order; fewer than were asked when `account` stopped being the
    /// connected wallet's on the way, which is looked at before each
    /// request: nothing was sent of the rest.
    pub async fn cancel_several(
        &self,
        account: &Account,
        cancels: Vec<CancelRequest>,
    ) -> Vec<Result<(), ApiError>> {
        let holds: Holds = {
            let (this, account) = (self.clone(), account.clone());
            Rc::new(move || untracked(|| this.account(&account.venue)).as_ref() == Some(&account))
        };
        let at_once = self.venue(&account.venue).and_then(|venue| {
            let cancelling = venue.cancel_several(&account.address, &cancels, holds.clone())?;
            Some((venue.name(), cancelling))
        });
        if let Some((venue, cancelling)) = at_once {
            let came = cancelling.await.into_iter();
            return came
                .map(|one| one.map_err(|error| told_why(venue, error)))
                .collect();
        }
        let mut came = Vec::with_capacity(cancels.len());
        for cancel in cancels {
            if !holds() {
                break;
            }
            came.push(self.cancel(&account.venue, cancel).await);
        }
        came
    }

    /// Sets how the connected account trades `instrument` on `venue`: its
    /// leverage and its margin mode.
    pub fn set_leverage(&self, venue: &str, instrument: &str, leverage: Leverage) -> Doing<()> {
        match self.acting(venue) {
            Ok((venue, address)) => told(
                venue.name(),
                venue.set_leverage(&address, instrument, leverage),
            ),
            Err(why) => refuse(why),
        }
    }

    /// Places `exits` for the whole of the position the connected account
    /// holds in `instrument` on `venue`.
    pub fn protect(&self, venue: &str, instrument: &str, exits: Exits) -> Doing<()> {
        match self.acting(venue) {
            Ok((venue, address)) => told(venue.name(), venue.protect(&address, instrument, exits)),
            Err(why) => refuse(why),
        }
    }

    /// Drops everything in flight and held (the app is going away). What
    /// the venues keep for the next run stays.
    pub(crate) fn shutdown(&self) {
        for desk in &self.0.desks {
            desk.enabling.take();
            desk.venue.release();
        }
    }

    fn desk(&self, venue: &str) -> Option<&Desk> {
        self.0.desks.iter().find(|desk| desk.venue.venue() == venue)
    }

    /// Every venue locked again, each letting go of what it held.
    fn lock(&self) {
        for desk in &self.0.desks {
            desk.close();
        }
    }

    /// Has each venue that kept something for the connected account take
    /// it up again, which asks the venue and no wallet: again and again
    /// while the venue cannot say. Enabling it meanwhile, or another
    /// account in the wallet, ends that.
    fn resume(&self) {
        let Some(account) = self.0.wallet.connected() else {
            return;
        };
        let address = account.address_text();
        for desk in &self.0.desks {
            if !desk.venue.kept(&address) {
                continue;
            }
            desk.access.set(Access::Resuming);
            let (venue, access) = (desk.venue.clone(), desk.access);
            let address = address.clone();
            let task = TaskHandle::spawn(async move {
                let mut again = ASK_AGAIN;
                loop {
                    let seen = venue.queries().answers();
                    let stands = match venue.resume(&address).await {
                        Ok(true) => Access::Ready,
                        // It no longer holds there: enabled again, or not.
                        Ok(false) => Access::Locked,
                        Err(error) if may_answer_later(&error) => {
                            access.try_set(Access::Unanswered(error.message.clone()));
                            unanswered(&venue, &error, seen, again).await;
                            again = (again * 2).min(ASK_AGAIN_MAX);
                            continue;
                        }
                        Err(error) => Access::Failed(format!(
                            "Could not ask {} whether trading is still enabled: {}",
                            venue.name(),
                            error.message
                        )),
                    };
                    access.try_set(stands);
                    return;
                }
            });
            *desk.enabling.borrow_mut() = Some(task);
        }
    }

    /// `venue` and the address of the account that acts on it; why there
    /// is none otherwise.
    fn acting(&self, venue: &str) -> Result<(&Rc<dyn TradingVenue>, String), &'static str> {
        let venue = self
            .venue(venue)
            .ok_or("This exchange is not available for trading in this version of Lattice.")?;
        let account = self
            .0
            .wallet
            .connected()
            .ok_or("Connect a wallet to trade.")?;
        Ok((venue, account.address_text()))
    }

    /// Watches the request `spec` makes of `venue`, in that venue's hub.
    fn watch<T: 'static>(
        &self,
        venue: &str,
        spec: impl FnOnce(&dyn TradingVenue) -> QuerySpec<T>,
    ) -> Result<Watch<T>, Unavailable> {
        let venue = self.venue(venue).ok_or(Unavailable::UnknownVenue)?;
        Ok(venue.queries().watch(spec(venue.as_ref())))
    }
}

impl Desk {
    /// Locked, with nothing held in memory and nothing being asked.
    fn close(&self) {
        self.enabling.take();
        self.venue.release();
        self.access.try_set(Access::Locked);
    }
}
