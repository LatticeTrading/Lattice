//! The Open Orders' session ([`OpenOrdersSession`]): the accounts whose
//! orders it lists (the wallet's own and those followed), each one's open
//! orders, the rows its view shows of them
//! together, and the cancelling of one or of all of them (the widget's
//! data, described in the parent module).
//!
//! What shows is made here, so the view only lays it out and it is tested
//! without one: an order as its row's cells read ([`rows_of`]), an order in
//! words ([`named`]), where an exchange stands ([`Stand`]), what is said of
//! the orders' reports ([`standing_line`]) and what cancelling every order
//! came to ([`cleared`]).

use std::rc::Rc;

use nsh_core::prelude::*;

use crate::{
    data::{
        Portfolio, SessionScope, Trading, Wallet,
        markets::Finder,
        net::TaskSet,
        portfolio::{Account, MarginAccount, MarketNames, Unavailable},
        trading::{Access, CancelRequest, Following, OpenOrder, OpenOrders, Side},
    },
    format,
    widgets::common::{
        Keyed, Shared,
        access::{Said, Voice},
        accounts::{
            AccountSettings, Mark, Reports, Standing, WalletNames, follow_all, said, shown,
        },
    },
};

use super::settings::OpenOrdersSettings;

/// One open order's row, as its cells show it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Row {
    /// What tells the row apart: the order's id, after its account when the
    /// rows are marked with whose they are. One that can only be read is
    /// another row than the same order once it can be cancelled.
    pub key: Rc<str>,
    /// Whose it is, where trading lists several exchanges or an account is
    /// followed.
    pub mark: Option<Rc<Mark>>,
    /// Whether it is the connected wallet's, and whose it is in words:
    /// [`OWN`], or what its wallet is called.
    pub own: bool,
    pub whose: String,
    /// Whether it can be cancelled here: trading lists it as the connected
    /// wallet's. Anything else is only read, and nothing here acts on it.
    pub cancels: bool,
    /// The account it is an order of, on the exchange it rests on.
    pub account: Account,
    /// The exchange's id of the order, which cancels it.
    pub id: String,
    /// The exchange's name for its market, which cancels it.
    pub instrument: String,
    /// What people call it, and what there is to say of it.
    pub market: String,
    pub note: Option<&'static str>,
    pub side: Side,
    /// What the exchange calls its kind, and that it only reduces.
    pub kind: String,
    /// The price it may trade at; a dash for one that has none.
    pub price: String,
    /// Whether it waits for a price before it trades: its own price is then
    /// only how far past that it may trade.
    pub waits: bool,
    /// What is left of it to fill; for the exit of a whole position what is
    /// held in it, `Position` while that is not known.
    pub size: String,
    /// The price it waits for; a dash for one that waits for none.
    pub trigger: String,
    /// The take profit and the stop loss placed with it
    /// (`65000.0 / 58000.0`), a dash for one it has none of.
    pub exits: String,
    /// The order in words (`Sell 4.5 BTC at 29792.0`): what its cancelling
    /// cell is labelled with, and what is said of cancelling it.
    pub line: String,
}

/// What [`Row::whose`] calls the connected wallet's own.
const OWN: &str = "Yours";

impl Row {
    fn of(order: &OpenOrder, part: &Part) -> Self {
        let key = Mark::key(part.mark.as_ref(), &order.id);
        let named_so = part.names.and_then(|names| names.0.get(&order.instrument));
        let market = named_so.unwrap_or(&order.instrument);
        Self {
            key: if part.cancels {
                key
            } else {
                format!("{key}\nread").into()
            },
            mark: part.mark.clone(),
            own: part.own,
            whose: if part.own {
                OWN.to_owned()
            } else {
                part.whose.clone()
            },
            cancels: part.cancels,
            account: part.account.clone(),
            id: order.id.clone(),
            instrument: order.instrument.clone(),
            market: market.clone(),
            note: None,
            side: order.side,
            kind: kind_of(order),
            price: shown(order.price, format::price_text),
            waits: order.trigger_price.is_some(),
            size: if order.whole_position {
                whole_size(order, &part.held)
                    .map_or_else(|| "Position".to_owned(), format::quantity)
            } else {
                shown(order.size, format::quantity)
            },
            trigger: shown(order.trigger_price, format::price_text),
            exits: format!(
                "{} / {}",
                shown(order.exits.take_profit, format::price_text),
                shown(order.exits.stop_loss, format::price_text)
            ),
            line: named(order, market),
        }
    }

    /// What cancels its order.
    fn request(&self) -> CancelRequest {
        CancelRequest {
            instrument: self.instrument.clone(),
            id: self.id.clone(),
        }
    }
}

/// How much is held in the position `order` is an exit of the whole of,
/// among the positions `held` says: the one of its instrument that it makes
/// smaller.
fn whole_size(order: &OpenOrder, held: &[Rc<MarginAccount>]) -> Option<f64> {
    let mut positions = held.iter().flat_map(|margin| &margin.positions);
    let closed = positions.find(|position| {
        position.instrument == order.instrument && Side::closing(position.direction) == order.side
    });
    closed.map(|position| position.size)
}

/// What an order's kind reads: what its exchange calls it, and that it
/// only reduces (which an order that waits to close a position always
/// does, and need not say).
fn kind_of(order: &OpenOrder) -> String {
    if order.reduce_only && order.trigger_price.is_none() && !order.whole_position {
        format!("{}, reduce only", order.kind)
    } else {
        order.kind.clone()
    }
}

/// `Sell 4.5 BTC at 29792.0`: an open order in words, as the Trade Panel
/// says one. An order that waits is known by the price it waits for (what
/// it may trade at past it is only a bound), and the exit of a whole
/// position has no size of its own (`Sell BTC position at 58000.0`). Its
/// market is called `market`.
pub(super) fn named(order: &OpenOrder, market: &str) -> String {
    let amount = if order.whole_position {
        format!("{market} position")
    } else {
        let size = order.size.map_or("?".to_owned(), format::quantity);
        format!("{size} {market}")
    };
    let price = order.trigger_price.or(order.price);
    format!(
        "{} {amount} at {}",
        order.side.label(),
        price.map_or("?".to_owned(), format::price_text)
    )
}

/// One account's open orders, as [`rows_of`] takes them.
pub(super) struct Part<'a> {
    /// What the account's wallet is called.
    pub whose: String,
    /// Whose they are, where trading lists several exchanges or an account
    /// is followed.
    pub mark: Option<Rc<Mark>>,
    pub account: &'a Account,
    /// Whether it is the connected wallet's.
    pub own: bool,
    /// Whether they can be cancelled here ([`Row::cancels`]).
    pub cancels: bool,
    /// The newest first, as the exchange lists them.
    pub orders: Vec<&'a OpenOrder>,
    /// The account's positions, as far as they are known.
    pub held: Vec<Rc<MarginAccount>>,
    /// What its exchange's markets are called that go by a code, once known.
    pub names: Option<&'a MarketNames>,
}

/// The rows of `parts`, in the table's order: a part after another, and each
/// one's orders the newest first.
pub(super) fn rows_of(parts: &[Part]) -> Vec<Row> {
    let rows = parts
        .iter()
        .flat_map(|part| part.orders.iter().map(|order| Row::of(order, part)));
    rows.collect()
}

/// What the markets of `account`'s exchange are called, among the `names`
/// that have arrived.
fn names_on<'a>(
    names: &'a [(Account, Rc<MarketNames>)],
    account: &Account,
) -> Option<&'a MarketNames> {
    let found = names.iter().find(|(of, _)| of.venue == account.venue);
    found.map(|(_, names)| &**names)
}

/// The keys of those of `rows` that `Cancel all` is about, in the table's
/// order: the ones that can be cancelled, and no other.
fn keys_to_cancel(rows: &[Row]) -> Vec<Rc<str>> {
    let own = rows.iter().filter(|row| row.cancels);
    own.map(|row| row.key.clone()).collect()
}

/// Where an exchange stands in the bar over the table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Stand {
    /// The connected account has not enabled trading there: none of its
    /// orders there are listed.
    Off,
    /// Whether trading is still enabled there is being asked.
    Checking,
    /// The wallet is being asked to enable trading there.
    Approving,
    /// Its orders are on their way.
    Loading,
    /// How many of its orders are open.
    Listed(usize),
}

impl Stand {
    /// What its cell reads beside the exchange.
    pub(super) fn figure(&self) -> String {
        match self {
            Self::Off => "off".to_owned(),
            Self::Checking | Self::Approving | Self::Loading => "…".to_owned(),
            Self::Listed(count) => count.to_string(),
        }
    }
}

/// `3 orders`, `1 order`.
fn counted(count: usize) -> String {
    format!("{count} order{}", if count == 1 { "" } else { "s" })
}

/// What an exchange called `name` standing as `stand` says in full, in its
/// cell's tooltip; `beyond` says that it has builder markets, whose orders
/// are not counted.
pub(super) fn stand_line(name: &str, stand: &Stand, beyond: bool) -> String {
    match stand {
        Stand::Off => format!(
            "{name}: trading is off, so its orders are not listed. Press your address in the top \
             bar, then Enable."
        ),
        Stand::Checking => format!("{name}: checking whether trading is still enabled."),
        Stand::Approving => format!("{name}: waiting for the approval in your wallet."),
        Stand::Loading => format!("{name}: loading its open orders."),
        Stand::Listed(count) if beyond => {
            format!(
                "{name}: {} open, except on builder markets.",
                counted(*count)
            )
        }
        Stand::Listed(count) => format!("{name}: {} open.", counted(*count)),
    }
}

/// What is said of the orders' reports standing as `standing`, and how;
/// nothing while all is well.
pub(super) fn standing_line(standing: &Standing) -> Option<(Voice, String)> {
    Some(match standing {
        Standing::Unset | Standing::Ready => return None,
        Standing::Loading => (Voice::Plain, "Loading open orders…".to_owned()),
        Standing::Arriving { arrived, total } => (
            Voice::Plain,
            format!("Loading open orders… {arrived} of {total} exchanges shown."),
        ),
        Standing::Unavailable(Unavailable::UnknownVenue) => (
            Voice::Waiting,
            "This exchange is not available for trading in this version of Lattice.".to_owned(),
        ),
        Standing::Unavailable(Unavailable::NotReported) => (
            Voice::Waiting,
            "This exchange does not report open orders.".to_owned(),
        ),
        Standing::Failed(why) => (
            Voice::Waiting,
            format!("Could not load the open orders: {why}"),
        ),
        Standing::Stale(why) => (
            Voice::Waiting,
            format!("The open orders are not up to date: {why}"),
        ),
        Standing::Partial(missing) => (
            Voice::Waiting,
            format!("Not every exchange's orders are shown. {missing}"),
        ),
    })
}

/// What is said of the wallet's orders on others' exchanges standing as
/// `standing`: only what is wrong, since what trading lists shows meanwhile.
pub(super) fn builders_line(standing: &Standing) -> Option<(Voice, String)> {
    let (warns, text) = said(standing, "", "your orders on builder markets")?;
    warns.then_some((Voice::Waiting, text))
}

/// What is said of the orders of the accounts followed, standing as
/// `standing`; `venue` is what the exchange of the first is called.
pub(super) fn followed_line(standing: &Standing, venue: &str) -> Option<(Voice, String)> {
    let (warns, text) = said(standing, venue, "open orders")?;
    let voice = if warns { Voice::Waiting } else { Voice::Plain };
    Some((voice, text))
}

/// What cancelling every order came to: `done` of `total` were cancelled,
/// `failed` is the first that was not, with why, and `unanswered` how many
/// no answer came about, with why: those may be cancelled or not.
pub(super) fn cleared(
    done: usize,
    total: usize,
    failed: Option<String>,
    unanswered: Option<(usize, String)>,
) -> Said {
    if let Some((count, why)) = unanswered {
        let cancelled = match done {
            0 => String::new(),
            _ => format!("Cancelled {done} of {}. ", counted(total)),
        };
        let refused = failed.map_or_else(String::new, |why| format!(" Not cancelled: {why}"));
        return Said {
            text: format!(
                "{cancelled}No answer for {} ({why}), which may still be open.{refused}",
                counted(count)
            ),
            voice: Voice::Failed,
        };
    }
    match failed {
        None => Said {
            text: format!("Cancelled {}.", counted(done)),
            voice: Voice::Passed,
        },
        Some(why) if done == 0 => Said {
            text: format!("No order cancelled. {why}"),
            voice: Voice::Failed,
        },
        Some(why) => Said {
            text: format!(
                "Cancelled {done} of {}. Not cancelled: {why}",
                counted(total)
            ),
            voice: Voice::Failed,
        },
    }
}

/// An Open Orders widget's session state: the accounts whose orders it
/// lists, their reports, what its view shows of them and what is being
/// cancelled (its watches live in the effect `follow_all` starts).
pub(crate) struct OpenOrdersSession {
    /// What cancels an order: trading for the connected wallet's account.
    pub(super) trading: Trading,
    /// Finds the market of a row, to send it to the link color.
    pub(super) finder: Finder,
    /// The wallet whose account's orders these are, which the widget
    /// connects while there is none.
    pub(super) wallet: Wallet,
    /// The exchanges trading lists, each with its name, in trading's order.
    pub(super) venues: Rc<[(&'static str, &'static str)]>,
    /// The exchanges that report accounts, which the settings list.
    pub(super) portfolio: Portfolio,
    /// Whether the connected wallet's orders are asked for, as the settings
    /// say.
    pub(super) wants_wallet: Memo<bool>,
    /// The accounts whose orders can be cancelled: the connected wallet's,
    /// on each exchange it has enabled trading on. None until then, and
    /// nothing is asked of an exchange before.
    pub(super) traders: Memo<Vec<Account>>,
    /// Each one's open orders as trading says them, and where they stand as
    /// one.
    pub(super) reports: Reports<OpenOrders>,
    /// Those of them whose exchange has others' exchanges on it, and each
    /// one's open orders everywhere, of which those there are listed.
    pub(super) beyond: Memo<Vec<Account>>,
    pub(super) builders: Reports<OpenOrders>,
    /// The accounts the settings name that are none of `traders`, and each
    /// one's open orders. They are only ever read.
    pub(super) followed: Memo<Vec<Account>>,
    pub(super) watched: Reports<OpenOrders>,
    /// The rows, in the table's order, updated while the widget is visible.
    pub(super) rows: Signal<Shared<Vec<Row>>>,
    /// The rows whose orders are being cancelled one by one, by key.
    pub(super) cancelling: Signal<Vec<Rc<str>>>,
    /// The rows the user was asked about again before all are cancelled,
    /// until they are or the rows that can be cancelled change.
    pub(super) armed: Signal<Option<Vec<Rc<str>>>>,
    /// How many rows can be cancelled: what `Cancel all` is about.
    pub(super) cancellable: Memo<usize>,
    /// Whether every order is being cancelled.
    pub(super) clearing: Signal<bool>,
    /// What the last cancel came to.
    pub(super) said: Signal<Option<Said>>,
    /// What waits for the exchanges' answers. Dropped with the session:
    /// what was sent stays sent.
    tasks: TaskSet,
}

impl OpenOrdersSession {
    pub(super) fn new(
        scope: SessionScope,
        portfolio: Portfolio,
        trading: Trading,
        wallet: Wallet,
        finder: Finder,
        settings: Signal<OpenOrdersSettings>,
    ) -> Self {
        let venues: Rc<[(&'static str, &'static str)]> = trading
            .venues()
            .map(|venue| (venue.venue(), venue.name()))
            .collect();
        let wants_wallet = computed(move || settings.with(OpenOrdersSettings::wallet));
        // Whose orders can be cancelled: the connected account's, on each
        // exchange it has enabled trading on.
        let traders = {
            let (trading, venues) = (trading.clone(), venues.clone());
            computed(move || {
                if !wants_wallet.get() {
                    return Vec::new();
                }
                let enabled = venues
                    .iter()
                    .filter(|(venue, _)| trading.access(venue) == Access::Ready);
                enabled
                    .filter_map(|(venue, _)| trading.account(venue))
                    .collect::<Vec<_>>()
            })
        };
        let reports = {
            let trading = trading.clone();
            follow_all(scope, traders, move |account| {
                trading.watch_open_orders(account)
            })
        };
        // Each is followed live while its orders are listed: an order
        // placed, filled or cancelled anywhere shows as its exchange says
        // it, with no request made. Held by the session, hidden or not.
        {
            let trading = trading.clone();
            let following = Keyed::<Account, Option<Following>>::default();
            effect(move || {
                let wanted: Vec<(Account, Account)> = traders.with(|traders| {
                    let keyed = |account: &Account| (account.clone(), account.clone());
                    traders.iter().map(keyed).collect()
                });
                untracked(|| {
                    following.follow(
                        wanted,
                        |_, _| true,
                        // Under the session, so its topics are the widget's.
                        |account| scope.run(|| trading.follow(account, |_| {})).ok(),
                    );
                });
            });
        }

        // What each of them has on others' exchanges, where there are any,
        // which trading does not list.
        let beyond = {
            let portfolio = portfolio.clone();
            computed(move || {
                traders.with(|traders| {
                    let there = |account: &&Account| portfolio.has_builder_markets(account);
                    traders.iter().filter(there).cloned().collect::<Vec<_>>()
                })
            })
        };
        // The accounts followed, each once: the wallet's own is listed as
        // that.
        let followed = computed(move || {
            let mut accounts = settings.with(|settings| settings.accounts().to_vec());
            traders.with(|traders| accounts.retain(|account| !traders.contains(account)));
            accounts
        });
        let read = |accounts: Memo<Vec<Account>>| {
            let portfolio = portfolio.clone();
            follow_all(scope, accounts, move |account| {
                portfolio.watch_open_orders(account)
            })
        };
        let (builders, watched) = (read(beyond), read(followed));

        // An exit of a whole position says no size: the positions of the
        // accounts that have one are watched, on others' exchanges apart.
        let guarded = |of_builders: bool| {
            let portfolio = portfolio.clone();
            computed(move || {
                let mut guarded: Vec<Account> = Vec::new();
                for reports in [reports, builders, watched] {
                    for (account, orders) in reports.arrived().unwrap_or_default() {
                        let guards = |order: &OpenOrder| {
                            order.whole_position
                                && portfolio.is_builder_market(&account.venue, &order.instrument)
                                    == of_builders
                        };
                        if !guarded.contains(&account) && orders.0.iter().any(guards) {
                            guarded.push(account);
                        }
                    }
                }
                guarded
            })
        };
        let positions = {
            let portfolio = portfolio.clone();
            follow_all(scope, guarded(false), move |account| {
                portfolio.watch_margin(account)
            })
        };
        let builder_positions = {
            let portfolio = portfolio.clone();
            follow_all(scope, guarded(true), move |account| {
                portfolio.watch_builder_margin(account)
            })
        };

        // What the markets that go by a code are called, while an order is in
        // one.
        let coded = {
            let portfolio = portfolio.clone();
            computed(move || {
                let mut coded: Vec<Account> = Vec::new();
                for reports in [reports, watched] {
                    for (account, orders) in reports.arrived().unwrap_or_default() {
                        let code = |order: &OpenOrder| {
                            portfolio.is_market_code(&account.venue, &order.instrument)
                        };
                        if !coded.contains(&account) && orders.0.iter().any(code) {
                            coded.push(account);
                        }
                    }
                }
                coded
            })
        };
        let names = {
            let portfolio = portfolio.clone();
            follow_all(scope, coded, move |account| {
                portfolio.watch_market_names(account)
            })
        };

        let rows = signal(Shared::new(Vec::<Row>::new()));
        let called = WalletNames::get();
        let several = venues.len() > 1;
        {
            let portfolio = portfolio.clone();
            scope.while_visible(move || {
                let portfolio = portfolio.clone();
                effect(move || {
                    // A row says whose it is where there are several
                    // exchanges to be on, or several to be of.
                    let marked = several || followed.with(|followed| !followed.is_empty());
                    let held: Vec<(Account, Rc<MarginAccount>)> = [positions, builder_positions]
                        .into_iter()
                        .flat_map(|reports| reports.arrived().unwrap_or_default())
                        .collect();
                    let arrived =
                        |reports: Reports<OpenOrders>| reports.arrived().unwrap_or_default();
                    let (trading, beyond, watched) =
                        (arrived(reports), arrived(builders), arrived(watched));
                    let names = names.arrived().unwrap_or_default();
                    let part = |account, orders, own, cancels| {
                        let of_it = held.iter().filter(|(of, _)| of == account);
                        Part {
                            mark: Mark::when(marked, &portfolio, account),
                            whose: called.called(&account.address).text,
                            account,
                            own,
                            cancels,
                            orders,
                            held: of_it.map(|(_, margin)| margin.clone()).collect(),
                            names: names_on(&names, account),
                        }
                    };
                    // The wallet's own, an exchange after another, then what
                    // it has on others', then the accounts followed.
                    let mut parts: Vec<Part> = Vec::new();
                    for (account, orders) in &trading {
                        parts.push(part(account, orders.0.iter().collect(), true, true));
                    }
                    for (account, orders) in &beyond {
                        let there = |order: &&OpenOrder| {
                            portfolio.is_builder_market(&account.venue, &order.instrument)
                        };
                        let orders = orders.0.iter().filter(there).collect();
                        parts.push(part(account, orders, true, false));
                    }
                    for (account, orders) in &watched {
                        parts.push(part(account, orders.0.iter().collect(), false, false));
                    }
                    // The session may be gone by now.
                    let mut made = rows_of(&parts);
                    for row in &mut made {
                        row.note = portfolio.market_note(&row.account.venue, &row.instrument);
                    }
                    rows.try_set(Shared::new(made));
                });
            });
        }
        let cancellable =
            computed(move || rows.with(|rows| rows.0.iter().filter(|row| row.cancels).count()));

        // The orders asked about again are the orders as they stood: one
        // more, one fewer or another lets the question go. What only shows
        // is no part of it.
        let armed = signal(None::<Vec<Rc<str>>>);
        effect(move || {
            let keys = rows.with(|rows| keys_to_cancel(&rows.0));
            untracked(|| {
                if armed.with(|armed| armed.as_ref().is_some_and(|armed| *armed != keys)) {
                    armed.set(None);
                }
            });
        });
        // What was said of one account's orders is not said of another's.
        let said = signal(None);
        effect(move || {
            let _ = traders.get();
            untracked(|| said.set(None));
        });

        Self {
            trading,
            finder,
            wallet,
            venues,
            portfolio,
            wants_wallet,
            traders,
            reports,
            beyond,
            builders,
            followed,
            watched,
            rows,
            cancellable,
            cancelling: signal(Vec::new()),
            armed,
            clearing: signal(false),
            said,
            tasks: TaskSet::default(),
        }
    }

    /// Where the exchange `venue` stands (tracked).
    pub(super) fn stand(&self, venue: &str) -> Stand {
        match self.trading.access(venue) {
            Access::Locked | Access::Failed(_) => Stand::Off,
            Access::Resuming | Access::Unanswered(_) => Stand::Checking,
            Access::Enabling => Stand::Approving,
            Access::Ready => {
                let arrived = self.reports.arrived().unwrap_or_default();
                let listed = arrived.iter().find(|(account, _)| account.venue == venue);
                listed.map_or(Stand::Loading, |(_, orders)| Stand::Listed(orders.0.len()))
            }
        }
    }

    /// Whether what shows is all there is: every account's orders have
    /// arrived or failed, and some have arrived of each kind there is
    /// (tracked). Never while an account followed has none to show: it may
    /// have orders nobody is told of.
    pub(super) fn settled(&self) -> bool {
        let settled = |accounts: Memo<Vec<Account>>, reports: Reports<OpenOrders>| {
            accounts.with(Vec::is_empty) || reports.settled()
        };
        settled(self.traders, self.reports)
            && settled(self.beyond, self.builders)
            && settled(self.followed, self.watched)
            && !self.watched.lacks_some()
    }

    /// How many orders of the accounts followed are open; `None` while none
    /// of their reports has arrived, or one of them has none to show
    /// (tracked).
    pub(super) fn followed_count(&self) -> Option<usize> {
        if self.watched.lacks_some() {
            return None;
        }
        let arrived = self.watched.arrived()?;
        Some(arrived.iter().map(|(_, orders)| orders.0.len()).sum())
    }

    /// The row whose key is `key`, as it is now.
    fn row(&self, key: &str) -> Option<Row> {
        self.rows
            .with_untracked(|rows| rows.0.iter().find(|row| &*row.key == key).cloned())
    }

    /// Whether `account` is still the connected wallet's own, which is the
    /// only one trading acts for.
    fn own(trading: &Trading, account: &Account) -> bool {
        untracked(|| trading.account(&account.venue)).as_ref() == Some(account)
    }

    /// Cancels the order of the row `key`.
    pub(super) fn cancel(&self, key: &Rc<str>) {
        let waiting = self
            .cancelling
            .with_untracked(|cancelling| cancelling.contains(key));
        if waiting || self.clearing.get_untracked() {
            return;
        }
        let Some(row) = self
            .row(key)
            .filter(|row| row.cancels && Self::own(&self.trading, &row.account))
        else {
            return;
        };
        self.cancelling
            .update(|cancelling| cancelling.push(key.clone()));
        let cancelling_it = self.trading.cancel(&row.account.venue, row.request());
        let (cancelling, said, key) = (self.cancelling, self.said, key.clone());
        self.tasks.spawn(async move {
            let came = match cancelling_it.await {
                Ok(()) => Said {
                    text: format!("Cancelled: {}.", row.line),
                    voice: Voice::Passed,
                },
                Err(error) => Said {
                    text: format!("Not cancelled: {}", error.message),
                    voice: Voice::Failed,
                },
            };
            // The session may be gone by now.
            if let Some(mut waiting) = cancelling.try_get() {
                waiting.retain(|waiting| *waiting != key);
                cancelling.try_set(waiting);
            }
            said.try_set(Some(came));
        });
    }

    /// Cancels every order listed that can be ([`Row::cancels`]: none that
    /// is only read), in the table's order, an account's together. With `confirm` the first press only asks again (the cell
    /// then reads how many) and the second cancels them.
    pub(super) fn cancel_all(&self, confirm: bool) {
        if self.clearing.get_untracked() {
            return;
        }
        let shown = self.rows.get_untracked();
        let keys = keys_to_cancel(&shown.0);
        if keys.is_empty() {
            return;
        }
        let asked = self
            .armed
            .with_untracked(|armed| armed.as_ref() == Some(&keys));
        self.said.set(None);
        if confirm && !asked {
            return self.armed.set(Some(keys));
        }
        self.armed.set(None);
        self.clearing.set(true);
        let rows: Vec<Row> = shown.0.iter().filter(|row| row.cancels).cloned().collect();
        let (trading, clearing, said) = (self.trading.clone(), self.clearing, self.said);
        self.tasks.spawn(async move {
            // The rows as they were confirmed, whatever is listed since.
            let (mut done, mut failed) = (0, None);
            let mut unanswered = None::<(usize, String)>;
            for of_one in rows.chunk_by(|row, next| row.account == next.account) {
                let requests = of_one.iter().map(Row::request).collect();
                let came = trading.cancel_several(&of_one[0].account, requests).await;
                let stopped = came.len() < of_one.len();
                // One the exchange refuses (filled meanwhile) does not
                // keep the rest.
                for (row, came) in of_one.iter().zip(came) {
                    match came {
                        Ok(()) => done += 1,
                        Err(error) if error.leaves_unknown() => {
                            unanswered.get_or_insert((0, error.message)).0 += 1;
                        }
                        Err(error) => {
                            failed
                                .get_or_insert_with(|| format!("{}: {}", row.line, error.message));
                        }
                    }
                }
                // Another account in the wallet meanwhile: what is left is
                // not its to cancel.
                if stopped {
                    failed.get_or_insert_with(|| {
                        "The wallet's account changed before the rest were cancelled.".to_owned()
                    });
                    break;
                }
            }
            // The session may be gone by now.
            clearing.try_set(false);
            said.try_set(Some(cleared(done, rows.len(), failed, unanswered)));
        });
    }

    /// Lets go of the question before every order is cancelled, with
    /// nothing sent.
    pub(super) fn disarm(&self) {
        self.armed.set(None);
    }
}
