//! The chart's view: the drawing toolbar down its left side while it is
//! open ([`drawings::toolbar`]), and beside it its plot, which is the
//! shared one with panes ([`paned_view`]: the tiles, the price and time axes, the
//! newest price's tag, the status, the crosshair and the pointer's
//! handling), with what is the chart's own over it: its indicators' lines
//! ([`indicators::layer`]), the key levels and the sessions' opens
//! ([`marks::layer`]), its drawings ([`drawings::layer`]), whose
//! editor hears the plot's pointer first ([`Editor`]) but for the click
//! that picks an anchored indicator's bar ([`indicators::Picker`]), the
//! header (the market charted and its exchange) and the note that a page of
//! older candles is on its way, or that the bars are made of live trades.
//! Over the plot's view, where a press is their own, float the badges beside
//! the header ([`badges`]: the one that says
//! the interval charted and opens the menu of them, [`timeframe::badge`],
//! the one that opens the indicators' menu, [`indicators::badge`], the
//! one that turns fast mode on and off, [`fast::badge`], and the one that
//! says how the candles are drawn and opens the menu of the styles,
//! [`style::badge`]),
//! the indicators' legend under the header
//! ([`indicators::legend`]) and in their panes
//! ([`indicators::pane_legends`]) and, while the toolbar is closed and the plot
//! is all of the chart, the badge that opens it
//! ([`drawings::toolbar_badge`]). While the plot shows the app's last run's
//! candles it is dimmed, and a note over it says that they are not live
//! ([`not_live`]).

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    ChartSettings, badges, compare,
    drawings::{self, Editor},
    fast, indicators, key_levels, marks,
    session::{ChartSession, Status},
    settings::Interval,
    style, timeframe,
};
use crate::{
    data::ferris::{Timeframe, Unit},
    exchanges, theme,
    widgets::{
        TabContext,
        common::plot::{self, PlotLook, Times, paned_view},
    },
};

/// The chart of `session`, as its tab's settings say.
pub(super) fn chart_view(session: &Rc<ChartSession>, tab: &TabContext<ChartSettings>) -> View {
    let saved = tab.settings;
    let status = session.status;
    let editor = Editor::new(session, tab);
    // The pick of an anchored indicator's bar hears the pointer before
    // the drawing tools do.
    let picker = indicators::Picker::new(session, tab, editor.clone());
    let pick = picker.pick();
    let title = computed(move || saved.with(heading));
    // How far under the header the compared market's row and the indicators'
    // reach.
    let legend = computed(move || {
        saved.with(|chart| {
            compare::row_height(chart) + indicators::legend_height(chart.indicators())
        })
    });
    // A candle is named by its day and time however it is drawn (as a
    // line too), one longer than a day by its date, whose year a chart of
    // them needs; a tick or a bar of seconds by its time of day.
    let interval = computed(move || saved.with(ChartSettings::interval));
    let times = computed(move || match interval.get() {
        Interval::Tick => Times::ByMode,
        Interval::Candles(timeframe) if timeframe.unit() == Unit::Second => Times::Seconds,
        Interval::Candles(timeframe) if timeframe.seconds() > Timeframe::D1.seconds() => {
            Times::Date
        }
        Interval::Candles(_) => Times::DayTime,
    });
    let look = PlotLook {
        id: "chart",
        grid: computed(move || saved.with(ChartSettings::grid)),
        bar_prices: computed(move || saved.with(ChartSettings::ohlc)),
        status: computed(move || status.get().text()),
        pointer: Some(picker.clone()),
        legend,
        times,
        values: crate::format::price_text,
    };
    let over = view()
        .absolute()
        .size_full()
        .child(compare::layer(session, saved))
        .child(indicators::layer(session))
        .child(marks::layer(key_levels::placed(session, saved)))
        .child(drawings::layer(&editor))
        .child(plot::header(move || title.get()).test_id("chart-header"))
        .child(note(session, legend));
    // Where the badges beside the header start: the timeframe's, as wide
    // as the interval it says, then the indicators', then fast mode's,
    // then the style's, as wide as the style it says. A tick chart hides
    // the last two, which then take no room.
    let drawn = computed(move || saved.with(ChartSettings::style));
    let lefts = badges::lefts(&session.plot, title, move || {
        let interval = interval.get();
        let candles = interval != Interval::Tick;
        [
            timeframe::badge_width(interval),
            indicators::BADGE_WIDTH,
            if candles { fast::BADGE_WIDTH } else { 0.0 },
            if candles {
                style::badge_width(drawn.get())
            } else {
                0.0
            },
        ]
    });
    // The plot, and laid over its view (after it, so over its surfaces)
    // the indicators' legend, the badges beside the header and the one
    // that opens the toolbar.
    let plot = view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .relative()
        .flex_col()
        .child(
            paned_view(&session.plot, look, over, {
                let tab = tab.clone();
                move |pane, share| indicators::resize(&tab, pane, share)
            })
            .style_when(
                move || status.get().not_live().is_some(),
                |s| s.opacity(DIMMED),
            ),
        )
        .child(not_live(status))
        .child(indicators::legend(
            session,
            tab,
            pick,
            compare::row(session, tab),
        ))
        .child(indicators::pane_legends(session, tab, pick))
        .child(timeframe::badge(tab, move || lefts.get()[0]))
        .child(indicators::badge(tab, pick, move || lefts.get()[1]))
        .child(fast::badge(tab, move || lefts.get()[2]))
        .child(style::badge(tab, move || lefts.get()[3]))
        .child(drawings::toolbar_badge(tab, &session.plot));
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_row()
        .test_id("chart")
        .child(drawings::toolbar(&editor, tab))
        .child(plot)
}

/// What the plot's header says, in its top left corner: the market
/// charted and its exchange. The interval is the badge's beside it.
fn heading(settings: &ChartSettings) -> String {
    let market = settings.market();
    format!(
        "{}  ·  {}",
        market.symbol,
        exchanges::display_name(&market.exchange)
    )
}

/// How opaque the plot is while none of its bars is the market now.
const DIMMED: f32 = 0.45;

/// The note over the dimmed plot that its bars are the app's last run's
/// ([`Status::not_live`](super::session::Status::not_live)), above the time
/// axis, where nothing else is written.
fn not_live(status: Signal<Status>) -> View {
    let note = move || status.get().not_live();
    view()
        .absolute()
        .left(px(0.0))
        .right(px(0.0))
        .bottom(px(40.0))
        .items_center()
        .pointer_events(nsh_core::PointerEvents::None)
        .style_when(move || note().is_none(), |s| s.hidden())
        .child(
            view()
                .px(px(10.0))
                .py(px(4.0))
                .bg(theme::SURFACE)
                .border_1()
                .border_color(theme::WARNING)
                .child(
                    text(move || note().unwrap_or_default())
                        .test_id("chart-not-live")
                        .number_of_lines(1)
                        .text_size(px(12.0))
                        .text_color(theme::WARNING),
                ),
        )
}

/// What the chart says of its bars under the header and the indicators' rows
/// (`legend` points of them): that they are made of the trades since it began,
/// or that a page of history is on its way; else why the key levels the
/// settings ask for are not there.
fn note(session: &ChartSession, legend: Memo<f32>) -> Text {
    let (loading, status) = (session.loading_older, session.status);
    let missing = session.key_levels.missing;
    let said = computed(move || {
        if status.get().building() {
            "Building from live trades"
        } else if loading.get() {
            "Loading older candles..."
        } else if missing.get() {
            "No daily candles for key levels"
        } else {
            ""
        }
    });
    let (left, top) = plot::UNDER_HEADER;
    text(move || said.get().to_owned())
        .test_id("chart-note")
        .absolute()
        .left(px(left))
        .top(move || px(top + legend.get()))
        .number_of_lines(1)
        .text_size(px(10.0))
        .text_color(theme::TEXT_FAINT)
        .style_when(move || said.with(|said| said.is_empty()), |s| s.hidden())
}
