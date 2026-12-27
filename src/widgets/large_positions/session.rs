//! The Large Positions' session ([`LargeSession`]): its watches, the lean of
//! the wallets followed, what is to be said of the exchanges shown, and the
//! two tables its view shows (the widget's data, described in the parent
//! module).

use std::rc::Rc;

use nsh_core::prelude::*;

use super::settings::{ChangeColumn, LargePositionsSettings, List, PositionColumn};
use crate::{
    data::{
        DataServices, Keyed, SessionScope, Shared,
        ferris::{
            Party,
            census::{
                Census, CensusPosition, Change, ChangeKind, Changes, Held, Liquidation, Positions,
                Rest,
            },
        },
        markets::{Finder, Found},
        net::{QueryState, Watch},
        portfolio::Account,
    },
    exchanges, format,
    shell::clock::{self, ClockPrefs},
    widgets::{
        common::{
            accounts::{Called, WalletCard, WalletNames},
            figures::Sign,
            request::{Standing, Words, data_of},
            table::{self, Rows, Table, TableSettings, Tone, none},
        },
        liquidation_map::session::{Asset, UNAVAILABLE, assets, is_absent, market_of},
        top_traders::session::{dollars, made},
        whale_tape::traders::Traders,
    },
};

/// The words its requests are warned of in.
const WORDS: Words = Words {
    kept: "showing them as they last came",
    ..Words::about("Lattice's server")
};

/// Whose a row is, as the census says it.
#[derive(Clone, Copy)]
pub(super) struct Who<'a> {
    pub exchange: &'static str,
    pub address: Option<&'a str>,
    /// Its account's number, on Lighter.
    pub account: Option<u64>,
    /// What it calls itself in public.
    pub name: Option<&'a str>,
}

impl Who<'_> {
    /// Its address, as far as it is known here (tracked).
    fn known(self, traders: &Traders) -> Option<String> {
        let numbered = || traders.address(Party::Account(self.account?));
        self.address.map(str::to_owned).or_else(numbered)
    }

    /// What it is called (tracked): as every wallet is, or its number while
    /// whose it is is not known.
    pub fn called(self, traders: &Traders, names: WalletNames) -> Called {
        if let Some(address) = self.known(traders) {
            return names.called_or(&address, self.name);
        }
        let number = self.account.map(|number| format!("#{number}"));
        Called {
            text: self
                .name
                .map(str::to_owned)
                .or(number)
                .unwrap_or_else(|| "Not known".to_owned()),
            yours: false,
        }
    }

    /// The whole of it, for a tooltip (tracked).
    pub fn spelled(self, traders: &Traders, names: WalletNames) -> String {
        match (self.known(traders), self.account) {
            (Some(address), _) => names.spelled(&address),
            (None, Some(number)) => format!(
                "{} account {number}: press to see whose it is",
                exchanges::display_name(self.exchange)
            ),
            (None, None) => "Lattice's server does not know whose it is".to_owned(),
        }
    }

    /// Whether a press can open its card, which has nothing to show of an
    /// exchange whose accounts are not read here.
    pub fn opens(self, traders: &Traders) -> bool {
        traders.reads(self.exchange) && (self.address.is_some() || self.account.is_some())
    }

    /// Opens `card` on it, asking whose it is first where only its number is
    /// known.
    pub fn open(self, traders: &Rc<Traders>, card: WalletCard) {
        match (self.address, self.account) {
            (Some(address), _) => card.open(Account {
                venue: self.exchange.to_owned(),
                address: address.to_owned(),
            }),
            (None, Some(number)) => traders.open(Party::Account(number), self.exchange, card),
            (None, None) => {}
        }
    }
}

/// What a table's rows share.
pub(super) trait Followed {
    fn who(&self) -> Who<'_>;
    /// The exchange, its own id of the market, and the coin that is in.
    fn market(&self) -> (&'static str, &str, &str);
}

/// One position, as its row shows it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Holding {
    pub exchange: &'static str,
    /// What its market is in.
    pub coin: String,
    pub mark: Option<f64>,
    /// In dollars, at the mark.
    pub value: Option<f64>,
    pub held: CensusPosition,
}

impl Holding {
    pub fn side(&self) -> &'static str {
        if self.held.size > 0.0 {
            "Long"
        } else {
            "Short"
        }
    }

    /// How far the mark has to move for it to be liquidated, as a fraction of
    /// it: below zero when it has to fall.
    pub fn away(&self) -> Option<f64> {
        let mark = self.mark?;
        match self.held.liquidation {
            Liquidation::At(price) => Some((price - mark) / mark),
            Liquidation::None | Liquidation::NotRead => None,
        }
    }
}

impl Followed for Holding {
    fn who(&self) -> Who<'_> {
        Who {
            exchange: self.exchange,
            address: self.held.address.as_deref(),
            account: self.held.account_id,
            name: self.held.name.as_deref(),
        }
    }

    fn market(&self) -> (&'static str, &str, &str) {
        (self.exchange, &self.held.market, &self.coin)
    }
}

/// One change, as its row shows it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Moved {
    pub exchange: &'static str,
    pub coin: String,
    pub change: Change,
}

impl Moved {
    /// What was done to the position.
    pub fn did(&self) -> &'static str {
        match self.change.kind {
            ChangeKind::Opened => "Opened",
            ChangeKind::Added => "Added",
            ChangeKind::Reduced => "Reduced",
            ChangeKind::Closed => "Closed",
            ChangeKind::Flipped => "Flipped",
            ChangeKind::Liquidated => "Liquidated",
        }
    }
}

impl Followed for Moved {
    fn who(&self) -> Who<'_> {
        Who {
            exchange: self.exchange,
            address: self.change.address.as_deref(),
            account: self.change.account_id,
            name: self.change.name.as_deref(),
        }
    }

    fn market(&self) -> (&'static str, &str, &str) {
        (self.exchange, &self.change.market, &self.coin)
    }
}

/// The positions of the exchanges shown, the largest first.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Holdings {
    pub rows: Vec<Holding>,
    /// Those too small, or too many, to be listed, added up.
    pub rest: Rest,
}

impl Rows for Holdings {
    type Row = Holding;

    fn rows(&self) -> &[Holding] {
        &self.rows
    }
}

/// Their changes, the newest first.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Moves {
    pub rows: Vec<Moved>,
    /// Some of the day are left out: there were too many.
    pub cut: bool,
}

impl Rows for Moves {
    type Row = Moved;

    fn rows(&self) -> &[Moved] {
        &self.rows
    }
}

/// What an exchange answered, by its id.
type Answers<T> = Vec<(&'static str, Option<Shared<T>>)>;

/// What `census` calls the market `id` of `exchange`, and its mark price; its
/// id where the count does not list it.
fn named(census: &Census, exchange: &str, id: &str) -> (String, Option<f64>) {
    let venue = census.venue(exchange);
    let market = venue.and_then(|venue| venue.markets.iter().find(|market| market.market == id));
    market.map_or_else(
        || (id.to_owned(), None),
        |market| (market.base.clone(), market.mark_price),
    )
}

/// The positions in `answers` as one list, named and priced by `census`.
pub(super) fn holdings(census: &Census, answers: &Answers<Positions>) -> Holdings {
    let mut all = Holdings::default();
    for (exchange, positions) in answers {
        let Some(Shared(positions)) = positions else {
            continue;
        };
        all.rest.long += positions.rest.long;
        all.rest.short += positions.rest.short;
        all.rest.positions += positions.rest.positions;
        all.rows.extend(positions.positions.iter().map(|held| {
            let (coin, mark) = named(census, exchange, &held.market);
            let mark = positions.mark_price.or(mark).filter(|mark| *mark > 0.0);
            Holding {
                exchange,
                coin,
                mark,
                value: mark.map(|mark| held.size.abs() * mark),
                held: held.clone(),
            }
        }));
    }
    let value = |row: &Holding| row.value.unwrap_or(f64::NEG_INFINITY);
    all.rows.sort_by(|a, b| value(b).total_cmp(&value(a)));
    all
}

/// The changes in `answers` as one list, named by `census`.
pub(super) fn moves(census: &Census, answers: &Answers<Changes>) -> Moves {
    let mut all = Moves::default();
    for (exchange, changes) in answers {
        let Some(Shared(changes)) = changes else {
            continue;
        };
        all.cut |= changes.cut;
        all.rows.extend(changes.changes.iter().map(|change| Moved {
            exchange,
            coin: named(census, exchange, &change.market).0,
            change: change.clone(),
        }));
    }
    let time = |row: &Moved| row.change.before_ms;
    all.rows.sort_by(|a, b| time(b).total_cmp(&time(a)));
    all
}

/// Which way the wallets followed lean.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Leaning {
    /// What part of all they hold is long, by value.
    pub tracked: Option<f64>,
    /// The same of those that made money over the last 30 days.
    pub in_profit: Option<f64>,
    /// How many wallets each rests on.
    pub wallets: Option<f64>,
    pub profitable: Option<f64>,
    /// What part of the longs open they hold, and of the shorts.
    pub covers: [Option<f64>; 2],
}

/// `held` added up, over the exchanges that say.
#[derive(Default)]
struct Sum {
    long: f64,
    short: f64,
    wallets: Option<f64>,
}

impl Sum {
    fn add(&mut self, held: &Held) {
        if let (Some(long), Some(short)) = (held.long, held.short) {
            self.long += long;
            self.short += short;
            if let Some(wallets) = held.wallets {
                *self.wallets.get_or_insert(0.0) += wallets;
            }
        }
    }

    fn long_share(&self) -> Option<f64> {
        let both = self.long + self.short;
        (both > 0.0).then(|| self.long / both)
    }
}

/// How the wallets followed on `venues` lean in `asset`, or in all they hold.
/// The counts are Ferris's: it has every wallet, and the lists here only the
/// large positions.
pub(super) fn leaning(census: &Census, venues: &[&'static str], asset: Option<&str>) -> Leaning {
    let (mut all, mut in_profit) = (Sum::default(), Sum::default());
    // Dollars covered and open, a side each, where both are known.
    let mut sides = [(0.0, 0.0); 2];
    for exchange in venues {
        let Some(venue) = census.venue(exchange) else {
            continue;
        };
        let market = asset.map(|asset| market_of(census, exchange, asset));
        let lean = match market {
            None => &venue.lean,
            Some(Some(market)) => &market.lean,
            Some(None) => continue,
        };
        all.add(&lean.all);
        in_profit.add(&lean.in_profit);
        let markets = match market {
            Some(market) => market.map(std::slice::from_ref).unwrap_or_default(),
            None => &venue.markets,
        };
        for market in markets {
            let (covers, held) = (&market.coverage, &market.lean.all);
            let each = [(covers.long, held.long), (covers.short, held.short)];
            for (side, (covered, held)) in sides.iter_mut().zip(each) {
                let Some(covered) = covered else { continue };
                // Against a pool less can be open on one side than on the
                // other, and the open interest is the larger one's: what is
                // held says what its own side comes to.
                let open = match held {
                    Some(held) if held > 0.0 && covered > 0.0 => Some(held / covered),
                    _ => market.open_interest,
                };
                if let Some(open) = open {
                    side.0 += covered * open;
                    side.1 += open;
                }
            }
        }
    }
    Leaning {
        tracked: all.long_share(),
        in_profit: in_profit.long_share(),
        wallets: all.wallets,
        profitable: in_profit.wallets,
        covers: sides.map(|(covered, open)| (open > 0.0).then(|| covered / open)),
    }
}

/// A share in whole percent; a dash for one that is not known.
fn percent(share: Option<f64>) -> String {
    match share.map(|share| share * 100.0) {
        None => none().0,
        Some(percent) if percent > 0.0 && percent < 0.5 => "under 1%".to_owned(),
        Some(percent) => format!("{}%", format::grouped(percent, 0)),
    }
}

impl Leaning {
    /// `Tracked: 46% long · In profit over 30 days: 58% long · covers 30% of
    /// longs, 35% of shorts`.
    pub fn says(&self) -> String {
        let [longs, shorts] = self.covers.map(percent);
        format!(
            "Tracked: {} long · In profit over 30 days: {} long · covers {longs} of longs, \
             {shorts} of shorts",
            percent(self.tracked),
            percent(self.in_profit),
        )
    }

    /// What each figure rests on.
    pub fn detail(&self) -> String {
        let count = |wallets: Option<f64>| match wallets {
            Some(1.0) => "1 wallet".to_owned(),
            Some(wallets) => format!("{} wallets", format::grouped(wallets, 0)),
            None => "an unknown number of wallets".to_owned(),
        };
        format!(
            "Tracked: what part of all they hold is long, by value, over {}.\nIn profit over 30 \
             days: the same over the {} known to have made money. A wallet whose profit is not \
             known is in the first figure alone.\nCovers: what part of the open interest they \
             hold. Who holds the rest is not known.",
            count(self.wallets),
            count(self.profitable),
        )
    }
}

/// What is to be said of the exchanges shown: that one is still being read,
/// or does not have the coin.
pub(super) fn notes(census: &Census, venues: &[&'static str], asset: Option<&str>) -> Vec<String> {
    let mut said = Vec::new();
    for exchange in venues {
        let name = exchanges::display_name(exchange);
        let Some(venue) = census.venue(exchange) else {
            said.push(format!("{name}: Lattice's server has not counted it."));
            continue;
        };
        if asset.is_some_and(|asset| market_of(census, exchange, asset).is_none()) {
            said.push(format!("{name}: no positions in this market are followed."));
        } else if venue.filling {
            let [long, _] = leaning(census, &[exchange], asset).covers;
            let long = percent(long);
            said.push(format!(
                "{name}: Reading positions, {long} of longs so far."
            ));
        }
    }
    said
}

/// The exchanges whose accounts have not been read for a while, on the clock
/// `prefs` set.
pub(super) fn old(census: &Census, venues: &[&'static str], prefs: ClockPrefs) -> Vec<String> {
    let venues = venues.iter().filter_map(|exchange| census.venue(exchange));
    venues
        .filter(|venue| venue.stale)
        .map(|venue| {
            let name = exchanges::display_name(&venue.exchange);
            match venue.fetched_ms {
                Some(ms) => format!("{name}: Positions as of {}.", time_text(ms, prefs)),
                None => format!("{name}: Positions are not being read."),
            }
        })
        .collect()
}

/// `Dec 27 14:05`: `ms` on the clock `prefs` set.
pub(super) fn time_text(ms: f64, prefs: ClockPrefs) -> String {
    clock::format_day_time((ms / 1000.0).floor() as i64, prefs)
}

/// What a wallet's cell reads.
pub(super) fn wallet_cell(
    row: &impl Followed,
    traders: &Traders,
    names: WalletNames,
) -> (String, Tone) {
    let called = row.who().called(traders, names);
    let tone = if called.yours {
        Tone::Plain
    } else {
        Tone::Muted
    };
    (called.text, tone)
}

/// What the cell of `row` reads in `column`; the wallet's is
/// [`wallet_cell`]'s.
pub(super) fn position_cell(row: &Holding, column: PositionColumn) -> (String, Tone) {
    let price = |price: Option<f64>| {
        price.map_or_else(none, |price| (format::price_text(price), Tone::Plain))
    };
    match column {
        PositionColumn::Wallet => none(),
        PositionColumn::Market => (row.coin.clone(), Tone::Plain),
        PositionColumn::Side => (row.side().to_owned(), way(row.held.size)),
        PositionColumn::Value => dollars(row.value),
        PositionColumn::Entry => price(row.held.entry_price),
        PositionColumn::Liquidation => row
            .away()
            .map_or_else(none, |away| (format::signed_percent(away), Tone::Plain)),
        PositionColumn::Leverage => row.held.leverage.map_or_else(none, |times| {
            (format!("{}x", format::quantity(times)), Tone::Muted)
        }),
        PositionColumn::Pnl => made(row.held.pnl_30d),
    }
}

/// `size` as its cell has room for: in short from a hundred thousand on.
/// The tooltip has the whole of it.
fn size_text(size: f64) -> String {
    if size.abs() < 100_000.0 {
        return format::quantity(size);
    }
    let sign = if size < 0.0 { "-" } else { "" };
    format!("{sign}{}", format::compact_count(size.abs()))
}

/// The color of a size: a long's, a short's, or nothing's.
fn way(size: f64) -> Tone {
    if size > 0.0 {
        Sign::Up.into()
    } else if size < 0.0 {
        Sign::Down.into()
    } else {
        Tone::Muted
    }
}

/// What the cell of a position says on hover.
pub(super) fn position_says(row: &Holding, column: PositionColumn) -> String {
    let coin = &row.coin;
    match column {
        PositionColumn::Value => {
            let size = format::quantity(row.held.size.abs());
            match row.mark {
                Some(mark) => format!("{size} {coin} at a mark of {}", format::price_text(mark)),
                None => format!("{size} {coin}, whose mark price is not known"),
            }
        }
        PositionColumn::Liquidation => match row.held.liquidation {
            Liquidation::At(price) => {
                let price = format::price_text(price);
                let cross = if row.held.cross == Some(true) {
                    ". It moves with the wallet's other positions, which share its margin"
                } else {
                    ""
                };
                format!("Liquidated at {price}{cross}.")
            }
            Liquidation::None => "The exchange says it has no liquidation price.".to_owned(),
            Liquidation::NotRead => {
                "Its liquidation price is not known: the price has passed the one last read, or this \
                 account is not among those read one by one."
                    .to_owned()
            }
        },
        PositionColumn::Leverage => match row.held.cross {
            Some(true) => "Cross margin: the whole account backs it.".to_owned(),
            Some(false) => "Isolated margin: it has its own.".to_owned(),
            None => "How it is margined is not known.".to_owned(),
        },
        PositionColumn::Pnl => profit_says(row.held.pnl_30d),
        PositionColumn::Entry if row.held.entry_price.is_none() => {
            "The price it was opened at is not known.".to_owned()
        }
        _ => PositionColumn::hint_of(column),
    }
}

fn profit_says(profit: Option<f64>) -> String {
    match profit {
        Some(_) => "What the wallet made on the exchange over the last 30 days.".to_owned(),
        None => "What the wallet made is not known, so it is not among those in profit.".to_owned(),
    }
}

impl PositionColumn {
    fn hint_of(self) -> String {
        table::Column::hint(self).to_owned()
    }
}

/// What the cell of `row` reads in `column`, on the clock `prefs` set.
pub(super) fn change_cell(row: &Moved, column: ChangeColumn, prefs: ClockPrefs) -> (String, Tone) {
    let change = &row.change;
    let size = |size: f64| (size_text(size), way(size));
    match column {
        ChangeColumn::Wallet => none(),
        ChangeColumn::Time => (time_text(change.before_ms, prefs), Tone::Muted),
        ChangeColumn::Market => (row.coin.clone(), Tone::Plain),
        ChangeColumn::Kind => (row.did().to_owned(), Tone::Plain),
        ChangeColumn::From => size(change.from),
        ChangeColumn::To => size(change.to),
        ChangeColumn::Value => dollars(change.notional),
        ChangeColumn::Price => change
            .mark_price
            .map_or_else(none, |price| (format::price_text(price), Tone::Muted)),
        ChangeColumn::Pnl => made(change.pnl_30d),
    }
}

/// What the cell of a change says on hover.
pub(super) fn change_says(row: &Moved, column: ChangeColumn, prefs: ClockPrefs) -> String {
    let change = &row.change;
    match column {
        ChangeColumn::Time => match change.after_ms {
            Some(after) if after < change.before_ms => format!(
                "Between {} and {}: the two times the wallet was read.",
                time_text(after, prefs),
                time_text(change.before_ms, prefs)
            ),
            Some(_) => "The time of the trade.".to_owned(),
            None => "By then: when it was before is not known.".to_owned(),
        },
        ChangeColumn::From | ChangeColumn::To => format!(
            "From {} to {} {}",
            format::quantity(change.from),
            format::quantity(change.to),
            row.coin
        ),
        ChangeColumn::Pnl => profit_says(change.pnl_30d),
        ChangeColumn::Kind if change.kind == ChangeKind::Liquidated => {
            "Closed by the exchange, in part or whole.".to_owned()
        }
        _ => table::Column::hint(column).to_owned(),
    }
}

/// What is asked of an exchange: its own id of the market, or every one, and
/// the least a row is worth.
type Asked = (&'static str, Option<String>, u32);

/// The requests a table's rows come from, an exchange each.
type Feeds<T> = Signal<Vec<(&'static str, ReadSignal<QueryState<T>>)>>;

/// Watches what `wanted` asks, under `scope`'s session: what is no longer
/// wanted is let go once the rest is held.
fn follow<T: 'static>(
    scope: SessionScope,
    wanted: Memo<Vec<Asked>>,
    watch: impl Fn(&Asked) -> Watch<T> + 'static,
) -> Feeds<T> {
    let held = Keyed::<Asked, Watch<T>>::default();
    let feeds = signal(Vec::new());
    effect(move || {
        let wanted = wanted.get();
        untracked(|| {
            held.follow(
                wanted.into_iter().map(|asked| (asked.clone(), asked)),
                |_, _| true,
                |asked| scope.run(|| watch(asked)),
            );
            feeds.set(held.with(|held| {
                let state =
                    |((exchange, ..), watch): &(Asked, Watch<T>)| (*exchange, watch.state());
                held.iter().map(state).collect()
            }));
        });
    });
    feeds
}

/// How the requests of `feeds` stand as one, and what is wrong with them.
fn stand<T: 'static>(feeds: Feeds<T>, what: &'static str) -> (Memo<Standing>, Memo<Vec<String>>) {
    let each = computed(move || {
        feeds.with(|feeds| {
            let stands = feeds.iter().map(|(exchange, state)| {
                // Whether it is old is the count's to say.
                (*exchange, Standing::read(Some(*state), |_| false))
            });
            stands.collect::<Vec<_>>()
        })
    });
    let whole = computed(move || {
        each.with(|each| {
            let mut stands = each.iter().map(|(_, standing)| standing);
            if each.is_empty() || stands.clone().any(Standing::has_data) {
                return Standing::Ready;
            }
            let failed = stands.find(|standing| matches!(standing, Standing::Failed(_)));
            failed.cloned().unwrap_or(Standing::Loading)
        })
    });
    let troubles = computed(move || {
        each.with(|each| {
            let said = each.iter().filter_map(|(exchange, standing)| {
                let of = format!("{} {what}", exchanges::display_name(exchange));
                standing.warning(&WORDS, &of)
            });
            said.collect::<Vec<_>>()
        })
    });
    (whole, troubles)
}

/// What each of `feeds` last got: the same while no reply came.
fn answers<T: 'static>(feeds: Feeds<T>) -> Memo<Answers<T>> {
    computed(move || {
        feeds.with(|feeds| {
            let got = feeds
                .iter()
                .map(|(exchange, state)| (*exchange, data_of(Some(*state)).map(Shared)));
            got.collect()
        })
    })
}

/// One of its tables, and how what it is made of stands.
pub(super) struct Board<L: Rows> {
    pub table: Signal<Shared<Table<L>>>,
    pub standing: Memo<Standing>,
    pub troubles: Memo<Vec<String>>,
}

/// A Large Positions' session state.
pub(crate) struct LargeSession {
    /// The coins the exchanges shown have positions in.
    pub(super) assets: Memo<Vec<Asset>>,
    /// Whether the picker of them is open, and what is typed in it.
    pub(super) picking: Signal<bool>,
    pub(super) typed: Signal<String>,
    /// The count of every exchange, once it came.
    pub(super) census: Memo<Option<Shared<Census>>>,
    pub(super) leaning: Memo<Option<Leaning>>,
    pub(super) positions: Board<Holdings>,
    pub(super) changes: Board<Moves>,
    /// Whose the numbered accounts are, and opens their cards.
    pub(super) traders: Rc<Traders>,
    finder: Finder,
    counts: Memo<Standing>,
    absent: Memo<bool>,
    _census: Watch<Census>,
}

impl LargeSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<LargePositionsSettings>,
    ) -> Self {
        let ferris = services.ferris.clone();
        let watch = ferris.queries().watch(ferris.census_query());
        let state = watch.state();
        let census = computed(move || data_of(Some(state)).map(Shared));
        let counts = computed(move || Standing::read(Some(state), |_| false));
        let absent = computed(move || {
            state.with(|state| state.data.is_none() && state.error.as_ref().is_some_and(is_absent))
        });

        // What is asked of each exchange that is counted and has the coin,
        // for the table that shows.
        let wanted = move |list: List| {
            computed(move || {
                settings.with(|settings| {
                    census.with(|census| {
                        let Some(Shared(census)) =
                            census.as_ref().filter(|_| settings.list() == list)
                        else {
                            return Vec::new();
                        };
                        let asked = |exchange: &&'static str| {
                            census.venue(exchange)?;
                            let market = match settings.asset() {
                                Some(asset) => {
                                    Some(market_of(census, exchange, asset)?.market.clone())
                                }
                                None => None,
                            };
                            Some((*exchange, market, settings.least().dollars()))
                        };
                        settings.venues().iter().filter_map(asked).collect()
                    })
                })
            })
        };
        let held = {
            let ferris = ferris.clone();
            follow(
                scope,
                wanted(List::Positions),
                move |(exchange, market, least)| {
                    let query =
                        ferris.census_positions_query(exchange, market.as_deref(), Some(*least));
                    ferris.queries().watch(query)
                },
            )
        };
        let changed = follow(
            scope,
            wanted(List::Changes),
            move |(exchange, market, least)| {
                let query = ferris.census_changes_query(exchange, market.as_deref(), *least);
                ferris.queries().watch(query)
            },
        );

        let positions = {
            let (standing, troubles) = stand(held, "positions");
            let got = answers(held);
            let list = computed(move || {
                let census = census.get()?;
                Some(Shared::new(got.with(|got| holdings(&census.0, got))))
            });
            Board {
                table: table::kept(
                    scope,
                    move || list.get().map(|list| list.0),
                    move |list| {
                        let (column, descending) = settings.with(|settings| {
                            let order = settings.positions();
                            (order.sort(), order.descending())
                        });
                        table::order_of(list, column, descending, |_| true)
                    },
                ),
                standing,
                troubles,
            }
        };
        let changes = {
            let (standing, troubles) = stand(changed, "changes");
            let got = answers(changed);
            let list = computed(move || {
                let census = census.get()?;
                Some(Shared::new(got.with(|got| moves(&census.0, got))))
            });
            Board {
                table: table::kept(
                    scope,
                    move || list.get().map(|list| list.0),
                    move |list| {
                        let (column, descending) = settings.with(|settings| {
                            let order = settings.changes();
                            (order.sort(), order.descending())
                        });
                        table::order_of(list, column, descending, |_| true)
                    },
                ),
                standing,
                troubles,
            }
        };

        let leaning = computed(move || {
            census.with(|census| {
                let Shared(census) = census.as_ref()?;
                Some(settings.with(|s| leaning(census, s.venues(), s.asset())))
            })
        });
        let assets = computed(move || {
            census.with(|census| {
                census.as_ref().map_or_else(Vec::new, |census| {
                    settings.with(|settings| assets(&census.0, settings.venues()))
                })
            })
        });
        let venues = computed(move || {
            settings.with(|settings| {
                let venues = settings.venues().iter();
                venues.map(|venue| (*venue).to_owned()).collect()
            })
        });

        Self {
            assets,
            picking: signal(false),
            typed: signal(String::new()),
            census,
            leaning,
            positions,
            changes,
            traders: Rc::new(Traders::new(scope, services.portfolio.clone(), venues)),
            finder: services.markets.finder(),
            counts,
            absent,
            _census: watch,
        }
    }

    /// What is wrong with the count itself (tracked), without which nothing
    /// shows.
    pub(super) fn trouble(&self) -> Option<String> {
        if self.absent.get() {
            return Some(UNAVAILABLE.to_owned());
        }
        self.counts
            .with(|standing| standing.warning(&WORDS, "wallets' positions"))
    }

    /// Whether the count is on its way (tracked).
    pub(super) fn is_loading(&self) -> bool {
        self.counts.with(|standing| *standing == Standing::Loading)
    }

    /// The market of `row`, once its exchange's catalog has arrived
    /// (tracked).
    pub(super) fn market(&self, row: &impl Followed) -> Option<Found> {
        let (exchange, id, coin) = row.market();
        self.finder
            .held(exchange, id)
            .or_else(|| self.finder.held(exchange, coin))
    }
}
