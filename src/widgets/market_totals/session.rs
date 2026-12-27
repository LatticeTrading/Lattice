//! The Market Totals' session ([`TotalsSession`]): the list its settings
//! name, and the table its view shows of it (the widget's data, described in
//! the parent module).

use std::rc::Rc;

use nsh_core::prelude::*;

use super::settings::{Column, Group, MarketTotalsSettings};
use crate::{
    data::{
        SessionScope,
        ferris::{
            Ferris,
            market_totals::{Total, Totals},
        },
        markets::{Finder, Found},
    },
    exchanges, format,
    widgets::common::{
        Shared,
        figures::Sign,
        request::{self, Standing, Words},
        table::{self, Rows, Table, TableSettings, Tone},
    },
};

/// The words the strip over the table warns of the list in.
pub(super) const WORDS: Words = Words::about("The recorder");

/// A row of the table: what one exchange, or one coin, adds up to.
pub(crate) struct Line {
    /// The exchange's name, or the coin.
    pub name: String,
    pub total: Rc<Total>,
    /// Whether it is a coin.
    pub coin: bool,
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
    pub(super) fn of(totals: Rc<Totals>) -> Self {
        let line = |total: &Rc<Total>| Line {
            name: if totals.coins {
                total.key.clone()
            } else {
                exchanges::display_name(&total.key).to_owned()
            },
            total: total.clone(),
            coin: totals.coins,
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
    }
}

/// What `line`'s cell of `column` says on hover: how its figure came to be,
/// or why there is none.
pub(super) fn says_of(line: &Line, column: Column) -> String {
    let (name, total) = (&line.name, &line.total);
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
    /// How the list stands.
    pub(super) standing: Memo<Standing>,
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
        let feed = request::follow(scope, by, move |by| {
            let coins = *by == Group::Coin;
            ferris.queries().watch(ferris.market_totals_query(coins))
        });
        let standing = computed(move || Standing::read(feed.get(), |totals: &Totals| totals.stale));
        // Made again once a reply: a request that is only asked again keeps
        // its data.
        let totals = computed(move || request::data_of(feed.get()).map(Shared));
        let listing = computed(move || {
            totals
                .get()
                .map(|totals| Shared::new(Listing::of(totals.0)))
        });

        let sorting = computed(move || settings.with(|s| (s.sort(), s.descending())));
        let table = table::kept(
            scope,
            move || listing.get().map(|listing| listing.0),
            move |listing: &Listing| {
                let (column, descending) = sorting.get();
                let typed = search.with(|text| text.trim().to_uppercase());
                table::order_of(listing, column, descending, |line| {
                    !line.coin || line.name.to_uppercase().contains(&typed)
                })
            },
        );
        Self {
            search,
            table,
            standing,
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
