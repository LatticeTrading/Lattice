//! The Liquidation Map's session ([`MapSession`]): its watches, where each
//! exchange stands and the map its view draws (the widget's data, described
//! in the parent module).

use std::{rc::Rc, time::Duration};

use nsh_core::{prelude::*, time::unix_ms};

use super::{
    cascade::{self, Book, Cascade},
    settings::{COUNTED, LiquidationMapSettings, POOLED, VENUES},
    tally::{Map, Mine, Pin, Stack},
};
use crate::{
    data::{
        DataServices, Keyed, SessionScope, Shared,
        ferris::{
            AmountUnit, MarketSelection, OrderBook, Venue,
            census::{Census, CensusMarket, Positions},
            coin,
            order_book::stream_key,
        },
        net::{ApiError, QueryState, Watch},
        portfolio::{Direction, MarginAccount},
    },
    exchanges, format,
    widgets::common::{
        accounts::{Reports, follow_all},
        books::{BookFeeds, past_a_move},
        request::{Standing, Words, data_of},
        search_picker::Line,
    },
};

/// What is said of a server that has no census.
pub(in crate::widgets) const UNAVAILABLE: &str =
    "Wallets' positions are not available from Lattice's server.";
/// How old the newest position read is before the map says when it is from.
const OLD_MS: f64 = 60.0 * 60.0 * 1_000.0;
/// How many levels a side are asked for of the books a pinned move is filled
/// against: as many as there are, up to what the books' widgets take.
const DEPTH: usize = 1_000;
/// How often what a pinned move sets off is worked out again as the books
/// change, at most: it is read, not watched.
const READ: Duration = Duration::from_millis(500);
/// The words its requests are warned of in.
const WORDS: Words = Words {
    kept: "showing them as they last came",
    ..Words::about("Lattice's server")
};

/// Whether `error` says that the server has no census: it is one without the
/// route, or with the part behind it switched off.
pub(in crate::widgets) fn is_absent(error: &ApiError) -> bool {
    error.status == Some(404) || error.code == "CENSUS_OFF"
}

/// What an exchange has to show.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Stands {
    Loading,
    /// Nothing came: why.
    Failed(String),
    /// Ferris counts no accounts there.
    Uncounted,
    /// It has no such market.
    Unlisted,
    /// It is a market of a builder's exchange there, which is not counted.
    Builders,
    /// Its positions are on the map.
    Mapped,
}

/// One of the exchanges the settings name.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Part {
    pub exchange: &'static str,
    pub stands: Stands,
    /// The count has not been through all its accounts once.
    pub filling: bool,
    /// The latest request for newer positions failed: why.
    pub behind: Option<String>,
    /// Its positions are old: when the newest of them was read, in Unix
    /// milliseconds, if that is known.
    pub old: Option<Option<f64>>,
}

impl Part {
    fn new(exchange: &'static str, stands: Stands) -> Self {
        Self {
            exchange,
            stands,
            filling: false,
            behind: None,
            old: None,
        }
    }
}

/// What the widget shows.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Shown {
    /// The settings' exchanges, in their order.
    pub parts: Vec<Part>,
    pub map: Map,
}

/// Whether `asset` is a builder's own market on `exchange`: named after the
/// builder's exchange, where that is part of this one.
fn is_builders(exchange: &str, asset: &str) -> bool {
    Venue::of(exchange).hosts_builders && asset.contains(':')
}

/// The exchanges the settings offer: those shown at first, and each other
/// that `census` counts. A server that does not count it has nothing of it to
/// show.
pub(in crate::widgets) fn offered(census: Option<&Census>) -> Vec<&'static str> {
    let counted = |venue: &&str| census.is_some_and(|census| census.venue(venue).is_some());
    let offered = COUNTED.into_iter();
    offered
        .filter(|venue| VENUES.contains(venue) || counted(venue))
        .collect()
}

/// The market of `census` in `asset` on `exchange`. A builder's market is
/// none of the exchange's own, whatever that has in the same coin; other
/// exchanges have it by its coin alone.
pub(in crate::widgets) fn market_of<'a>(
    census: &'a Census,
    exchange: &str,
    asset: &str,
) -> Option<&'a CensusMarket> {
    if is_builders(exchange, asset) {
        return None;
    }
    let coin = asset.rsplit_once(':').map_or(asset, |(_, coin)| coin);
    census.venue(exchange)?.of(coin)
}

/// A coin the exchanges shown have positions in, as the picker lists it.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::widgets) struct Asset {
    pub coin: String,
    /// The exchanges that list it.
    venues: Vec<&'static str>,
    /// Theirs together, one side of it, in dollars; none while none is known.
    pub open_interest: Option<f64>,
}

impl From<Asset> for Line<String> {
    fn from(asset: Asset) -> Self {
        let named = asset.venues.iter().map(|id| exchanges::display_name(id));
        Self {
            note: named.collect::<Vec<_>>().join(", "),
            figure: asset.open_interest.map(format::compact_usd),
            exchange: None,
            name: asset.coin.clone(),
            key: asset.coin,
        }
    }
}

/// The coins `venues` have positions in, the most open interest first.
pub(in crate::widgets) fn assets(census: &Census, venues: &[&'static str]) -> Vec<Asset> {
    let mut assets: Vec<Asset> = Vec::new();
    for exchange in venues {
        let Some(venue) = census.venue(exchange) else {
            continue;
        };
        for market in &venue.markets {
            let same = assets
                .iter_mut()
                .find(|asset| coin::same(&asset.coin, &market.base));
            let asset = match same {
                Some(asset) => asset,
                None => {
                    assets.push(Asset {
                        coin: market.base.clone(),
                        venues: Vec::new(),
                        open_interest: None,
                    });
                    assets.last_mut().expect("it was just added")
                }
            };
            if !asset.venues.contains(exchange) {
                asset.venues.push(exchange);
            }
            if let Some(more) = market.open_interest {
                *asset.open_interest.get_or_insert(0.0) += more;
            }
        }
    }
    let size = |asset: &Asset| asset.open_interest.unwrap_or(f64::NEG_INFINITY);
    assets.sort_by(|a, b| {
        size(b)
            .total_cmp(&size(a))
            .then_with(|| format::compare_text(&a.coin, &b.coin))
    });
    assets
}

/// The assets `typed` finds: all of them with nothing typed.
pub(in crate::widgets) fn found(assets: &[Asset], typed: &str) -> Vec<Asset> {
    let typed = typed.trim().to_ascii_lowercase();
    let fits = |asset: &&Asset| asset.coin.to_ascii_lowercase().contains(&typed);
    assets.iter().filter(fits).cloned().collect()
}

/// A market whose positions are watched: the exchange, and its own id of the
/// market.
type Wanted = (&'static str, String);

/// Where `exchange` stands with `positions` of the market the census calls
/// `market`, and its bars once there are any, at `now` in Unix milliseconds.
fn part_of(
    exchange: &'static str,
    market: &CensusMarket,
    positions: &QueryState<Positions>,
    settings: &LiquidationMapSettings,
    now: f64,
) -> (Part, Option<Stack>) {
    let error = positions.error.as_ref().map(|error| error.message.clone());
    let Some(held) = positions.data.as_deref() else {
        let stands = error.map_or(Stands::Loading, Stands::Failed);
        return (Part::new(exchange, stands), None);
    };
    if !held.tracked {
        return (Part::new(exchange, Stands::Unlisted), None);
    }
    let Some(mark) = held.mark_price.or(market.mark_price) else {
        let why = "it gives no mark price".to_owned();
        return (Part::new(exchange, Stands::Failed(why)), None);
    };
    let newest = held.newest_ms();
    let is_old = held.stale || newest.is_some_and(|read| now - read > OLD_MS);
    let part = Part {
        behind: error,
        old: is_old.then_some(newest),
        ..Part::new(exchange, Stands::Mapped)
    };
    let stack = Stack::of(exchange, held, mark, settings.range());
    (part, Some(stack))
}

/// Where the wallet's own positions on the exchanges of `stacks` are
/// liquidated, from its `reports`.
fn mine_of(
    census: &Census,
    asset: &str,
    stacks: &[Stack],
    reports: Reports<MarginAccount>,
) -> Vec<Mine> {
    let mut mine = Vec::new();
    for (account, margin) in reports.arrived().unwrap_or_default() {
        let Some(stack) = stacks.iter().find(|s| s.exchange == account.venue) else {
            continue;
        };
        let Some(market) = market_of(census, stack.exchange, asset) else {
            continue;
        };
        let here = |instrument: &str| {
            instrument.eq_ignore_ascii_case(&market.market) || coin::same(instrument, &market.base)
        };
        mine.extend(
            margin
                .positions
                .iter()
                .filter(|held| here(&held.instrument))
                .filter_map(|held| {
                    let price = held.liquidation_price.filter(|price| *price > 0.0)?;
                    Some(Mine {
                        exchange: stack.exchange,
                        direction: held.direction,
                        price,
                        mark: stack.mark,
                    })
                }),
        );
    }
    mine
}

/// What a pinned move sets off, an exchange on the map each.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Pinned {
    pub pin: Pin,
    pub effects: Vec<(&'static str, Cascade)>,
}

impl Pinned {
    /// What it sets off on `exchange`.
    pub fn of(&self, exchange: &str) -> Option<&Cascade> {
        let mut effects = self.effects.iter();
        effects
            .find(|(of, _)| *of == exchange)
            .map(|(_, made)| made)
    }
}

/// A book that a pinned move is filled against, as last read.
#[derive(Clone, Debug)]
enum Read {
    Waiting,
    Missing,
    Here(Rc<OrderBook>),
}

impl Read {
    /// What its feed brought: `book`, and whether it `failed`. One whose sizes
    /// are not in coins can't be held against positions that are.
    fn of(book: Option<Rc<OrderBook>>, failed: bool) -> Self {
        let in_coins = |book: &OrderBook| {
            let unit = book.traits.unit;
            unit.is_none_or(|unit| unit == AmountUnit::Base)
        };
        match book {
            _ if failed => Self::Missing,
            None => Self::Waiting,
            Some(book) if in_coins(&book) => Self::Here(book),
            Some(_) => Self::Missing,
        }
    }

    /// Its side that a move liquidating `direction` eats into.
    fn side(&self, direction: Direction) -> Book<'_> {
        match (self, direction) {
            (Self::Waiting, _) => Book::Waiting,
            (Self::Missing, _) => Book::Missing,
            (Self::Here(book), Direction::Long) => Book::Levels(&book.bids),
            (Self::Here(book), Direction::Short) => Book::Levels(&book.asks),
        }
    }
}

/// A Liquidation Map's session state.
pub(crate) struct MapSession {
    /// The exchanges the settings offer.
    pub(super) offered: Memo<Vec<&'static str>>,
    /// The coins the exchanges shown have positions in.
    pub(super) assets: Memo<Vec<Asset>>,
    /// Whether the picker of them is open, and what is typed in it.
    pub(super) picking: Signal<bool>,
    pub(super) typed: Signal<String>,
    /// The map, and where each exchange stands.
    pub(super) shown: Memo<Shared<Shown>>,
    /// The move pinned, and what it sets off.
    pin: Signal<Option<Pin>>,
    pub(super) pinned: Memo<Option<Pinned>>,
    /// How the census stands: nothing shows without it.
    census: Memo<Standing>,
    absent: Memo<bool>,
    _census: Watch<Census>,
}

impl MapSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<LiquidationMapSettings>,
    ) -> Self {
        let ferris = services.ferris.clone();
        let watch = ferris.queries().watch(ferris.census_query());
        let state = watch.state();
        let counted = computed(move || data_of(Some(state)).map(Shared));
        let standing = computed(move || Standing::read(Some(state), |_| false));
        let absent = computed(move || {
            state.with(|state| state.data.is_none() && state.error.as_ref().is_some_and(is_absent))
        });

        let wanted = computed(move || {
            settings.with(|settings| {
                counted.with(|census| {
                    let Some(census) = census else {
                        return Vec::new();
                    };
                    let mapped = |exchange: &&'static str| {
                        let market = market_of(&census.0, exchange, settings.asset())?;
                        Some((*exchange, market.market.clone()))
                    };
                    settings.venues().iter().filter_map(mapped).collect()
                })
            })
        });
        let held: Rc<Keyed<Wanted, Watch<Positions>>> = Rc::default();
        let feeds = signal(Vec::<(&'static str, ReadSignal<QueryState<Positions>>)>::new());
        effect(move || {
            let wanted: Vec<Wanted> = wanted.get();
            untracked(|| {
                held.follow(
                    wanted.into_iter().map(|wanted| (wanted.clone(), wanted)),
                    |_, _| true,
                    |(exchange, market)| {
                        let query = ferris.census_positions_query(exchange, Some(market), None);
                        scope.run(|| ferris.queries().watch(query))
                    },
                );
                feeds.set(held.with(|held| {
                    held.iter()
                        .map(|((exchange, _), watch)| (*exchange, watch.state()))
                        .collect()
                }));
            });
        });

        // The connected wallet's own positions: the report every widget that
        // shows them shares.
        let own = {
            let trading = services.trading.clone();
            computed(move || {
                settings.with(|settings| {
                    if !settings.mine() {
                        return Vec::new();
                    }
                    let venues = settings.venues().iter();
                    venues.filter_map(|venue| trading.account(venue)).collect()
                })
            })
        };
        let portfolio = services.portfolio.clone();
        let reports = follow_all(scope, own, move |account| portfolio.watch_margin(account));

        let shown = computed(move || {
            let now = unix_ms();
            let settings = settings.get();
            let census = counted.get();
            let none = Census::default();
            let known = census.as_ref().map_or(&none, |census| &*census.0);
            let mut parts = Vec::new();
            let mut stacks = Vec::new();
            for &exchange in settings.venues() {
                let venue = known.venue(exchange);
                let (part, stack) = match (venue, market_of(known, exchange, settings.asset())) {
                    _ if census.is_none() => (Part::new(exchange, Stands::Loading), None),
                    (None, _) => (Part::new(exchange, Stands::Uncounted), None),
                    (_, None) if is_builders(exchange, settings.asset()) => {
                        (Part::new(exchange, Stands::Builders), None)
                    }
                    (_, None) => (Part::new(exchange, Stands::Unlisted), None),
                    (_, Some(market)) => {
                        let feed = feeds.with(|feeds| {
                            let mut feeds = feeds.iter();
                            feeds.find(|(of, _)| *of == exchange).map(|(_, feed)| *feed)
                        });
                        match feed {
                            Some(feed) => {
                                feed.with(|state| part_of(exchange, market, state, &settings, now))
                            }
                            None => (Part::new(exchange, Stands::Loading), None),
                        }
                    }
                };
                parts.push(Part {
                    filling: venue.is_some_and(|venue| venue.filling),
                    ..part
                });
                stacks.extend(stack);
            }
            let mine = mine_of(known, settings.asset(), &stacks, reports);
            Shared::new(Shown {
                parts,
                map: Map {
                    range: settings.range(),
                    stacks,
                    mine,
                },
            })
        });
        // A pinned move is one of this coin's.
        let pin = signal(None::<Pin>);
        let asset = computed(move || settings.with(|settings| settings.asset().to_owned()));
        effect(move || {
            asset.get();
            untracked(|| pin.set(None));
        });

        // The books, followed while something is pinned.
        let finder = services.markets.finder();
        let listed = {
            let finder = finder.clone();
            computed(move || {
                if pin.with(Option::is_none) {
                    return Vec::new();
                }
                let wanted = wanted.get();
                let found = |(exchange, market): &Wanted| {
                    let base = || {
                        counted.with(|census| {
                            let venue = census.as_ref()?.0.venue(exchange)?;
                            let mut markets = venue.markets.iter();
                            let named = markets.find(|listed| listed.market == *market)?;
                            finder.held(exchange, &named.base)
                        })
                    };
                    let found = finder.held(exchange, market).or_else(base)?;
                    let key = stream_key(&found, DEPTH as u32)?;
                    Some((*exchange, key, MarketSelection::clone(&found)))
                };
                wanted.iter().filter_map(found).collect::<Vec<_>>()
            })
        };
        let feeds = BookFeeds::new(services.ferris.clone());
        {
            let feeds = feeds.clone();
            effect(move || {
                let listed = listed.get();
                untracked(|| {
                    let books = listed.iter().map(|(_, key, market)| (key.clone(), market));
                    feeds.follow_markets(books, DEPTH);
                });
                feeds.mark();
            });
        }
        // As far as what the pinned move sets off may go.
        {
            let feeds = feeds.clone();
            effect(move || {
                if let Some(pin) = pin.get() {
                    feeds.reach(past_a_move(pin.moved));
                    feeds.mark();
                }
            });
        }
        let books = signal(Shared::new(Vec::<(&'static str, Read)>::new()));
        scope.while_visible(move || {
            feeds.at_most_every(READ, move |read, failed| {
                let read = read.into_iter().zip(failed);
                let read = read.map(|(book, failed)| Read::of(book, failed));
                let exchanges = listed.with_untracked(|listed| {
                    let exchanges = listed.iter().map(|(exchange, ..)| *exchange);
                    exchanges.collect::<Vec<_>>()
                });
                books.try_set(Shared::new(exchanges.into_iter().zip(read).collect()));
            });
        });
        let pinned = computed(move || {
            let pin = pin.get()?;
            let effect = |stack: &Stack| {
                let price = stack.mark * (1.0 + pin.moved);
                let exits = &stack.side(pin.direction).exits;
                let run = |book: Book| cascade::run(pin.direction, exits, stack.mark, price, book);
                let is_listed =
                    listed.with(|listed| listed.iter().any(|(of, ..)| *of == stack.exchange));
                if POOLED.contains(&stack.exchange) {
                    return (stack.exchange, run(Book::Pool));
                }
                let made = books.with(|books| {
                    let mut books = books.0.iter();
                    match books.find(|(of, _)| *of == stack.exchange) {
                        // Its catalog has no such market.
                        _ if !is_listed && !finder.awaits(stack.exchange) => run(Book::Missing),
                        Some((_, read)) if is_listed => run(read.side(pin.direction)),
                        _ => run(Book::Waiting),
                    }
                });
                (stack.exchange, made)
            };
            let effects = shown.with(|shown| shown.0.map.stacks.iter().map(effect).collect());
            Some(Pinned { pin, effects })
        });
        let assets = computed(move || {
            counted.with(|census| {
                let census = census.as_ref();
                census.map_or_else(Vec::new, |census| {
                    settings.with(|settings| assets(&census.0, settings.venues()))
                })
            })
        });

        let offered = computed(move || {
            counted.with(|census| offered(census.as_ref().map(|census| &*census.0)))
        });

        Self {
            offered,
            assets,
            picking: signal(false),
            typed: signal(String::new()),
            shown,
            pin,
            pinned,
            census: standing,
            absent,
            _census: watch,
        }
    }

    /// Pins a move, or lets go of it when it is the one pinned.
    pub(super) fn press(&self, pin: Pin) {
        let held = self.pin.get_untracked();
        self.pin.set((held != Some(pin)).then_some(pin));
    }

    /// Lets go of what is pinned.
    pub(super) fn unpin(&self) {
        self.pin.set(None);
    }

    /// What is wrong with the census itself (tracked); nothing while all is
    /// well.
    pub(super) fn trouble(&self) -> Option<String> {
        if self.absent.get() {
            return Some(UNAVAILABLE.to_owned());
        }
        self.census
            .with(|standing| standing.warning(&WORDS, "wallets' positions"))
    }

    /// Whether the census came (tracked).
    pub(super) fn has_census(&self) -> bool {
        self.census.with(Standing::has_data)
    }
}
