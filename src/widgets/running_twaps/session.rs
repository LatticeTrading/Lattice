//! The Running TWAPs' session ([`TwapsSession`]): the watch of the list and
//! what its view shows of it ([`Board`], made by [`board_of`]; the widget's
//! data, described in the parent module).

use std::{rc::Rc, time::Duration};

use nsh_core::{prelude::*, time::unix_ms};

use super::settings::{Least, RunningTwapsSettings, Sides};
use crate::{
    data::{
        SessionScope,
        ferris::{
            Ferris, Side,
            rankings::VENUE,
            twaps::{LIMIT, Twap, Twaps},
        },
        markets::Finder,
    },
    format,
    widgets::common::{
        Shared,
        accounts::{NONE, WalletNames, shown},
        choice::Choice,
        request::{self, Standing, Words},
    },
};

/// How often the rows are made again while they show: the time left counts
/// seconds.
const TICK: Duration = Duration::from_secs(1);
/// How far the share filled lags the share of the time gone when an order is
/// behind schedule, and what a difference of the two may be off by.
const LAG: f64 = 0.10;
const ROUNDING: f64 = 1e-9;
/// The words the list is warned of in.
const WORDS: Words = Words::about("Hyperliquid");
/// What is said of a server that has no such list.
pub(super) const UNAVAILABLE: &str = "Running TWAPs are not available from Lattice's server.";

/// One order's row, as its cells show it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Row {
    pub key: Rc<str>,
    pub address: String,
    /// What its wallet is called.
    pub whose: String,
    /// What Hyperliquid calls its market, and what people do.
    pub coin: String,
    pub market: String,
    pub side: Side,
    pub worth: String,
    pub left: String,
    /// How much of it is filled, as a fraction and as written.
    pub share: Option<f32>,
    pub filled: String,
    /// The two sizes behind that, in words.
    pub sizes: String,
    pub behind: bool,
    pub average: String,
    /// The time it has left (`01:46:40`).
    pub time: String,
    pub started_ms: f64,
    pub ends_ms: f64,
    pub reduce_only: bool,
    pub randomize: bool,
}

/// What is left to trade on one side.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Sum {
    /// In US dollars, of the orders that say; none while none of them does.
    pub left: Option<f64>,
    /// How many do not say.
    pub unknown: usize,
}

impl Sum {
    fn of(orders: &[&Twap], side: Side) -> Self {
        let orders = orders.iter().filter(|order| order.side == side);
        let (mut sum, mut known, mut unknown) = (0.0, 0_usize, 0);
        for order in orders {
            match order.left() {
                Some(left) => {
                    sum += left;
                    known += 1;
                }
                None => unknown += 1,
            }
        }
        Self {
            // No order on a side has nothing left there.
            left: (known > 0 || unknown == 0).then_some(sum),
            unknown,
        }
    }
}

/// What the widget shows of the list.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Board {
    pub rows: Rc<Vec<Row>>,
    pub buys: Sum,
    pub sells: Sum,
    /// Whether the list is as long as it gets, so there may be more.
    pub cut: bool,
}

/// The orders of `list` that `sides` takes and that still run at `now_ms`,
/// the one with the most left first and those that do not say last.
/// `called` says what the wallet at an address is called, and `market` what
/// people call one of Hyperliquid's.
pub(super) fn board_of(
    list: &Twaps,
    sides: Sides,
    now_ms: f64,
    called: impl Fn(&str) -> String,
    market: impl Fn(&str) -> String,
) -> Board {
    let mut orders: Vec<&Twap> = list
        .twaps
        .iter()
        .filter(|order| sides.takes(order.side) && order.ends_ms > now_ms)
        .collect();
    let left = |order: &Twap| order.left().unwrap_or(f64::NEG_INFINITY);
    orders.sort_by(|a, b| left(b).total_cmp(&left(a)));
    // What is filled is as old as the list, so the time gone is told then
    // too. A list that is not kept up says nothing of who is late.
    let made_ms = (!list.credit.stale).then(|| list.credit.fetched_at_ms.unwrap_or(now_ms));
    let rows = orders.iter().map(|order| {
        let share = order.share();
        let behind = made_ms
            .and_then(|made| order.elapsed(made))
            .zip(share)
            .is_some_and(|(gone, share)| gone - share >= LAG - ROUNDING);
        let market = market(&order.coin);
        let sizes = match (order.filled, order.size) {
            (Some(filled), Some(size)) => format!(
                "{} of {} filled",
                format::quantity(filled),
                format::quantity(size)
            ),
            (None, Some(size)) => format!(
                "{} in all: how much is filled is not known yet",
                format::quantity(size)
            ),
            (_, None) => "Its size is not known".to_owned(),
        };
        Row {
            key: order.id.as_str().into(),
            address: order.address.clone(),
            whose: called(&order.address),
            coin: order.coin.clone(),
            market,
            side: order.side,
            worth: shown(order.notional, format::compact_usd),
            left: shown(order.left(), format::compact_usd),
            #[expect(clippy::cast_possible_truncation)]
            share: share.map(|share| share as f32),
            filled: share.map_or_else(|| NONE.to_owned(), |share| format!("{:.1}%", share * 100.0)),
            sizes,
            behind,
            average: shown(order.average, format::price_text),
            time: format::countdown(order.ends_ms - now_ms),
            started_ms: order.started_ms,
            ends_ms: order.ends_ms,
            reduce_only: order.reduce_only,
            randomize: order.randomize,
        }
    });
    Board {
        rows: Rc::new(rows.collect()),
        buys: Sum::of(&orders, Side::Buy),
        sells: Sum::of(&orders, Side::Sell),
        cut: list.twaps.len() >= LIMIT,
    }
}

/// What is said of a list with no order to show.
pub(super) fn nothing(least: Least, sides: Sides) -> String {
    let side = match sides {
        Sides::Both => "",
        Sides::Buys => "buy ",
        Sides::Sells => "sell ",
    };
    match least {
        Least::Nothing => format!("No {side}TWAP is running."),
        least => format!("No {side}TWAP worth {} or more is running.", least.label()),
    }
}

/// A Running TWAPs' session state.
pub(crate) struct TwapsSession {
    /// Finds the market of a row, to send it to the link color.
    pub(super) finder: Finder,
    /// What shows, made again while the widget is visible.
    pub(super) board: Signal<Shared<Board>>,
    /// The list it was made of; none before one has arrived.
    pub(super) list: Memo<Option<Shared<Twaps>>>,
    pub(super) standing: Memo<Standing>,
    /// What is wrong, in a sentence; nothing while all is well.
    pub(super) trouble: Memo<Option<String>>,
}

impl TwapsSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        finder: Finder,
        settings: Signal<RunningTwapsSettings>,
    ) -> Self {
        let least = computed(move || {
            let least = settings.with(RunningTwapsSettings::least);
            scope.is_visible().then_some(least.dollars())
        });
        let feed = request::follow_some(scope, least, move |least| ferris.watch_twaps(*least));
        let standing =
            computed(move || Standing::read(feed.get(), |list: &Twaps| list.credit.stale));
        let trouble = computed(move || {
            let gone = feed.get().is_some_and(|state| {
                state.with(|state| state.error.as_ref().is_some_and(request::unserved))
            });
            if gone {
                return Some(UNAVAILABLE.to_owned());
            }
            standing.with(|standing| standing.warning(&WORDS, "list"))
        });
        let list = computed(move || request::data_of(feed.get()).map(Shared));

        let names = WalletNames::get();
        let board = signal(Shared::new(Board::default()));
        let finds = finder.clone();
        scope.while_visible(move || {
            let tick = signal(0_u64);
            let finder = finds.clone();
            effect(move || {
                tick.get();
                let sides = settings.with(RunningTwapsSettings::sides);
                let made = list.with(|list| {
                    list.as_ref().map(|list| {
                        board_of(
                            &list.0,
                            sides,
                            unix_ms(),
                            |address| names.called(address).text,
                            |coin| people_say(&finder, coin),
                        )
                    })
                });
                board.try_set(Shared::new(made.unwrap_or_default()));
            });
            spawn(async move {
                let mut ticks = 0_u64;
                loop {
                    timer(TICK).await;
                    if board.with_untracked(|board| board.0.rows.is_empty()) {
                        continue;
                    }
                    ticks = ticks.wrapping_add(1);
                    tick.try_set(ticks);
                }
            });
        });
        Self {
            finder,
            board,
            list,
            standing,
            trouble,
        }
    }
}

/// What people call the market Hyperliquid calls `coin` (tracked): a spot
/// market's pair, which it names by a number (`@107`), once its catalog has
/// arrived; every other one goes by its own name.
fn people_say(finder: &Finder, coin: &str) -> String {
    let pair = coin
        .starts_with('@')
        .then(|| finder.traded(VENUE, coin))
        .flatten()
        .map(|market| market.symbol.clone());
    pair.unwrap_or_else(|| coin.to_owned())
}
