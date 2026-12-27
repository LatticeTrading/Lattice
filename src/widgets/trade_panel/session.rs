//! The Trade Panel's session ([`TradeSession`]): whose account it trades
//! for and where that account stands, what it reads of the exchange, the
//! order being written ([`Ticket`]) and what the last one came to
//! (the widget's data, described in the parent module).
//!
//! While it has an account to trade for it follows that account live
//! ([`Trading::follow`]): the open orders and the figures it watches are
//! then brought up to date as the market changes them, and each fill is
//! said under the ticket as it happens ([`fill_line`]).
//!
//! What the order is written for is followed too: where the position it opens
//! would be liquidated ([`liquidation_of`]), by the exchange's own tiers and
//! the account's margin.
//!
//! Besides the order: how the account is set to trade the market (its
//! leverage and margin mode, watched and set: [`TradeSession::set_leverage`]),
//! and, when it holds a position in it, that position with the exits typed
//! for it ([`TradeSession::protect`]).
//!
//! What is sent is made here from what was typed ([`request_of`]) and said
//! in the words every trading widget says an order in ([`order_line`],
//! [`placed_line`]: [`orders`](crate::widgets::common::orders)), so the
//! view only lays it out and both are tested without one.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use nsh_core::{prelude::*, time::unix_ms};

use super::settings::TradePanelSettings;
use crate::{
    data::{
        Prices, SessionScope, Trading, Wallet,
        margin::{Opening, Tiers, Unliquidated},
        net::{QueryState, TaskHandle, TaskSet, Watch},
        portfolio::{
            Account, Direction, Leverage, MarginAccount, MarginMode, Position, Unavailable,
        },
        prices::PriceKind,
        trading::{
            Access, AccountEvent, CancelRequest, Exits, Following, Instrument, Instruments,
            OpenOrder, OpenOrders, OrderKind, OrderRequest, Side, Surplus as Reported, TimeInForce,
        },
    },
    exchanges, format,
    widgets::common::{
        access::Voice,
        accounts::{Reports, Standing, follow_all},
        orders::fill_line,
        request,
    },
};
// What an order is typed and said in, and how far a market order may trade,
// are every trading widget's: named here for the view and the tests.
pub(super) use crate::{
    data::trading::MARKET_SLIPPAGE as SLIPPAGE,
    widgets::common::{
        access::Said,
        orders::{order_line, placed_line, typed},
    },
};

/// What the ticket holds as it is typed: plain values, read from its
/// signals ([`Ticket::draft`]).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Draft {
    pub side: Side,
    /// Whether it trades at the market's price; else at [`Self::price`].
    pub market: bool,
    pub time_in_force: TimeInForce,
    pub price: String,
    pub size: String,
    pub reduce_only: bool,
    /// The exits placed with it, as typed; nothing typed is none.
    pub take_profit: String,
    pub stop_loss: String,
}

/// The exits typed as `take_profit` and `stop_loss`: nothing typed is
/// none, and anything else is a price above zero or said not to be.
pub(super) fn exits_of(take_profit: &str, stop_loss: &str) -> Result<Exits, &'static str> {
    let price = |text: &str, missing: &'static str| {
        if text.trim().is_empty() {
            return Ok(None);
        }
        let price = typed(text).filter(|price| *price > 0.0);
        price.map(Some).ok_or(missing)
    };
    Ok(Exits {
        take_profit: price(
            take_profit,
            "Enter a take profit price above zero, or leave it empty.",
        )?,
        stop_loss: price(
            stop_loss,
            "Enter a stop loss price above zero, or leave it empty.",
        )?,
    })
}

/// The order `draft` is for `instrument`, or what is missing of it. `mid`
/// is the market's price now, where it is known: what a market order's
/// exits are measured from.
pub(super) fn request_of(
    draft: &Draft,
    instrument: &str,
    mid: Option<f64>,
) -> Result<OrderRequest, &'static str> {
    let above_zero = |text: &str| typed(text).filter(|number| *number > 0.0);
    let size = above_zero(&draft.size).ok_or("Enter a size above zero (1.5).")?;
    let (kind, from) = if draft.market {
        (OrderKind::Market { slippage: SLIPPAGE }, mid)
    } else {
        let price = above_zero(&draft.price).ok_or("Enter a price above zero (61000.5).")?;
        let kind = OrderKind::Limit {
            price,
            time_in_force: draft.time_in_force,
        };
        (kind, Some(price))
    };
    // An order that only reduces opens nothing to exit: what was typed for
    // one before it was switched to that is not sent with it.
    let exits = if draft.reduce_only {
        Exits::default()
    } else {
        exits_of(&draft.take_profit, &draft.stop_loss)?
    };
    // One on the wrong side of the order's price would trigger at once.
    if let Some(from) = from
        && let Some(why) = exits.misplaced(draft.side == Side::Buy, from)
    {
        return Err(why);
    }
    Ok(OrderRequest {
        instrument: instrument.to_owned(),
        side: draft.side,
        size,
        kind,
        reduce_only: draft.reduce_only,
        exits,
    })
}

/// What was typed as a leverage, with the margin `mode` picked: a whole
/// number of times (`20`, `20x`), or said not to be.
pub(super) fn leverage_of(text: &str, mode: MarginMode) -> Result<Leverage, &'static str> {
    let times = text.trim().trim_end_matches(['x', 'X']);
    typed(times)
        .filter(|times| *times >= 1.0 && times.fract() == 0.0)
        .map(|value| Leverage { value, mode })
        .ok_or("Enter leverage as a whole number (20).")
}

/// What the account's cross margin can lose, as far as it is known.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Surplus {
    Known(f64),
    /// Why it is not.
    Unknown(String),
}

/// What the ticket's order would open a position with, besides what is
/// typed.
pub(super) struct Backing<'a> {
    /// The market's price now.
    pub mid: Option<f64>,
    /// How the account is set to trade the market, or why that is not known;
    /// `None` until it is said, and on an exchange without such a setting.
    pub leverage: Option<Result<Leverage, String>>,
    pub tiers: Option<&'a Tiers>,
    /// Whether the account holds a position in the market; why that is not
    /// known, when it is not.
    pub held: Result<bool, String>,
    pub surplus: Surplus,
}

/// Why nothing is said of a market whose tiers did not read.
pub(super) const NO_TIERS: &str =
    "Not available for this contract: its leverage tiers could not be read.";
/// Why nothing is said while what is known of the account may be old.
pub(super) const LOADING: &str = "Loading the account";
/// How much later than it is due a figure of the account may be, for the time
/// its request takes, and still count as the account's.
const LATE: Duration = Duration::from_secs(3);
/// How often the exchanges are asked again for the leverage.
const LEVERAGE_EVERY: Duration = Duration::from_secs(60);
/// How long after a leverage was set another may still be the answer to a
/// request sent before.
const SETTLES: Duration = Duration::from_secs(2);
/// The least time between two askings for a leverage that is out of date.
const LEVERAGE_AGAIN: Duration = Duration::from_secs(2);
/// How much money coming or going makes the account another one, in US dollars:
/// less is what funding and rounding move.
const MOVED: f64 = 1.0;

/// What of an account changes by what is done, not by the market: what it
/// holds, and its money without what its positions have made.
#[derive(Clone, Debug, PartialEq)]
struct Makeup {
    account: Account,
    held: Vec<(String, Direction, f64, Option<f64>)>,
    money: Option<f64>,
}

impl Makeup {
    fn of(account: &Account, margin: &MarginAccount) -> Self {
        let held = margin.positions.iter().map(|position| {
            (
                position.instrument.clone(),
                position.direction,
                position.size,
                position.entry_price,
            )
        });
        Self {
            account: account.clone(),
            held: held.collect(),
            money: margin
                .equity
                .zip(margin.unrealized_pnl)
                .map(|(equity, made)| equity - made),
        }
    }

    /// Whether something was done to the account since it was `before`.
    fn changed_since(&self, before: &Self) -> bool {
        let moved = match (self.money, before.money) {
            (Some(now), Some(then)) => (now - then).abs() >= MOVED,
            (now, then) => now.is_some() != then.is_some(),
        };
        moved || self.account != before.account || self.held != before.held
    }
}

/// What `state` says the account can lose, at `now`: only a figure asked for
/// after `changed`, when something last happened to the account, and no older
/// than its interval. (All in Unix milliseconds.)
pub(super) fn surplus_of(state: &QueryState<Reported>, changed: f64, now: f64) -> Surplus {
    let unknown = |why: &str| Surplus::Unknown(why.to_owned());
    match (&state.error, state.data.as_deref()) {
        (Some(error), _) => unknown(&format!("Could not read the account: {}", error.message)),
        (None, None) => unknown(LOADING),
        (None, Some(said)) if outdated(said, changed, now) => unknown(LOADING),
        (None, Some(said)) => said.left.map_or_else(
            || unknown("Not known for how this account is margined."),
            Surplus::Known,
        ),
    }
}

/// Whether `said` is of before `changed`, or older than it is let be at `now`.
fn outdated(said: &Reported, changed: f64, now: f64) -> bool {
    said.asked_at_ms <= changed || now - said.asked_at_ms > ms(said.every + LATE)
}

fn ms(time: Duration) -> f64 {
    time.as_secs_f64() * 1_000.0
}

/// How `state` says the account trades the market, at `now`: not while the
/// latest request failed or is overdue, nor what may be from before `set`, a
/// setting made here and when. `None` until it is said, and for a market with
/// no setting.
pub(super) fn leverage_now(
    state: &QueryState<Option<Leverage>>,
    set: Option<(Leverage, f64)>,
    now: f64,
) -> Option<Result<Leverage, String>> {
    if let Some(error) = &state.error {
        return Some(Err(format!(
            "Could not read the leverage: {}",
            error.message
        )));
    }
    let said = state.data.as_deref().copied()??;
    let at = state.updated_at_ms.unwrap_or(0.0);
    let old = now - at > ms(LEVERAGE_EVERY + LATE);
    let before = set.is_some_and(|(wanted, set_at)| said != wanted && at <= set_at + ms(SETTLES));
    Some(if old || before {
        Err(LOADING.to_owned())
    } else {
        Ok(said)
    })
}

/// Whether a report asked for at `asked`, or, where that is not said, one
/// that came at `arrived`, tells what an order that traded at `traded` did.
pub(super) fn tells(asked: Option<f64>, arrived: Option<f64>, traded: f64) -> bool {
    asked.or(arrived).unwrap_or(0.0) >= traded
}

/// Has `ask` ask again while `outdated` says that what is known is, at once
/// and then with `pace` between two askings at least.
pub(super) fn ask_while(
    outdated: Memo<bool>,
    pace: impl Fn() -> Duration + 'static,
    ask: impl Fn() + 'static,
) {
    let (ask, pace) = (Rc::new(ask), Rc::new(pace));
    let asked: Rc<Cell<f64>> = Rc::default();
    let asking: RefCell<Option<TaskHandle>> = RefCell::new(None);
    effect(move || {
        let task = outdated.get().then(|| {
            let (ask, asked, pace) = (ask.clone(), asked.clone(), pace.clone());
            TaskHandle::spawn(async move {
                loop {
                    let since = (unix_ms() - asked.get()).max(0.0);
                    let since = Duration::from_secs_f64(since / 1_000.0);
                    timer(pace().saturating_sub(since)).await;
                    asked.set(unix_ms());
                    ask();
                }
            })
        });
        *asking.borrow_mut() = task;
    });
}

/// The price at which the position `draft`'s order opens would be
/// liquidated, or why there is none to say. `None` while there is no such
/// order yet (no size or price typed, no leverage known), and for one that
/// only reduces.
///
/// It is that of the whole order filled: at the market's price when that is
/// better than a limit's, since it then trades at once.
pub(super) fn liquidation_of(draft: &Draft, backing: Backing) -> Option<Result<f64, String>> {
    let above_zero = |text: &str| typed(text).filter(|number| *number > 0.0);
    if draft.reduce_only {
        return None;
    }
    let size = above_zero(&draft.size)?;
    let limit = match draft.market {
        true => None,
        false => Some(above_zero(&draft.price)?),
    };
    let leverage = backing.leverage?;
    let price = || {
        let tiers = backing.tiers.ok_or_else(|| NO_TIERS.to_owned())?;
        let leverage = leverage?;
        if backing.held? {
            return Err("Its order would change the position you hold here.".to_owned());
        }
        let mid = backing
            .mid
            .ok_or_else(|| "Waiting for the market's price".to_owned())?;
        let (direction, entry) = match draft.side {
            Side::Buy => (Direction::Long, limit.map_or(mid, |limit| limit.min(mid))),
            Side::Sell => (Direction::Short, limit.map_or(mid, |limit| limit.max(mid))),
        };
        let opening = Opening {
            direction,
            entry,
            size,
            leverage: leverage.value,
        };
        match (leverage.mode, backing.surplus) {
            (MarginMode::Isolated, _) => tiers.isolated(opening),
            (MarginMode::Cross, Surplus::Known(surplus)) => tiers.cross(opening, surplus),
            (MarginMode::Cross, Surplus::Unknown(why)) => return Err(why),
        }
        .map_err(Unliquidated::sentence)
    };
    Some(price())
}

/// `20x Isolated`: a leverage setting.
pub(super) fn leverage_text(leverage: Leverage) -> String {
    format!(
        "{}x {}",
        format::quantity(leverage.value),
        leverage.mode.label()
    )
}

/// The position `margin` holds in `instrument`, if it holds one.
pub(super) fn position_in(margin: &MarginAccount, instrument: &str) -> Option<Position> {
    let held = |position: &&Position| position.instrument == instrument;
    margin.positions.iter().find(held).cloned()
}

/// `Take profit at 65000 and stop loss at 58000 placed for the BTC
/// position.`: what placing `exits` for a position came to.
pub(super) fn protected_line(instrument: &str, exits: Exits) -> String {
    let named = [
        exits
            .take_profit
            .map(|price| format!("take profit at {price}")),
        exits.stop_loss.map(|price| format!("stop loss at {price}")),
    ];
    let named: Vec<String> = named.into_iter().flatten().collect();
    let mut line = named.join(" and ");
    if let Some(first) = line.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    format!("{line} placed for the {instrument} position.")
}

/// The price an open order is known by: the one it waits for when it
/// waits for one (what it may trade at past it is only a bound), else its
/// own.
pub(super) fn order_price(order: &OpenOrder) -> Option<f64> {
    order.trigger_price.or(order.price)
}

/// `4.5 BTC`: how much of what an open order is for; `BTC position` for
/// the exit of a whole position, which has no size of its own.
pub(super) fn order_amount(order: &OpenOrder) -> String {
    if order.whole_position {
        return format!("{} position", order.instrument);
    }
    let size = order.size.map_or("?".to_owned(), format::quantity);
    format!("{size} {}", order.instrument)
}

/// `Sell 4.5 BTC at 29792.0`: an open order, as its line's label and what
/// is said of cancelling it name it.
pub(super) fn open_order_line(order: &OpenOrder) -> String {
    format!(
        "{} {} at {}",
        order.side.label(),
        order_amount(order),
        order_price(order).map_or("?".to_owned(), format::price_text)
    )
}

/// Where the instrument the settings name stands on the exchange.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Listing {
    /// The exchange has not said what it trades yet.
    Unknown,
    Listed(Instrument),
    /// It trades nothing of this name.
    Missing,
    /// It no longer takes orders for it: its name, as the exchange
    /// writes it.
    Delisted(String),
}

impl Listing {
    pub(super) fn of(instruments: Option<&Instruments>, symbol: &str) -> Self {
        match instruments.map(|instruments| instruments.find(symbol)) {
            None => Self::Unknown,
            Some(None) => Self::Missing,
            Some(Some(instrument)) if instrument.tradable => Self::Listed(instrument.clone()),
            Some(Some(instrument)) => Self::Delisted(instrument.symbol.clone()),
        }
    }
}

/// The order being written. Kept in the session, so a tab switch or
/// another page leaves it as it was; a restart starts it over.
#[derive(Clone, Copy)]
pub(super) struct Ticket {
    pub side: Signal<Side>,
    pub market: Signal<bool>,
    pub time_in_force: Signal<TimeInForce>,
    pub price: Signal<String>,
    pub size: Signal<String>,
    pub reduce_only: Signal<bool>,
    pub take_profit: Signal<String>,
    pub stop_loss: Signal<String>,
}

impl Ticket {
    fn new() -> Self {
        Self {
            side: signal(Side::Buy),
            market: signal(false),
            time_in_force: signal(TimeInForce::default()),
            price: signal(String::new()),
            size: signal(String::new()),
            reduce_only: signal(false),
            take_profit: signal(String::new()),
            stop_loss: signal(String::new()),
        }
    }

    /// What it holds now (tracked).
    pub(super) fn draft(&self) -> Draft {
        Draft {
            side: self.side.get(),
            market: self.market.get(),
            time_in_force: self.time_in_force.get(),
            price: self.price.get(),
            size: self.size.get(),
            reduce_only: self.reduce_only.get(),
            take_profit: self.take_profit.get(),
            stop_loss: self.stop_loss.get(),
        }
    }
}

/// The watch `watch` makes of the exchange `venue` names, followed as it
/// changes (none while it names none): the value it last gave. Made under
/// the session (`scope`), so it is watched for as long as the widget is
/// in the workspace.
fn follow_venue<T: PartialEq + 'static>(
    scope: SessionScope,
    venue: Memo<Option<String>>,
    watch: impl Fn(&str) -> Result<Watch<T>, Unavailable> + 'static,
) -> Memo<Option<Rc<T>>> {
    let current = signal(None);
    let held: Rc<RefCell<Option<Watch<T>>>> = Rc::default();
    effect(move || {
        let venue = venue.get();
        untracked(|| {
            // Under the session, not this run of the effect, which the
            // watch's state must outlive.
            let made = venue.and_then(|venue| scope.run(|| watch(&venue)).ok());
            current.set(made.as_ref().map(Watch::state));
            // The new watch is held before the old one goes.
            *held.borrow_mut() = made;
        });
    });
    computed(move || {
        current
            .get()
            .and_then(|state| state.with(|state| state.data.clone()))
    })
}

/// A Trade Panel's session state.
pub(crate) struct TradeSession {
    pub(super) trading: Trading,
    /// The wallet whose account is traded for, which the panel connects
    /// while there is none.
    pub(super) wallet: Wallet,
    /// The exchange traded on: the settings', else the first there is.
    pub(super) venue: Memo<String>,
    /// What that exchange is called: its own name for itself, else the one
    /// Lattice knows its id by (a save from a build that traded on more).
    pub(super) venue_name: Memo<String>,
    /// What is traded there, as the settings name it.
    pub(super) symbol: Memo<String>,
    /// The account orders are placed for: the connected wallet's, once it
    /// has enabled trading on the exchange. None until then, and nothing
    /// is asked of the exchange for it.
    pub(super) trader: Memo<Option<Account>>,
    /// Its perpetuals account: what it has to trade with.
    pub(super) margin: Reports<MarginAccount>,
    /// Its open orders.
    pub(super) orders: Reports<OpenOrders>,
    /// Where the instrument stands on the exchange.
    pub(super) listing: Memo<Listing>,
    /// The instrument's price now (the middle of its best bid and offer),
    /// followed live while the widget shows; none where nothing prices
    /// the exchange.
    pub(super) mid: Signal<Option<f64>>,
    pub(super) ticket: Ticket,
    /// The order the user was asked about again, until it is sent or the
    /// ticket changes.
    pub(super) armed: Signal<Option<OrderRequest>>,
    /// Whether an order is on its way.
    pub(super) sending: Signal<bool>,
    /// The open orders being cancelled, by id.
    pub(super) cancelling: Signal<Vec<String>>,
    pub(super) said: Signal<Option<Said>>,
    /// How the account is set to trade the instrument now: its leverage
    /// and margin mode there. None until the exchange has said.
    pub(super) leverage: Memo<Option<Leverage>>,
    /// Whether there is such a setting to show and to set: the exchange
    /// has one, for a market it lists. Without, there is no row for it.
    pub(super) leverage_offered: Signal<bool>,
    /// The setting as it is being changed: the leverage as typed and the
    /// mode picked, which start over from the setting whenever it changes.
    pub(super) leverage_draft: Signal<String>,
    pub(super) mode_draft: Signal<MarginMode>,
    /// Whether a new setting is on its way.
    pub(super) setting: Signal<bool>,
    /// The setting last made here for the instrument, and when, in Unix
    /// milliseconds.
    leverage_set: Signal<Option<(Leverage, f64)>>,
    /// When something last happened to the account, in Unix milliseconds.
    changed: Signal<f64>,
    /// When an order of its own last traded, or was last taken from here.
    traded_at: Signal<f64>,
    /// The position the account holds in the instrument, if it holds one.
    pub(super) position: Memo<Option<Position>>,
    /// Where the position the ticket's order opens would be liquidated, or
    /// why that cannot be said ([`liquidation_of`]).
    pub(super) liquidation: Memo<Option<Result<f64, String>>>,
    /// The exits being typed for that position.
    pub(super) protect_take: Signal<String>,
    pub(super) protect_stop: Signal<String>,
    /// Whether exits for it are on their way.
    pub(super) protecting: Signal<bool>,
    /// What waits for the exchange's answers. Dropped with the session:
    /// what was sent stays sent.
    tasks: TaskSet,
}

impl TradeSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        trading: Trading,
        prices: Prices,
        wallet: Wallet,
        settings: Signal<TradePanelSettings>,
    ) -> Self {
        let first = trading
            .venues()
            .next()
            .map_or("", |venue| venue.venue())
            .to_owned();
        let venue = computed(move || {
            settings.with(|settings| {
                settings
                    .venue()
                    .map_or_else(|| first.clone(), str::to_owned)
            })
        });
        let venue_name = {
            let trading = trading.clone();
            computed(move || {
                let id = venue.get();
                let named = trading.venue(&id).map(|venue| venue.name());
                named.map_or_else(|| exchanges::display_name(&id).to_owned(), str::to_owned)
            })
        };
        let symbol = computed(move || settings.with(|settings| settings.instrument().to_owned()));
        let trader = {
            let trading = trading.clone();
            computed(move || {
                let venue = venue.get();
                (trading.access(&venue) == Access::Ready)
                    .then(|| trading.account(&venue))
                    .flatten()
            })
        };
        // The exchange, while there is an account to trade for on it.
        let traded = computed(move || trader.with(Option::is_some).then(|| venue.get()));

        // The account's reports, watched while it trades.
        let accounts = computed(move || trader.get().into_iter().collect::<Vec<_>>());
        let margin = {
            let trading = trading.clone();
            follow_all(scope, accounts, move |account| {
                trading.watch_margin(account)
            })
        };
        let orders = {
            let trading = trading.clone();
            follow_all(scope, accounts, move |account| {
                trading.watch_open_orders(account)
            })
        };

        let instruments = {
            let trading = trading.clone();
            follow_venue(scope, traded, move |venue| trading.watch_instruments(venue))
        };
        let listing = computed(move || {
            instruments.with(|instruments| Listing::of(instruments.as_deref(), &symbol.get()))
        });

        // The market's price is followed live, where something prices the
        // exchange: only while the widget is open and has an account to
        // trade a listed market for. The window out of sight, it goes on:
        // back in sight, the ticket is worth what it says.
        let priced = computed(move || {
            let venue = traded.get()?;
            match listing.get() {
                Listing::Listed(instrument) => Some((venue, instrument.symbol)),
                _ => None,
            }
        });
        let mid = signal(None);
        scope.while_open(move || {
            let prices = prices.clone();
            effect(move || {
                // Owned by this run: let go with another exchange or market,
                // no account, or the widget not open.
                mid.set(None);
                let Some((venue, symbol)) = priced.get() else {
                    return;
                };
                let hears = move |price: Option<f64>| {
                    // The session may be gone by the time it is told.
                    mid.try_set(price);
                };
                let feed = untracked(|| prices.follow(&venue, &symbol, PriceKind::Live, hears));
                cleanup(move || drop(feed));
            });
        });

        let ticket = Ticket::new();
        let armed = signal(None);
        // An order asked about again is the order as it stood: any change
        // of the ticket, the instrument or the exchange lets it go.
        effect(move || {
            let _ = (ticket.draft(), symbol.get(), venue.get());
            untracked(|| armed.set(None));
        });
        let said = signal(None);
        // What was said of one account's order is not said of another's.
        effect(move || {
            let _ = trader.get();
            untracked(|| said.set(None));
        });

        // When something last happened to the account, in Unix milliseconds,
        // and when an order of its own last traded: what was known of it before
        // prices no order any more, nor what was before the panel followed it.
        let (changed, traded_at) = (signal(unix_ms()), signal(0.0_f64));
        {
            let last: RefCell<Option<Makeup>> = RefCell::new(None);
            effect(move || {
                let arrived = margin.arrived().and_then(|all| all.into_iter().next());
                let Some((account, report)) = arrived else {
                    return;
                };
                let made = Makeup::of(&account, &report);
                let before = last.borrow_mut().replace(made.clone());
                if before.is_some_and(|before| made.changed_since(&before)) {
                    changed.set(unix_ms());
                }
            });
        }

        // The account is followed live for as long as it trades here: what
        // the watches above read arrives as it changes, and a fill is said
        // as it happens. Held by the session, so a hidden widget's orders
        // are current the moment it shows.
        let following: Rc<RefCell<Option<Following>>> = Rc::default();
        {
            let trading = trading.clone();
            effect(move || {
                let trader = trader.get();
                untracked(|| {
                    let hears = move |event: &AccountEvent| match event {
                        AccountEvent::Filled(fill) => {
                            let now = unix_ms();
                            // The session may be gone by the time it is told.
                            changed.try_set(now);
                            traded_at.try_set(now);
                            said.try_set(Some(Said {
                                text: fill_line(fill),
                                voice: Voice::Passed,
                            }));
                        }
                    };
                    // Under the session, so what it asks for is the
                    // widget's; the new hold is taken before the old goes.
                    let held = trader
                        .and_then(|account| scope.run(|| trading.follow(&account, hears)).ok());
                    *following.borrow_mut() = held;
                });
            });
        }

        // How the account is set to trade the instrument, watched for the
        // account and the instrument as the exchange names it.
        let set_for = computed(move || {
            let account = trader.get()?;
            match listing.get() {
                Listing::Listed(instrument) => Some((account, instrument.symbol)),
                _ => None,
            }
        });
        let leverage_offered = signal(false);
        let leverage_state = signal(None::<ReadSignal<QueryState<Option<Leverage>>>>);
        let leverage_watch: Rc<RefCell<Option<Watch<Option<Leverage>>>>> = Rc::default();
        let leverage_set = signal(None::<(Leverage, f64)>);
        let leverage = {
            let trading = trading.clone();
            let (current, held) = (leverage_state, leverage_watch.clone());
            effect(move || {
                let wanted = set_for.get();
                untracked(|| {
                    // Under the session, not this run of the effect.
                    let made = wanted.map(|(account, symbol)| {
                        scope.run(|| trading.watch_leverage(&account, &symbol))
                    });
                    // There is one to show and to set for a market the
                    // exchange lists, on an exchange that has such a
                    // setting.
                    let made = made.and_then(Result::ok);
                    leverage_offered.set(made.is_some());
                    // What was set was another market's.
                    leverage_set.set(None);
                    current.set(made.as_ref().map(Watch::state));
                    *held.borrow_mut() = made;
                });
            });
            computed(move || {
                let state = current.get()?;
                state.with(|state| state.data.as_deref().copied().flatten())
            })
        };
        // What is being typed starts over from the setting when it changes
        // (it was set, here or elsewhere, or it is another market's).
        let (leverage_draft, mode_draft) = (signal(String::new()), signal(MarginMode::Cross));
        effect(move || {
            let current = leverage.get();
            untracked(|| match current {
                Some(current) => {
                    leverage_draft.set(format::quantity(current.value));
                    mode_draft.set(current.mode);
                }
                None => leverage_draft.set(String::new()),
            });
        });

        let position = computed(move || {
            let Listing::Listed(instrument) = listing.get() else {
                return None;
            };
            let (_, account) = margin.arrived()?.into_iter().next()?;
            position_in(&account, &instrument.symbol)
        });
        let setting = signal(false);
        let liquidation = {
            // What the cross margin can lose is asked for only while an
            // order is written that it would back.
            let written = computed(move || {
                let opens = !ticket.reduce_only.get()
                    && ticket
                        .size
                        .with(|size| typed(size).is_some_and(|size| size > 0.0));
                trader.get().filter(|_| opens)
            });
            let backed = computed(move || {
                let mode = leverage.get().map(|leverage| leverage.mode);
                written.get().filter(|_| mode == Some(MarginMode::Cross))
            });
            let feed = signal(None::<ReadSignal<QueryState<Reported>>>);
            let held: Rc<RefCell<Option<Watch<Reported>>>> = Rc::default();
            {
                let (trading, held) = (trading.clone(), held.clone());
                effect(move || {
                    let backed = backed.get();
                    untracked(|| {
                        // Under the session, not this run of the effect.
                        let made = backed
                            .and_then(|account| scope.run(|| trading.watch_surplus(&account)).ok());
                        feed.set(made.as_ref().map(Watch::state));
                        *held.borrow_mut() = made;
                    });
                });
            }
            // What is known of the account ages with nothing said: looked at
            // again every second an order is written.
            let tick = signal(0_u64);
            {
                let ticking: RefCell<Option<TaskHandle>> = RefCell::new(None);
                effect(move || {
                    let ticks = written.with(Option::is_some).then(|| {
                        TaskHandle::spawn(async move {
                            loop {
                                timer(Duration::from_secs(1)).await;
                                let now = tick.try_get().unwrap_or_default();
                                tick.try_set(now.wrapping_add(1));
                            }
                        })
                    });
                    *ticking.borrow_mut() = ticks;
                });
            }
            let now = move || {
                tick.get();
                unix_ms()
            };
            let set = move || leverage_set.get();
            let current = move || {
                let state = leverage_state.get()?;
                state.with(|state| leverage_now(state, set(), now()))
            };
            // One that is out of date is asked for at once, and again until
            // it is not; one that fails is asked again as every request is.
            let old = computed(move || {
                feed.get().is_some_and(|state| {
                    state.with(|state| {
                        let said = state.data.as_deref().filter(|_| state.error.is_none());
                        said.is_some_and(|said| outdated(said, changed.get(), now()))
                    })
                })
            });
            let pace = move || {
                let said = request::data_of(feed.get_untracked());
                said.map_or(LEVERAGE_AGAIN, |said| said.again)
            };
            ask_while(old, pace, move || {
                if let Some(watch) = &*held.borrow() {
                    watch.refresh();
                }
            });
            let unset = computed(move || {
                written.with(Option::is_some) && current() == Some(Err(LOADING.to_owned()))
            });
            let watched = leverage_watch.clone();
            ask_while(
                unset,
                || LEVERAGE_AGAIN,
                move || {
                    if let Some(watch) = &*watched.borrow() {
                        watch.refresh();
                    }
                },
            );
            computed(move || {
                let Listing::Listed(instrument) = listing.get() else {
                    return None;
                };
                let account = trader.get()?;
                // A report from before an order of the account's traded does
                // not say what that opened.
                let arrived = margin.arrived().and_then(|all| all.into_iter().next());
                let asked = arrived.and_then(|(_, report)| report.asked_at_ms);
                let told = tells(asked, margin.updated_at_ms(&account), traded_at.get());
                let held = match margin.standing.get() {
                    Standing::Ready if !told => Err(LOADING.to_owned()),
                    Standing::Ready => Ok(position.with(Option::is_some)),
                    Standing::Failed(why) | Standing::Stale(why) => {
                        Err(format!("Could not read the account: {why}"))
                    }
                    _ => Err(LOADING.to_owned()),
                };
                let surplus = match feed.get() {
                    Some(state) => state.with(|state| surplus_of(state, changed.get(), now())),
                    None => Surplus::Unknown(
                        "The exchange does not say what backs a cross position.".to_owned(),
                    ),
                };
                let leverage = match current() {
                    // Another is on its way to the exchange.
                    Some(_) if setting.get() => Some(Err(LOADING.to_owned())),
                    current => current,
                };
                liquidation_of(
                    &ticket.draft(),
                    Backing {
                        mid: mid.get(),
                        leverage,
                        tiers: instrument.tiers.as_ref(),
                        held,
                        surplus,
                    },
                )
            })
        };
        let (protect_take, protect_stop) = (signal(String::new()), signal(String::new()));

        Self {
            trading,
            wallet,
            venue,
            venue_name,
            symbol,
            trader,
            margin,
            orders,
            listing,
            mid,
            ticket,
            armed,
            sending: signal(false),
            cancelling: signal(Vec::new()),
            said,
            leverage,
            leverage_offered,
            leverage_draft,
            mode_draft,
            setting,
            leverage_set,
            changed,
            traded_at,
            position,
            liquidation,
            protect_take,
            protect_stop,
            protecting: signal(false),
            tasks: TaskSet::default(),
        }
    }

    /// The account's perpetuals account, once it has arrived (tracked).
    pub(super) fn standing(&self) -> Option<Rc<MarginAccount>> {
        self.margin
            .arrived()
            .and_then(|arrived| arrived.into_iter().next())
            .map(|(_, margin)| margin)
    }

    /// The account's open orders, once they have arrived (tracked).
    pub(super) fn open_orders(&self) -> Option<Rc<OpenOrders>> {
        self.orders
            .arrived()
            .and_then(|arrived| arrived.into_iter().next())
            .map(|(_, orders)| orders)
    }

    /// Sends the ticket's order. With `confirm` the first press only arms
    /// it (its button then asks again) and the second sends it; what is
    /// missing of it is said instead.
    pub(super) fn submit(&self, confirm: bool) {
        if self.sending.get_untracked() {
            return;
        }
        let symbol = match self.listing.get_untracked() {
            Listing::Listed(instrument) => instrument.symbol,
            _ => self.symbol.get_untracked(),
        };
        let mid = self.mid.get_untracked();
        let order = match request_of(&untracked(|| self.ticket.draft()), &symbol, mid) {
            Ok(order) => order,
            Err(missing) => {
                self.said.set(Some(Said {
                    text: missing.to_owned(),
                    voice: Voice::Failed,
                }));
                return;
            }
        };
        if confirm && self.armed.get_untracked().as_ref() != Some(&order) {
            self.said.set(None);
            self.armed.set(Some(order));
            return;
        }
        self.armed.set(None);
        self.said.set(None);
        self.sending.set(true);
        let placing = self
            .trading
            .place(&self.venue.get_untracked(), order.clone());
        let (sending, said) = (self.sending, self.said);
        let (changed, traded_at) = (self.changed, self.traded_at);
        self.tasks.spawn(async move {
            let came = match placing.await {
                Ok(placed) => {
                    // It may have traded, though no fill was heard of yet.
                    let now = unix_ms();
                    changed.try_set(now);
                    traded_at.try_set(now);
                    Said {
                        text: placed_line(&order, &placed),
                        voice: Voice::Passed,
                    }
                }
                Err(error) => Said {
                    text: error.message,
                    voice: Voice::Failed,
                },
            };
            sending.try_set(false);
            said.try_set(Some(came));
        });
    }

    /// Writes the mid price into the ticket, as a price an order for the
    /// instrument may have (a mid is often between two ticks).
    pub(super) fn price_at_mid(&self) {
        let (Some(mid), Listing::Listed(instrument)) =
            (self.mid.get_untracked(), self.listing.get_untracked())
        else {
            return;
        };
        let venue = self.venue.get_untracked();
        if let Some(price) = self.trading.nearest_price(&venue, &instrument, mid) {
            self.ticket.price.set(format!("{price}"));
        }
    }

    /// Lets go of the order the user was asked about again.
    pub(super) fn disarm(&self) {
        self.armed.set(None);
    }

    /// Says `text` under the ticket as something that did not happen.
    fn refuse(&self, text: impl Into<String>) {
        self.said.set(Some(Said {
            text: text.into(),
            voice: Voice::Failed,
        }));
    }

    /// Whether what is typed for the leverage and picked for the margin
    /// mode is another setting than the account's (tracked): what there is
    /// to set. What is typed that is no leverage counts, so that setting it
    /// says why.
    pub(super) fn leverage_differs(&self) -> bool {
        let typed = leverage_of(&self.leverage_draft.get(), self.mode_draft.get());
        typed.ok() != self.leverage.get()
    }

    /// Sets the account to trade the instrument at the leverage typed and
    /// the margin mode picked.
    pub(super) fn set_leverage(&self) {
        if self.setting.get_untracked() {
            return;
        }
        let Listing::Listed(instrument) = self.listing.get_untracked() else {
            return;
        };
        let typed = self.leverage_draft.get_untracked();
        let wanted = match leverage_of(&typed, self.mode_draft.get_untracked()) {
            Ok(wanted) => wanted,
            Err(missing) => return self.refuse(missing),
        };
        self.said.set(None);
        self.setting.set(true);
        let venue = self.venue.get_untracked();
        let setting_it = self
            .trading
            .set_leverage(&venue, &instrument.symbol, wanted);
        let (setting, said, set) = (self.setting, self.said, self.leverage_set);
        let symbol = self.symbol;
        let of = symbol.get_untracked();
        self.tasks.spawn(async move {
            let came = match setting_it.await {
                Ok(()) => {
                    // The panel may be on another market by now, or gone.
                    if symbol.try_get() == Some(of) {
                        set.try_set(Some((wanted, unix_ms())));
                    }
                    Said {
                        text: format!("{} set to {}.", instrument.symbol, leverage_text(wanted)),
                        voice: Voice::Passed,
                    }
                }
                Err(error) => Said {
                    text: error.message,
                    voice: Voice::Failed,
                },
            };
            setting.try_set(false);
            said.try_set(Some(came));
        });
    }

    /// Places the exits typed for the position held in the instrument.
    pub(super) fn protect(&self) {
        if self.protecting.get_untracked() {
            return;
        }
        let Some(position) = self.position.get_untracked() else {
            return;
        };
        let (take, stop) = (self.protect_take, self.protect_stop);
        let exits = match exits_of(&take.get_untracked(), &stop.get_untracked()) {
            Ok(exits) if exits.is_empty() => {
                return self.refuse("Enter a take profit or a stop loss.");
            }
            Ok(exits) => exits,
            Err(missing) => return self.refuse(missing),
        };
        // One on the wrong side of the mark would close it at once.
        let long = position.direction == Direction::Long;
        if let Some(mark) = position.mark_price
            && let Some(why) = exits.misplaced(long, mark)
        {
            return self.refuse(why);
        }
        self.said.set(None);
        self.protecting.set(true);
        let venue = self.venue.get_untracked();
        let protecting_it = self.trading.protect(&venue, &position.instrument, exits);
        let (protecting, said) = (self.protecting, self.said);
        self.tasks.spawn(async move {
            let came = match protecting_it.await {
                Ok(()) => {
                    // Placed: the fields are for the next ones.
                    take.try_set(String::new());
                    stop.try_set(String::new());
                    Said {
                        text: protected_line(&position.instrument, exits),
                        voice: Voice::Passed,
                    }
                }
                Err(error) => Said {
                    text: error.message,
                    voice: Voice::Failed,
                },
            };
            protecting.try_set(false);
            said.try_set(Some(came));
        });
    }

    /// Cancels the open order `order`.
    pub(super) fn cancel(&self, order: &OpenOrder) {
        if self
            .cancelling
            .with_untracked(|cancelling| cancelling.contains(&order.id))
        {
            return;
        }
        let id = order.id.clone();
        self.cancelling
            .update(|cancelling| cancelling.push(id.clone()));
        let cancel = CancelRequest {
            instrument: order.instrument.clone(),
            id: id.clone(),
        };
        let cancelling_it = self.trading.cancel(&self.venue.get_untracked(), cancel);
        let (cancelling, said, line) = (self.cancelling, self.said, open_order_line(order));
        self.tasks.spawn(async move {
            let came = match cancelling_it.await {
                Ok(()) => Said {
                    text: format!("Cancelled: {line}."),
                    voice: Voice::Passed,
                },
                Err(error) => Said {
                    text: format!("Not cancelled: {}", error.message),
                    voice: Voice::Failed,
                },
            };
            // The session may be gone by now.
            if let Some(mut waiting) = cancelling.try_get() {
                waiting.retain(|waiting| *waiting != id);
                cancelling.try_set(waiting);
            }
            said.try_set(Some(came));
        });
    }
}
