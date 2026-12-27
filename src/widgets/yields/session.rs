//! The Yields' session ([`YieldsSession`]): the rates, the funding of the
//! market they are held against, and the table its view shows of both (the
//! widget's data, described in the parent module).

use nsh_core::{prelude::*, time::unix_ms};

use super::settings::{Column, Show, YieldsSettings};
use crate::{
    data::{
        SessionScope, Shared,
        ferris::{
            Capabilities, Credit, Ferris, MarketSelection, MarketType, StatsFieldName,
            market_stats::FieldState,
            universe::{FeedSnap, is_dollar},
            yields::{DOLLAR, Kind, Yield, YieldList},
        },
        net::Watch,
    },
    exchanges, format,
    widgets::{
        common::{
            figures::Sign,
            request::{self, Standing, Words},
            table::{self, Rows, Table, TableSettings, Tone, none},
        },
        funding_rates::session::{Rate, interval_text},
        market_data::{
            figures::statistics,
            session::{Feed, follow_scopes, snaps_of},
        },
    },
};

/// The words the strip over the table warns of the rates in.
pub(super) const WORDS: Words = Words {
    source: "DefiLlama",
    last: "these are the last",
    kept: "showing them as they last came",
};
/// What is said of a server that has no such rates.
pub(super) const UNAVAILABLE: &str = "Yields are not available from Lattice's server.";
/// The fields asked of the perpetuals: the ones the Funding Arb Finder asks
/// for, so the two share their requests.
const FIELDS: [StatsFieldName; 3] = [
    StatsFieldName::Funding,
    StatsFieldName::MarkPrice,
    StatsFieldName::Volume24h,
];

/// What a perpetual pays now.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Funding {
    /// Percent a year, not compounded: positive is what a short receives.
    pub apr: f64,
    /// The same as the API wrote it.
    pub written: Rate,
    /// How often it is paid (`8h`).
    pub interval: String,
    /// Older than its exchange's rates are good for.
    pub stale: bool,
}

/// The funding of `market` as of `now`, or why there is none; `known`: the
/// statistics its exchange has are in `snaps`.
pub(super) fn funding_of(
    market: &MarketSelection,
    known: Result<bool, &str>,
    snaps: &[FeedSnap],
    now: f64,
) -> Result<Funding, String> {
    let exchange = exchanges::display_name(&market.exchange);
    match known {
        Err(error) => return Err(format!("Market statistics could not be loaded: {error}")),
        Ok(false) => return Err(format!("Loading {exchange}'s funding")),
        Ok(true) => {}
    }
    let Some((snap, stats)) = statistics(snaps, market) else {
        let own = || snaps.iter().filter(|snap| !snap.absent());
        if own().any(|snap| snap.snapshot.is_none() && snap.error.is_none()) {
            return Err(format!("Loading {exchange}'s funding"));
        }
        let failed = own().filter(|snap| snap.snapshot.is_none());
        return Err(match failed.filter_map(|snap| snap.error.as_ref()).next() {
            Some(error) => format!(
                "{exchange}'s funding could not be loaded: {}",
                error.message
            ),
            None if own().next().is_none() => {
                format!("{exchange} publishes no funding statistics.")
            }
            None => format!("{exchange}'s statistics do not list this market."),
        });
    };
    let state = snap.effective(stats, StatsFieldName::Funding, now);
    let usable = matches!(state, FieldState::Available | FieldState::Stale);
    let funding = stats.fields.funding.as_ref().filter(|_| usable);
    let funding = funding.and_then(|field| field.value.as_ref());
    let yearly = funding.and_then(|funding| {
        let yearly = funding.equivalents.as_ref()?.annualized_percent.as_ref()?;
        let apr: f64 = yearly.as_str().trim().parse().ok()?;
        apr.is_finite().then(|| (apr, Rate::of(yearly)))
    });
    let Some(((apr, written), funding)) = yearly.zip(funding) else {
        return Err(format!(
            "{exchange} does not say what this market pays a year."
        ));
    };
    Ok(Funding {
        apr,
        written,
        interval: interval_text(funding.payment_interval_ms),
        stale: state == FieldState::Stale,
    })
}

/// The coin of `market`, as the rates name one: a dollar whichever it is.
pub(super) fn coin_of(market: &MarketSelection) -> String {
    if is_dollar(&market.base) {
        DOLLAR.to_owned()
    } else {
        market.base.trim().to_ascii_uppercase()
    }
}

/// The words of a protocol's id that are not written as names are.
const WRITTEN: [(&str, &str); 6] = [
    ("ai", "AI"),
    ("btc", "BTC"),
    ("eth", "ETH"),
    ("usd", "USD"),
    ("usde", "USDe"),
    ("usyc", "USYC"),
];

/// `Aave V3`: the id DefiLlama has of a protocol (`aave-v3`), to be read.
fn name_of(project: &str) -> String {
    let words = project.split(['-', ' ']).filter(|word| !word.is_empty());
    let words = words.map(|word| {
        if let Some((_, written)) = WRITTEN.iter().find(|(id, _)| *id == word) {
            return (*written).to_owned();
        }
        let mut letters = word.chars();
        let first = letters.next().into_iter().flat_map(char::to_uppercase);
        first.chain(letters).collect()
    });
    words.collect::<Vec<String>>().join(" ")
}

/// A rate as the table has it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Row {
    pub name: String,
    pub rate: Yield,
    /// Its supply rate and the perpetual's funding, or why they do not add up.
    pub with_short: Result<f64, String>,
}

/// The rates shown: those that add up with the funding first, by what they add
/// up to, then the rest by their supply rate.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Listing {
    pub rows: Vec<Row>,
    /// No row is of a coin the market's funding is added to.
    pub alone: bool,
    /// The coin that was asked for and nothing is listed of.
    pub without: Option<String>,
    pub credit: Credit,
}

impl Rows for Listing {
    type Row = Row;

    fn rows(&self) -> &[Row] {
        &self.rows
    }
}

/// The rates of `list` that `show` has for `market`, over its `funding`; none
/// for a market that is no perpetual.
pub(super) fn listing_of(
    list: &YieldList,
    market: &MarketSelection,
    show: Show,
    funding: Option<&Result<Funding, String>>,
) -> Listing {
    let coin = coin_of(market);
    let listed = list.yields.iter().any(|rate| rate.asset == coin);
    let takes = |rate: &&Yield| match show {
        Show::Coin if listed => rate.asset == coin,
        Show::Both => rate.asset == coin || rate.asset == DOLLAR,
        // A coin with nothing of its own is held against the dollar.
        Show::Coin | Show::Dollars => rate.asset == DOLLAR,
    };
    let with_short = |rate: &Yield| {
        if rate.asset == DOLLAR {
            return Err("A rate on dollars: there is no coin here to short against.".to_owned());
        }
        let funding = funding.ok_or_else(|| {
            let kind = market.kind.as_str();
            format!("The market is {kind}, which has no funding. Pick the coin's perpetual.")
        })?;
        let funding = funding.as_ref().map_err(Clone::clone)?;
        let apr = rate.apr;
        apr.map(|apr| apr + funding.apr)
            .ok_or_else(|| "What it pays is not known.".to_owned())
    };
    let mut rows: Vec<Row> = list
        .yields
        .iter()
        .filter(takes)
        .map(|rate| Row {
            name: name_of(&rate.project),
            rate: rate.clone(),
            with_short: with_short(rate),
        })
        .collect();
    // Those that add up first; the rest stay by their supply rate.
    let sum = |row: &Row| {
        row.with_short
            .as_ref()
            .map_or(f64::NEG_INFINITY, |sum| *sum)
    };
    rows.sort_by(|a, b| sum(b).total_cmp(&sum(a)));
    Listing {
        alone: funding.is_none() || rows.iter().all(|row| row.rate.asset == DOLLAR),
        rows,
        without: (!listed && show != Show::Dollars).then(|| market.base.clone()),
        credit: list.credit.clone(),
    }
}

/// `2.25%`.
fn percent(rate: f64) -> String {
    format!("{}%", format::grouped(rate, 2))
}

/// What `row`'s cell of `column` reads.
pub(super) fn cell_of(row: &Row, column: Column) -> (String, Tone) {
    let read = |rate: Option<f64>, tone| rate.map_or_else(none, |rate| (percent(rate), tone));
    let rate = &row.rate;
    match column {
        Column::Name => (row.name.clone(), Tone::Plain),
        Column::Chain => match &rate.chain {
            Some(chain) => (chain.clone(), Tone::Muted),
            None => none(),
        },
        Column::Kind => match rate.kind {
            Some(kind) => (kind.label().to_owned(), Tone::Muted),
            None => none(),
        },
        Column::Supply => read(rate.apr, Tone::Plain),
        Column::WithShort => table::change(row.with_short.as_ref().ok().map(|sum| sum / 100.0)),
        Column::Borrow => read(rate.borrow_apr, Tone::Muted),
        Column::Size => rate
            .size_usd
            .map_or_else(none, |usd| (format::compact_usd(usd), Tone::Plain)),
    }
}

/// What the supply rate of `row` is besides its figure.
pub(super) fn supply_hint(row: &Row) -> String {
    let rate = &row.rate;
    if rate.apr.is_none() {
        return "The source does not say what it pays now.".to_owned();
    }
    let mut said = Vec::new();
    if let Some(apy) = rate.apy {
        said.push(format!("{} compounded", percent(apy)));
    }
    if let Some(reward) = rate.apy_reward.filter(|reward| *reward > 0.0) {
        said.push(format!(
            "{} of it in the protocol's own token",
            percent(reward)
        ));
    }
    if let Some(mean) = rate.apy_mean_30d {
        said.push(format!(
            "{} on average over 30 days, compounded",
            percent(mean)
        ));
    }
    if rate.kind == Some(Kind::Staking) {
        said.push("Paid in the staked token's price".to_owned());
    }
    said.join("\n")
}

/// How the sum of `row` came to be under `funding`, or why there is none.
pub(super) fn sum_hint(row: &Row, funding: Option<&Result<Funding, String>>) -> String {
    match (&row.with_short, row.rate.apr, funding) {
        (Err(why), ..) => why.clone(),
        (Ok(_), Some(apr), Some(Ok(funding))) => {
            let paid = if funding.apr < 0.0 {
                "a short pays"
            } else {
                "a short receives"
            };
            format!(
                "{} supplied, and {} funding, which {paid}. Before costs, at today's rates",
                percent(apr),
                format::signed_percent(funding.apr / 100.0)
            )
        }
        _ => String::new(),
    }
}

/// A Yields' session state.
pub(crate) struct YieldsSession {
    /// Held so the capabilities and the rates stay watched for as long as the
    /// session lives.
    _discovery: Watch<Capabilities>,
    _rates: Watch<YieldList>,
    /// What the market pays, or why that is not known; nothing for a market
    /// that is no perpetual.
    pub(super) funding: Memo<Option<Result<Funding, String>>>,
    pub(super) standing: Memo<Standing>,
    /// The rates, in the order the settings name, made again while the widget
    /// shows.
    pub(super) table: Signal<Shared<Table<Listing>>>,
}

impl YieldsSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        settings: Signal<YieldsSettings>,
    ) -> Self {
        let market = computed(move || settings.with(YieldsSettings::market));
        let show = computed(move || settings.with(YieldsSettings::show));
        let sorting = computed(move || settings.with(|s| (s.sort(), s.descending())));
        let rates = scope.run(|| ferris.queries().watch(ferris.yields_query()));
        let rated = Some(rates.state());

        let discovery = ferris.watch_capabilities();
        let found = discovery.state();
        let feeds = signal(Vec::<Feed>::new());
        let scoped = signal(None);
        let polled = computed(move || {
            market.with(|market| {
                (market.kind == MarketType::Perp).then(|| (market.exchange.clone(), market.kind))
            })
        });
        follow_scopes(scope, ferris, found, polled, &FIELDS, feeds, scoped);
        let funding = computed(move || {
            let wanted = polled.get()?;
            let failed = found.with(|state| match (&state.data, &state.error) {
                (None, Some(error)) => Some(error.message.clone()),
                _ => None,
            });
            let known = match &failed {
                Some(error) => Err(error.as_str()),
                None => Ok(scoped.get() == Some(wanted)),
            };
            let snaps = snaps_of(feeds);
            Some(market.with(|market| funding_of(market, known, &snaps, unix_ms())))
        });

        let standing = computed(move || {
            Standing::read_or_missing(
                rated,
                |list| list.credit.stale,
                |error| (error.status == Some(404)).then_some(Standing::Missing),
            )
        });
        let list = computed(move || request::data_of(rated).map(Shared));
        let listing = computed(move || {
            let list = list.get()?;
            let made = market.with(|market| {
                funding.with(|funding| listing_of(&list.0, market, show.get(), funding.as_ref()))
            });
            Some(Shared::new(made))
        });
        let table = table::kept(
            scope,
            move || listing.get().map(|listing| listing.0),
            move |list| {
                let (column, descending) = sorting.get();
                table::order_of(list, column, descending, |_| true)
            },
        );

        Self {
            _discovery: discovery,
            _rates: rates,
            funding,
            standing,
            table,
        }
    }
}

/// Which way a short is paid by `apr`.
pub(super) fn sign_of(funding: &Funding) -> Sign {
    Sign::of(funding.apr, 5)
}
