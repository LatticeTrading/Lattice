//! The Market Totals' session ([`TotalsSession`]): the list its settings
//! name, and the table its view shows of it (the widget's data, described in
//! the parent module).

use std::rc::Rc;

use nsh_core::prelude::*;

use super::settings::{Column, DepthCoin, Group, MarketTotalsSettings};
use crate::{
    data::{
        SessionScope,
        ferris::{
            Ferris,
            coin::Key,
            exchange_comparison::{Compared, Comparison},
            market_totals::{Total, Totals},
        },
        markets::{Finder, Found},
    },
    exchanges, format,
    widgets::common::{
        Shared,
        choice::Choice as _,
        figures::Sign,
        request::{self, Standing, Words},
        table::{self, Rows, Table, TableSettings, Tone},
    },
};

/// The words the strip over the table warns of the list in.
pub(super) const WORDS: Words = Words::about("The recorder");

/// A row of the table: what one exchange, or one coin, adds up to.
pub(crate) struct Line {
    /// The exchange's name, or the coin's ticker.
    pub name: String,
    /// What sets the coin apart from the one of its ticker.
    pub apart: Option<String>,
    pub total: Rc<Total>,
    /// Whether it is a coin.
    pub coin: bool,
    /// Its figures beside the other exchanges', or why there are none.
    comparison: Result<Rc<Compared>, String>,
    /// Whose books those are by.
    depth_coin: DepthCoin,
}

impl Line {
    /// It in a sentence.
    pub fn spoken(&self) -> String {
        Key {
            ticker: &self.name,
            apart: self.apart.as_deref(),
        }
        .spoken()
    }

    /// Whether `typed` (upper case) is in what it reads.
    pub(super) fn has(&self, typed: &str) -> bool {
        let part = |text: &str| text.to_uppercase().contains(typed);
        part(&self.name) || self.apart.as_deref().is_some_and(part)
    }

    /// Its figures beside the other exchanges'.
    pub fn compared(&self) -> Option<&Compared> {
        self.comparison.as_deref().ok()
    }
}

/// The exchanges' comparison as asked for.
#[derive(Clone, PartialEq)]
pub(super) enum Comparing {
    /// Not answered yet, or not asked.
    Loading,
    /// It failed, with this.
    Failed(String),
    Got(Shared<Comparison>),
}

impl Comparing {
    /// What it says of `exchange`, called `name`.
    fn of(&self, exchange: &str, name: &str) -> Result<Rc<Compared>, String> {
        match self {
            Self::Loading => Err("The exchanges are being compared.".to_owned()),
            Self::Failed(error) => Err(format!("The exchanges could not be compared: {error}")),
            Self::Got(comparison) => match comparison.0.exchanges.get(exchange) {
                Some(compared) => Ok(compared.clone()),
                None => Err(format!("{name} is not among the exchanges compared.")),
            },
        }
    }
}

/// The table's list, by open interest.
pub(crate) struct Listing {
    lines: Vec<Line>,
    pub totals: Rc<Totals>,
}

impl Rows for Listing {
    type Row = Line;

    fn rows(&self) -> &[Line] {
        &self.lines
    }
}

impl Listing {
    /// The rows of `totals`, the exchanges beside each other as `comparing`
    /// says, by the books of `depth_coin`.
    pub(super) fn of(totals: Rc<Totals>, comparing: &Comparing, depth_coin: DepthCoin) -> Self {
        let line = |total: &Rc<Total>| {
            let (name, apart) = if totals.coins {
                let key = Key::read(&total.key);
                (key.ticker.to_owned(), key.apart.map(str::to_owned))
            } else {
                (exchanges::display_name(&total.key).to_owned(), None)
            };
            Line {
                comparison: if totals.coins {
                    Err(String::new())
                } else {
                    comparing.of(&total.key, &name)
                },
                name,
                apart,
                total: total.clone(),
                coin: totals.coins,
                depth_coin,
            }
        };
        Self {
            lines: totals.rows.iter().map(line).collect(),
            totals,
        }
    }
}

/// A figure in US dollars as the table writes it.
fn dollars(usd: Option<f64>) -> (String, Tone) {
    match usd {
        Some(usd) => (format::compact_usd(usd), Tone::Plain),
        None => table::none(),
    }
}

/// `percent` as the table writes a part of something.
fn percent(percent: f64) -> String {
    format!("{}%", format::grouped(percent, 2))
}

/// What `line`'s cell of `column` reads.
pub(super) fn cell_of(line: &Line, column: Column) -> (String, Tone) {
    let total = &line.total;
    let share =
        |share: Option<f64>| share.map_or_else(table::none, |share| (percent(share), Tone::Plain));
    let compared = line.compared();
    let plain = |figure: Option<f64>, places: usize| {
        figure.map_or_else(table::none, |figure| {
            (format::grouped(figure, places), Tone::Plain)
        })
    };
    match column {
        Column::Name => (line.name.clone(), Tone::Plain),
        Column::OpenInterest => dollars(total.open_interest),
        Column::OpenInterestShare => share(total.open_interest_share),
        Column::OpenInterest24h => table::change(total.open_interest_24h.map(|by| by / 100.0)),
        Column::Volume => dollars(total.volume_24h),
        Column::VolumeShare => share(total.volume_share),
        Column::Funding => total
            .funding_apr
            .map_or_else(table::none, |apr| (percent(apr), Sign::of(apr, 2).into())),
        Column::Markets => total.markets.map_or_else(table::none, |markets| {
            (format::grouped(markets, 0), Tone::Muted)
        }),
        Column::Turnover => plain(compared.and_then(Compared::turnover), 2),
        Column::Spread => plain(compared.and_then(|compared| compared.spread_bps), 2),
        Column::Depth => match compared.and_then(|compared| Some((compared, compared.depth?))) {
            Some((compared, usd)) => {
                let usd = format::compact_usd(usd);
                let least = if compared.depth_is_floor { "≥ " } else { "" };
                (format!("{least}{usd}"), Tone::Plain)
            }
            None => table::none(),
        },
        Column::Timing => plain(compared.and_then(|compared| compared.timing), 2),
    }
}

/// What `line`'s cell of `column` says on hover: how its figure came to be,
/// or why there is none.
pub(super) fn says_of(line: &Line, column: Column) -> String {
    let (name, total) = (&line.spoken(), &line.total);
    let found = |figure: Option<f64>, says: String, lacks: String| {
        if figure.is_some() { says } else { lacks }
    };
    match column {
        Column::Name => name.clone(),
        Column::OpenInterest | Column::OpenInterestShare => found(
            total.open_interest,
            format!("{name}'s open interest, each contract counted once."),
            format!("There is no open interest of {name}."),
        ),
        Column::OpenInterest24h => found(
            total.open_interest_24h,
            "In dollars, so the price's own move is in it.".to_owned(),
            "A whole day of it has not been recorded yet.".to_owned(),
        ),
        Column::Volume | Column::VolumeShare => found(
            total.volume_24h,
            format!("What was traded of {name} in 24 hours."),
            if line.coin {
                format!("There is no 24h volume of {name}.")
            } else {
                format!("{name} publishes no 24h volume.")
            },
        ),
        Column::Funding => {
            if total.funding_apr.is_none() {
                return format!("No market of {name} has both a funding rate and open interest.");
            }
            let mut says = "Weighted by open interest:".to_owned();
            for member in total.members.iter().filter(|_| line.coin) {
                says.push_str(&format!(
                    "\n{}  {}% of it at {}",
                    exchanges::display_name(&member.exchange),
                    format::grouped(member.weight, 1),
                    percent(member.apr),
                ));
            }
            if !line.coin {
                says = format!("The funding of {name}'s perpetuals, weighted by open interest.");
            }
            says
        }
        Column::Markets => format!("How many markets of {name} are added up."),
        Column::Turnover | Column::Spread | Column::Depth | Column::Timing => {
            match &line.comparison {
                Ok(compared) => compared_says(line, compared, column),
                Err(why) => why.clone(),
            }
        }
    }
}

/// What `line`'s cell of `column`, one that compares exchanges, says of what
/// `compared` holds.
fn compared_says(line: &Line, compared: &Compared, column: Column) -> String {
    let (name, coin) = (&line.name, line.depth_coin.id());
    match column {
        Column::Turnover => {
            let (Some(volume), Some(held)) = (compared.volume_24h, compared.open_interest) else {
                return if compared.open_interest.is_none() {
                    format!("{name} gives no open interest.")
                } else {
                    format!("{name} publishes no 24h volume.")
                };
            };
            let mut says = format!(
                "{} of its perpetuals traded in 24 hours, {} open.",
                format::compact_usd(volume),
                format::compact_usd(held),
            );
            if let Some(missing) = compared.open_interest_missing.filter(|count| *count > 0.0) {
                says.push_str(&format!(
                    " Markets of it that give no open interest: {}.",
                    format::grouped(missing, 0)
                ));
            }
            says
        }
        Column::Spread if compared.spread_bps.is_some() => {
            format!("Between {name}'s best bid and offer on {coin}, in basis points.")
        }
        Column::Depth if compared.depth.is_some() => {
            let mut says = format!(
                "What rests within 10 basis points of the middle of {name}'s {coin} book, on its \
                 thinner side: the median of 24 hours."
            );
            if compared.depth_is_floor {
                says.push_str(" The book is too short to reach that far: there is at least this.");
            }
            says
        }
        Column::Timing => {
            if compared.timing.is_none() {
                return format!("{name} serves no one-minute candles to measure it by.");
            }
            let against = compared.timing_against.as_deref();
            let against = against.map_or("the largest exchange", exchanges::display_name);
            format!(
                "How closely {name}'s BTC volume, minute by minute, moves with {against}'s: the \
                 rank correlation of the last 200 minutes' volumes, averaged over 24 hours. 1 is \
                 alike, 0 unrelated. A low one is unusual, not proof of anything."
            )
        }
        _ => format!("There is no {coin} book of {name} to read it from."),
    }
}

/// A Market Totals widget's session state: what is typed in its search, and
/// what its view shows (its watch lives in the effects `new` starts).
pub(crate) struct TotalsSession {
    /// What is typed in the search field, kept while the widget is in the
    /// workspace.
    pub(super) search: Signal<String>,
    /// The rows, in order, made again while the widget shows.
    pub(super) table: Signal<Shared<Table<Listing>>>,
    /// How the list stands, and the comparison: loading while no column
    /// shows it.
    pub(super) standing: Memo<Standing>,
    pub(super) compared: Memo<Standing>,
    finder: Finder,
}

impl TotalsSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        finder: Finder,
        settings: Signal<MarketTotalsSettings>,
    ) -> Self {
        let search = signal(String::new());
        let by = computed(move || settings.with(MarketTotalsSettings::by));
        // Asked only while a column shows it.
        let compares = computed(move || settings.with(MarketTotalsSettings::compares));
        let comparison = {
            let ferris = ferris.clone();
            request::follow_some(scope, compares, move |coin: &DepthCoin| {
                ferris
                    .queries()
                    .watch(ferris.exchange_comparison_query(coin.id()))
            })
        };
        let compared = computed(move || {
            Standing::read(comparison.get(), |comparison: &Comparison| comparison.stale)
        });
        let comparing = computed(move || {
            if let Some(comparison) = request::data_of(comparison.get()) {
                return Comparing::Got(Shared(comparison));
            }
            match compared.get() {
                Standing::Failed(error) => Comparing::Failed(error),
                _ => Comparing::Loading,
            }
        });
        let feed = request::follow(scope, by, move |by| {
            let coins = *by == Group::Coin;
            ferris.queries().watch(ferris.market_totals_query(coins))
        });
        let standing = computed(move || Standing::read(feed.get(), |totals: &Totals| totals.stale));
        // Made again once a reply: a request that is only asked again keeps
        // its data.
        let totals = computed(move || request::data_of(feed.get()).map(Shared));
        let listing = computed(move || {
            let totals = totals.get()?.0;
            let coin = compares.get().unwrap_or(DepthCoin::Btc);
            let listing = comparing.with(|comparing| Listing::of(totals, comparing, coin));
            Some(Shared::new(listing))
        });

        let sorting = computed(move || settings.with(|s| (s.sort(), s.descending())));
        let table = table::kept(
            scope,
            move || listing.get().map(|listing| listing.0),
            move |listing: &Listing| {
                let (column, descending) = sorting.get();
                let typed = search.with(|text| text.trim().to_uppercase());
                table::order_of(listing, column, descending, |line| {
                    !line.coin || line.has(&typed)
                })
            },
        );
        Self {
            search,
            table,
            standing,
            compared,
            finder,
        }
    }

    /// The market a press on `line` sends: a coin's largest one, when Lattice
    /// knows it (tracked).
    pub(super) fn market(&self, line: &Line) -> Option<Found> {
        let largest = line.total.largest.as_ref().filter(|_| line.coin)?;
        self.finder.listed(&largest.exchange, &largest.market_id)
    }
}
