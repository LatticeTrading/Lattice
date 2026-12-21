//! The Ethos Markets' session ([`EthosMarketsSession`]): Ethos's markets,
//! and the table its view shows of them for what is searched and how its
//! settings order them (the widget's data, described in the parent
//! module).

use std::{cmp::Ordering, rc::Rc};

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
    format,
    widgets::common::{
        Shared,
        ethos::{Standing, Unit, amount_text, level_label, price_text, score_text},
        figures::{NONE, Sign},
    },
};

/// What colors a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tone {
    Plain,
    Muted,
    Faint,
    Up,
    Down,
}

/// What a cell with nothing to show reads.
fn none() -> (String, Tone) {
    (NONE.to_owned(), Tone::Faint)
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
        Column::Change => match market.change_24h {
            Some(percent) => {
                let fraction = percent / 100.0;
                let tone = match Sign::of_percent(fraction) {
                    Sign::Up => Tone::Up,
                    Sign::Down => Tone::Down,
                    Sign::Flat => Tone::Muted,
                };
                (format::signed_percent(fraction), tone)
            }
            None => none(),
        },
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

/// `market`'s figure in `column`, for a column ordered by one.
fn figure_of(market: &Market, column: Column) -> Option<f64> {
    match column {
        Column::Trust => market.trust_price,
        Column::Distrust => market.distrust_price,
        Column::Change => market.change_24h,
        Column::Volume24h => market.volume_24h,
        Column::Volume => market.volume_total,
        Column::Backing => market.backing,
        Column::Score => market.score(),
        Column::Rank | Column::Name | Column::Level => None,
    }
}

/// The markets of `list` that `search` names (every one, for none), in the
/// order `column` and its direction give them, as places in the list
/// (which is by the day's volume, so a place is a rank less one). A market
/// with nothing in the column comes last either way, and markets that tie
/// keep their order by the day's volume.
pub(super) fn order_of(
    list: &Markets,
    search: &str,
    column: Column,
    descending: bool,
) -> Vec<usize> {
    let rows = &list.markets;
    let search = search.trim().to_lowercase();
    let named = |market: &Market| {
        search.is_empty()
            || market
                .subject
                .as_ref()
                .is_some_and(|subject| subject.matches(&search))
    };
    let mut order: Vec<usize> = (0..rows.len()).filter(|at| named(&rows[*at])).collect();
    let directed = |ordering: Ordering| {
        if descending {
            ordering.reverse()
        } else {
            ordering
        }
    };
    match column {
        // The list's own order, the most traded first.
        Column::Rank | Column::Level => {}
        Column::Volume24h if descending => {}
        Column::Name => {
            order
                .sort_by(|a, b| directed(format::compare_text(&rows[*a].name(), &rows[*b].name())));
        }
        _ => order.sort_by(|a, b| {
            match (figure_of(&rows[*a], column), figure_of(&rows[*b], column)) {
                (Some(a), Some(b)) => directed(a.total_cmp(&b)),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            }
        }),
    }
    order
}

/// What the table shows: the markets, and the ones listed in order.
#[derive(Default)]
pub(super) struct Table {
    /// The markets shown; none until they came.
    pub list: Option<Rc<Markets>>,
    /// Places in the list, in the order shown.
    order: Vec<usize>,
}

impl Table {
    /// The markets of `list` that `search` names, ordered by `column`.
    pub fn of(list: Option<Rc<Markets>>, search: &str, column: Column, descending: bool) -> Self {
        let order = list
            .as_deref()
            .map_or_else(Vec::new, |list| order_of(list, search, column, descending));
        Self { list, order }
    }

    /// How many rows it shows.
    pub fn len(&self) -> usize {
        self.order.len()
    }

    /// The market shown at `at`, with its rank by the day's volume.
    pub fn row(&self, at: usize) -> Option<(usize, &Market)> {
        let place = *self.order.get(at)?;
        let market = self.list.as_ref()?.markets.get(place)?;
        Some((place + 1, market))
    }
}

/// An Ethos Markets widget's session state: what is typed in its search,
/// and what its view shows.
pub(crate) struct EthosMarketsSession {
    /// What is typed in the search field, kept while the widget is in the
    /// workspace.
    pub(super) search: Signal<String>,
    /// The rows, in order, made again while the widget shows.
    pub(super) table: Signal<Shared<Table>>,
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
        let standing = computed(move || {
            feed.with(|state| {
                Standing::of(
                    state.data.as_deref().map(|list| list.credit.stale),
                    state.error.as_ref(),
                )
            })
        });

        let table = signal(Shared::new(Table::default()));
        scope.while_visible(move || {
            effect(move || {
                let list = feed.with(|state| state.data.clone());
                let (column, descending) = sorting.get();
                let made = search.with(|search| Table::of(list, search, column, descending));
                table.set(Shared::new(made));
            });
        });

        Self {
            search,
            table,
            standing,
            _watch: watch,
        }
    }
}
