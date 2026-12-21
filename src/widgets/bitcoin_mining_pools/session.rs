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
    widgets::common::{
        bitcoin::count,
        request::{self, Standing, State},
        table::{self, Rows, Table, TableSettings, Tone, none},
    },
};

/// What the table says until a ranking came, and of one with no pool.
pub(super) const LOADING: &str = "Loading mining pools…";
pub(super) const EMPTY: &str = "No blocks found over this period.";

/// The table's rows: the ranking's pools, which are by blocks found.
impl Rows for Pools {
    type Row = Pool;

    fn rows(&self) -> &[Pool] {
        &self.pools
    }
}

/// What `pool`'s cell of `column` reads.
pub(super) fn cell_of(pool: &Pool, column: Column) -> (String, Tone) {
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
        Column::FeeDelta => table::change(pool.avg_fee_delta),
    }
}

/// The largest share among `ranking`'s pools, which the shares' bars are
/// drawn against.
pub(super) fn largest(ranking: &Pools) -> f64 {
    ranking
        .pools
        .iter()
        .filter_map(|pool| pool.share)
        .fold(0.0, f64::max)
}

/// How long `pool`'s share's bar is, from 0 to 1 of the `largest` pool's.
pub(super) fn bar(pool: &Pool, largest: f64) -> f32 {
    match pool.share {
        Some(share) if largest > 0.0 => (share / largest).clamp(0.0, 1.0) as f32,
        _ => 0.0,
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
    pub(super) table: Signal<Shared<Table<Pools>>>,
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

        let table = table::kept(
            scope,
            move || request::data_of(ranking.get()),
            move |ranking| {
                let (column, descending) = sorting.get();
                table::order_of(ranking, column, descending, |_| true)
            },
        );

        Self {
            ranking,
            standing,
            table,
        }
    }
}
