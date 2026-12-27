//! The Hyperliquid Apps' session: its watch, how it stands, the table its
//! view shows, and what its cells read (the widget's data, described in the
//! parent module).

use nsh_core::prelude::*;

use super::settings::{Column, HyperliquidAppsSettings};
use crate::{
    data::{
        SessionScope, Shared,
        ferris::{
            Ferris,
            hyperliquid_apps::{App, Apps, Days},
        },
    },
    format,
    widgets::common::{
        request::{self, Standing, unserved},
        table::{self, Rows, Table, TableSettings, Tone, none},
    },
};

/// What the table says until the apps came, and of a reply without one.
pub(super) const LOADING: &str = "Loading apps…";
pub(super) const EMPTY: &str = "No app traded over this period.";
/// What is said with a server from before it had the apps.
pub(super) const UNSERVED: &str = "Apps' volumes are not available from Lattice's server.";

/// The table's rows: the reply's apps, which are by volume.
impl Rows for Apps {
    type Row = App;

    fn rows(&self) -> &[App] {
        &self.apps
    }
}

/// What `app`'s cell of `column` reads.
pub(super) fn cell_of(app: &App, column: Column) -> (String, Tone) {
    let dollars =
        |amount: Option<f64>| amount.map(|amount| (format::compact_usd(amount), Tone::Plain));
    match column {
        Column::Name => Some((app.name.clone(), Tone::Plain)),
        Column::Volume => dollars(app.volume),
        Column::Share => app
            .share_percent
            .map(|share| (format!("{share:.2}%"), Tone::Plain)),
        Column::Fees => dollars(app.fees),
        Column::FeeRate => app
            .fee_bps
            .map(|rate| (format!("{} bp", format::grouped(rate, 2)), Tone::Muted)),
        Column::Wallets => app
            .wallets
            .map(|wallets| (format::grouped(wallets, 0), Tone::Plain)),
        Column::Builder => app
            .builder_part()
            .map(|part| (format!("{:.1}%", part * 100.0), Tone::Muted)),
        Column::Change => return table::change(app.change()),
    }
    .unwrap_or_else(none)
}

/// What `app`'s cell of `column` says on hover: the figure in full or what
/// it is made of, and for a dash why.
pub(super) fn said_of(app: &App, column: Column) -> String {
    const UNKNOWN: &str = "Lattice's server does not have it.";
    let known = |figure: Option<f64>, write: fn(f64) -> String| {
        figure.map_or_else(|| UNKNOWN.to_owned(), write)
    };
    match column {
        Column::Name => app.name.clone(),
        Column::Volume => known(app.volume, format::usd),
        Column::Fees => known(app.fees, format::usd),
        Column::FeeRate => known(app.fee_bps, |rate| {
            format!("{:.4}% of what is traded", rate / 100.0)
        }),
        Column::Wallets => known(app.wallets, |wallets| {
            format!("{} a day", format::grouped(wallets, 0))
        }),
        Column::Share => match app.share_percent {
            Some(_) => "Of everything traded on Hyperliquid, both sides counted",
            None => {
                "Not known yet: Lattice's server has not recorded what all of Hyperliquid \
                 traded on every day shown."
            }
        }
        .to_owned(),
        Column::Builder => match app.volume {
            Some(0.0) => "Nothing was traded through it.".to_owned(),
            _ => known(app.builder_volume, |volume| {
                format!("{} on exchanges others built", format::usd(volume))
            }),
        },
        Column::Change => match app.previous_volume {
            None => "Not known yet: the days before are not stored.".to_owned(),
            Some(0.0) => "Nothing was traded through it in the days before.".to_owned(),
            Some(before) => format!("{} in the days before", format::usd(before)),
        },
    }
}

/// A Hyperliquid Apps' session state (its watch lives in the effect `new`
/// starts).
pub(crate) struct HyperliquidAppsSession {
    pub(super) standing: Memo<Standing>,
    /// The apps in order, made again while the widget shows.
    pub(super) table: Signal<Shared<Table<Apps>>>,
}

impl HyperliquidAppsSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        settings: Signal<HyperliquidAppsSettings>,
    ) -> Self {
        let period = computed(move || settings.with(HyperliquidAppsSettings::period));
        let sorting = computed(move || settings.with(|s| (s.sort(), s.descending())));
        let apps = request::follow(scope, period, move |days: &Days| {
            ferris.watch_hyperliquid_apps(*days)
        });
        let standing = computed(move || {
            Standing::read_or_missing(
                apps.get(),
                |apps: &Apps| apps.credit.stale,
                |error| unserved(error).then_some(Standing::Missing),
            )
        });
        let table = table::kept(
            scope,
            move || request::data_of(apps.get()),
            move |apps| {
                let (column, descending) = sorting.get();
                table::order_of(apps, column, descending, |_| true)
            },
        );
        Self { standing, table }
    }
}
