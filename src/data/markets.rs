//! The app's markets: every market of every exchange Ferris lists, kept
//! once for whatever offers markets (the Everything Bar's search, the
//! market picker), and how much each trades, for whatever ranks them (the
//! old app's `MarketUniverseService` and `MarketSymbolService`).
//!
//! - The [`Directory`]: the capabilities say which exchanges list markets
//!   and which catalog scopes to ask for ([`catalog_scopes`]); each scope is
//!   a shared catalog query, kept while the directory is leased
//!   ([`Ferris::resting_catalog_query`]: asked again rarely) and refreshed
//!   every minute while something offers markets to pick
//!   ([`MarketsLease::offer`], [`Ferris::catalog_query`]). Whoever begins to
//!   offer them shows the ones held at once, and has any older than a
//!   minute asked again. Exchanges appear as their catalogs arrive, in the
//!   old app's order; one that fails says so and keeps the markets it had.
//!   Whoever comes by a market the directory does not list yet (statistics
//!   are polled far more often) has its exchange asked again
//!   ([`Markets::seek`]).
//!   Who shows nothing of it yet holds it without hurry
//!   ([`Markets::lease_later`]): its catalogs are then asked for once the
//!   app has started.
//! - The [`Volumes`]: each perpetual's estimated 24h USD volume, from the
//!   statistics of every perpetual scope ([`stats_scopes`], the queries the
//!   Market Screener polls, so a screener in the workspace shares them)
//!   through a [`Universe`]. They are polled only while something ranks
//!   ([`MarketsLease::rank`]): the statistics are large. Until an
//!   exchange's have answered, its markets rank as they last did, this run
//!   or the one before ([`Remembered`]); one never ranked before is awaited
//!   ([`Volumes::awaits`]).
//! - What a market's catalog calls it, for a selection that does not say
//!   ([`Directory::market_id`]).
//! - A [`Search`]: what a search of the directory lists, in an order that
//!   never changes under the user's hand.
//!
//! [`Markets::lease`] is a consumer's hold on the directory. The first lease
//! starts it, under the data services' owner, so what it watches never
//! belongs to whichever view asked first; while nothing leases it, it asks
//! for no catalogs (the query hub keeps their values ten minutes, so the
//! next lease starts from them). The shell's Everything Bar leases it for
//! as long as the app runs, which is what keeps the search and every market
//! picker instant.

mod market_id;

use std::{
    cell::{OnceCell, RefCell},
    cmp::Ordering,
    collections::{BTreeMap, HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use nsh_core::{prelude::*, time::unix_ms};

use super::{
    Keyed, Shared,
    ferris::{
        Capabilities, Catalog, CatalogMarket, CatalogScope, Ferris, MarketStatsScope, Product,
        StatsFieldName, StatsSnapshot, SymbolQuery, VENUES, Venue, catalog, catalog_scopes,
        merge_catalogs, stats_scopes,
        universe::{FeedSnap, Universe},
    },
    net::{ApiError, Consumer, QueryState, Watch},
};
use crate::storage;
pub use market_id::MarketId;

/// Who the directory's requests are for, as the connection panel names it:
/// the directory is no widget, and outlives whichever view leased it first.
const DIRECTORY: Consumer = Consumer::Part("Market directory");

/// One exchange of the [`Directory`].
pub struct Listed {
    /// The exchange id, lower case.
    pub exchange: String,
    /// Its markets, each once, in list order; none until a catalog of it
    /// arrives.
    pub markets: Vec<Rc<CatalogMarket>>,
    /// A catalog of it has not answered yet.
    pub loading: bool,
    /// Why a catalog of it could not load, while that catalog has no
    /// markets to show.
    pub error: Option<ApiError>,
}

/// Every market on offer, from what has arrived.
#[derive(Default)]
pub struct Directory {
    /// What each exchange supports; `None` until it is known.
    pub capabilities: Option<Rc<Capabilities>>,
    /// Why the capabilities could not load, while there are none.
    pub error: Option<ApiError>,
    /// Every exchange that lists markets, in the old app's order.
    pub exchanges: Vec<Listed>,
}

impl Directory {
    fn of(capabilities: Option<Rc<Capabilities>>, error: Option<ApiError>, got: &[Got]) -> Self {
        if capabilities.is_none() {
            return Self {
                error,
                ..Self::default()
            };
        }
        let mut ids: Vec<&str> = got.iter().map(|got| got.exchange.as_str()).collect();
        ids.sort_by_key(|id| rank(id));
        ids.dedup();
        let exchanges = ids
            .into_iter()
            .map(|id| {
                let scopes: Vec<&Got> = got.iter().filter(|got| got.exchange == id).collect();
                Listed {
                    exchange: id.to_owned(),
                    loading: scopes
                        .iter()
                        .any(|got| got.data.is_none() && got.error.is_none()),
                    error: scopes
                        .iter()
                        .find(|got| got.data.is_none())
                        .and_then(|got| got.error.clone()),
                    markets: merge_catalogs(
                        scopes
                            .iter()
                            .filter_map(|got| got.data.as_ref())
                            .map(|catalog| &catalog.markets),
                    ),
                }
            })
            .collect();
        Self {
            capabilities,
            error: None,
            exchanges,
        }
    }

    /// Something has not answered yet: the capabilities, or a catalog.
    pub fn loading(&self) -> bool {
        match &self.capabilities {
            None => self.error.is_none(),
            Some(_) => self.exchanges.iter().any(|listed| listed.loading),
        }
    }

    /// The market of `exchange` the catalog gave the id `market_id`, once its
    /// catalog has arrived.
    pub fn market(&self, exchange: &str, market_id: &str) -> Option<&Rc<CatalogMarket>> {
        self.exchanges
            .iter()
            .filter(|listed| listed.exchange == exchange)
            .flat_map(|listed| &listed.markets)
            .find(|market| market.selection.market_id.as_deref() == Some(market_id))
    }

    /// No market has arrived.
    pub fn is_empty(&self) -> bool {
        self.exchanges
            .iter()
            .all(|listed| listed.markets.is_empty())
    }

    /// What a search for `typed` lists, best first (the old app's
    /// `searchMarketUniverse`, which ranked matches by volume alone; here
    /// how well a market matches comes first):
    ///
    /// - Nothing typed: each exchange's [`TOP_PER_EXCHANGE`] most traded
    ///   markets, the most traded of them all first. An exchange whose
    ///   volumes are still on their way ([`Volumes::awaits`]) is left out
    ///   until they arrive, rather than listed by name and then reshuffled.
    /// - Else every market whose pair matches ([`SymbolQuery`]: case and
    ///   punctuation ignored) or whose exchange's name contains what was
    ///   typed: the whole pair first, then pairs starting with it, then
    ///   pairs containing it, then the exchange's other markets; within
    ///   each, the most traded first.
    /// - Several words that match nothing that way are an exchange and a
    ///   pair (`hyperliquid btc`): words that start an exchange's id or
    ///   name pick the exchanges, the others together are the pair.
    ///
    /// A market `volumes` has no estimate for (spot, dated futures, one
    /// that was not among its exchange's most traded when they were last
    /// saved, or every market while none is known) comes after those it has
    /// one for, in list order.
    pub fn search(&self, volumes: &Volumes, typed: &str) -> Vec<Rc<CatalogMarket>> {
        let query = SymbolQuery::new(typed);
        let mut at = 0_usize;
        let mut hit = |market, tier| {
            at += 1;
            Hit {
                market,
                tier,
                volume: volumes.of_market(market),
                at,
            }
        };
        let mut hits = Vec::new();
        if query.is_empty() {
            for listed in &self.exchanges {
                if volumes.awaits(&listed.exchange) {
                    continue;
                }
                let mut top: Vec<Hit<'_>> =
                    listed.markets.iter().map(|market| hit(market, 0)).collect();
                top.sort_by(Hit::order);
                top.truncate(TOP_PER_EXCHANGE);
                hits.extend(top);
            }
        } else {
            let typed = typed.trim().to_lowercase();
            for listed in &self.exchanges {
                let named = exchange_name(&listed.exchange)
                    .to_lowercase()
                    .contains(&typed);
                for market in &listed.markets {
                    let tier = pair_tier(&query, market).max(u8::from(named));
                    if tier > 0 {
                        hits.push(hit(market, tier));
                    }
                }
            }
            if hits.is_empty() {
                let (exchanges, pair) = self.worded(&typed);
                let query = SymbolQuery::new(&pair);
                for listed in &self.exchanges {
                    if !exchanges.contains(&listed.exchange.as_str()) {
                        continue;
                    }
                    for market in &listed.markets {
                        let tier = if query.is_empty() {
                            1
                        } else {
                            pair_tier(&query, market)
                        };
                        if tier > 0 {
                            hits.push(hit(market, tier));
                        }
                    }
                }
            }
        }
        hits.sort_by(Hit::order);
        hits.into_iter().map(|hit| hit.market.clone()).collect()
    }

    /// `typed` (lower case) read as an exchange and a pair: the exchanges
    /// its words name (each word that starts an exchange's id or name, or
    /// is one of its short names; several such words must agree), and its
    /// other words run together. No exchange unless there are several
    /// words and one of them names one.
    fn worded(&self, typed: &str) -> (Vec<&str>, String) {
        let words: Vec<&str> = typed.split_whitespace().collect();
        let mut exchanges: Option<Vec<&str>> = None;
        let mut pair = String::new();
        if words.len() < 2 {
            return (Vec::new(), pair);
        }
        for word in words {
            let named: Vec<&str> = self
                .exchanges
                .iter()
                .map(|listed| listed.exchange.as_str())
                .filter(|id| names_exchange(word, id))
                .collect();
            if named.is_empty() {
                pair.push_str(word);
                continue;
            }
            exchanges = Some(match exchanges {
                None => named,
                Some(held) => held.into_iter().filter(|id| named.contains(id)).collect(),
            });
        }
        (exchanges.unwrap_or_default(), pair)
    }
}

/// How many of each exchange's markets an empty search lists (the old
/// app's `DEFAULT_RESULTS_PER_EXCHANGE`).
const TOP_PER_EXCHANGE: usize = 25;

/// One market a search lists, and where it comes among them.
struct Hit<'a> {
    market: &'a Rc<CatalogMarket>,
    /// How well it matches; higher is better.
    tier: u8,
    volume: Option<f64>,
    /// Its place in the directory, which ties keep.
    at: usize,
}

impl Hit<'_> {
    /// Better matches first, then the most traded (those with no estimate
    /// last), then list order.
    fn order(a: &Self, b: &Self) -> Ordering {
        b.tier
            .cmp(&a.tier)
            .then_with(|| match (a.volume, b.volume) {
                (Some(a), Some(b)) => b.total_cmp(&a),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            })
            .then_with(|| a.at.cmp(&b.at))
    }
}

/// How well `market`'s pair matches `query`: 4 the whole pair, 3 its
/// start, 2 anywhere in it, 0 not at all ([`SymbolQuery::score`]'s steps).
fn pair_tier(query: &SymbolQuery, market: &CatalogMarket) -> u8 {
    match query.score(market) {
        0 => 0,
        score if score >= 118 => 4,
        score if score >= 100 => 3,
        _ => 2,
    }
}

/// An exchange's name for people, or its id when Lattice does not know it.
fn exchange_name(id: &str) -> &str {
    Venue::listed(id).map_or(id, |venue| venue.name)
}

/// Whether `word` (lower case, two characters at least) names the exchange
/// `id`: it starts its id or its name, or is one of its short names.
fn names_exchange(word: &str, id: &str) -> bool {
    word.len() >= 2
        && (id.starts_with(word)
            || exchange_name(id).to_lowercase().starts_with(word)
            || Venue::listed(id).is_some_and(|venue| venue.logo_aliases.contains(&word)))
}

/// Where `exchange` comes among the exchanges: the venue table's order
/// (the old app's), then any other by id.
fn rank(exchange: &str) -> (usize, &str) {
    let at = VENUES
        .iter()
        .position(|venue| venue.id == exchange)
        .unwrap_or(VENUES.len());
    (at, exchange)
}

/// How much one exchange's perpetuals trade: each one's estimated 24h volume
/// in USD, by its catalog id.
type Ranks = HashMap<String, f64>;

/// How much the perpetuals trade, by exchange: what markets are ranked by,
/// never shown. Spot markets and dated futures have no estimate.
#[derive(Clone, Default)]
pub struct Volumes {
    /// Every exchange that can be ranked now: its statistics answered (with
    /// nothing in them, if they failed), or it was ranked before.
    ranked: BTreeMap<String, Rc<Ranks>>,
    /// The exchanges whose statistics have not all answered, and which were
    /// never ranked before.
    awaited: Vec<String>,
}

impl Volumes {
    /// The volumes of `answers`, with what is `remembered` of the exchanges
    /// that have not answered, or not with everything.
    fn of(answers: &[Answer], remembered: &Remembered) -> Self {
        let mut volumes = Self::default();
        for answer in answers {
            let before = remembered.ranks.get(&answer.exchange);
            let ranks = match (answer.standing, before) {
                (Standing::Complete, _) | (Standing::Failed, None) => answer.ranks.clone(),
                (Standing::Awaited, None) => {
                    volumes.awaited.push(answer.exchange.clone());
                    continue;
                }
                (Standing::Awaited | Standing::Failed, Some(before)) => {
                    if answer.ranks.is_empty() {
                        before.clone()
                    } else {
                        let mut ranks = Ranks::clone(before);
                        ranks.extend(answer.ranks.iter().map(|(id, v)| (id.clone(), *v)));
                        Rc::new(ranks)
                    }
                }
            };
            volumes.ranked.insert(answer.exchange.clone(), ranks);
        }
        volumes
    }

    /// Takes from `latest` the exchanges these cannot rank yet, and leaves
    /// the ones they rank as they are; whether there were any.
    fn complete(&mut self, latest: &Self) -> bool {
        let before = self.ranked.len();
        for (exchange, ranks) in &latest.ranked {
            if !self.ranked.contains_key(exchange) {
                self.ranked.insert(exchange.clone(), ranks.clone());
            }
        }
        self.awaited = latest.awaited.clone();
        self.awaited
            .retain(|exchange| !self.ranked.contains_key(exchange));
        self.ranked.len() > before
    }

    /// Some exchange cannot be ranked yet, but will be.
    pub fn pending(&self) -> bool {
        !self.awaited.is_empty()
    }

    /// Whether `exchange`'s markets cannot be ranked yet, but will be: its
    /// statistics are still on their way, and it was never ranked before.
    pub fn awaits(&self, exchange: &str) -> bool {
        self.awaited.iter().any(|awaited| awaited == exchange)
    }

    /// `market`'s estimated 24h USD volume, when it has one.
    pub fn of_market(&self, market: &CatalogMarket) -> Option<f64> {
        let id = market.selection.market_id.as_deref()?;
        self.ranked
            .get(&market.selection.exchange)?
            .get(id)
            .copied()
    }
}

/// What one exchange's statistics have answered so far.
struct Answer {
    exchange: String,
    standing: Standing,
    ranks: Rc<Ranks>,
}

/// How far an exchange's statistics have come; the furthest from complete
/// last.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Standing {
    Complete,
    /// All answered, some with nothing but an error.
    Failed,
    /// Some have not answered.
    Awaited,
}

impl Answer {
    /// The answers of `exchanges` (each once, in order), from the statistics
    /// that were asked for.
    fn all(exchanges: &[String], inputs: &[StatsInput]) -> Vec<Self> {
        if exchanges.is_empty() {
            return Vec::new();
        }
        let feeds = inputs
            .iter()
            .map(|input| {
                FeedSnap::new(
                    input.scope.clone(),
                    input.snapshot.clone(),
                    input.error.clone(),
                )
            })
            .collect();
        let universe = Universe::build(feeds, unix_ms());
        let mut ranks: HashMap<&str, Ranks> = HashMap::new();
        for row in &universe.rows {
            if let Some(volume) = row.usd_volume.value {
                ranks
                    .entry(&universe.feed(row).scope.exchange)
                    .or_default()
                    .insert(universe.market(row).market_id.clone(), volume);
            }
        }
        exchanges
            .iter()
            .map(|exchange| {
                let standing = universe
                    .feeds
                    .iter()
                    .filter(|feed| feed.scope.exchange == *exchange)
                    .map(|feed| match (&feed.snapshot, &feed.error) {
                        (None, None) => Standing::Awaited,
                        (None, Some(_)) if !feed.absent() => Standing::Failed,
                        _ => Standing::Complete,
                    })
                    .max()
                    // None asked for yet: they are about to be.
                    .unwrap_or(Standing::Awaited);
                Self {
                    exchange: exchange.clone(),
                    standing,
                    ranks: Rc::new(ranks.remove(exchange.as_str()).unwrap_or_default()),
                }
            })
            .collect()
    }
}

/// How long at least between two saves of the ranks, unless there is an
/// exchange to save that the last one did not have.
const SAVE_EVERY: Duration = Duration::from_secs(60 * 60);

/// The volumes the exchanges' markets were last ranked by, kept so the next
/// search has its order before any statistics answer: all of them for this
/// run, each exchange's [`TOP_PER_EXCHANGE`] (what an empty search lists) in
/// the app's storage for the next. An old one costs an order that is a
/// little off until the user types, never a wrong figure: none is shown.
#[derive(Default)]
struct Remembered {
    ranks: BTreeMap<String, Rc<Ranks>>,
    /// When they were last saved this run (Unix ms), and how many exchanges.
    saved: Option<(f64, usize)>,
}

impl Remembered {
    /// What the last run saved.
    fn load() -> Self {
        let ranks = storage::load_market_ranks()
            .into_iter()
            .map(|(exchange, ranks)| {
                let ranks = ranks.into_iter().map(|(id, volume)| (id, volume as f64));
                (exchange, Rc::new(ranks.collect()))
            })
            .collect();
        Self { ranks, saved: None }
    }

    /// Takes over what markets are ranked by now. An exchange with nothing
    /// to rank by keeps what it had.
    fn learn(&mut self, volumes: &Volumes) {
        for (exchange, ranks) in &volumes.ranked {
            if !ranks.is_empty() {
                self.ranks.insert(exchange.clone(), ranks.clone());
            }
        }
    }

    /// What is to be saved at `now_ms`, when it is time to.
    fn due(&mut self, now_ms: f64) -> Option<BTreeMap<&str, BTreeMap<&str, u64>>> {
        let recent = self.saved.is_some_and(|(at, exchanges)| {
            let since = now_ms - at;
            exchanges >= self.ranks.len()
                && (0.0..SAVE_EVERY.as_secs_f64() * 1000.0).contains(&since)
        });
        if self.ranks.is_empty() || recent {
            return None;
        }
        self.saved = Some((now_ms, self.ranks.len()));
        Some(
            self.ranks
                .iter()
                .map(|(exchange, ranks)| {
                    let mut ranks: Vec<(&str, f64)> =
                        ranks.iter().map(|(id, v)| (id.as_str(), *v)).collect();
                    ranks.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(b.0)));
                    ranks.truncate(TOP_PER_EXCHANGE);
                    let ranks = ranks.into_iter().map(|(id, v)| (id, v as u64));
                    (exchange.as_str(), ranks.collect())
                })
                .collect(),
        )
    }
}

/// What a search of the [`Directory`] lists while its results show. What is
/// typed decides the order ([`Directory::search`]); until something else is,
/// whatever arrives (an exchange's volumes, a catalog) only adds rows below
/// the ones listed, so none moves under the pointer or the keyboard's row.
///
/// One that opens before every exchange can be listed and ranked settles
/// first: what it still waits for sorts in by volume, until it has it all or
/// the user takes to the list ([`Search::touch`]).
#[derive(Default)]
pub struct Search {
    /// What it was last made of: the text, the directory and the volumes.
    by: Option<(String, Shared<Directory>, Volumes)>,
    found: Rc<Vec<Rc<CatalogMarket>>>,
    settling: bool,
}

impl Search {
    /// Follows what is `typed`, the `directory` and the `latest` volumes;
    /// what it lists now, when that changed.
    pub fn follow(
        &mut self,
        typed: &str,
        directory: &Shared<Directory>,
        latest: &Volumes,
    ) -> Option<Rc<Vec<Rc<CatalogMarket>>>> {
        match &mut self.by {
            Some((searched, held, volumes)) if searched == typed => {
                if !volumes.complete(latest) && held == directory {
                    return None;
                }
                held.clone_from(directory);
                let found = directory.0.search(volumes, typed);
                self.found = Rc::new(if self.settling {
                    found
                } else {
                    below(&self.found, found)
                });
                self.settling &= volumes.pending() || directory.0.loading();
            }
            by => {
                // Typing is taking to the list, but for what it opened with.
                self.settling = by.is_none() && (latest.pending() || directory.0.loading());
                self.found = Rc::new(directory.0.search(latest, typed));
                *by = Some((typed.to_owned(), directory.clone(), latest.clone()));
            }
        }
        Some(self.found.clone())
    }

    /// The user takes to the list as it is: from now on only typing moves
    /// its rows.
    pub fn touch(&mut self) {
        self.settling = false;
    }
}

/// `listed` in its order, each market as `found` has it now (one no longer
/// found stays until the next search), then the rest of `found`.
fn below(listed: &[Rc<CatalogMarket>], found: Vec<Rc<CatalogMarket>>) -> Vec<Rc<CatalogMarket>> {
    let key = |market: &Rc<CatalogMarket>| (market.selection.exchange.clone(), market.key.clone());
    let held: HashSet<_> = listed.iter().map(key).collect();
    let (now, new): (Vec<_>, Vec<_>) = found.into_iter().partition(|m| held.contains(&key(m)));
    let now: HashMap<_, _> = now
        .into_iter()
        .map(|market| (key(&market), market))
        .collect();
    listed
        .iter()
        .map(|market| now.get(&key(market)).unwrap_or(market).clone())
        .chain(new)
        .collect()
}

/// One catalog scope's watch: its exchange and its query's state.
#[derive(Clone, PartialEq)]
struct CatalogFeed {
    exchange: String,
    state: ReadSignal<QueryState<Catalog>>,
}

/// One catalog scope's latest result: what the directory is made of (a
/// fetch starting changes nothing).
#[derive(Clone)]
struct Got {
    exchange: String,
    data: Option<Rc<Catalog>>,
    error: Option<ApiError>,
}

impl PartialEq for Got {
    fn eq(&self, other: &Self) -> bool {
        same(&self.data, &other.data)
            && self.exchange == other.exchange
            && self.error == other.error
    }
}

/// One statistics scope's watch.
#[derive(Clone)]
struct StatsFeed {
    scope: Rc<MarketStatsScope>,
    state: ReadSignal<QueryState<StatsSnapshot>>,
}

impl PartialEq for StatsFeed {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.scope, &other.scope) && self.state == other.state
    }
}

/// One statistics scope's latest result (a fetch starting changes nothing).
#[derive(Clone)]
struct StatsInput {
    scope: Rc<MarketStatsScope>,
    snapshot: Option<Rc<StatsSnapshot>>,
    error: Option<ApiError>,
}

impl PartialEq for StatsInput {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.scope, &other.scope)
            && same(&self.snapshot, &other.snapshot)
            && self.error == other.error
    }
}

/// The same fetched value, or none on both sides.
fn same<T>(a: &Option<Rc<T>>, b: &Option<Rc<T>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => Rc::ptr_eq(a, b),
        (None, None) => true,
        _ => false,
    }
}

/// How long after the directory starts, which is when the app does, the
/// catalogs that nobody shows yet are asked for: what the widgets on screen
/// show goes first, over a slow network and on a slow machine.
const AFTER_START: Duration = Duration::from_secs(4);

type Catalogs = Rc<Keyed<String, (CatalogScope, Watch<Catalog>)>>;
/// The second watches of the catalogs, while something offers their markets.
type Offered = Rc<Keyed<String, Watch<Catalog>>>;
type Statistics = Rc<Keyed<String, (Rc<MarketStatsScope>, Watch<StatsSnapshot>)>>;

/// The directory once something leased it: its watches and what they got,
/// all made under the data services' owner.
struct Running {
    /// How many leases hold the directory, how many of them offer its
    /// markets, and how many rank; and how many others can wait for it.
    held: Signal<usize>,
    waiting: Signal<usize>,
    offering: Signal<usize>,
    ranked: Signal<usize>,
    capabilities: Watch<Capabilities>,
    catalogs: Catalogs,
    statistics: Statistics,
    directory: Memo<Shared<Directory>>,
    volumes: Memo<Shared<Volumes>>,
}

impl Running {
    /// Starts the directory under the current owner (the data services').
    fn start(ferris: &Ferris) -> Self {
        let owner = Owner::current();
        let held = signal(0_usize);
        let waiting = signal(0_usize);
        let offering = signal(0_usize);
        let ranked = signal(0_usize);
        let offered = computed(move || offering.get() > 0);
        // Once asked for at all, the catalogs are there for whoever waits.
        let due = signal(false);
        spawn(async move {
            timer(AFTER_START).await;
            due.try_set(true);
        });
        effect(move || {
            if held.get() > 0 {
                due.set(true);
            }
        });
        let wanted = computed(move || held.get() > 0 || (waiting.get() > 0 && due.get()));
        let ranking = computed(move || ranked.get() > 0);
        // Kept while the services live: one small request every few minutes.
        let capabilities = DIRECTORY.scope(|| ferris.watch_capabilities());
        let discovery = capabilities.state();
        // Refetched every few minutes: the same document changes nothing.
        let document = computed(move || discovery.with(|state| state.data.clone().map(Shared)));
        let discovery_error = computed(move || discovery.with(|state| state.error.clone()));

        let catalogs = Catalogs::default();
        let refreshed = Offered::default();
        let catalog_feeds = signal(Vec::<CatalogFeed>::new());
        {
            let (ferris, catalogs) = (ferris.clone(), catalogs.clone());
            effect(move || {
                let (document, wanted, offered) = (document.get(), wanted.get(), offered.get());
                untracked(|| {
                    let scopes = match (&document, wanted) {
                        (Some(document), true) => catalog_scopes(&document.0, None, |_, _| true),
                        _ => Vec::new(),
                    };
                    let watch =
                        |spec| owner.run(|| DIRECTORY.scope(|| ferris.queries().watch(spec)));
                    // Scopes no longer called for are let go.
                    catalogs.follow(
                        scopes
                            .iter()
                            .enumerate()
                            .map(|(place, scope)| (scope.key.clone(), (place, scope))),
                        |(held, _), (_, scope)| {
                            held.clone_from(scope);
                            true
                        },
                        |&(place, scope)| {
                            let spec = ferris.resting_catalog_query(scope, place);
                            (scope.clone(), watch(spec))
                        },
                    );
                    // Whose value is the first watch's: only the request's
                    // interval, and how old it may be, change.
                    let offered: &[CatalogScope] = if offered { &scopes } else { &[] };
                    refreshed.follow(
                        offered.iter().map(|scope| (scope.key.clone(), scope)),
                        |_, _| true,
                        |scope| watch(ferris.catalog_query(scope)),
                    );
                    catalog_feeds.set(catalogs.with(|held| {
                        held.iter()
                            .map(|(_, (scope, watch))| CatalogFeed {
                                exchange: scope.exchange.clone(),
                                state: watch.state(),
                            })
                            .collect()
                    }));
                });
            });
        }
        let got = computed(move || {
            catalog_feeds.with(|feeds| {
                feeds
                    .iter()
                    .map(|feed| {
                        feed.state.with(|state| Got {
                            exchange: feed.exchange.clone(),
                            data: state.data.clone(),
                            error: state.error.clone(),
                        })
                    })
                    .collect::<Vec<_>>()
            })
        });
        let directory = computed(move || {
            let document = document.get().map(|document| document.0);
            let error = discovery_error.get();
            got.with(|got| Shared::new(Directory::of(document, error, got)))
        });

        let statistics = Statistics::default();
        let stats_feeds = signal(Vec::<StatsFeed>::new());
        {
            let (ferris, statistics) = (ferris.clone(), statistics.clone());
            effect(move || {
                let (document, ranking) = (document.get(), ranking.get());
                untracked(|| {
                    let scopes = match (&document, ranking) {
                        (Some(document), true) => {
                            stats_scopes(&document.0, &[Product::Perp], &StatsFieldName::ALL)
                        }
                        _ => Vec::new(),
                    };
                    // A kept scope keeps its watch unless its cadence changed.
                    statistics.follow(
                        scopes
                            .into_iter()
                            .map(|scope| (scope.key.clone(), Rc::new(scope))),
                        |(held, _), scope| {
                            let same =
                                held.capability.poll_interval == scope.capability.poll_interval;
                            if same {
                                *held = scope.clone();
                            }
                            same
                        },
                        |scope| {
                            let watch = owner.run(|| {
                                DIRECTORY.scope(|| {
                                    ferris.queries().watch(ferris.market_stats_query(scope))
                                })
                            });
                            (scope.clone(), watch)
                        },
                    );
                    stats_feeds.set(statistics.with(|held| {
                        held.iter()
                            .map(|(_, (scope, watch))| StatsFeed {
                                scope: scope.clone(),
                                state: watch.state(),
                            })
                            .collect()
                    }));
                });
            });
        }
        let inputs = computed(move || {
            stats_feeds.with(|feeds| {
                feeds
                    .iter()
                    .map(|feed| {
                        feed.state.with(|state| StatsInput {
                            scope: feed.scope.clone(),
                            snapshot: state.data.clone(),
                            error: state.error.clone(),
                        })
                    })
                    .collect::<Vec<_>>()
            })
        });
        // The exchanges to rank, known before their statistics are asked for:
        // one is awaited from the first moment, never taken for one without.
        let exchanges = computed(move || {
            let mut exchanges: Vec<String> = match (document.get(), ranking.get()) {
                (Some(document), true) => {
                    stats_scopes(&document.0, &[Product::Perp], &StatsFieldName::ALL)
                        .into_iter()
                        .map(|scope| scope.exchange)
                        .collect()
                }
                _ => Vec::new(),
            };
            exchanges.sort();
            exchanges.dedup();
            exchanges
        });
        let answers = computed(move || {
            exchanges
                .with(|exchanges| inputs.with(|inputs| Shared::new(Answer::all(exchanges, inputs))))
        });
        let remembered = Rc::new(RefCell::new(Remembered::load()));
        let volumes = {
            let remembered = remembered.clone();
            computed(move || {
                answers.with(|answers| Shared::new(Volumes::of(&answers.0, &remembered.borrow())))
            })
        };
        effect(move || {
            volumes.with(|volumes| remembered.borrow_mut().learn(&volumes.0));
            // Saved when the ranking ends, not while the user reads by it.
            if !ranking.get()
                && let Some(ranks) = remembered.borrow_mut().due(unix_ms())
                && let Err(error) = storage::save_market_ranks(&ranks)
            {
                log::warn!("Lattice: unable to save the markets' ranks: {error}");
            }
        });

        Self {
            held,
            waiting,
            offering,
            ranked,
            capabilities,
            catalogs,
            statistics,
            directory,
            volumes,
        }
    }

    /// Asks `exchange`'s catalogs again, but those that settled within the
    /// time one is fresh.
    fn seek(&self, exchange: &str) {
        self.catalogs.with(|held| {
            for (_, (scope, watch)) in held {
                if scope.exchange == exchange {
                    watch.refresh_older_than(catalog::REFRESH);
                }
            }
        });
    }

    /// Asks again for what failed.
    fn retry(&self) {
        if self
            .capabilities
            .state()
            .with_untracked(|state| state.error.is_some())
        {
            self.capabilities.refresh();
        }
        self.catalogs.with(|held| {
            for (_, (_, watch)) in held {
                if watch.state().with_untracked(|state| state.error.is_some()) {
                    watch.refresh();
                }
            }
        });
        self.statistics.with(|held| {
            for (_, (_, watch)) in held {
                if watch.state().with_untracked(|state| state.error.is_some()) {
                    watch.refresh();
                }
            }
        });
    }
}

/// One more holder of `count`; nothing once the services are gone.
fn hold(count: Signal<usize>) {
    untracked(|| {
        if let Some(held) = count.try_get() {
            count.try_set(held + 1);
        }
    });
}

/// One holder of `count` fewer; nothing once the services are gone.
fn release(count: Signal<usize>) {
    untracked(|| {
        if let Some(held) = count.try_get() {
            count.try_set(held.saturating_sub(1));
        }
    });
}

/// The app's markets, shared by everything that offers or ranks them.
/// Cloning is cheap: every clone is the same directory.
#[derive(Clone)]
pub struct Markets(Rc<Core>);

struct Core {
    ferris: Ferris,
    /// The data services' owner: what the directory makes lives with them.
    owner: Owner,
    running: OnceCell<Running>,
}

impl Markets {
    /// The markets `ferris` lists, made under the current owner (the data
    /// services'). Nothing is asked for until something leases them.
    pub(crate) fn new(ferris: Ferris) -> Self {
        Self(Rc::new(Core {
            ferris,
            owner: Owner::current(),
            running: OnceCell::new(),
        }))
    }

    fn running(&self) -> &Running {
        let core = &self.0;
        core.running
            .get_or_init(|| core.owner.run(|| Running::start(&core.ferris)))
    }

    /// A hold on the directory: its catalogs are asked for and kept while
    /// any lease lives. One that offers its markets to pick says so
    /// ([`MarketsLease::offer`]).
    pub fn lease(&self) -> MarketsLease {
        self.hold(self.running().held)
    }

    /// The same for one that shows nothing of the directory yet: the
    /// catalogs are asked for once the app has started, or as soon as another
    /// lease wants them.
    pub fn lease_later(&self) -> MarketsLease {
        self.hold(self.running().waiting)
    }

    fn hold(&self, counted: Signal<usize>) -> MarketsLease {
        hold(counted);
        MarketsLease {
            markets: self.clone(),
            counted,
        }
    }

    /// A market of `exchange` is shown that the directory does not list: it
    /// may be newer than the exchange's catalogs, which are asked for again
    /// unless they were within the last minute.
    pub fn seek(&self, exchange: &str) {
        if let Some(running) = self.0.running.get() {
            running.seek(exchange);
        }
    }

    /// Asks again for what could not load (the capabilities, catalogs,
    /// statistics); nothing while nothing ever leased the directory.
    pub fn retry(&self) {
        if let Some(running) = self.0.running.get() {
            running.retry();
        }
    }
}

/// One consumer's hold on the directory (see [`Markets::lease`]). Dropping
/// it lets the directory go once no other consumer holds it.
#[must_use = "dropping a lease releases the directory"]
pub struct MarketsLease {
    markets: Markets,
    /// The count it is one of.
    counted: Signal<usize>,
}

impl MarketsLease {
    /// Every market on offer (a memo the data services own: read it only
    /// while the lease is held).
    pub fn directory(&self) -> Memo<Shared<Directory>> {
        self.markets.running().directory
    }

    /// Also offers the markets to pick: while the returned lease lives, which
    /// holds the directory too, no catalog is older than a minute or so.
    pub fn offer(&self) -> OfferLease {
        hold(self.markets.running().offering);
        OfferLease(self.markets.lease())
    }

    /// Also ranks: the perpetuals' statistics are polled while the returned
    /// lease lives, which holds the directory too.
    pub fn rank(&self) -> RankLease {
        hold(self.markets.running().ranked);
        RankLease {
            markets: self.markets.clone(),
            _directory: self.markets.lease(),
        }
    }

    /// Holds the directory until the current owner (a view) is cleaned up,
    /// and gives it to read meanwhile.
    pub fn release_on_cleanup(self) -> Memo<Shared<Directory>> {
        let directory = self.directory();
        cleanup(move || drop(self));
        directory
    }
}

impl Drop for MarketsLease {
    fn drop(&mut self) {
        release(self.counted);
    }
}

/// One consumer's offer of the markets (see [`MarketsLease::offer`]).
/// Dropping it ends the demand for fresh ones.
#[must_use = "dropping a lease stops the refreshing"]
pub struct OfferLease(MarketsLease);

impl OfferLease {
    /// Offers until the current owner (a view) is cleaned up, and gives the
    /// directory to read meanwhile.
    pub fn release_on_cleanup(self) -> Memo<Shared<Directory>> {
        let directory = self.0.directory();
        cleanup(move || drop(self));
        directory
    }
}

impl Drop for OfferLease {
    fn drop(&mut self) {
        release(self.0.markets.running().offering);
    }
}

/// One consumer's demand for the markets' volumes (see
/// [`MarketsLease::rank`]). Dropping it ends the demand.
#[must_use = "dropping a lease stops the ranking"]
pub struct RankLease {
    markets: Markets,
    _directory: MarketsLease,
}

impl RankLease {
    /// How much each perpetual trades (a memo the data services own: read
    /// it only while the lease is held).
    pub fn volumes(&self) -> Memo<Shared<Volumes>> {
        self.markets.running().volumes
    }

    /// Ranks until the current owner (a view) is cleaned up, and gives the
    /// volumes to read meanwhile.
    pub fn release_on_cleanup(self) -> Memo<Shared<Volumes>> {
        let volumes = self.volumes();
        cleanup(move || drop(self));
        volumes
    }
}

impl Drop for RankLease {
    fn drop(&mut self) {
        release(self.markets.running().ranked);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use nsh_core::element::Root;
    use nsh_engine::{HttpBody, HttpRequest};
    use nsh_testing::{Headless, StubReply, StubRoute};
    use serde_json::{Value, json};

    use super::*;
    use crate::widgets::common::ferris_bench::{self, FERRIS};

    /// A catalog row; its id is what its volume is filed under.
    fn row(exchange: &str, base: &str, quote: &str, kind: &str) -> Value {
        json!({
            "symbol": format!("{base}/{quote}"),
            "base": base,
            "quote": quote,
            "type": kind,
            "active": true,
            "marketId": id(exchange, base, quote, kind),
            "settle": if kind == "perp" { json!(quote) } else { Value::Null },
            "info": { "exchangeSymbol": format!("{base}{quote}") },
        })
    }

    fn id(exchange: &str, base: &str, quote: &str, kind: &str) -> String {
        format!("{exchange}:{kind}:{base}{quote}")
    }

    fn got(exchange: &str, rows: &[Value]) -> Got {
        Got {
            exchange: exchange.to_owned(),
            data: Some(Rc::new(
                catalog::parse(&json!(rows), exchange).expect("the rows are a catalog"),
            )),
            error: None,
        }
    }

    fn directory(got: &[Got]) -> Directory {
        Directory::of(Some(Rc::new(Capabilities::default())), None, got)
    }

    /// The volumes `known`, by catalog id (`bybit:perp:BTCUSDT`).
    fn volumes(known: &[(String, f64)]) -> Volumes {
        let mut volumes = Volumes::default();
        for (id, volume) in known {
            let exchange = id.split(':').next().unwrap_or_default().to_owned();
            let ranks = volumes.ranked.entry(exchange).or_default();
            Rc::make_mut(ranks).insert(id.clone(), *volume);
        }
        volumes
    }

    /// What a search listed, as `exchange PAIR TYPE`.
    fn listed(found: &[Rc<CatalogMarket>]) -> Vec<String> {
        found
            .iter()
            .map(|market| {
                let market = &market.selection;
                format!(
                    "{} {} {}",
                    market.exchange,
                    market.symbol,
                    market.kind.label()
                )
            })
            .collect()
    }

    #[test]
    fn the_directory_lists_exchanges_in_the_venue_tables_order_with_what_failed() {
        let nothing = Directory::of(None, None, &[]);
        assert!(nothing.loading() && nothing.is_empty());
        let failed = Directory::of(None, Some(ApiError::network("offline")), &[]);
        assert!(!failed.loading());

        let waiting = Got {
            exchange: "aster".to_owned(),
            data: None,
            error: None,
        };
        let refused = Got {
            exchange: "apex".to_owned(),
            data: None,
            error: Some(ApiError::network("offline")),
        };
        let directory = directory(&[
            got("hyperliquid", &[row("hyperliquid", "BTC", "USDC", "perp")]),
            waiting,
            // Two scopes of one exchange are one exchange.
            got("bybit", &[row("bybit", "BTC", "USDT", "perp")]),
            got("bybit", &[row("bybit", "BTC", "USDT", "spot")]),
            refused,
        ]);
        let ids: Vec<&str> = directory
            .exchanges
            .iter()
            .map(|listed| listed.exchange.as_str())
            .collect();
        assert_eq!(ids, ["bybit", "hyperliquid", "aster", "apex"]);
        assert_eq!(directory.exchanges[0].markets.len(), 2);
        assert!(directory.loading() && !directory.is_empty());
        assert!(directory.exchanges[2].loading && directory.exchanges[2].error.is_none());
        assert!(!directory.exchanges[3].loading && directory.exchanges[3].error.is_some());
    }

    #[test]
    fn an_empty_search_lists_each_exchanges_most_traded_markets() {
        // Thirty perpetuals, the later the more traded, and a spot pair.
        let coins: Vec<String> = (0..30).map(|n| format!("C{n:02}")).collect();
        let mut rows: Vec<Value> = coins
            .iter()
            .map(|coin| row("bybit", coin, "USDT", "perp"))
            .collect();
        rows.push(row("bybit", "AAA", "USDT", "spot"));
        let mut known: Vec<(String, f64)> = coins
            .iter()
            .enumerate()
            .map(|(n, coin)| (id("bybit", coin, "USDT", "perp"), n as f64))
            .collect();
        known.push((id("hyperliquid", "BTC", "USDC", "perp"), 12.5));
        let directory = directory(&[
            got("bybit", &rows),
            got(
                "hyperliquid",
                &[
                    row("hyperliquid", "BTC", "USDC", "perp"),
                    row("hyperliquid", "BTC", "USDC", "spot"),
                ],
            ),
        ]);

        let found = listed(&directory.search(&volumes(&known), ""));
        // Bybit's top 25 and both of Hyperliquid's, the most traded first,
        // the one nothing ranks last.
        assert_eq!(found.len(), TOP_PER_EXCHANGE + 2);
        assert_eq!(found[0], "bybit C29/USDT PERP");
        assert_eq!(found[17], "hyperliquid BTC/USDC PERP");
        assert_eq!(found[25], "bybit C05/USDT PERP");
        assert_eq!(found[26], "hyperliquid BTC/USDC SPOT");
        assert!(!found.contains(&"bybit AAA/USDT SPOT".to_owned()));

        // With no volume known, each exchange's first markets in list order.
        let unranked = listed(&directory.search(&Volumes::default(), ""));
        assert_eq!(unranked.len(), TOP_PER_EXCHANGE + 2);
        assert_eq!(unranked[0], "bybit AAA/USDT SPOT");
        assert_eq!(unranked[1], "bybit C00/USDT PERP");

        // An exchange whose volumes are on their way waits for them; a
        // typed search does not.
        let awaiting = Volumes {
            awaited: vec!["bybit".to_owned()],
            ..volumes(&known)
        };
        assert!(awaiting.pending());
        assert_eq!(
            listed(&directory.search(&awaiting, "")),
            ["hyperliquid BTC/USDC PERP", "hyperliquid BTC/USDC SPOT"]
        );
        assert_eq!(directory.search(&awaiting, "c0").len(), 10);
    }

    #[test]
    fn a_typed_search_ranks_the_match_before_the_volume() {
        let directory = directory(&[
            got(
                "bybit",
                &[
                    row("bybit", "BTC", "USDT", "perp"),
                    row("bybit", "BTC", "USDT", "spot"),
                    row("bybit", "BTCDOM", "USDT", "perp"),
                    row("bybit", "WBTC", "USDT", "perp"),
                    row("bybit", "ETH", "USDT", "perp"),
                ],
            ),
            got("hyperliquid", &[row("hyperliquid", "BTC", "USDC", "perp")]),
        ]);
        let volumes = volumes(&[
            (id("bybit", "BTC", "USDT", "perp"), 50.0),
            (id("bybit", "BTCDOM", "USDT", "perp"), 60.0),
            (id("bybit", "WBTC", "USDT", "perp"), 900.0),
            (id("hyperliquid", "BTC", "USDC", "perp"), 70.0),
        ]);

        // Pairs starting with it, the most traded first, the unranked spot
        // pair after them; then the pair that only contains it, however
        // much it trades.
        assert_eq!(
            listed(&directory.search(&volumes, "btc")),
            [
                "hyperliquid BTC/USDC PERP",
                "bybit BTCDOM/USDT PERP",
                "bybit BTC/USDT PERP",
                "bybit BTC/USDT SPOT",
                "bybit WBTC/USDT PERP",
            ]
        );
        // The whole pair, with or without its slash, before the pair that
        // contains it.
        assert_eq!(
            listed(&directory.search(&volumes, " BTCusdt ")),
            [
                "bybit BTC/USDT PERP",
                "bybit BTC/USDT SPOT",
                "bybit WBTC/USDT PERP",
            ]
        );
        assert!(directory.search(&volumes, "doge").is_empty());
    }

    #[test]
    fn an_exchanges_name_finds_its_markets_and_words_name_an_exchange_and_a_pair() {
        let directory = directory(&[
            got(
                "bybit",
                &[
                    row("bybit", "BTC", "USDC", "perp"),
                    row("bybit", "HYPER", "USDT", "perp"),
                ],
            ),
            got(
                "hyperliquid",
                &[
                    row("hyperliquid", "BTC", "USDC", "perp"),
                    row("hyperliquid", "ETH", "USDC", "perp"),
                ],
            ),
        ]);
        let none = Volumes::default();

        // A pair that matches comes before the exchange's other markets.
        assert_eq!(
            listed(&directory.search(&none, "hyper")),
            [
                "bybit HYPER/USDT PERP",
                "hyperliquid BTC/USDC PERP",
                "hyperliquid ETH/USDC PERP",
            ]
        );
        // Words: an exchange (its name's start, or its short name) and a
        // pair, in either order.
        for typed in ["hyperliquid btc/usdc", "btc hyper", "hl btcusdc"] {
            assert_eq!(
                listed(&directory.search(&none, typed)),
                ["hyperliquid BTC/USDC PERP"],
                "{typed}"
            );
        }
        // An exchange alone, in words, lists its markets.
        assert_eq!(directory.search(&none, "by bit").len(), 0);
        assert_eq!(directory.search(&none, "bybit hl").len(), 0);
        assert_eq!(
            listed(&directory.search(&none, "bybit  bybit")),
            ["bybit BTC/USDC PERP", "bybit HYPER/USDT PERP"]
        );
        // Words that are a pair stay a pair.
        assert_eq!(
            listed(&directory.search(&none, "btc usdc")),
            ["bybit BTC/USDC PERP", "hyperliquid BTC/USDC PERP"]
        );
    }

    /// What the stubbed Ferris lists, how it answers, and what it was asked.
    #[derive(Default)]
    struct Backend {
        /// The bases of each exchange's perpetuals.
        bases: HashMap<&'static str, Vec<&'static str>>,
        /// Catalogs are not answered but kept here, until the test sends them.
        slow: bool,
        owed: Vec<Box<dyn FnOnce() + Send>>,
        /// The status catalogs are answered with, when not their markets.
        broken: Option<u16>,
        /// The exchanges whose catalogs were asked for, in order.
        asked: Vec<String>,
    }

    /// The exchanges the stubbed Ferris has, a catalog each.
    const EXCHANGES: [&str; 3] = ["bybit", "hyperliquid", "apex"];
    const MINUTE: Duration = Duration::from_secs(60);

    /// The directory held as the bar holds it, with how often what follows
    /// it ran; offered from when "Look" is pressed to the next time.
    #[component]
    fn Bar() -> impl IntoElement {
        let markets = ferris_bench::services().markets;
        let directory = markets.lease().release_on_cleanup();
        let looking = signal(false);
        let runs = Rc::new(std::cell::Cell::new(0));
        let sought = markets.clone();
        let pairs = |directory: &Shared<Directory>| {
            let listed = directory
                .0
                .exchanges
                .iter()
                .flat_map(|listed| &listed.markets);
            listed
                .map(|market| format!("{} {}", market.selection.exchange, market.selection.base))
                .collect::<Vec<_>>()
                .join(", ")
        };
        view()
            .child(text(move || {
                directory.with(|_| runs.set(runs.get() + 1));
                format!("Runs {}", runs.get())
            }))
            .child(button("Look").on_press(move || looking.update(|looking| *looking = !*looking)))
            .child(button("Seek").on_press(move || sought.seek("bybit")))
            .child(dynamic(move || {
                looking.get().then(|| {
                    let directory = markets.lease().offer().release_on_cleanup();
                    text(move || format!("Offers {}", directory.with(pairs)))
                })
            }))
    }

    fn button(label: &'static str) -> View {
        view()
            .role(AccessibilityRole::Button)
            .label(label)
            .size(px(20.0))
    }

    /// The [`Bar`] over a stubbed Ferris that lists one perpetual on each
    /// exchange, on a manual clock, once its catalogs arrived.
    fn started() -> (Headless, Arc<Mutex<Backend>>) {
        let (app, backend) = started_over(Backend {
            bases: HashMap::from(EXCHANGES.map(|exchange| (exchange, vec!["BTC"]))),
            ..Backend::default()
        });
        assert_eq!(take(&backend), EXCHANGES);
        (app, backend)
    }

    fn started_over(backend: Backend) -> (Headless, Arc<Mutex<Backend>>) {
        started_at(nsh_testing::windowed_root::<Bar>(), backend)
    }

    /// An app at `root` over `backend`, a second after its start.
    fn started_at(root: Root, backend: Backend) -> (Headless, Arc<Mutex<Backend>>) {
        let backend = Arc::new(Mutex::new(backend));
        let capabilities = json!({ "exchanges": EXCHANGES.map(|exchange| json!({
            "exchange": exchange,
            "features": { "fetchMarkets": {
                "state": "supported",
                "supportedProducts": ["perp"],
            } },
        })) });
        let answering = backend.clone();
        let routes = vec![
            (
                format!("GET {FERRIS}/v1/capabilities"),
                StubRoute::Handler(Arc::new(move |_, reply| {
                    ferris_bench::answer(reply, 200, &capabilities);
                })),
            ),
            (
                format!("POST {FERRIS}/v1/fetchMarkets"),
                StubRoute::Handler(Arc::new(move |request: HttpRequest, reply| {
                    catalog_answer(&answering, &request, reply);
                })),
            ),
        ];
        let (mut app, _) = ferris_bench::start_manual(root, routes);
        app.run_for(Duration::from_secs(1)).unwrap();
        (app, backend)
    }

    fn catalog_answer(backend: &Mutex<Backend>, request: &HttpRequest, reply: StubReply) {
        let HttpBody::Bytes(body) = &request.body else {
            panic!("a catalog request has a body");
        };
        let body: Value = serde_json::from_slice(body).unwrap();
        let exchange = body["exchange"].as_str().unwrap();
        let mut backend = backend.lock().unwrap();
        backend.asked.push(exchange.to_owned());
        let bases = backend.bases.get(exchange).cloned().unwrap_or_default();
        // As Ferris stamps every reply, whatever it lists.
        let answer = json!({
            "timestamp": backend.asked.len(),
            "markets": bases.iter().map(|base| row(exchange, base, "USDT", "perp")).collect::<Vec<_>>(),
        });
        let (status, answer) = match backend.broken {
            Some(status) => (
                status,
                json!({ "error": { "code": "DOWN", "message": "down" } }),
            ),
            None => (200, answer),
        };
        let send = move || ferris_bench::answer(reply, status, &answer);
        if backend.slow {
            backend.owed.push(Box::new(send));
        } else {
            send();
        }
    }

    /// What was asked since it was last taken.
    fn take(backend: &Mutex<Backend>) -> Vec<String> {
        std::mem::take(&mut backend.lock().unwrap().asked)
    }

    /// How many catalogs were asked for in each of the next `minutes`.
    fn by_minute(app: &mut Headless, backend: &Mutex<Backend>, minutes: usize) -> Vec<usize> {
        (0..minutes)
            .map(|_| {
                app.run_for(MINUTE).unwrap();
                take(backend).len()
            })
            .collect()
    }

    #[test]
    fn catalogs_nobody_looks_at_are_asked_for_rarely_and_one_after_another() {
        let (mut app, backend) = started();
        assert_eq!(by_minute(&mut app, &backend, 44), [0; 44]);
        // Each a minute after the one before, then as long again.
        assert_eq!(by_minute(&mut app, &backend, 5), [1, 1, 1, 0, 0]);
        assert_eq!(by_minute(&mut app, &backend, 40), [0; 40]);
        assert_eq!(by_minute(&mut app, &backend, 6).iter().sum::<usize>(), 3);
    }

    /// The directory held as something holds it that shows nothing of it yet.
    #[component]
    fn Patient() -> impl IntoElement {
        let markets = ferris_bench::services().markets;
        markets.lease_later().release_on_cleanup();
        let looking = signal(false);
        view()
            .child(button("Look").on_press(move || looking.update(|looking| *looking = !*looking)))
            .child(dynamic(move || {
                looking.get().then(|| {
                    markets.lease().offer().release_on_cleanup();
                    view()
                })
            }))
    }

    #[test]
    fn a_lease_that_can_wait_lets_the_start_go_first_unless_somebody_looks() {
        let backend = || Backend {
            bases: HashMap::from(EXCHANGES.map(|exchange| (exchange, vec!["BTC"]))),
            ..Backend::default()
        };
        let root = || nsh_testing::windowed_root::<Patient>();
        let (mut app, asked) = started_at(root(), backend());
        app.run_for(AFTER_START - Duration::from_secs(2)).unwrap();
        assert!(take(&asked).is_empty());
        app.run_for(Duration::from_secs(2)).unwrap();
        assert_eq!(take(&asked), EXCHANGES);

        let (mut app, asked) = started_at(root(), backend());
        app.press("label:Look").unwrap();
        app.run_for(Duration::from_secs(1)).unwrap();
        assert_eq!(take(&asked), EXCHANGES);
        // Looked away before the wait was over: they stay held.
        app.press("label:Look").unwrap();
        app.run_for(5 * MINUTE).unwrap();
        assert!(take(&asked).is_empty());
    }

    #[test]
    fn looking_shows_what_is_there_and_what_was_listed_since_once_it_answers() {
        let (mut app, backend) = started();
        app.run_for(5 * MINUTE).unwrap();
        assert!(take(&backend).is_empty());
        {
            let mut backend = backend.lock().unwrap();
            backend.bases.insert("bybit", vec!["BTC", "NEW"]);
            backend.slow = true;
        }
        app.press("label:Look").unwrap();
        app.run_for(Duration::from_secs(1)).unwrap();
        // Shown at once, and asked again behind it.
        assert!(app.shows("Offers bybit BTC, hyperliquid BTC, apex BTC"));
        assert_eq!(take(&backend).len(), 3);
        let owed = {
            let mut backend = backend.lock().unwrap();
            backend.slow = false;
            std::mem::take(&mut backend.owed)
        };
        for send in owed {
            send();
        }
        app.run_for(Duration::from_secs(1)).unwrap();
        assert!(app.shows("Offers bybit BTC, bybit NEW, hyperliquid BTC, apex BTC"));

        // Every minute while they are offered; not once they are not.
        assert_eq!(by_minute(&mut app, &backend, 3), [3; 3]);
        app.press("label:Look").unwrap();
        assert_eq!(by_minute(&mut app, &backend, 44), [0; 44]);
        assert_eq!(by_minute(&mut app, &backend, 4).iter().sum::<usize>(), 3);
    }

    #[test]
    fn looking_again_within_a_minute_asks_for_nothing_new() {
        let (mut app, backend) = started();
        app.run_for(5 * MINUTE).unwrap();
        for (wait, asked) in [(20, 3), (40, 0), (20, 3)] {
            app.press("label:Look").unwrap();
            app.run_for(Duration::from_secs(1)).unwrap();
            assert_eq!(take(&backend).len(), asked);
            app.press("label:Look").unwrap();
            app.run_for(Duration::from_secs(wait)).unwrap();
        }
    }

    #[test]
    fn a_reply_that_lists_the_same_markets_changes_nothing() {
        let (mut app, backend) = started();
        app.press("label:Look").unwrap();
        app.run_for(Duration::from_secs(1)).unwrap();
        let runs = |app: &Headless| {
            (0..100)
                .find(|runs| app.shows(&format!("Runs {runs}")))
                .expect("how often it ran")
        };
        let before = runs(&app);
        assert_eq!(by_minute(&mut app, &backend, 3), [3; 3]);
        assert_eq!(runs(&app), before);
        // Every member a widget keeps of a market counts, not its names alone.
        backend.lock().unwrap().bases.insert("apex", vec!["ETH"]);
        app.run_for(MINUTE).unwrap();
        assert!(runs(&app) > before);
        assert!(app.shows("Offers bybit BTC, hyperliquid BTC, apex ETH"));
        let parsed = |settle: &str| {
            let mut row = row("bybit", "BTC", "USDT", "perp");
            row["settle"] = json!(settle);
            catalog::parse(&json!([row]), "bybit").unwrap()
        };
        assert!(parsed("USDT") == parsed("USDT") && parsed("USDT") != parsed("USDC"));
    }

    #[test]
    fn a_refresh_that_fails_keeps_the_markets_and_is_asked_again_within_a_minute() {
        let (mut app, backend) = started();
        app.run_for(44 * MINUTE).unwrap();
        take(&backend);
        backend.lock().unwrap().broken = Some(503);
        // Each from when it was due.
        assert_eq!(by_minute(&mut app, &backend, 5), [1, 2, 3, 3, 3]);
        app.press("label:Look").unwrap();
        app.run_for(Duration::from_secs(1)).unwrap();
        assert!(app.shows("Offers bybit BTC, hyperliquid BTC, apex BTC"));
        app.press("label:Look").unwrap();
        backend.lock().unwrap().broken = None;
        app.run_for(2 * MINUTE).unwrap();
        take(&backend);
        assert_eq!(by_minute(&mut app, &backend, 42), [0; 42]);
    }

    #[test]
    fn catalogs_that_never_answered_are_retried_as_often_as_offered_ones() {
        let (mut app, backend) = started_over(Backend {
            broken: Some(503),
            bases: HashMap::from([("bybit", vec!["BTC"])]),
            ..Backend::default()
        });
        app.run_for(4 * MINUTE).unwrap();
        take(&backend);
        // Backed off to a minute, not to the time a catalog held rests for.
        assert_eq!(by_minute(&mut app, &backend, 3), [3; 3]);
        backend.lock().unwrap().broken = None;
        app.run_for(MINUTE).unwrap();
        take(&backend);
        assert_eq!(by_minute(&mut app, &backend, 40), [0; 40]);
    }

    #[test]
    fn a_market_not_listed_yet_has_its_exchange_alone_asked_once_a_minute() {
        let (mut app, backend) = started();
        app.press("label:Seek").unwrap();
        app.run_for(5 * MINUTE).unwrap();
        // Its catalog was seconds old.
        assert!(take(&backend).is_empty());
        for asked in [1, 0] {
            app.press("label:Seek").unwrap();
            app.run_for(Duration::from_secs(20)).unwrap();
            assert_eq!(take(&backend), vec!["bybit"; asked]);
        }
        // One that fails is asked again as any that does, though nobody
        // seeks it any more.
        backend.lock().unwrap().broken = Some(503);
        app.run_for(MINUTE).unwrap();
        app.press("label:Seek").unwrap();
        app.run_for(Duration::from_secs(1)).unwrap();
        assert_eq!(take(&backend), ["bybit"]);
        assert_eq!(by_minute(&mut app, &backend, 3), [1, 1, 1]);
    }

    fn answer(exchange: &str, standing: Standing, known: &[(&str, f64)]) -> Answer {
        let ranks = known.iter().map(|(id, volume)| ((*id).to_owned(), *volume));
        Answer {
            exchange: exchange.to_owned(),
            standing,
            ranks: Rc::new(ranks.collect()),
        }
    }

    /// What `volumes` ranks `exchange`'s markets by, sorted by id.
    fn ranks(volumes: &Volumes, exchange: &str) -> Vec<(String, f64)> {
        let ranks = volumes.ranked.get(exchange);
        let mut ranks: Vec<_> = ranks
            .map(|ranks| ranks.iter().map(|(id, v)| (id.clone(), *v)).collect())
            .unwrap_or_default();
        ranks.sort_by(|a, b| a.0.cmp(&b.0));
        ranks
    }

    #[test]
    fn an_exchange_ranks_as_it_last_did_until_its_statistics_answer() {
        let mut remembered = Remembered::default();
        let first = [
            answer("bybit", Standing::Complete, &[("a", 1.0), ("b", 2.0)]),
            answer("aster", Standing::Awaited, &[]),
        ];
        let volumes = Volumes::of(&first, &remembered);
        assert!(volumes.pending() && volumes.awaits("aster") && !volumes.awaits("bybit"));
        remembered.learn(&volumes);

        // Asked again: what is remembered stands in, over what has come of
        // it, and an exchange never ranked is still awaited.
        for standing in [Standing::Awaited, Standing::Failed] {
            let again = [
                answer("bybit", standing, &[("b", 3.0)]),
                answer("aster", Standing::Awaited, &[]),
            ];
            let volumes = Volumes::of(&again, &remembered);
            assert!(!volumes.awaits("bybit") && volumes.awaits("aster"));
            assert_eq!(
                ranks(&volumes, "bybit"),
                [("a".to_owned(), 1.0), ("b".to_owned(), 3.0)]
            );
        }
        // An exchange that failed and was never ranked is listed unranked,
        // which is nothing to remember.
        let failed = Volumes::of(&[answer("aster", Standing::Failed, &[])], &remembered);
        assert!(!failed.awaits("aster"));
        remembered.learn(&failed);
        assert!(!remembered.ranks.contains_key("aster"));

        // Answered whole, only the new volumes count.
        let whole = [answer("bybit", Standing::Complete, &[("b", 4.0)])];
        let volumes = Volumes::of(&whole, &remembered);
        assert_eq!(ranks(&volumes, "bybit"), [("b".to_owned(), 4.0)]);
    }

    #[test]
    fn the_ranks_are_saved_small_and_rarely() {
        let hour = SAVE_EVERY.as_secs_f64() * 1000.0;
        let ids: Vec<String> = (0..60).map(|n| format!("m{n:02}")).collect();
        let known: Vec<(&str, f64)> = ids
            .iter()
            .enumerate()
            .map(|(n, id)| (id.as_str(), n as f64 + 0.5))
            .collect();
        let mut remembered = Remembered::default();
        assert!(remembered.due(0.0).is_none(), "nothing to save");
        remembered.learn(&Volumes::of(
            &[answer("bybit", Standing::Complete, &known)],
            &Remembered::default(),
        ));

        // The markets an empty search lists, their volumes whole dollars.
        let saved = remembered.due(1000.0).expect("the first save");
        assert_eq!(saved["bybit"].len(), TOP_PER_EXCHANGE);
        assert_eq!(saved["bybit"]["m59"], 59);
        assert_eq!(saved["bybit"]["m35"], 35);

        // Once an hour, or when another exchange is known; a clock set back
        // does not hold it off.
        assert!(remembered.due(hour).is_none());
        assert!(remembered.due(hour + 1000.0).is_some());
        remembered.learn(&Volumes::of(
            &[answer("aster", Standing::Complete, &[("x", 1.0)])],
            &Remembered::default(),
        ));
        assert_eq!(remembered.due(hour + 2000.0).expect("a new one").len(), 2);
        assert!(remembered.due(0.0).is_some());
    }

    #[test]
    fn a_search_that_opens_before_its_ranks_settles_until_it_is_touched() {
        let both = Shared::new(directory(&[
            got(
                "bybit",
                &[
                    row("bybit", "BTC", "USDT", "perp"),
                    row("bybit", "ETH", "USDT", "perp"),
                ],
            ),
            got("hyperliquid", &[row("hyperliquid", "BTC", "USDC", "perp")]),
        ]));
        let bybit = |btc: f64| {
            [
                (id("bybit", "BTC", "USDT", "perp"), btc),
                (id("bybit", "ETH", "USDT", "perp"), 5.0),
            ]
        };
        let hype = (id("hyperliquid", "BTC", "USDC", "perp"), 30.0);
        let first = Volumes {
            awaited: vec!["hyperliquid".to_owned()],
            ..volumes(&bybit(9.0))
        };
        let all = |btc: f64| {
            let mut known = bybit(btc).to_vec();
            known.push(hype.clone());
            volumes(&known)
        };
        const BYBIT: [&str; 2] = ["bybit BTC/USDT PERP", "bybit ETH/USDT PERP"];
        const HYPERLIQUID: &str = "hyperliquid BTC/USDC PERP";

        // Untouched, an exchange that answers later takes its place; the
        // one there keeps the volumes it was listed by.
        let mut search = Search::default();
        assert_eq!(listed(&search.follow("", &both, &first).unwrap()), BYBIT);
        let found = search.follow("", &both, &all(1.0)).unwrap();
        assert_eq!(listed(&found), [HYPERLIQUID, BYBIT[0], BYBIT[1]]);
        // With everything there, it has settled.
        assert!(search.follow("", &both, &all(1.0)).is_none());
        assert!(!search.settling);

        // Touched, it goes below; so it does when something was typed.
        for typed in [false, true] {
            let mut search = Search::default();
            search.follow("", &both, &first).unwrap();
            if typed {
                search.follow("u", &both, &first).unwrap();
            } else {
                search.touch();
            }
            let text = if typed { "u" } else { "" };
            let found = search.follow(text, &both, &all(1.0)).unwrap();
            assert_eq!(listed(&found)[..2], BYBIT, "typed: {typed}");
        }
    }

    #[test]
    fn only_typing_moves_the_rows_a_search_lists() {
        let bybit = got(
            "bybit",
            &[
                row("bybit", "BTC", "USDT", "perp"),
                row("bybit", "ETH", "USDT", "perp"),
            ],
        );
        let hyperliquid = got("hyperliquid", &[row("hyperliquid", "BTC", "USDC", "perp")]);
        let of = |got: &[Got]| Shared::new(directory(got));
        let both = of(&[bybit.clone(), hyperliquid.clone()]);
        let btc = (id("bybit", "BTC", "USDT", "perp"), 9.0);
        let eth = (id("bybit", "ETH", "USDT", "perp"), 5.0);
        let hype = (id("hyperliquid", "BTC", "USDC", "perp"), 30.0);

        // The first run ever, in the user's hands: exchanges appear as they
        // answer, each below those already there, however much it trades.
        let mut search = Search::default();
        let awaited = |awaited: &[&str], known: &[(String, f64)]| Volumes {
            awaited: awaited.iter().map(|id| (*id).to_owned()).collect(),
            ..volumes(known)
        };
        let none = awaited(&["bybit", "hyperliquid"], &[]);
        assert!(search.follow("", &both, &none).unwrap().is_empty());
        search.touch();
        let one = awaited(&["hyperliquid"], &[btc.clone(), eth.clone()]);
        let found = search.follow("", &both, &one).unwrap();
        assert_eq!(
            listed(&found),
            ["bybit BTC/USDT PERP", "bybit ETH/USDT PERP"]
        );
        let all = volumes(&[btc.clone(), eth.clone(), hype.clone()]);
        let found = search.follow("", &both, &all).unwrap();
        assert_eq!(
            listed(&found),
            [
                "bybit BTC/USDT PERP",
                "bybit ETH/USDT PERP",
                "hyperliquid BTC/USDC PERP",
            ]
        );

        // Volumes that change the order wait for the user.
        let moved = volumes(&[(btc.0.clone(), 1.0), eth.clone(), hype.clone()]);
        assert!(search.follow("", &both, &moved).is_none());
        // So does a catalog: what it adds goes below, and what it no longer
        // lists stays.
        let changed = of(&[
            got(
                "bybit",
                &[
                    row("bybit", "AAA", "USDT", "perp"),
                    row("bybit", "ETH", "USDT", "perp"),
                ],
            ),
            hyperliquid,
        ]);
        let found = search.follow("", &changed, &moved).unwrap();
        assert_eq!(
            listed(&found),
            [
                "bybit BTC/USDT PERP",
                "bybit ETH/USDT PERP",
                "hyperliquid BTC/USDC PERP",
                "bybit AAA/USDT PERP",
            ]
        );

        // Typing takes everything into account.
        let found = search.follow("usd", &changed, &moved).unwrap();
        assert_eq!(
            listed(&found),
            [
                "hyperliquid BTC/USDC PERP",
                "bybit ETH/USDT PERP",
                "bybit AAA/USDT PERP",
            ]
        );
    }
}
