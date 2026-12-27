//! The Bitcoin Mining Pools' session: its watches, and the table its view
//! shows.
//!
//! - The ranking of a period is one watched request, shared with every
//!   widget ranking the same period and asked again every ten minutes. The
//!   watch follows the settings: another period is watched before the last
//!   one is let go.
//! - The pools' shares week by week over three months are another,
//!   whatever the period ranked: how far each pool's moved is joined to the
//!   ranking by the pool's name, which is all the two share.
//! - The table (the ranking in the order the settings name) is made again
//!   while the widget shows; a hidden one keeps its watches and makes
//!   nothing.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::settings::{BitcoinMiningPoolsSettings, Column};
use crate::{
    data::{
        SessionScope, Shared,
        ferris::{
            Ferris,
            bitcoin::{Dominance, Period, Pool, Pools},
        },
    },
    format,
    widgets::common::{
        bitcoin::count,
        figures::Sign,
        request::{self, Standing},
        table::{self, Rows, Table, TableSettings, Tone, none},
    },
};

/// What the table says until a ranking came, and of one with no pool.
pub(super) const LOADING: &str = "Loading mining pools…";
pub(super) const EMPTY: &str = "No blocks found over this period.";

/// The stretch a share's change is told over.
const CHANGE_PERIOD: Period = Period::M3;

/// A row of the table: a pool of the ranking, and how far its share of the
/// hashrate moved over [`CHANGE_PERIOD`], as a fraction of the whole.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PoolRow {
    pub pool: Pool,
    pub share_change: Option<f64>,
}

/// What the table lists: a ranking, and its pools' rows.
pub(crate) struct Ranking {
    /// The ranking as Ferris last had it.
    pub reply: Rc<Pools>,
    rows: Vec<PoolRow>,
}

impl Ranking {
    /// The rows of `reply`, each with what `dominance` has of its pool.
    pub fn of(reply: Rc<Pools>, dominance: Option<&Dominance>) -> Self {
        let rows = reply
            .pools
            .iter()
            .map(|pool| PoolRow {
                pool: pool.clone(),
                share_change: dominance.and_then(|dominance| dominance.change(&pool.name)),
            })
            .collect();
        Self { reply, rows }
    }
}

/// The table's rows: the ranking's pools, which are by blocks found.
impl Rows for Ranking {
    type Row = PoolRow;

    fn rows(&self) -> &[PoolRow] {
        &self.rows
    }
}

/// What `row`'s cell of `column` reads.
pub(super) fn cell_of(row: &PoolRow, column: Column) -> (String, Tone) {
    let pool = &row.pool;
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
        Column::ShareChange => row.share_change.map_or_else(none, |change| {
            (
                format::signed_points(change),
                Sign::of_percent(change).into(),
            )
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
    /// How the ranking of the period stands, and the shares its changes
    /// are told from.
    pub(super) standing: Memo<Standing>,
    pub(super) shares_standing: Memo<Standing>,
    /// The ranking and its rows, in order, made again while the widget
    /// shows.
    pub(super) table: Signal<Shared<Table<Ranking>>>,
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
        // The same request whatever the settings: watched once, under the
        // session, which its state is let go with.
        let shares = scope.run(|| {
            ferris
                .watch_bitcoin_dominance(CHANGE_PERIOD)
                .release_on_cleanup()
        });
        let ranking = request::follow(scope, period, move |period: &Period| {
            ferris.watch_bitcoin_pools(*period)
        });
        let standing =
            computed(move || Standing::read(ranking.get(), |ranking| ranking.credit.stale));
        let shares_standing =
            computed(move || Standing::read(Some(shares), |shares| shares.credit.stale));

        // Each reply by itself, so that only another one makes the rows
        // again, not its request being asked again.
        let ranked = computed(move || request::data_of(ranking.get()).map(Shared));
        let shared = computed(move || request::data_of(Some(shares)).map(Shared));
        let table = table::kept(
            scope,
            move || {
                let ranked = ranked.get()?.0;
                let shares = shared.get().map(|shares| shares.0);
                Some(Rc::new(Ranking::of(ranked, shares.as_deref())))
            },
            move |ranking| {
                let (column, descending) = sorting.get();
                table::order_of(ranking, column, descending, |_| true)
            },
        );

        Self {
            standing,
            shares_standing,
            table,
        }
    }
}
