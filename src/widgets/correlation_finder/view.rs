//! The Correlation Finder's view, a column of full-width blocks:
//!
//! - its bar: the market the others are held against, which opens the market
//!   picker, then how many days back;
//! - what is to be said, as strips hidden while there is nothing to say:
//!   what is wrong, and how much Ferris has loaded so far;
//! - the table ([`table`], the widgets' shared one): titles that order the
//!   rows on a press and move their column, over a row a market. A press on
//!   a row sends its market to the widget's link color;
//! - its strip: how many markets, and the last day the figures are of.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    panel,
    session::{self, CorrelationFinderSession, EMPTY, LOADING},
    settings::{CorrelationFinderSettings, DAYS},
};
use crate::{
    data::ferris::correlations::{Correlated, Correlations},
    format,
    shell::clock::{self, ClockPrefs},
    widgets::{
        TabContext,
        common::{
            access::{Voice, strip_when, warning},
            choice::choice_select,
            foot_strip, market_named, opens_picker, strip_cell,
            table::{self, Extra, RowPress, Shown},
        },
    },
};

/// What its test ids start with.
const ID: &str = "correlation-finder";
/// The period's select's width in the bar: `Period 365D` and its padding.
const SELECT_WIDTH: f32 = 104.0;

/// What the strip under the table says of `list`: how many markets there
/// are, and the last day that closed (a UTC day, whatever clock is set).
pub(super) fn summary(list: &Correlations) -> String {
    let markets = match list.rows.len() {
        1 => "1 market".to_owned(),
        count => format!("{} markets", format::grouped(count as f64, 0)),
    };
    match list.through_ms {
        Some(through) => {
            let day = (through / 1000.0).floor() as i64;
            let day = clock::format_date(day, ClockPrefs::default());
            format!("{markets} · closes through {day}")
        }
        None => markets,
    }
}

/// How much is loaded, while more is on its way.
pub(super) fn progress(list: &Correlations) -> Option<String> {
    let (loaded, of) = list.loading()?;
    let count = |count: f64| format::grouped(count, 0);
    Some(format!("Loaded {} of {} markets", count(loaded), count(of)))
}

/// The Correlation Finder of `session`, as its tab's settings say.
pub(super) fn finder_view(
    session: &Rc<CorrelationFinderSession>,
    tab: &TabContext<CorrelationFinderSettings>,
) -> View {
    let (saved, table, trouble) = (tab.settings, session.table, session.trouble);
    let picking = signal(false);
    // A tab that is not shown has no picker open.
    let shown = tab.shown;
    effect(move || {
        if !shown.get() && picking.get_untracked() {
            picking.set(false);
        }
    });
    let picker = {
        let tab = tab.clone();
        dynamic(move || picking.get().then(|| panel::picker(&tab, picking)))
    };
    let market = computed(move || saved.with(CorrelationFinderSettings::market));
    let asked = dynamic(move || {
        market.with(|market| opens_picker(market_named(market), ID, market, picking))
    });
    let rows = Shown {
        id: ID,
        label: "Markets",
        scrollbar: "Scroll markets",
        table,
        standing: session.standing,
        says: [LOADING, "", EMPTY],
        press: Some(sends(session, tab)),
    }
    .view(
        tab,
        // Another market starts at the top, as another order does.
        move || market.with(|_| ()),
        |listed, column| session::cell_of(listed.row, column),
        |_, _| Extra::None,
    );
    let read = move |of: fn(&Correlations) -> Option<String>| {
        table.with(|table| table.0.list.as_deref().and_then(of))
    };
    table::frame(ID)
        .child(
            table::bar()
                .child(asked)
                .child(choice_select(tab, &DAYS, SELECT_WIDTH)),
        )
        .child(warning(move || trouble.get()).test_id(&format!("{ID}-warning")))
        .child(strip_when(move || read(progress), Voice::Plain).test_id(&format!("{ID}-progress")))
        .child(rows)
        .child(
            foot_strip(
                strip_cell(
                    text(move || read(|list| Some(summary(list))).unwrap_or_default())
                        .tabular_nums(),
                )
                .test_id(&format!("{ID}-summary")),
            )
            .style_when(
                move || table.with(|table| table.0.list.is_none()),
                |s| s.hidden(),
            ),
        )
        .child(picker)
}

/// A press on a row sends its market to `tab`'s link color; none while the
/// tab has no color, or the exchange lists no such market.
fn sends(
    session: &Rc<CorrelationFinderSession>,
    tab: &TabContext<CorrelationFinderSettings>,
) -> RowPress<Correlated> {
    let saved = tab.settings;
    let finder = session.finder.clone();
    let find = Rc::new(move |row: &Correlated| {
        saved.with(|settings| finder.listed(&settings.market().exchange, &row.market_id))
    });
    let (offered, link, tab) = (find.clone(), tab.clone(), tab.clone());
    RowPress {
        chosen: None,
        offered: Box::new(move |row| link.link_color().is_some() && offered(row).is_some()),
        press: Box::new(move |row| {
            if let Some(market) = untracked(|| find(row)) {
                tab.link_market(&market);
            }
        }),
    }
}
