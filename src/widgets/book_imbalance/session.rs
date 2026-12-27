//! The Book Imbalance's session ([`Imbalances`]): one book lease per market
//! its settings measure, and the rows its view shows (the widget's data,
//! described in the parent module).

use std::{cell::Cell, rc::Rc, time::Duration};

use nsh_core::{prelude::*, time::unix_ms};

use super::{
    imbalance::Reading,
    settings::{Band, BookImbalanceSettings},
};
use crate::{
    data::{
        SessionScope,
        ferris::{
            Availability, Capabilities, Channel, Ferris, MarketKey, MarketSelection, OrderBook,
            OrderBookFeed, Requirement, order_book,
        },
        net::Watch,
    },
    exchanges,
    widgets::common::{
        Keyed, Shared,
        books::{Coarser, within},
    },
};

/// How one market's row stands.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum State {
    /// Its book has not come yet.
    Waiting,
    /// Its exchange streams no order book for markets of its kind, as the
    /// capabilities say: no book is asked for.
    Unsupported,
    /// The server refused its book's topic, and no book came.
    Unavailable,
    /// Its book came without a mid price: a side is empty.
    NoMid,
    /// What its book says (boxed: a reading is many times the size of
    /// the other states).
    Ready(Box<Reading>),
}

impl State {
    /// The state of a market whose exchange streams books or not
    /// (`supported`), from the book its feed holds and whether the feed
    /// `failed`.
    pub fn of(supported: bool, book: Option<&OrderBook>, failed: bool) -> Self {
        if !supported {
            return Self::Unsupported;
        }
        let empty = book.is_none_or(|book| book.bids.is_empty() && book.asks.is_empty());
        match book.and_then(Reading::of) {
            Some(reading) => Self::Ready(Box::new(reading)),
            None if !empty => Self::NoMid,
            None if failed => Self::Unavailable,
            None => Self::Waiting,
        }
    }

    pub fn reading(&self) -> Option<&Reading> {
        match self {
            Self::Ready(reading) => Some(reading.as_ref()),
            _ => None,
        }
    }

    /// What its row says beside its market while it has no reading.
    pub fn word(&self) -> Option<&'static str> {
        match self {
            Self::Waiting => Some("Waiting…"),
            Self::Unsupported => Some("Unsupported"),
            Self::Unavailable => Some("Unavailable"),
            Self::NoMid => Some("No mid price"),
            Self::Ready(_) => None,
        }
    }
}

/// One measured market's row.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Row {
    pub key: MarketKey,
    pub market: Rc<MarketSelection>,
    pub state: State,
}

/// A market the widget measures, with what its row and its book's feed are
/// known by: each made once per change of the settings.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Watched {
    key: MarketKey,
    market: Rc<MarketSelection>,
    /// The levels a side its venue streams for the depth asked
    /// ([`order_book::stream_levels`]).
    levels: u32,
}

impl Watched {
    pub fn of(market: MarketSelection, depth: u16) -> Self {
        Self {
            key: market.identity(),
            levels: order_book::stream_levels(&market.exchange, u32::from(depth)),
            market: Rc::new(market),
        }
    }

    /// What its feed's lease is held by: two depths that stream the same
    /// levels keep one lease.
    fn lease(&self) -> (MarketKey, u32) {
        (self.key.clone(), self.levels)
    }
}

/// The markets the settings measure, in order.
fn watched(settings: &BookImbalanceSettings) -> Vec<Watched> {
    let depth = settings.depth();
    settings
        .markets()
        .into_iter()
        .map(|market| Watched::of(market, depth))
        .collect()
}

/// Whether `market`'s exchange streams an order book for markets of its
/// kind. Only an explicit denial says no: capabilities that are not known
/// yet, or that say nothing of the channel, leave the book asked for.
pub(super) fn serves(capabilities: Option<&Capabilities>, market: &MarketSelection) -> bool {
    capabilities.is_none_or(|capabilities| {
        Requirement::realtime(Channel::OrderBook).availability(
            capabilities,
            &market.exchange,
            market.kind.product(),
        ) != Availability::Unsupported
    })
}

/// The rows of `watched`, in its order: each from whether its exchange
/// streams books (`supported`, in the same order) and from what `held`
/// gives of its feed (its newest book, and whether its topic was refused;
/// none for a market that has no feed).
pub(super) fn rows_of(
    watched: &[Watched],
    supported: &[bool],
    mut held: impl FnMut(&Watched) -> Option<(Option<Rc<OrderBook>>, bool)>,
) -> Vec<Row> {
    watched
        .iter()
        .enumerate()
        .map(|(at, watched)| {
            let supported = supported.get(at).copied().unwrap_or(true);
            let (book, failed) = held(watched).unwrap_or((None, false));
            Row {
                key: watched.key.clone(),
                market: watched.market.clone(),
                state: State::of(supported, book.as_deref(), failed),
            }
        })
        .collect()
}

/// `Bybit BTC/USDT`: a market's exchange and pair.
fn short_name(market: &MarketSelection) -> String {
    format!(
        "{} {}",
        exchanges::display_name(&market.exchange),
        market.symbol
    )
}

/// What the widget says over its table of the rows that can show nothing:
/// the markets whose exchange streams no book, and those whose book the
/// server refused. `None` while every row can show.
pub(super) fn notice_text(rows: &[Row]) -> Option<String> {
    let named = |state: State| -> Vec<String> {
        rows.iter()
            .filter(|row| row.state == state)
            .map(|row| short_name(&row.market))
            .collect()
    };
    let (unsupported, unavailable) = (named(State::Unsupported), named(State::Unavailable));
    let mut said = Vec::new();
    if !unsupported.is_empty() {
        said.push(format!(
            "No order book is streamed for {}: {} none for this kind of market.",
            unsupported.join(", "),
            if unsupported.len() == 1 {
                "its exchange serves"
            } else {
                "their exchanges serve"
            }
        ));
    }
    if !unavailable.is_empty() {
        said.push(format!(
            "The order book of {} could not be streamed.",
            unavailable.join(", ")
        ));
    }
    if said.is_empty() {
        return None;
    }
    if rows.len() > unsupported.len() + unavailable.len() {
        said.push("The other markets keep streaming.".to_owned());
    }
    Some(said.join(" "))
}

/// How long the books' next repaint waits, in milliseconds: nothing once
/// `every` has passed since the `last` one at `now`, else what is left of
/// it. A clock that went backwards waits no longer than `every`.
pub(super) fn due_in(last: f64, every: f64, now: f64) -> f64 {
    let waited = now - last;
    if waited.is_nan() || waited >= every {
        0.0
    } else {
        (every - waited.max(0.0)).max(0.0)
    }
}

/// A Book Imbalance's session state: what its view shows (its leases and
/// settings live in the effects `new` starts).
pub(crate) struct Imbalances {
    /// Held so the capabilities stay watched, and refreshed, for as long as
    /// the session lives.
    _discovery: Watch<Capabilities>,
    /// The rows, in the settings' order, updated while the widget is
    /// visible.
    pub(super) rows: Signal<Shared<Vec<Row>>>,
    /// Whether the table has room for every band, which its view says: a
    /// book is followed no further out than the bands on screen.
    pub(super) wide: Signal<bool>,
}

impl Imbalances {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        settings: Signal<BookImbalanceSettings>,
    ) -> Self {
        let discovery = ferris.watch_capabilities();
        let found = discovery.state();
        let rows = signal(Shared::new(Vec::new()));
        let wide = signal(false);
        let feeds: Rc<Keyed<(MarketKey, u32), OrderBookFeed>> = Rc::default();
        // A book changed (or the settings did) since the rows were made.
        let dirty = Rc::new(Cell::new(true));
        // Bumped when `dirty` is set, so the visible view schedules a
        // repaint.
        let wake = signal(0_u64);
        let mark: Rc<dyn Fn()> = {
            let (dirty, wakes) = (dirty.clone(), Cell::new(0_u64));
            Rc::new(move || {
                if !dirty.replace(true) {
                    wakes.set(wakes.get().wrapping_add(1));
                    wake.try_set(wakes.get());
                }
            })
        };

        let coarser = Rc::new(Coarser::new(ferris.clone(), mark.clone()));
        // The bands on screen.
        let bands = computed(move || {
            if wide.get() {
                Band::ALL.to_vec()
            } else {
                vec![settings.with(BookImbalanceSettings::band)]
            }
        });

        let watched = computed(move || settings.with(|settings| Rc::new(watched(settings))));
        let refresh_every = computed(move || settings.with(BookImbalanceSettings::refresh));
        // Whether each market's exchange streams books, in `watched`'s
        // order: all of them while the capabilities are not known.
        let supported = computed(move || {
            let capabilities = found.with(|state| state.data.clone());
            watched.with(|watched| {
                watched
                    .iter()
                    .map(|watched| serves(capabilities.as_deref(), &watched.market))
                    .collect::<Vec<bool>>()
            })
        });
        // The capabilities answered, or could not be read. No book is
        // leased before: one asked of an exchange that streams none would
        // be let go a moment later (a feed's own snapshot waits for the
        // same answer, so no book shows later for it).
        let settled =
            computed(move || found.with(|state| state.data.is_some() || state.error.is_some()));

        // The leases follow the markets the settings measure, the depth
        // they ask, and what the capabilities say can stream.
        {
            let (feeds, mark) = (feeds.clone(), mark.clone());
            effect(move || {
                let (next, served) = (watched.get(), supported.get());
                let leased: &[Watched] = if settled.get() { &next } else { &[] };
                untracked(|| follow_markets(&ferris, &feeds, leased, &served, &mark));
                mark();
            });
        }

        scope.while_visible(move || {
            // When the rows were last made, in Unix milliseconds.
            let last = Rc::new(Cell::new(f64::NEG_INFINITY));
            let refresh: Rc<dyn Fn()> = {
                let (feeds, dirty, last) = (feeds.clone(), dirty.clone(), last.clone());
                let coarser = coarser.clone();
                Rc::new(move || {
                    dirty.set(false);
                    last.set(unix_ms());
                    let (watched, supported) = (watched.get_untracked(), supported.get_untracked());
                    let next = feeds.with(|held| {
                        let books = held.iter().map(|(_, feed)| (feed.market(), feed.book()));
                        let shares = bands.with_untracked(|bands| {
                            bands.iter().map(|band| band.fraction()).collect()
                        });
                        let books = coarser.continued(books.collect(), &within(shares));
                        rows_of(&watched, &supported, |watched| {
                            let lease = watched.lease();
                            let at = held.iter().position(|(key, _)| *key == lease)?;
                            Some((books[at].clone(), held[at].1.failed()))
                        })
                    });
                    // Only what changed: a book that moved outside every
                    // band sets nothing.
                    if rows.with_untracked(|rows| *rows.0 != next) {
                        rows.try_set(Shared::new(next));
                    }
                })
            };
            // The settings, the bands on screen and the capabilities: at once.
            {
                let refresh = refresh.clone();
                effect(move || {
                    watched.get();
                    supported.get();
                    bands.with(|_| ());
                    untracked(|| refresh());
                });
            }
            // The books: a book streams many times a second, and the table
            // is made again at most once per `refresh_every`. The first
            // change after a quiet spell shows a frame later; the ones
            // that follow wait for the rest of the interval, and are read
            // together when it ends.
            let (dirty, pending) = (dirty.clone(), Rc::new(Cell::new(false)));
            effect(move || {
                wake.get();
                if !dirty.get() || pending.replace(true) {
                    return;
                }
                let every = f64::from(refresh_every.get_untracked());
                let wait = due_in(last.get(), every, unix_ms());
                let (dirty, pending, refresh) = (dirty.clone(), pending.clone(), refresh.clone());
                spawn(async move {
                    if wait > 0.0 {
                        timer(Duration::from_millis(wait.ceil() as u64)).await;
                    } else {
                        next_frame().await;
                    }
                    pending.set(false);
                    if dirty.get() {
                        refresh();
                    }
                });
            });
        });

        Self {
            _discovery: discovery,
            rows,
            wide,
        }
    }
}

/// Keeps one book lease per market of `watched` whose exchange streams
/// books (`supported`, in the same order): a market already leased at the
/// same levels keeps its lease, a new one gets a lease that marks the
/// widget dirty on each change, and the rest are let go.
///
/// A feed's `on_change` runs in the socket's callback, for every frame of
/// the book: it only marks the widget dirty there.
fn follow_markets(
    ferris: &Ferris,
    feeds: &Keyed<(MarketKey, u32), OrderBookFeed>,
    watched: &[Watched],
    supported: &[bool],
    mark: &Rc<dyn Fn()>,
) {
    let leased = watched
        .iter()
        .enumerate()
        .filter(|(at, _)| supported.get(*at).copied().unwrap_or(true))
        .map(|(_, watched)| (watched.lease(), watched));
    feeds.follow(
        leased,
        |_, _| true,
        |watched| {
            let mark = mark.clone();
            ferris.order_book(&watched.market, watched.levels, move || mark())
        },
    );
}
