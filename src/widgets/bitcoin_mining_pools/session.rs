//! The Bitcoin Mining Pools' session: its ranking's watch, and the table
//! its view shows.
//!
//! - The ranking of a period is one watched request, shared with every
//!   widget ranking the same period and asked again every ten minutes. The
//!   watch follows the settings: another period is watched before the last
//!   one is let go.
//! - The table (the ranking in the order the settings name) is made again
//!   while the widget shows; a hidden one keeps its watch and makes
//!   nothing.

use std::{cmp::Ordering, rc::Rc};

use nsh_core::prelude::*;

use super::settings::{BitcoinMiningPoolsSettings, Column};
use crate::{
    data::{
        SessionScope, Shared,
        ferris::{
            Ferris,
            bitcoin::{Period, Pool, Pools},
        },
    },
    format,
    widgets::common::{
        bitcoin::count,
        figures::NONE,
        request::{self, Standing, State},
    },
};

/// What the table says until a ranking came, and of one with no pool.
pub(super) const LOADING: &str = "Loading mining pools…";
pub(super) const EMPTY: &str = "No blocks found over this period.";

/// What colors a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tone {
    Plain,
    Muted,
    Faint,
    Up,
    Down,
}

/// What `pool`'s cell of `column` reads.
pub(super) fn cell_of(pool: &Pool, column: Column) -> (String, Tone) {
    let none = || (NONE.to_owned(), Tone::Faint);
    match column {
        Column::Rank => pool
            .rank
            .map_or_else(none, |rank| (count(rank), Tone::Faint)),
        Column::Name => (pool.name.clone(), Tone::Plain),
        Column::Blocks => pool
            .block_count
            .map_or_else(none, |blocks| (count(blocks), Tone::Plain)),
        Column::Share => pool.share.map_or_else(none, |share| {
            (format!("{:.2}%", share * 100.0), Tone::Plain)
        }),
        Column::Empty => match pool.empty_blocks {
            None => none(),
            Some(0.0) => ("0".to_owned(), Tone::Faint),
            Some(empty) => (count(empty), Tone::Plain),
        },
        Column::Health => pool
            .avg_match_rate
            .map_or_else(none, |rate| (format!("{rate:.2}%"), Tone::Muted)),
        Column::FeeDelta => pool.avg_fee_delta.map_or_else(none, |delta| {
            let text = format::signed_percent(delta);
            let tone = match text.as_bytes().first() {
                Some(b'+') => Tone::Up,
                Some(b'-') => Tone::Down,
                _ => Tone::Muted,
            };
            (text, tone)
        }),
    }
}

/// `pool`'s figure in `column`, for a column ordered by one.
fn figure_of(pool: &Pool, column: Column) -> Option<f64> {
    match column {
        Column::Rank => pool.rank,
        Column::Blocks => pool.block_count,
        Column::Share => pool.share,
        Column::Empty => pool.empty_blocks,
        Column::Health => pool.avg_match_rate,
        Column::FeeDelta => pool.avg_fee_delta,
        Column::Name => None,
    }
}

/// `ranking`'s pools in the order `column` and its direction give them, as
/// places in the ranking (which is by blocks found). A pool with nothing
/// in the column comes last either way, and pools that tie keep their
/// order by blocks.
pub(super) fn order_of(ranking: &Pools, column: Column, descending: bool) -> Vec<usize> {
    let pools = &ranking.pools;
    let mut order: Vec<usize> = (0..pools.len()).collect();
    let directed = |ordering: Ordering| {
        if descending {
            ordering.reverse()
        } else {
            ordering
        }
    };
    match column {
        // The ranking's own order, most blocks first.
        Column::Rank => {}
        Column::Blocks if descending => {}
        Column::Name => {
            order.sort_by(|a, b| directed(format::compare_text(&pools[*a].name, &pools[*b].name)));
        }
        _ => order.sort_by(|a, b| {
            match (figure_of(&pools[*a], column), figure_of(&pools[*b], column)) {
                (Some(a), Some(b)) => directed(a.total_cmp(&b)),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            }
        }),
    }
    order
}

/// What the table shows: a ranking, and its pools in order.
#[derive(Default)]
pub(super) struct Table {
    /// The ranking shown; none until one came.
    pub ranking: Option<Rc<Pools>>,
    /// Places in the ranking, in the order shown.
    order: Vec<usize>,
    /// The largest share among the pools, which the shares' bars are
    /// drawn against.
    largest: f64,
}

impl Table {
    /// `ranking` ordered by `column`.
    pub fn of(ranking: Option<Rc<Pools>>, column: Column, descending: bool) -> Self {
        let order = ranking
            .as_deref()
            .map_or_else(Vec::new, |ranking| order_of(ranking, column, descending));
        let largest = ranking
            .as_deref()
            .into_iter()
            .flat_map(|ranking| &ranking.pools)
            .filter_map(|pool| pool.share)
            .fold(0.0, f64::max);
        Self {
            ranking,
            order,
            largest,
        }
    }

    /// How many rows it shows.
    pub fn len(&self) -> usize {
        self.order.len()
    }

    /// The pool shown at `at`.
    pub fn row(&self, at: usize) -> Option<&Pool> {
        let place = *self.order.get(at)?;
        self.ranking.as_ref()?.pools.get(place)
    }

    /// How long the share's bar of the pool at `at` is, from 0 to 1 of the
    /// largest pool's.
    pub fn bar(&self, at: usize) -> f32 {
        match self.row(at).and_then(|pool| pool.share) {
            Some(share) if self.largest > 0.0 => (share / self.largest).clamp(0.0, 1.0) as f32,
            _ => 0.0,
        }
    }
}

/// A Bitcoin Mining Pools' session state: its ranking, and what its view
/// shows.
pub(crate) struct BitcoinMiningPoolsSession {
    /// The ranking of the period, as watched.
    pub(super) ranking: Signal<State<Pools>>,
    /// How it stands.
    pub(super) standing: Memo<Standing>,
    /// The rows, in order, made again while the widget shows.
    pub(super) table: Signal<Shared<Table>>,
}

impl BitcoinMiningPoolsSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        settings: Signal<BitcoinMiningPoolsSettings>,
    ) -> Self {
        let period = computed(move || settings.with(BitcoinMiningPoolsSettings::period));
        let sorting = computed(move || settings.with(|s| (s.sort(), s.descending())));
        let ranking = request::follow(scope, period, move |period: &Period| {
            ferris.watch_bitcoin_pools(*period)
        });
        let standing =
            computed(move || Standing::read(ranking.get(), |ranking| ranking.credit.stale));

        let table = signal(Shared::new(Table::default()));
        scope.while_visible(move || {
            effect(move || {
                let data = request::data_of(ranking.get());
                let (column, descending) = sorting.get();
                table.set(Shared::new(Table::of(data, column, descending)));
            });
        });

        Self {
            ranking,
            standing,
            table,
        }
    }
}
