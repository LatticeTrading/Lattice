//! The Funding Arb Finder's session ([`Arb`]): the statistics watches of
//! the exchanges its settings take in, what its pairs cost (the exchanges'
//! fees, the connected wallet's own on Hyperliquid, the best pairs' order
//! books), what they paid (each exchange's summary of settled rates, and the
//! picked pair's own by day), and the pairs its view shows (the widget's data,
//! described in the parent module).

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use nsh_core::{prelude::*, time::unix_ms};

use super::{
    calc::{
        Fee, Leg, Opportunity, Paid, Pair, Quote, Ranked, Slip, Terms, Window, asset_of, next_pair,
        opportunities, rank,
    },
    record::{Record, Records, Settles},
    settings::FundingArbSettings,
    slippage::{Books, Slippage, Trouble, Wanted},
};
use crate::{
    data::{
        DataServices, SessionScope,
        ferris::{
            Capabilities, Ferris, MarketSelection, MarketStatsScope, Product, StatsFieldName,
            StatsSnapshot,
            coin::{finds, is_name_of, unit_name},
            market_stats::{FieldState, StatsField, StatsMarket},
            stats_scopes,
            universe::{FeedSnap, is_dollar},
        },
        hyperliquid::Mids,
        markets::{Directory, Listed, MarketsLease},
        net::{ApiError, QueryState, Watch},
        portfolio,
    },
    exchanges, format,
    widgets::common::{
        Keyed, Shared,
        accounts::follow_all,
        funding_paid::{Summaries, Summary, follow_summaries, lacking, summaries_now, told},
        request::follow_while,
    },
};

/// Funding is a perpetual's: the only product asked for, unless the long leg
/// can be spot ([`spot_scopes`]).
pub(super) const PRODUCTS: [Product; 1] = [Product::Perp];
/// The fields asked for: what a pair is made by, what its two venues'
/// prices are compared by, and what each leg trades.
pub(in crate::widgets) const FIELDS: [StatsFieldName; 3] = [
    StatsFieldName::Funding,
    StatsFieldName::MarkPrice,
    StatsFieldName::Volume24h,
];
/// What is asked of spot markets: what they cost, and what they trade.
const SPOT_FIELDS: [StatsFieldName; 2] = [StatsFieldName::LastPrice, StatsFieldName::Volume24h];
/// How old Hyperliquid's mid prices may grow and still price its spot
/// markets, in milliseconds.
const MIDS_KEPT_MS: f64 = 60_000.0;
/// The pairs the table shows, at most: the best ones.
pub(super) const MAX_ROWS: usize = 100;
/// The pairs whose legs' books are read: the first as they rank.
pub(super) const MEASURED: usize = 25;
/// The most books those and the pairs taken in their place are read from.
const MOST_BOOKS: usize = 2 * MEASURED;
/// How many pairs are tried in place of an asset's best when a leg is too
/// thin.
const TRIES: usize = 2;
/// The exchange a connected wallet's own rates are read from, and the taker
/// rates everybody starts at there, in basis points: the wallet's share of
/// one is its share of every perpetual's, or every spot market's.
const HYPERLIQUID: &str = "hyperliquid";
const HYPERLIQUID_BASE_BPS: f64 = 4.5;
const HYPERLIQUID_SPOT_BASE_BPS: f64 = 7.0;

/// Where the widget stands with what it needs before any statistics.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Status {
    /// The capabilities have not answered yet.
    Loading,
    /// They could not be read, and why.
    Failed(String),
    /// No exchange serves funding statistics of its perpetuals.
    Unsupported,
    /// Fewer than two of the exchanges that do are taken in, or none where
    /// one is enough (spot and a perpetual): no pair.
    TooFew,
    Ready,
}

/// The exchanges the capabilities list, by whether a pair's leg can be on
/// them.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Venues {
    /// Those that serve the funding of all their perpetuals at once, in
    /// the capabilities' order.
    pub offered: Vec<String>,
    /// Those that do not: no leg is ever on them.
    pub unserved: Vec<String>,
    /// Those offered that say nothing of what their perpetuals trade: a
    /// least volume leaves all of them out.
    pub without_volume: Vec<String>,
}

impl Venues {
    /// How `capabilities`' exchanges stand, given their funding `scopes`.
    pub fn of(capabilities: &Capabilities, scopes: &[MarketStatsScope]) -> Self {
        let mut venues = Self::default();
        for scope in scopes {
            if !venues.offered.contains(&scope.exchange) {
                venues.offered.push(scope.exchange.clone());
            }
        }
        for exchange in &venues.offered {
            let says = scopes.iter().any(|scope| {
                scope.exchange == *exchange && scope.fields.contains(&StatsFieldName::Volume24h)
            });
            if !says {
                venues.without_volume.push(exchange.clone());
            }
        }
        for listed in &capabilities.exchanges {
            let id = listed.exchange.trim().to_ascii_lowercase();
            if !venues.offered.contains(&id) && !venues.unserved.contains(&id) {
                venues.unserved.push(id);
            }
        }
        venues
    }

    /// How many of those offered `excluded` leaves in.
    pub fn enabled(&self, excluded: &[String]) -> usize {
        self.offered
            .iter()
            .filter(|id| !excluded.contains(id))
            .count()
    }
}

/// The funding scopes of `capabilities`: every perpetual scope that serves
/// funding for all its markets at once, asking for [`FIELDS`].
pub(in crate::widgets) fn funding_scopes(capabilities: &Capabilities) -> Vec<MarketStatsScope> {
    stats_scopes(capabilities, &PRODUCTS, &FIELDS)
        .into_iter()
        .filter(|scope| scope.fields.contains(&StatsFieldName::Funding))
        .collect()
}

/// The scopes of `capabilities` a spot leg can come from: those that say
/// what their markets cost, and Hyperliquid's, whose prices are its own to
/// ask ([`Mids`]): the statistics do not take its mid prices for last ones.
pub(super) fn spot_scopes(capabilities: &Capabilities) -> Vec<MarketStatsScope> {
    stats_scopes(capabilities, &[Product::Spot], &SPOT_FIELDS)
        .into_iter()
        .filter(|scope| {
            scope.exchange == HYPERLIQUID || scope.fields.contains(&StatsFieldName::LastPrice)
        })
        .collect()
}

/// What the view shows of the statistics.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Board {
    /// The best pairs, the best net first: [`MAX_ROWS`] at most.
    pub rows: Vec<Opportunity>,
    /// How many more pairs there are than the rows show.
    pub more: usize,
    /// How many assets have no pair for what the settings leave out.
    pub left_out: usize,
    /// The picked asset's pair, among the rows or not.
    pub selected: Option<Opportunity>,
    /// The picked asset is one of those left out.
    pub selected_left_out: bool,
    /// How many perpetuals have usable funding.
    pub legs: usize,
    /// Some scope has neither statistics nor an error yet.
    pub waiting: bool,
    /// One line per scope whose latest request failed, and what of the costs
    /// the server does not say.
    pub messages: Vec<String>,
}

/// One scope the session polls, and its query's state.
#[derive(Clone)]
struct Feed {
    scope: Rc<MarketStatsScope>,
    state: ReadSignal<QueryState<StatsSnapshot>>,
}

impl PartialEq for Feed {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.scope, &other.scope) && self.state == other.state
    }
}

/// A feed's latest result: equal while the data and error are the same,
/// so a fetch merely starting does not make the pairs again.
struct Input {
    scope: Rc<MarketStatsScope>,
    snapshot: Option<Rc<StatsSnapshot>>,
    error: Option<ApiError>,
}

impl PartialEq for Input {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.scope, &other.scope)
            && match (&self.snapshot, &other.snapshot) {
                (Some(a), Some(b)) => Rc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
            && self.error == other.error
    }
}

/// One shared statistics watch per scope, by query key, with the scope it
/// was made for.
type Watches = Rc<Keyed<String, (Rc<MarketStatsScope>, Watch<StatsSnapshot>)>>;

/// A Funding Arb Finder's session state: its data leases and what its view
/// shows (its watches live in the effects `new` starts).
pub(crate) struct Arb {
    /// Held so the capabilities stay watched, and refreshed, for as long as
    /// the session lives.
    _discovery: Watch<Capabilities>,
    /// Held so the catalogs a leg's market is found in stay asked for.
    _directory: MarketsLease,
    /// Every market on offer: where a leg's market is found.
    listing: Memo<Shared<Directory>>,
    /// The exchanges by whether a leg can be on them; `None` until the
    /// capabilities are known.
    pub(super) venues: Signal<Option<Rc<Venues>>>,
    /// Where the widget stands before any statistics.
    pub(super) status: Memo<Status>,
    /// The pairs, updated while the widget is visible.
    pub(super) board: Signal<Shared<Board>>,
    /// What each exchange taken in has paid.
    summaries: Summaries,
    /// What the picked pair paid by day, updated while the widget is visible.
    pub(super) record: Signal<Record>,
}

impl Arb {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<FundingArbSettings>,
    ) -> Self {
        let ferris = services.ferris.clone();
        let discovery = ferris.watch_capabilities();
        let found = discovery.state();
        let markets = services.markets.clone();
        let directory = markets.lease();
        let listing = directory.directory();
        let feeds = signal(Vec::<Feed>::new());
        let venues = signal(None::<Rc<Venues>>);
        let excluded = computed(move || settings.with(|settings| settings.excluded().to_vec()));
        let spots = computed(move || settings.with(|settings| settings.pairs().spots()));
        follow_venues(scope, ferris.clone(), found, excluded, spots, feeds, venues);
        let priced = computed(move || {
            spots.get() && excluded.with(|excluded| !excluded.iter().any(|id| id == HYPERLIQUID))
        });
        let hyperliquid = services.hyperliquid.clone();
        let mids = follow_while(scope, priced, move || {
            hyperliquid.queries().watch(hyperliquid.mids_query())
        });
        let own_share = follow_own_share(scope, services);
        let slippage = Rc::new(Slippage::new());
        let paid_shows = computed(move || settings.with(FundingArbSettings::wants_paid));
        let taken_in = computed(move || {
            let offered = venues
                .get()
                .map_or_else(Vec::new, |venues| venues.offered.clone());
            let left_out = excluded.get();
            let taken = offered.into_iter().filter(|id| !left_out.contains(id));
            taken.collect::<Vec<_>>()
        });
        let summaries = follow_summaries(scope, ferris.clone(), paid_shows, taken_in);

        let status = computed(move || {
            let pending = found.with(|state| match (&state.data, &state.error) {
                (None, None) => Some(Status::Loading),
                (None, Some(error)) => Some(Status::Failed(error.message.clone())),
                _ => None,
            });
            if let Some(pending) = pending {
                return pending;
            }
            let enabled = venues.with(|venues| {
                venues.as_ref().map(|venues| {
                    let enabled = excluded.with(|excluded| venues.enabled(excluded));
                    (venues.offered.len(), enabled)
                })
            });
            match enabled {
                Some((0, _)) => Status::Unsupported,
                Some((_, enabled)) if enabled < if spots.get() { 1 } else { 2 } => Status::TooFew,
                _ => Status::Ready,
            }
        });

        let board = signal(Shared::new(Board::default()));
        let picked = computed(move || {
            board.with(|board| {
                let pair = board.0.selected.as_ref()?;
                Some([&pair.long, &pair.short].map(Settles::of))
            })
        });
        let records = Records::follow(scope, ferris.clone(), found, picked);
        let record = signal(Record::Loading);
        scope.while_visible(move || {
            let shown = records.clone();
            effect(move || {
                // Those of the pair picked now.
                picked.with(|_| ());
                shown.show(true);
            });
            let hidden = records.clone();
            cleanup(move || hidden.show(false));
            let records = records.clone();
            effect(move || {
                let next = records.read();
                if record.with_untracked(|record| *record != next) {
                    record.set(next);
                }
            });
            let markets = markets.clone();
            let wanted = signal(Vec::<Wanted>::new());
            slippage.follow(scope, ferris.clone(), listing, wanted);
            let books = slippage.books;
            let inputs = computed(move || {
                feeds.with(|feeds| {
                    feeds
                        .iter()
                        .map(|feed| {
                            feed.state.with(|state| Input {
                                scope: feed.scope.clone(),
                                snapshot: state.data.clone(),
                                error: state.error.clone(),
                            })
                        })
                        .collect::<Vec<_>>()
                })
            });
            // What the pairs are made by, besides the statistics.
            let shaped = computed(move || {
                settings.with(|settings| {
                    (
                        settings.terms(),
                        settings.assets().to_vec(),
                        settings.selected().map(str::to_owned),
                    )
                })
            });
            effect(move || {
                let snaps: Vec<FeedSnap> = inputs.with(|inputs| {
                    inputs
                        .iter()
                        .map(|input| {
                            FeedSnap::new(
                                input.scope.clone(),
                                input.snapshot.clone(),
                                input.error.clone(),
                            )
                        })
                        .collect()
                });
                let past = summaries_now(summaries);
                let now = unix_ms();
                let mids = mids.get().and_then(|state| {
                    state.with(|state| {
                        let read = state.updated_at_ms?;
                        state.data.clone().filter(|_| now - read < MIDS_KEPT_MS)
                    })
                });
                let (next, asks) = shaped.with(|(terms, assets, selected)| {
                    listing.with(|listing| {
                        books.with(|books| {
                            let costs = Costs {
                                listing: &|exchange, id| listing_of(&listing.0, exchange, id),
                                own_share: own_share.get(),
                                mid: &|id| mid_of(&listing.0, mids.as_deref()?, id),
                                books: &books.0,
                                paid: &|exchange, id| paid_of(&past, exchange, id),
                            };
                            let selected = selected.as_deref();
                            board_of(&snaps, now, terms, assets, selected, &costs)
                        })
                    })
                });
                // Its books are asked for again only when the pairs change,
                // not each time their rates do.
                if wanted.with_untracked(|wanted| *wanted != asks) {
                    wanted.set(asks);
                }
                // A leg read out that the catalogs do not list has no market
                // to link: it may be newer than its exchange's.
                untracked(|| {
                    for leg in next
                        .selected
                        .iter()
                        .flat_map(|pair| [&pair.long, &pair.short])
                    {
                        if listing.with(|listing| {
                            listing.0.market(&leg.exchange, &leg.market_id).is_none()
                        }) {
                            markets.seek(&leg.exchange);
                        }
                    }
                });
                // Only what changed: a refresh that brings the same rates
                // sets nothing.
                if board.with_untracked(|board| *board.0 != next) {
                    board.set(Shared::new(next));
                }
            });
        });

        Self {
            _discovery: discovery,
            _directory: directory,
            listing,
            venues,
            status,
            board,
            summaries,
            record,
        }
    }

    /// What a cell of what `pair` paid over `window` says on hover (tracked):
    /// how it came to be, or why there is none.
    pub(super) fn paid_hint(&self, pair: &Opportunity, window: Window) -> String {
        paid_hint(pair, window, &summaries_now(self.summaries), unix_ms())
    }

    /// The market `leg` names, as the app's market directory lists it
    /// (tracked): what a leg is shown as, and what linking it would send.
    /// None until its exchange's catalog has arrived.
    pub(super) fn market(&self, leg: &Leg) -> Option<Rc<MarketSelection>> {
        self.listing.with(|directory| {
            directory
                .0
                .market(&leg.exchange, &leg.market_id)
                .map(|market| Rc::new(market.selection.clone()))
        })
    }
}

impl Leg {
    /// Its market, as what is asked of one names it.
    pub(super) fn wanted(&self) -> Wanted {
        Wanted {
            exchange: self.exchange.clone(),
            market_id: self.market_id.clone(),
        }
    }
}

/// What the market `id` of `exchange` paid, by the summaries `past`.
fn paid_of(past: &[(String, Summary)], exchange: &str, id: &str) -> Paid {
    let summary = past.iter().find(|(of, _)| of == exchange);
    let settled = summary.and_then(|(_, summary)| summary.data.as_ref()?.markets.get(id));
    settled.map_or([None; 2], |settled| [settled.paid[0], settled.paid[1]])
}

/// [`Arb::paid_hint`] by the summaries `past`, as of `now`.
pub(super) fn paid_hint(
    pair: &Opportunity,
    window: Window,
    past: &[(String, Summary)],
    now: f64,
) -> String {
    let days = window.days();
    let legs = [("Short", &pair.short), ("Long", &pair.long)].map(|(side, leg)| {
        let name = exchanges::display_name(&leg.exchange);
        let summary = past.iter().find(|(of, _)| *of == leg.exchange);
        let summary = summary.map(|(_, summary)| summary);
        if leg.is_spot() {
            return format!("{side} on {name}: spot, which pays no funding.");
        }
        let says = match told(&leg.exchange, &leg.market_id, summary) {
            Err(why) => why,
            Ok(told) => match told.settled.paid[window as usize] {
                Some(paid) => format!("{}.{}", points(paid), told.note),
                None => format!("{}{}", lacking(told.settled, days, now), told.fetching),
            },
        };
        format!("{side} on {name}: {says}")
    });
    let whole = match pair.paid[window as usize] {
        Some(paid) => format!(
            "Holding the pair for the last {days} days paid {} of one leg, before costs: the \
             short's settled rates less the long's.",
            points(paid)
        ),
        None => format!("What the pair paid over {days} days is not known."),
    };
    format!("{whole}\n{}", legs.join("\n"))
}

/// `+1.068%`: settled rates added up, to a tenth of a basis point.
fn points(percent: f64) -> String {
    let sign = if percent > 0.0 { "+" } else { "" };
    format!("{sign}{}%", format::grouped(percent, 3))
}

/// Keeps one statistics watch per funding scope of the exchanges the
/// settings take in, and per spot scope of theirs while the long leg can be
/// `spots`, and `feeds` listing them: an exchange left out is not
/// polled, a scope no longer needed is let go (the shared query keeps its
/// value for a while, so taking it in again soon is instant), and a kept
/// scope keeps its watch and its data. `venues` says which exchanges serve
/// funding at all. Runs under the session, so the watches live as long as
/// it does.
fn follow_venues(
    session: SessionScope,
    ferris: Ferris,
    discovery: ReadSignal<QueryState<Capabilities>>,
    excluded: Memo<Vec<String>>,
    spots: Memo<bool>,
    feeds: Signal<Vec<Feed>>,
    venues: Signal<Option<Rc<Venues>>>,
) {
    let watches: Watches = Rc::default();
    type Followed = (Rc<Capabilities>, Vec<String>, bool);
    let followed: RefCell<Option<Followed>> = RefCell::new(None);
    effect(move || {
        let Some(capabilities) = discovery.with(|state| state.data.clone()) else {
            return;
        };
        let (left_out, spots) = (excluded.get(), spots.get());
        // The capabilities are refetched every few minutes; the same
        // document and the same exchanges change nothing.
        let same = followed
            .borrow()
            .as_ref()
            .is_some_and(|(document, excluded, had)| {
                Rc::ptr_eq(document, &capabilities) && *excluded == left_out && *had == spots
            });
        if same {
            return;
        }
        *followed.borrow_mut() = Some((capabilities.clone(), left_out.clone(), spots));
        untracked(|| {
            let scopes = funding_scopes(&capabilities);
            let listed = Venues::of(&capabilities, &scopes);
            if venues.with_untracked(|held| held.as_deref() != Some(&listed)) {
                venues.set(Some(Rc::new(listed)));
            }
            let spot = spots.then(|| spot_scopes(&capabilities));
            let polled = scopes
                .into_iter()
                .chain(spot.into_iter().flatten())
                .filter(|scope| !left_out.contains(&scope.exchange));
            // A kept scope keeps its watch unless its cadence changed (the
            // new watch is made before the old one goes, so the value stays
            // cached between them).
            watches.follow(
                polled.map(|scope| (scope.key.clone(), Rc::new(scope))),
                |(held, _), scope| {
                    let same = held.capability.poll_interval == scope.capability.poll_interval;
                    if same {
                        *held = scope.clone();
                    }
                    same
                },
                |scope| {
                    let watch =
                        session.run(|| ferris.queries().watch(ferris.market_stats_query(scope)));
                    (scope.clone(), watch)
                },
            );
            feeds.set(watches.with(|held| {
                held.iter()
                    .map(|(_, (scope, watch))| Feed {
                        scope: scope.clone(),
                        state: watch.state(),
                    })
                    .collect()
            }));
        });
    });
}

/// What the connected wallet's account pays on Hyperliquid of the taker rates
/// everybody starts at (`0.8`: four fifths), while a wallet is connected and
/// its rates have arrived. Each product has a tier of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct OwnShare {
    pub perp: Option<f64>,
    pub spot: Option<f64>,
}

impl OwnShare {
    /// By the account's own taker rates, as fractions of what is traded.
    pub fn of(fees: &portfolio::Fees) -> Self {
        Self {
            perp: share(fees.taker, HYPERLIQUID_BASE_BPS),
            spot: share(fees.spot_taker, HYPERLIQUID_SPOT_BASE_BPS),
        }
    }
}

fn follow_own_share(session: SessionScope, services: &DataServices) -> Memo<OwnShare> {
    let wallet = services.wallet.clone();
    let accounts = computed(move || {
        let account = wallet.account().map(|account| portfolio::Account {
            venue: HYPERLIQUID.to_owned(),
            address: account.address_text(),
        });
        account.into_iter().collect::<Vec<_>>()
    });
    let portfolio = services.portfolio.clone();
    let fees = follow_all(session, accounts, move |account| {
        portfolio.watch_fees(account)
    });
    computed(move || {
        let arrived = fees.arrived().unwrap_or_default();
        arrived
            .first()
            .map_or_else(OwnShare::default, |(_, fees)| OwnShare::of(fees))
    })
}

/// `taker`, a fraction of what is traded, as a share of `base_bps`; none for
/// what is no rate to pay.
fn share(taker: Option<f64>, base_bps: f64) -> Option<f64> {
    let share = taker? * 10_000.0 / base_bps;
    (share.is_finite() && share > 0.0).then_some(share)
}

/// What Hyperliquid's spot market `id` trades at, by its `mids`: they name it
/// by its number, or the few that have none by their pair.
fn mid_of(directory: &Directory, mids: &Mids, id: &str) -> Option<f64> {
    let market = &directory.market(HYPERLIQUID, id)?.selection;
    let number = market.exchange_market_id.as_deref();
    number
        .and_then(|number| mids.of(number))
        .or_else(|| mids.of(&market.symbol))
}

/// What the catalogs say of a market's fee.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Listing {
    /// Its exchange's catalog has not arrived.
    Loading,
    /// The catalog does not list it.
    Missing,
    /// It is listed by a server that says nothing of fees.
    Unsaid,
    /// It is listed, its taker rate in basis points when the exchange's is
    /// known.
    Taker(Option<f64>),
}

/// What `directory` says of the fee of `exchange`'s market `id`.
fn listing_of(directory: &Directory, exchange: &str, id: &str) -> Listing {
    if let Some(market) = directory.market(exchange, id) {
        return market
            .fees
            .map_or(Listing::Unsaid, |fees| Listing::Taker(fees.taker_bps));
    }
    let of_exchange = |listed: &&Listed| listed.exchange == exchange;
    match directory.exchanges.iter().find(of_exchange) {
        Some(listed) if !listed.loading => Listing::Missing,
        None if !directory.loading() => Listing::Missing,
        _ => Listing::Loading,
    }
}

/// What pairs are costed from, besides the statistics.
pub(super) struct Costs<'a> {
    pub listing: &'a dyn Fn(&str, &str) -> Listing,
    /// The connected wallet's share of Hyperliquid's base rates.
    pub own_share: OwnShare,
    /// What a spot market of Hyperliquid's trades at, by its catalog id.
    pub mid: &'a dyn Fn(&str) -> Option<f64>,
    pub books: &'a Books,
    /// What each market settled added up, by its exchange and its catalog id.
    pub paid: &'a dyn Fn(&str, &str) -> Paid,
}

impl Costs<'_> {
    fn fee(&self, exchange: &str, market: &StatsMarket) -> Fee {
        let share = match market.product {
            Product::Spot => self.own_share.spot,
            _ => self.own_share.perp,
        };
        match ((self.listing)(exchange, &market.market_id), share) {
            (Listing::Loading, _) => Fee::Loading,
            (Listing::Missing, _) => Fee::Unlisted,
            (Listing::Unsaid | Listing::Taker(None), _) => Fee::Unknown,
            (Listing::Taker(Some(bps)), Some(share)) if exchange == HYPERLIQUID => Fee::Taker {
                bps: bps * share,
                own: true,
            },
            (Listing::Taker(Some(bps)), _) => Fee::Taker { bps, own: false },
        }
    }

    /// What a leg on `quote` loses to its book; `asked`: the pair is one of
    /// those whose books are read.
    fn slip(&self, quote: &Quote<'_>, terms: &Terms, asked: bool, now: f64) -> Slip {
        match quote.fee {
            // No request can name it.
            Fee::Loading if asked => Slip::Loading,
            Fee::Unlisted => Slip::NoBook("the exchange's catalog does not list it yet".into()),
            _ => {
                let (exchange, id) = (quote.exchange, quote.market_id);
                self.books.slip(exchange, id, terms.size_usd, asked, now)
            }
        }
    }
}

/// A decimal the API sent, as a number; none when it is not one.
fn number(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|n| n.is_finite())
}

/// The spot `market`'s quote as of `now`, from the feed `snap`: what it last
/// traded at, or on Hyperliquid the middle of its book.
fn spot_quote<'a>(
    snap: &'a FeedSnap,
    market: &'a StatsMarket,
    now: f64,
    costs: &Costs<'_>,
) -> Quote<'a> {
    let exchange = snap.scope.exchange.as_str();
    let field = market.fields.last_price.as_ref();
    let state = snap.effective(market, StatsFieldName::LastPrice, now);
    let last = field
        .filter(|_| matches!(state, FieldState::Available | FieldState::Stale))
        .and_then(|field| number(field.value.as_ref()?.amount.as_str()));
    let mid = || {
        (exchange == HYPERLIQUID)
            .then(|| (costs.mid)(&market.market_id))
            .flatten()
    };
    Quote {
        exchange,
        market_id: &market.market_id,
        symbol: &market.symbol,
        base: name_of(&snap.scope.exchange, market),
        annualized: None,
        apr: 0.0,
        mark: last.or_else(mid).filter(|price| *price > 0.0),
        interval_ms: None,
        stale: state == FieldState::Stale,
        in_dollars: is_dollar(&market.quote),
        volume: snap.dollar_volume(market, now),
        fee: costs.fee(exchange, market),
        // Spot settles nothing: what the pair paid is the short leg's.
        paid: [Some(0.0); 2],
    }
}

/// What the pairs of `exchange`'s `market` are grouped by.
fn name_of<'a>(exchange: &str, market: &'a StatsMarket) -> &'a str {
    let native = market.exchange_market_id.as_deref();
    unit_name(exchange, native, &market.base, market.asset_class)
}

/// `market`'s quote as of `now`, from the feed `snap`: its funding a year
/// while that is available or stale and the API restates it (the Funding
/// Rates' rule for its 1Y column, and the same figure), with its mark price
/// when it has one.
fn quote_of<'a>(
    snap: &'a FeedSnap,
    market: &'a StatsMarket,
    now: f64,
    costs: &Costs<'_>,
) -> Option<Quote<'a>> {
    let field = market.fields.funding.as_ref()?;
    let state = snap.effective(market, StatsFieldName::Funding, now);
    if !matches!(state, FieldState::Available | FieldState::Stale) {
        return None;
    }
    let funding = field.value.as_ref()?;
    let annualized = funding.equivalents.as_ref()?.annualized_percent.as_ref()?;
    let apr = number(annualized.as_str())?;
    let mark = market
        .fields
        .mark_price
        .as_ref()
        .and_then(StatsField::usable)
        .and_then(|price| number(price.amount.as_str()))
        .filter(|price| *price > 0.0);
    Some(Quote {
        exchange: &snap.scope.exchange,
        market_id: &market.market_id,
        symbol: &market.symbol,
        base: name_of(&snap.scope.exchange, market),
        annualized: Some(annualized),
        apr,
        mark,
        interval_ms: funding.payment_interval_ms,
        stale: state == FieldState::Stale,
        in_dollars: is_dollar(&market.quote),
        volume: snap.dollar_volume(market, now),
        fee: costs.fee(&snap.scope.exchange, market),
        paid: (costs.paid)(&snap.scope.exchange, &market.market_id),
    })
}

/// Every active perpetual of `snaps` with usable funding as of `now`, and
/// every spot market where those are asked for, each once (an exchange's last listing of a market wins), of `assets` alone
/// when it names any.
pub(super) fn quotes_of<'a>(
    snaps: &'a [FeedSnap],
    now: f64,
    assets: &[String],
    costs: &Costs<'_>,
) -> Vec<Quote<'a>> {
    let mut quotes: Vec<Quote<'a>> = Vec::new();
    let mut seen: HashMap<(&str, &str), usize> = HashMap::new();
    for snap in snaps {
        let Some(snapshot) = &snap.snapshot else {
            continue;
        };
        for market in &snapshot.markets {
            if !market.active || market.product != snap.scope.partition.product {
                continue;
            }
            let asset = asset_of(name_of(&snap.scope.exchange, market));
            if !assets.is_empty() && !assets.iter().any(|named| finds(named, &asset)) {
                continue;
            }
            let quote = match market.product {
                Product::Spot => Some(spot_quote(snap, market, now, costs)),
                _ => quote_of(snap, market, now, costs),
            };
            let Some(quote) = quote else {
                continue;
            };
            let key = (snap.scope.exchange.as_str(), market.market_id.as_str());
            match seen.get(&key) {
                Some(&at) => quotes[at] = quote,
                None => {
                    seen.insert(key, quotes.len());
                    quotes.push(quote);
                }
            }
        }
    }
    quotes
}

/// What `pair`'s legs lose to their books. Those are added to the `wanted`
/// ones, where the pair is to be read and they do not become too many.
fn slips_of(
    pair: &Pair<'_>,
    terms: &Terms,
    costs: &Costs<'_>,
    wanted: Option<&mut Vec<Wanted>>,
    now: f64,
) -> [Slip; 2] {
    let legs = [&pair.long, &pair.short];
    let asked = wanted.is_some_and(|wanted| {
        let mut books: Vec<Wanted> = legs
            .iter()
            .filter(|leg| !matches!(leg.fee, Fee::Loading | Fee::Unlisted))
            .map(|leg| Wanted {
                exchange: leg.exchange.to_owned(),
                market_id: leg.market_id.to_owned(),
            })
            .collect();
        books.retain(|book| !wanted.contains(book));
        let fits = wanted.len() + books.len() <= MOST_BOOKS;
        if fits {
            wanted.append(&mut books);
        }
        fits
    });
    legs.map(|leg| costs.slip(leg, terms, asked, now))
}

/// What the view shows of `snaps` as of `now`: the pairs of `assets` (or of
/// every asset) that `terms` let through, after what `costs` says they cost,
/// and the pair of the asset `selected`. With it the markets whose books are
/// to be read: both legs of the first [`MEASURED`] pairs whose fees are known,
/// and of those taken in place of one that is too thin, while they are no more
/// than [`MOST_BOOKS`].
pub(super) fn board_of(
    snaps: &[FeedSnap],
    now: f64,
    terms: &Terms,
    assets: &[String],
    selected: Option<&str>,
    costs: &Costs<'_>,
) -> (Board, Vec<Wanted>) {
    let quotes = quotes_of(snaps, now, assets, costs);
    let mut found = opportunities(&quotes, terms);
    // The table is cut here, not once ranked: a pair whose size turns out not
    // to fit is last of those shown, not gone without a word.
    let shown = found.pairs.len().min(MAX_ROWS);
    let rest = found.pairs.split_off(shown);
    let more = rest.len();
    let mut wanted: Vec<Wanted> = Vec::new();
    let mut slips = Vec::with_capacity(shown);
    // They come in the order they rank.
    let mut place = 0;
    for pair in &mut found.pairs {
        let asked = pair.after_fees.is_some() && place < MEASURED;
        place += usize::from(pair.after_fees.is_some());
        let mut read = slips_of(pair, terms, costs, asked.then_some(&mut wanted), now);
        // The books of the legs passed over stay wanted: what says that they
        // are too thin must not run out.
        for _ in 0..TRIES {
            let Some(next) = next_pair(pair, &read, &quotes, terms) else {
                break;
            };
            *pair = next;
            read = slips_of(pair, terms, costs, asked.then_some(&mut wanted), now);
        }
        slips.push(read);
    }
    let mut slips = slips.into_iter();
    let ranked = rank(found.pairs, terms, |_| {
        slips.next().expect("one for each pair, in their order")
    });
    // In an order of their own, so the same pairs ranked anew are the same
    // request.
    wanted.sort_unstable();
    let of_picked = |pair: &Pair<'_>| selected.is_some_and(|asset| is_name_of(asset, &pair.asset));
    let picked = match ranked.iter().find(|row| of_picked(&row.pair)) {
        Some(row) => Some(row.keep()),
        None => {
            let rest = rest.into_iter().filter(of_picked).collect();
            let row = rank(rest, terms, |pair| slips_of(pair, terms, costs, None, now));
            row.first().map(Ranked::keep)
        }
    };
    let answering = || snaps.iter().filter(|snap| !snap.absent());
    let messages = answering()
        .filter_map(|snap| {
            let error = snap.error.as_ref()?;
            Some(format!("{}: {}", snap.label, error.message))
        })
        .chain(unsaid(&quotes, terms, costs, &wanted))
        .collect();
    let board = Board {
        rows: ranked.iter().map(Ranked::keep).collect(),
        more,
        left_out: found.left_out.len(),
        selected: picked,
        selected_left_out: selected
            .is_some_and(|asset| found.left_out.iter().any(|left| is_name_of(asset, left))),
        legs: quotes
            .iter()
            .filter(|quote| quote.annualized.is_some())
            .count(),
        waiting: answering().any(|snap| snap.snapshot.is_none() && snap.error.is_none()),
        messages,
    };
    (board, wanted)
}

/// What the server does not say of the costs of `quotes`' pairs, the books of
/// the markets `wanted` among them: a line each.
fn unsaid(
    quotes: &[Quote<'_>],
    terms: &Terms,
    costs: &Costs<'_>,
    wanted: &[Wanted],
) -> Vec<String> {
    let mut lines = Vec::new();
    let mut listed = quotes
        .iter()
        .map(|quote| (costs.listing)(quote.exchange, quote.market_id))
        .filter(|listing| matches!(listing, Listing::Unsaid | Listing::Taker(_)))
        .peekable();
    if terms.own_fee_bps.is_none()
        && listed.peek().is_some()
        && listed.all(|listing| listing == Listing::Unsaid)
    {
        lines.push(
            "Lattice's backend does not say the exchanges' fees yet, so no cost is known. The \
             settings take a total of your own."
                .to_owned(),
        );
    }
    let mut failed: Vec<(&str, Vec<&str>)> = Vec::new();
    for (exchange, trouble) in costs.books.troubles() {
        match trouble {
            Trouble::Unserved => {
                lines.push(
                    "Lattice's backend cannot measure slippage yet: costs are fees alone (+)."
                        .to_owned(),
                );
                return lines;
            }
            // One nothing is asked of any more is no trouble.
            Trouble::Failed(_) if !wanted.iter().any(|market| market.exchange == exchange) => {}
            Trouble::Failed(error) => {
                let name = exchanges::display_name(exchange);
                match failed.iter_mut().find(|(why, _)| why == error) {
                    Some((_, names)) => names.push(name),
                    None => failed.push((error, vec![name])),
                }
            }
        }
    }
    for (error, names) in failed {
        lines.push(format!(
            "Could not read the order books of {} ({error}): costs marked + are fees alone.",
            names.join(", ")
        ));
    }
    lines
}
