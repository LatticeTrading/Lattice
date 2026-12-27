//! The Hyperliquid Apps' view. From the top:
//!
//! - its bar: how many apps show and what was traded through them, then the
//!   period, which opens the list of them;
//! - a strip that says how many days there are while the past is still being
//!   fetched, and one that warns while the request failed, the server does
//!   not have the apps, or its newest day is old;
//! - the table ([`table`], the widgets' shared one), whose cells say their
//!   figure in full on hover, or why there is none;
//! - its strip: the days shown and that only known apps are listed, then
//!   Hyperliquid's credit.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    session::{EMPTY, HyperliquidAppsSession, LOADING, UNSERVED, cell_of, said_of},
    settings::{HyperliquidAppsSettings, PERIOD},
};
use crate::{
    data::ferris::{hyperliquid_apps::Apps, rankings},
    format,
    shell::clock::{self, ClockPrefs},
    theme, ui,
    widgets::{
        TabContext,
        common::{
            access::{Voice, strip_when, warning},
            bitcoin::counted,
            choice::choice_select,
            credit_strip,
            request::{Standing, Words},
            source_credit, strip_cell,
            table::{self, Extra, Shown},
        },
    },
};

/// What its test ids start with.
const ID: &str = "hyperliquid-apps";
/// The period select's width.
const SELECT_WIDTH: f32 = 110.0;
/// The words its request is warned of in.
const WORDS: Words = Words::about("Hyperliquid");

/// What the bar says of `apps`: how many, and what was traded through them.
pub(super) fn totals(apps: &Apps) -> String {
    let count = counted(apps.apps.len() as f64, "app", "apps");
    let volumes = || apps.apps.iter().filter_map(|app| app.volume);
    if volumes().next().is_none() {
        return count;
    }
    let volume = format::compact_usd(volumes().sum());
    format!("{count} · {volume} traded")
}

/// The day the moment `ms` is of. Days are Hyperliquid's, in UTC, whatever
/// the clock is set to.
fn day_of(ms: f64) -> String {
    clock::format_date((ms / 1000.0).floor() as i64, ClockPrefs::default())
}

/// The last day of `apps`, which ends as the period does.
fn last_day(apps: &Apps) -> Option<String> {
    apps.to_ms.map(|to| day_of(to - 1.0))
}

/// What the strip under the table says of `apps`: its days, and whose apps
/// they are.
pub(super) fn summary(apps: &Apps) -> String {
    const KNOWN: &str = "Known apps only";
    let Some(last) = last_day(apps) else {
        return KNOWN.to_owned();
    };
    match apps.from_ms.map(day_of).filter(|first| *first != last) {
        Some(first) => format!("{first} – {last} · {KNOWN}"),
        None => format!("{last} · {KNOWN}"),
    }
}

/// How far the past of `apps` is fetched, while it is not all there.
pub(super) fn fetching(apps: &Apps) -> Option<String> {
    let (stored, asked) = apps.fetching()?;
    Some(format!(
        "{stored:.0} of {asked:.0} days: the ones before are still being fetched."
    ))
}

/// What is wrong with a request that `stands` so, whose last reply's newest
/// day is `last`.
pub(super) fn trouble(stands: &Standing, last: Option<String>) -> Option<String> {
    match (stands, last) {
        (Standing::Missing, _) => Some(UNSERVED.to_owned()),
        // Not that this request failed: no newer day was published or read.
        (Standing::Stale, Some(last)) => {
            Some(format!("The newest day Lattice's server has is {last}."))
        }
        _ => stands.warning(&WORDS, "list"),
    }
}

/// The Hyperliquid Apps of `session`, as its tab's settings say.
pub(super) fn apps_view(
    session: &Rc<HyperliquidAppsSession>,
    tab: &TabContext<HyperliquidAppsSettings>,
) -> View {
    let (table, standing, saved) = (session.table, session.standing, tab.settings);
    let bar = table::bar()
        .child(
            view()
                .h_full()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .px(px(10.0))
                .text_color(theme::TEXT_MUTED)
                .test_id(&format!("{ID}-totals"))
                .child(
                    text(move || {
                        table.with(|table| table.0.list.as_deref().map(totals).unwrap_or_default())
                    })
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .tabular_nums(),
                ),
        )
        .child(choice_select(tab, &PERIOD, SELECT_WIDTH));
    let rows = Shown {
        id: ID,
        label: "Apps",
        scrollbar: "Scroll apps",
        table,
        standing,
        says: [LOADING, "", EMPTY],
        press: None,
    }
    .view(
        tab,
        // Another period starts at the top, as another order does.
        move || saved.with(|_| ()),
        |listed, column| cell_of(listed.row, column),
        |column, _| Extra::Says(Box::new(move |app| said_of(app, column))),
    );
    let past = move || table.with(|table| table.0.list.as_deref().and_then(fetching));
    let wrong = move || {
        let last = table.with(|table| table.0.list.as_deref().and_then(last_day));
        standing.with(|standing| trouble(standing, last))
    };
    table::frame(ID)
        .child(bar)
        .child(strip_when(past, Voice::Plain).test_id(&format!("{ID}-fetching")))
        .child(warning(wrong).test_id(&format!("{ID}-warning")))
        .child(rows)
        .child(strip(session))
}

/// The strip under the table: its days, then Hyperliquid's credit.
fn strip(session: &Rc<HyperliquidAppsSession>) -> View {
    let table = session.table;
    let says = move || table.with(|table| table.0.list.as_deref().map(summary).unwrap_or_default());
    let page = move || {
        table.with_untracked(|table| {
            table.0.list.as_deref().map_or_else(
                || rankings::SOURCE_URL.to_owned(),
                |apps| apps.credit.source_url.clone(),
            )
        })
    };
    credit_strip(
        strip_cell(text(says).tabular_nums())
            .test_id(&format!("{ID}-summary"))
            .tooltip(ui::hint(|| {
                "Hyperliquid publishes the trades of a day (UTC) two days later, app by app: \
                 one whose address is not known is not listed."
                    .to_owned()
            })),
        source_credit("Hyperliquid", page).test_id(&format!("{ID}-credit")),
    )
}
