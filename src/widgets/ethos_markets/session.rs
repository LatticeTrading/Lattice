//! The Ethos Markets' session ([`EthosMarketsSession`]): Ethos's markets,
//! and the table its view shows of them for what is searched and how its
//! settings order them (the widget's data, described in the parent
//! module).

use nsh_core::prelude::*;

use super::settings::{Column, EthosMarketsSettings};
use crate::{
    data::{
        SessionScope,
        ferris::{
            Ferris,
            ethos::{Market, Markets},
        },
        net::Watch,
    },
    widgets::common::{
        Shared,
        ethos::{Unit, amount_text, level_label, price_text, score_text},
        figures::NONE,
        request::Standing,
        table::{self, Rows, Table, TableSettings, Tone, none},
    },
};

/// The table's rows: every market, by the day's volume.
impl Rows for Markets {
    type Row = Market;

    fn rows(&self) -> &[Market] {
        &self.markets
    }
}

/// What `market`'s cell of `column` reads, `rank` being its place by the
/// day's volume, amounts in `unit` at `rate` dollars a WHUF.
pub(super) fn cell_of(
    rank: usize,
    market: &Market,
    column: Column,
    unit: Unit,
    rate: Option<f64>,
) -> (String, Tone) {
    let amount = |amount: Option<f64>| match amount_text(amount, unit, rate) {
        text if text == NONE => none(),
        text => (text, Tone::Plain),
    };
    let price = |price: Option<f64>, tone: Tone| match price {
        Some(price) => (price_text(price), tone),
        None => none(),
    };
    match column {
        Column::Rank => (rank.to_string(), Tone::Faint),
        Column::Name => (market.name(), Tone::Plain),
        Column::Trust => price(market.trust_price, Tone::Plain),
        Column::Distrust => price(market.distrust_price, Tone::Muted),
        Column::Change => table::change(market.change_24h.map(|percent| percent / 100.0)),
        Column::Volume24h => amount(market.volume_24h),
        Column::Volume => amount(market.volume_total),
        Column::Backing => amount(market.backing),
        Column::Score => match market.score() {
            Some(score) => (score_text(score), Tone::Plain),
            None => none(),
        },
        Column::Level => match market.subject.as_ref().and_then(|s| s.level.as_deref()) {
            Some(level) => (level_label(level), Tone::Muted),
            None => none(),
        },
    }
}

/// The markets of `list` that `search` names (every one, for none), in the
/// order `column` and its direction give them, as places in the list
/// ([`table::order_of`]).
pub(super) fn named(list: &Markets, search: &str, column: Column, descending: bool) -> Vec<usize> {
    let search = search.trim().to_lowercase();
    table::order_of(list, column, descending, |market| {
        search.is_empty()
            || market
                .subject
                .as_ref()
                .is_some_and(|subject| subject.matches(&search))
    })
}

/// An Ethos Markets widget's session state: what is typed in its search,
/// and what its view shows.
pub(crate) struct EthosMarketsSession {
    /// What is typed in the search field, kept while the widget is in the
    /// workspace.
    pub(super) search: Signal<String>,
    /// The rows, in order, made again while the widget shows.
    pub(super) table: Signal<Shared<Table<Markets>>>,
    /// How the markets stand.
    pub(super) standing: Memo<Standing>,
    /// The markets' watch, held while the widget is in the workspace.
    _watch: Watch<Markets>,
}

impl EthosMarketsSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        settings: Signal<EthosMarketsSettings>,
    ) -> Self {
        let search = signal(String::new());
        let sorting = computed(move || settings.with(|s| (s.sort(), s.descending())));
        // Every market: one watch, shared by every widget showing them.
        let watch = scope.run(|| ferris.watch_ethos_markets());
        let feed = watch.state();
        let standing =
            computed(move || Standing::read(Some(feed), |list: &Markets| list.credit.stale));

        let table = table::kept(
            scope,
            move || feed.with(|state| state.data.clone()),
            move |list| {
                let (column, descending) = sorting.get();
                search.with(|search| named(list, search, column, descending))
            },
        );

        Self {
            search,
            table,
            standing,
            _watch: watch,
        }
    }
}
