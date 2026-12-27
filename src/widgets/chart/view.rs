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
    events, fast, indicators, key_levels, marks,
    session::{ChartSession, Standing},
    settings::Interval,
    style, timeframe,
};
use crate::{
    data::ferris::{Timeframe, Unit},
    theme, ui,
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
    let opened = indicators::Opened::new();
    let title = computed(move || saved.with(|settings| settings.charted().title()));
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
        status: computed(move || {
            let standing = status.get();
            saved
                .with(|settings| standing.text(&settings.charted()))
                .into()
        }),
        pointer: Some(picker.clone()),
        legend,
        times,
        values: crate::format::price_text,
    };
    // Where the badges beside the header start: the timeframe's, as wide
    // as the interval it says, then the indicators', then fast mode's,
    // then the style's, as wide as the style it says. A tick chart hides
    // the last two, which then take no room. Where the header's name would not
    // fit before them, they say less.
    let drawn = computed(move || saved.with(ChartSettings::style));
    let fast = computed(move || saved.with(ChartSettings::takes_fast));
    let widths = move |short: bool| {
        let interval = interval.get();
        let candles = interval != Interval::Tick;
        [
            timeframe::badge_width(interval),
            indicators::badge_width(short),
            if fast.get() {
                fast::badge_width(short)
            } else {
                0.0
            },
            if candles {
                style::badge_width(drawn.get())
            } else {
                0.0
            },
        ]
    };
    let size = session.plot.size;
    let short = computed(move || {
        let name = saved.with(|settings| settings.charted().name());
        badges::crowd(&name, &widths(false), size.get().0)
    });
    let lefts = badges::lefts(&session.plot, title, move || widths(short.get()));
    // The header, as much of it as there is room for before the first badge.
    let shown = computed(move || {
        let most = plot::header_room(lefts.get()[0] - badges::GAP);
        saved.with(|settings| settings.charted().title_within(most))
    });
    let dates = events::placed(session, saved);
    let over = view()
        .absolute()
        .size_full()
        .child(compare::layer(session, saved))
        .child(indicators::layer(session))
        .child(marks::layer(key_levels::placed(session, saved)))
        .child(marks::dates_layer(dates))
        .child(drawings::layer(&editor))
        .child(marks::dates_hover(dates, session.plot.pointer))
        .child(plot::header(move || shown.get()).test_id("chart-header"))
        .child(note(session, legend));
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
                move || status.get().status.not_live().is_some(),
                |s| s.opacity(DIMMED),
            ),
        )
        .child(not_live(status))
        .child(indicators::legend(
            session,
            tab,
            pick,
            opened,
            compare::row(session, tab),
        ))
        .child(indicators::pane_legends(session, tab, pick, opened))
        .child(more(saved, title, shown))
        .child(timeframe::badge(tab, move || lefts.get()[0]))
        .child(indicators::badge(tab, pick, short, move || lefts.get()[1]))
        .child(fast::badge(tab, short, move || lefts.get()[2]))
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

/// Over the header (`shown`), what it cannot say itself: the whole of what is
/// charted where it is cut short, and of two markets made into one that nobody
/// knows how far the bars' wicks went. Nothing over any other.
fn more(saved: Memo<ChartSettings>, title: Memo<String>, shown: Memo<String>) -> View {
    let (left, top) = plot::HEADER_ORIGIN;
    let says = computed(move || {
        let cut = title.with(|title| shown.with(|shown| title != shown));
        // Bars of live prices have the wicks they had.
        let approximate =
            saved.with(|saved| saved.charted().second.is_some() && saved.takes_fast());
        let whole = cut.then(|| title.get());
        let wicks = approximate.then(|| APPROXIMATE.to_owned());
        let says: Vec<String> = whole.into_iter().chain(wicks).collect();
        says.join("\n")
    });
    view()
        .absolute()
        .left(px(left))
        .top(px(top))
        .w(move || px(shown.with(|shown| plot::header_end(shown)) - left))
        .h(px(16.0))
        .test_id("chart-title")
        .tooltip(ui::hint(move || says.get()))
        .style_when(move || says.with(String::is_empty), |s| s.hidden())
}

/// What the header of two markets says of their bars.
const APPROXIMATE: &str = "Wicks are approximate, and so are the last day's, week's and month's \
highs and lows: candles do not say which prices the two markets had at one moment. Opens and \
closes are exact.";

/// How opaque the plot is while none of its bars is the market now.
const DIMMED: f32 = 0.45;

/// The note over the dimmed plot that its bars are the app's last run's
/// ([`Status::not_live`](super::session::Status::not_live)), above the time
/// axis, where nothing else is written.
fn not_live(status: Signal<Standing>) -> View {
    let note = move || status.get().status.not_live();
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
/// or that a page of history is on its way; else that the key levels or the
/// events the settings ask for are not there.
fn note(session: &ChartSession, legend: Memo<f32>) -> Text {
    let (loading, status) = (session.loading_older, session.status);
    let (missing, events) = (session.key_levels.missing, session.events.missing);
    let said = computed(move || {
        if let Some(building) = status.get().status.building() {
            return building.to_owned();
        }
        if loading.get() {
            return "Loading older candles...".to_owned();
        }
        let levels = missing.get().then_some("No daily candles for key levels");
        let missing: Vec<&str> = levels.into_iter().chain(events.get()).collect();
        missing.join("  \u{b7}  ")
    });
    let (left, top) = plot::UNDER_HEADER;
    text(move || said.get())
        .test_id("chart-note")
        .absolute()
        .left(px(left))
        .top(move || px(top + legend.get()))
        .number_of_lines(1)
        .text_size(px(10.0))
        .text_color(theme::TEXT_FAINT)
        .style_when(move || said.with(String::is_empty), |s| s.hidden())
}
