//! The Unusual Activity's view, a column of full-width blocks:
//!
//! - what is to be said, as strips hidden while there is nothing to say: why
//!   nothing is known, and how many days the markets have been learned for;
//! - the table ([`table`], the widgets' shared one): titles that order the
//!   rows on a press and move their column, over a row a deviation. A press on
//!   a row sends its market to the widget's link color;
//! - its strip: how many rows show, how many markets are still learned, and
//!   when the figures are from.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    session::{Said, UnusualSession},
    settings::{Column, UnusualSettings},
};
use crate::{
    data::ferris::{
        recorder::Missing,
        unusual::{Deviation, Measure, Unusual},
    },
    exchanges, format,
    shell::clock::{self, Clock, ClockPrefs},
    theme, ui,
    widgets::{
        TabContext,
        common::{
            LogoStyle,
            access::{Voice, strip_when, warning},
            bound_exchange_logo,
            figures::Sign,
            foot_strip, strip_cell,
            table::{self, Extra, RowPress, Shown, Tone, none},
        },
    },
};

/// What its test ids start with.
const ID: &str = "unusual-activity";
pub(super) const EMPTY: &str = "Nothing over 2× now";
/// What is said of a server without the recorder, or an older one.
pub(super) const UNAVAILABLE: &str = "Unusual activity is not available from Lattice's server.";
/// How the table draws an exchange's logo.
const LOGO: LogoStyle = LogoStyle {
    size: 12.0,
    color: theme::TEXT,
    initials_size: 6.0,
    boxed: true,
};

/// `percent` to a tenth, or a hundredth under one.
fn figure(percent: f64) -> String {
    format::grouped(percent, if percent.abs() < 1.0 { 2 } else { 1 })
}

/// The same as a move, a gain saying so: `+18.4%`.
fn signed(percent: f64) -> String {
    let written = figure(percent);
    let plus = if percent > 0.0 && written != "0.00" {
        "+"
    } else {
        ""
    };
    format!("{plus}{written}%")
}

/// What is unusual of `row`: `OI +18.4% in 1h`.
pub(super) fn what(row: &Deviation) -> String {
    let value = signed(row.value);
    match row.measure {
        Measure::OpenInterest => format!("OI {value} in 1h"),
        Measure::Price => format!("Price {value} in 1h"),
        Measure::Funding => format!("Funding {value} a year"),
        Measure::Volume => format!("24h volume {value}"),
    }
}

/// `8.8×`.
pub(super) fn times_text(times: f64) -> String {
    format!("{}×", format::grouped(times, 1))
}

/// Its usual large move: `±2.1%`.
pub(super) fn usual_text(row: &Deviation) -> Option<String> {
    let large = row.usual_large?;
    Some(format!("±{}%", figure(large)))
}

/// `ms` on the clock `prefs` set.
fn time_text(ms: f64, prefs: ClockPrefs) -> String {
    clock::format_day_time((ms / 1000.0).floor() as i64, prefs)
}

/// What `row`'s cell of `column` reads.
pub(super) fn cell_of(row: &Deviation, column: Column, prefs: ClockPrefs) -> (String, Tone) {
    match column {
        Column::Since => row
            .since_ms
            .map_or_else(none, |ms| (time_text(ms, prefs), Tone::Muted)),
        Column::Market => (row.symbol.clone(), Tone::Plain),
        Column::What => (what(row), Sign::of(row.value, 2).into()),
        Column::Usual => usual_text(row).map_or_else(none, |usual| (usual, Tone::Muted)),
        Column::Times => (times_text(row.times), Tone::Plain),
        Column::OpenInterest => row
            .oi_usd
            .map_or_else(none, |usd| (format::compact_usd(usd), Tone::Plain)),
    }
}

/// How `row` is held against its own past, in a sentence.
pub(super) fn usual_hint(row: &Deviation) -> String {
    let (Some(usual), Some(large)) = (row.usual, usual_text(row)) else {
        return "What is usual here did not come with it.".to_owned();
    };
    let of = match row.measure {
        Measure::OpenInterest => "An hour's move of its open interest",
        Measure::Price => "An hour's move of its price",
        Measure::Funding => "Its funding a year",
        Measure::Volume => "Its 24h volume, against the median one,",
    };
    format!(
        "{of} is usually {}, and 95 times of 100 within {large} of that. Now it is {}.",
        signed(usual),
        signed(row.value)
    )
}

/// Why there is nothing for now, on the clock `prefs` set.
pub(super) fn trouble(missing: &Missing, prefs: ClockPrefs) -> String {
    match missing {
        Missing::Failed(why) => format!("Could not load what is unusual: {why}"),
        Missing::Stale(Some(at)) => format!(
            "Nothing has been recorded since {}, so what is unusual now is not known.",
            time_text(*at, prefs)
        ),
        Missing::Stale(None) => "Nothing has been recorded yet.".to_owned(),
        _ => UNAVAILABLE.to_owned(),
    }
}

/// `Learning: 3 of 7 days`, while the markets are.
pub(super) fn learning(unusual: &Unusual) -> Option<String> {
    let (days, needed) = unusual.learning_days()?;
    let whole = |days: f64| format::grouped(days.floor(), 0);
    Some(format!(
        "Learning: {} of {} days",
        whole(days),
        whole(needed)
    ))
}

/// What the strip under the table says of `unusual`, of which `shown` rows
/// show, on the clock `prefs` set.
pub(super) fn summary(unusual: &Unusual, shown: usize, prefs: ClockPrefs) -> String {
    let count = |count: f64| format::grouped(count, 0);
    let all = unusual.rows.len();
    let mut said = vec![if shown < all {
        format!("{} of {} shown", count(shown as f64), count(all as f64))
    } else {
        format!("{} unusual", count(all as f64))
    }];
    match unusual.learning {
        Some(1.0) => said.push("1 market still learned".to_owned()),
        Some(markets) if markets > 0.0 => {
            said.push(format!("{} markets still learned", count(markets)));
        }
        _ => {}
    }
    if let Some(at) = unusual.recorded_at {
        said.push(format!("as of {}", time_text(at, prefs)));
    }
    said.join(" · ")
}

/// The Unusual Activity of `session`, as its tab's settings say.
pub(super) fn unusual_view(
    session: &Rc<UnusualSession>,
    tab: &TabContext<UnusualSettings>,
) -> View {
    let (said, table, saved) = (session.said, session.table, tab.settings);
    let clock = use_context::<Clock>();
    let prefs = move || clock.map(Clock::get).unwrap_or_default();
    let filter = computed(move || saved.with(UnusualSettings::filter));
    let rows = Shown {
        id: ID,
        label: "Unusual activity",
        scrollbar: "Scroll unusual activity",
        table,
        standing: session.standing,
        // The strips say why nothing is known, or that it is learned.
        says: ["Loading unusual activity…", "", EMPTY],
        press: Some(sends(session, tab)),
    }
    .view(
        tab,
        // Other rows start at the top, as another order does.
        move || filter.with(|_| ()),
        move |listed, column| cell_of(listed.row, column, prefs()),
        move |column, at| match column {
            Column::Market => Extra::Lead(logo(table, at)),
            Column::What | Column::Usual | Column::Times => Extra::Says(Box::new(usual_hint)),
            _ => Extra::None,
        },
    );
    let warned = move || {
        said.with(|said| match said {
            Said::Missing(missing) => Some(trouble(missing, prefs())),
            _ => None,
        })
    };
    let learned = move || {
        said.with(|said| match said {
            Said::Got(unusual) => learning(&unusual.0),
            _ => None,
        })
    };
    let says = move || {
        table.with(|table| {
            let list = table.0.list.as_deref();
            list.map(|list| summary(list, table.0.len(), prefs()))
        })
    };
    table::frame(ID)
        .child(warning(warned).test_id(&format!("{ID}-warning")))
        .child(strip_when(learned, Voice::Plain).test_id(&format!("{ID}-learning")))
        .child(rows)
        .child(
            foot_strip(
                strip_cell(text(move || says().unwrap_or_default()).tabular_nums())
                    // A narrow pane cuts it short: the tooltip has all of it.
                    .tooltip(ui::hint(move || says().unwrap_or_default()))
                    .test_id(&format!("{ID}-summary")),
            )
            .style_when(
                move || table.with(|table| table.0.list.is_none()),
                |s| s.hidden(),
            ),
        )
}

/// A press on a row sends its market to `tab`'s link color; none while the tab
/// has no color, or Lattice knows no such market.
fn sends(session: &Rc<UnusualSession>, tab: &TabContext<UnusualSettings>) -> RowPress<Deviation> {
    let (finds, session) = (session.clone(), session.clone());
    let (linked, tab) = (tab.clone(), tab.clone());
    RowPress {
        chosen: None,
        offered: Box::new(move |row| linked.link_color().is_some() && finds.market(row).is_some()),
        press: Box::new(move |row| {
            if let Some(market) = untracked(|| session.market(row)) {
                tab.link_market(&market);
            }
        }),
    }
}

/// The logo of the exchange of the row at `at`, before its market.
fn logo(
    table: Signal<crate::widgets::common::Shared<table::Table<Unusual>>>,
    at: Position,
) -> View {
    let exchange =
        computed(move || table.with(|table| Some(table.0.row(at.index())?.row.exchange.clone())));
    let name = move || {
        exchange.with(|id| {
            id.as_deref()
                .map(|id| exchanges::display_name(id).to_owned())
                .unwrap_or_default()
        })
    };
    let (logo, initials) = bound_exchange_logo(move || exchange.get(), LOGO);
    view()
        .flex_none()
        .pl(px(8.0))
        .tooltip(ui::hint(name))
        .child(logo)
        .child(initials)
}
