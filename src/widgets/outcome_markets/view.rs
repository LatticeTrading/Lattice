//! The Outcome Markets' view, a column of full-width blocks:
//!
//! - its bar: the search field, which fills it, the coin the rows are of
//!   while there is one, which a press lets go, and the group select;
//! - what is wrong with the list, as a strip hidden while nothing is;
//! - the table ([`table`], the widgets' shared one). A question's outcomes
//!   are indented under it, the row charted has an edge at its left, and
//!   every cell says on hover what its figure is or why there is none;
//! - the chart of one outcome's price, in a pane tall enough for both, under
//!   a line with what it is of, its latest price and how far that moved;
//! - its strip: how many markets show, that they are thinly traded and when
//!   they are from, then Hyperliquid's credit.

use std::rc::Rc;

use nsh_core::{prelude::*, time::unix_ms};

use super::{
    session::{
        Charted, EMPTY, LOADING, List, OutcomesSession, Part, Readout, Row, UNSERVED, WORDS,
        chance, level_text,
    },
    settings::{Column, GROUP, OutcomeMarketsSettings},
};
use crate::{
    data::{
        Shared,
        ferris::{outcomes::Settles, rankings},
    },
    format,
    shell::clock::{self, Clock, ClockPrefs},
    theme, ui,
    widgets::{
        TabContext,
        common::{
            access::warning,
            choice::choice_select,
            credit_strip,
            figures::{Sign, span},
            plot::{PlotLook, Times, plot_block},
            request::{self, Standing},
            source_credit, strip_cell,
            table::{self, Extra, RowPress, Shown, Table, Tone, none},
        },
    },
};

/// What its test ids start with.
const ID: &str = "outcome-markets";
/// The group select's width in the bar.
const SELECT_WIDTH: f32 = 120.0;
/// The edge of the row charted, and how far an outcome is indented.
const EDGE: f32 = 2.0;
const INDENT: f32 = 14.0;
/// The chart's part of the room the table and it share, the least and the
/// most of it, and the least room that has a chart.
const CHART: f32 = 0.42;
const CHART_LEAST: f32 = 160.0;
const CHART_MOST: f32 = 280.0;
const ROOM_FOR_BOTH: f32 = 300.0;
/// The line over the chart, with the one under it.
const LINE_HEIGHT: f32 = 29.0;

/// What `row`'s cell of `column` reads. A question has no chance and no
/// shares of its own: its outcomes do.
pub(super) fn cell_of(row: &Row, column: Column, prefs: ClockPrefs) -> (String, Tone) {
    let plain = |text: String| (text, Tone::Plain);
    let blank = || (String::new(), Tone::Plain);
    let asks = row.part == Part::Question;
    let under = matches!(row.part, Part::Outcome(_));
    let outcome = row.outcome();
    match column {
        Column::Market => plain(row.name()),
        Column::Probability | Column::Change | Column::Shares if asks => blank(),
        // Its question's, which says it once.
        Column::Distance | Column::Expiry if under => blank(),
        Column::Probability => match (row.market.settles, row.market.implied_price) {
            (Settles::Range, Some(price)) => (format!("at {}", level_text(price)), Tone::Muted),
            _ => outcome
                .and_then(|outcome| outcome.probability)
                .map_or_else(none, |share| plain(chance(share))),
        },
        Column::Change => {
            outcome
                .and_then(|outcome| outcome.change_24h)
                .map_or_else(none, |moved| {
                    let sign = Sign::of_percent(moved);
                    (format::signed_points(moved), sign.into())
                })
        }
        Column::Distance => row
            .distance
            .map_or_else(none, |by| (format::signed_percent(by), Tone::Plain)),
        Column::Expiry => row.market.expires_ms.map_or_else(none, |at| {
            (clock::format_date(seconds(at), prefs), Tone::Muted)
        }),
        Column::Volume => row
            .volume()
            .map_or_else(none, |volume| plain(format::compact_usd(volume))),
        Column::Shares => outcome
            .and_then(|outcome| outcome.shares)
            .map_or_else(none, |shares| plain(format::grouped(shares, 0))),
    }
}

fn seconds(ms: f64) -> i64 {
    (ms / 1000.0).floor() as i64
}

/// What `row`'s cell of `column` says on hover: what its figure is, or why
/// there is none.
pub(super) fn said_of(row: &Row, column: Column, prefs: ClockPrefs, now_ms: f64) -> String {
    let market = &row.market;
    let coin = market.asset.as_deref().unwrap_or("the coin");
    if row.part == Part::Question
        && matches!(
            column,
            Column::Probability | Column::Change | Column::Shares
        )
    {
        return "Each of its outcomes has its own.".to_owned();
    }
    let outcome = row.outcome();
    match column {
        Column::Market => {
            let settles = match market.settles {
                Settles::Touch => "\nPays if the price reaches the level at any time before then.",
                Settles::Above => "\nPays if the price is above the level then.",
                Settles::Range => "\nPays between the two levels, by where the price is then.",
                Settles::Otherwise => "",
            };
            match row.part {
                Part::Outcome(_) => format!("{}: {}", market.title, row.name()),
                _ => format!("{}{settles}", market.title),
            }
        }
        Column::Probability => match (market.bounds, market.implied_price) {
            (Some((low, high)), Some(price)) if market.settles == Settles::Range => format!(
                "It pays from nothing at {} to all at {}, so its price is no chance: it puts \
                 {coin} at {}.",
                level_text(low),
                level_text(high),
                level_text(price)
            ),
            _ if outcome.is_some_and(|outcome| outcome.probability.is_some()) => {
                if matches!(row.part, Part::Outcome(_)) {
                    "The middle of its bid and offer, scaled so that the question's outcomes add \
                     up to 100%."
                        .to_owned()
                } else {
                    "The middle of its bid and offer.".to_owned()
                }
            }
            _ => "Not known: it, or another outcome of its question, is not quoted on both sides."
                .to_owned(),
        },
        Column::Change => match outcome.and_then(|outcome| outcome.change_24h) {
            Some(_) => "How far its price moved in 24 hours.".to_owned(),
            None => "Not known: it has no price now, or had none 24 hours ago.".to_owned(),
        },
        Column::Distance => match (market.level, row.price) {
            (None, _) => "It asks about no single price.".to_owned(),
            (Some(_), None) => format!("Not known: no price of {coin} came from Hyperliquid."),
            (Some(level), Some(price)) => format!(
                "{} against {coin}'s mark price of {}.",
                level_text(level),
                format::price_text(price)
            ),
        },
        Column::Expiry => market.expires_ms.map_or_else(
            || "Not known: Hyperliquid does not say.".to_owned(),
            |at| {
                let when = clock::format_date_time(seconds(at), prefs);
                if at > now_ms {
                    format!("{when}, in {}", span(at - now_ms))
                } else {
                    format!("{when}: it waits to be settled")
                }
            },
        ),
        Column::Volume => match row.volume() {
            Some(volume) if row.part == Part::Question => {
                format!("{} of all its outcomes", format::usd(volume))
            }
            Some(volume) => format::usd(volume),
            None => "Not known: Hyperliquid does not say.".to_owned(),
        },
        Column::Shares => match outcome.and_then(|outcome| outcome.shares) {
            Some(shares) => format!("{} shares that say it happens", format::grouped(shares, 0)),
            None => "Not known: Hyperliquid does not say.".to_owned(),
        },
    }
}

/// A probability on the chart's axis, in percent: nothing for one past none
/// or certainty, as the plot shows a little past what it fits.
fn percent_axis(percent: f64) -> String {
    if (0.0..=100.0).contains(&percent) {
        format!("{percent:.1}%")
    } else {
        String::new()
    }
}

/// An implied price there.
fn price_axis(price: f64) -> String {
    format::grouped(price, if price.abs() >= 1_000.0 { 0 } else { 2 })
}

/// What the strip says of `list`, on the clock `prefs` set.
pub(super) fn summary(list: &List, prefs: ClockPrefs) -> String {
    let count = match (list.markets(), list.all) {
        (1, 1) => "1 market".to_owned(),
        (shown, all) if shown < all => format!("{shown} of {all} markets"),
        (_, all) => format!("{all} markets"),
    };
    let mut said = format!("{count} · Thinly traded");
    if let Some(at) = request::as_of(&list.credit, prefs) {
        said.push_str(" · ");
        said.push_str(&at);
    }
    said
}

/// The Outcome Markets of `session`, as its tab's settings say.
pub(super) fn markets_view(
    session: &Rc<OutcomesSession>,
    tab: &TabContext<OutcomeMarketsSettings>,
) -> View {
    let (standing, history, saved) = (session.standing, session.history_standing, tab.settings);
    let search = ui::text_field(session.search)
        .placeholder("Search markets…")
        .label("Search markets")
        .test_id(&format!("{ID}-search"))
        .flex_1();
    let wrong = move || {
        if standing.with(|standing| *standing == Standing::Missing) {
            return Some(UNSERVED.to_owned());
        }
        let (list, history) = (standing.get(), history.get());
        request::warnings(&WORDS, &[(&list, "outcome markets"), (&history, "prices")])
    };
    let height = signal(0.0_f32);
    let room = session.room;
    let charts = {
        let session = session.clone();
        computed(move || {
            saved.with(OutcomeMarketsSettings::history)
                && room.get()
                && session.charted.with(Option::is_some)
        })
    };
    let chart = {
        let session = session.clone();
        let charted = session.charted;
        let implies = computed(move || {
            charted.with(|charted| charted.as_ref().is_some_and(Charted::implies))
        });
        dynamic(move || charts.get().then(|| chart(&session, implies.get(), height)))
    };
    let both = view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .on_layout(move |bounds: &Bounds<Points>| {
            let tall = bounds.size.height.0;
            height.set(tall);
            room.set(tall >= ROOM_FOR_BOTH);
        })
        .child(
            view()
                .flex_1()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .flex_col()
                .child(rows(session, tab, charts)),
        )
        .child(chart);
    table::frame(ID)
        .child(
            table::bar()
                .child(search)
                .child(coin(tab))
                .child(choice_select(tab, &GROUP, SELECT_WIDTH)),
        )
        .child(warning(wrong).test_id(&format!("{ID}-warning")))
        .child(both)
        .child(strip(session.table))
}

/// The coin the rows are of, hidden while they are of any: a press lists
/// every coin's again.
fn coin(tab: &TabContext<OutcomeMarketsSettings>) -> AnyElement {
    let (tab, saved) = (tab.clone(), tab.settings);
    let coin = computed(move || saved.with(|settings| settings.asset().map(str::to_owned)));
    dynamic(move || {
        let coin = coin.get()?;
        let tab = tab.clone();
        Some(
            view()
                .h_full()
                .flex_none()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .px(px(10.0))
                .border_l_1()
                .border_color(theme::BORDER)
                .text_color(theme::ACCENT)
                .role(AccessibilityRole::Button)
                .label(format!("List every coin, not {coin} alone"))
                .test_id(&format!("{ID}-coin"))
                .tooltip(ui::hint(|| "List every coin".to_owned()))
                .hover(|s| s.bg(theme::PANEL))
                .active(|s| s.bg(theme::BORDER))
                .on_press(move || tab.save(&saved.get_untracked().with_asset("")))
                .child(text(coin).number_of_lines(1))
                .child(text("×").text_color(theme::TEXT_FAINT)),
        )
    })
    .into_element()
}

/// The table: a press on a row charts its outcome while the chart shows
/// (`charts`), and sends its coin to the link color.
fn rows(
    session: &Rc<OutcomesSession>,
    tab: &TabContext<OutcomeMarketsSettings>,
    charts: Memo<bool>,
) -> View {
    let (table, saved, typed) = (session.table, tab.settings, session.search);
    let clock = use_context::<Clock>();
    let prefs = move || clock.map(Clock::get).unwrap_or_default();
    let press = {
        let (finds, session) = (session.clone(), session.clone());
        let (linked, tab) = (tab.clone(), tab.clone());
        RowPress {
            offered: Box::new(move |row: &Row| {
                (charts.get() && row.charts().is_some())
                    || (linked.link_color().is_some() && finds.market(row).is_some())
            }),
            press: Box::new(move |row| {
                if let Some(outcome) = row.charts() {
                    session.picked.set(Some(outcome.id.clone()));
                }
                if let Some(market) = untracked(|| session.market(row)) {
                    tab.link_market(&market);
                }
            }),
        }
    };
    let picked = session.picked;
    let shown = Shown {
        id: ID,
        label: "Outcome markets",
        scrollbar: "Scroll outcome markets",
        table,
        standing: session.standing,
        says: [LOADING, "", EMPTY],
        press: Some(press),
    };
    shown.view(
        tab,
        // Other rows start at the top, as another order does; the chart
        // shown or hidden leaves them where they are.
        move || {
            saved.with(|settings| (settings.group(), settings.asset().map(str::to_owned)));
            typed.with(|_| ());
        },
        move |listed, column| cell_of(listed.row, column, prefs()),
        move |column, at| {
            let says = Box::new(move |row: &Row| said_of(row, column, prefs(), unix_ms()));
            match column {
                Column::Market => Extra::LeadSays(lead(table, picked, charts, at), says),
                _ => Extra::Says(says),
            }
        },
    )
}

/// What stands before the name in the row at `at`: an edge while its outcome
/// is the one charted, and the room an outcome is indented by.
fn lead(
    table: Signal<Shared<Table<List>>>,
    picked: Signal<Option<String>>,
    charts: Memo<bool>,
    at: Position,
) -> View {
    let row = move |read: &dyn Fn(&Row) -> bool| {
        table.with(|table| {
            table
                .0
                .row(at.index())
                .is_some_and(|listed| read(listed.row))
        })
    };
    let charted = computed(move || {
        charts.get()
            && picked.with(|picked| {
                row(&|row| {
                    let id = row.outcome().map(|outcome| &outcome.id);
                    id.is_some() && id == picked.as_ref()
                })
            })
    });
    let under = computed(move || row(&|row| matches!(row.part, Part::Outcome(_))));
    view()
        .h_full()
        .flex_none()
        .w(move || px(if under.get() { INDENT } else { EDGE }))
        .border_l(px(EDGE))
        .border_l_color(theme::ACCENT.opacity(0.0))
        .style_when(move || charted.get(), |s| s.border_l_color(theme::ACCENT))
}

/// The chart of the outcome charted, in percent, or for one that `implies` a
/// price as that price: a line that names it with its latest price and how
/// far that moved, over the plot.
fn chart(session: &Rc<OutcomesSession>, implies: bool, height: Signal<f32>) -> View {
    let (charted, readout) = (session.charted, session.plotted.readout);
    let status = session.plotted.status;
    let look = PlotLook {
        id: ID,
        grid: computed(|| true),
        // A point is one value, which the line over the plot says.
        bar_prices: computed(|| false),
        status: computed(move || status.get().into()),
        pointer: None,
        legend: computed(|| 0.0),
        times: computed(|| Times::DayTime),
        values: if implies { price_axis } else { percent_axis },
    };
    let name = move || {
        charted.with(|charted| {
            let charted = charted.as_ref();
            charted.map(|charted| charted.name.clone())
        })
    };
    let figure = |id: &str, hint: &'static str| {
        view()
            .h_full()
            .flex_none()
            .flex()
            .items_center()
            .px(px(10.0))
            .border_l_1()
            .border_color(theme::BORDER)
            .test_id(&format!("{ID}-{id}"))
            .tooltip(ui::hint(move || hint.to_owned()))
    };
    let said = |read: fn(&Readout) -> &String| {
        text(move || readout.with(|readout| read(readout).clone()))
            .number_of_lines(1)
            .tabular_nums()
            .font_weight(FontWeight::MEDIUM)
    };
    let line = view()
        .h(px(LINE_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .bg(theme::SURFACE)
        .child(
            strip_cell(text(move || name().unwrap_or_default()))
                .test_id(&format!("{ID}-charted"))
                .tooltip(ui::hint(move || name().unwrap_or_default())),
        )
        .child(
            figure(
                "price",
                "Its price in the last hour it traded: not scaled as the table's probability is",
            )
            .child(said(|readout| &readout.value)),
        )
        .child(
            figure("moved", "How far that moved since the first hour shown").child(
                said(|readout| &readout.change)
                    .text_color(move || readout.with(|readout| readout.sign).color()),
            ),
        );
    view()
        .h(move || px((height.get() * CHART).clamp(CHART_LEAST, CHART_MOST)))
        .w_full()
        .flex_none()
        .flex_col()
        .border_t_1()
        .border_color(theme::BORDER)
        .test_id(&format!("{ID}-chart"))
        .child(line)
        .child(plot_block(
            &session.plotted.plot,
            look,
            Vec::new(),
            Vec::new(),
            Vec::new(),
        ))
}

/// The strip under everything.
fn strip(table: Signal<Shared<Table<List>>>) -> View {
    let clock = use_context::<Clock>();
    let says = move || {
        let prefs = clock.map(Clock::get).unwrap_or_default();
        table.with(|table| {
            let list = table.0.list.as_deref();
            list.map(|list| summary(list, prefs)).unwrap_or_default()
        })
    };
    let page = move || {
        table.with_untracked(|table| {
            table.0.list.as_deref().map_or_else(
                || rankings::SOURCE_URL.to_owned(),
                |list| list.credit.source_url.clone(),
            )
        })
    };
    credit_strip(
        strip_cell(text(says).tabular_nums())
            .test_id(&format!("{ID}-summary"))
            .tooltip(ui::hint(|| {
                "Few people trade these: a price can be old, one order can move it, and \
                 neighbouring levels can contradict each other."
                    .to_owned()
            })),
        source_credit("Hyperliquid", page).test_id(&format!("{ID}-credit")),
    )
}
