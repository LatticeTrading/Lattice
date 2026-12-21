//! The Account Performance's view: the frame every account widget has
//! (what could not be read, the form while no account is set), without the
//! account's strip ([`bare_account_frame`]), around the plot, which is all
//! of it. The plot is the shared one ([`plot_view`]: the line on shader
//! tiles, the axes, the newest value's tag, the status, the crosshair and
//! the pointer's handling, all as the Chart's), with in its top left corner:
//!
//! - its header: the account's exchange's logo and its address (of several
//!   accounts: their exchanges' logos and how many they are), which opens
//!   the panel that changes them ([`account_badge`]), then the period's badge,
//!   which says the period plotted (`30D`) and opens the menu of them
//!   ([`choice_badge`]);
//! - under it, a line each: what the window plotted made (green above zero,
//!   red below) and traded.
//!
//! What is plotted (the account's value or its profit and loss) and of
//! which part of the account (all of it or its perpetuals) are the settings
//! panel's.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    session::{AccountPerformanceSession, Readout},
    settings::{AccountPerformanceSettings, PERIOD},
};
use crate::{
    data::portfolio::Period,
    theme,
    widgets::{
        TabContext,
        common::{
            accounts::{Tone, account_badge, bare_account_frame},
            choice::choice_badge,
            plot::{self, LINE, PlotLook, Times, figure, plot_view},
        },
    },
};

/// What its test ids start with.
const ID: &str = "account-performance";
/// How far apart the header's badges are.
const GAP: f32 = 6.0;
/// The figures' text size under the header, and how many there are.
const FIGURE_SIZE: f32 = 11.0;
const FIGURES: usize = 2;

/// The Account Performance of `session`, as its tab's settings say.
pub(super) fn performance_view(
    session: &Rc<AccountPerformanceSession>,
    tab: &TabContext<AccountPerformanceSettings>,
) -> View {
    bare_account_frame(
        tab,
        &session.portfolio,
        session.reports.standing,
        "account history",
        plot(session, tab),
    )
}

/// The plot, with the figures over it and, laid over its view (after it,
/// so over its surfaces: a press on a badge is its own), the header.
fn plot(
    session: &Rc<AccountPerformanceSession>,
    tab: &TabContext<AccountPerformanceSettings>,
) -> View {
    let saved = tab.settings;
    let status = session.plotted.status;
    let look = PlotLook {
        id: ID,
        grid: computed(move || saved.with(AccountPerformanceSettings::grid)),
        // A point is one value, which the crosshair's tag on the axis
        // names.
        bar_prices: computed(|| false),
        status: computed(move || status.get()),
        pointer: None,
        legend: computed(|| FIGURES as f32 * LINE),
        // Samples are hours or days apart: a time of day alone says
        // nothing, and all time runs over years.
        times: computed(
            move || match saved.with(AccountPerformanceSettings::period) {
                Period::AllTime => Times::Date,
                _ => Times::DayTime,
            },
        ),
        values: crate::format::price_text,
    };
    let over = view()
        .absolute()
        .size_full()
        .child(figures(session.plotted.readout));
    // The header stays inside the plot's area in a pane too narrow for it.
    let size = session.plotted.plot.size;
    let (area_left, _) = plot::AREA_ORIGIN;
    let (left, top) = plot::HEADER_ORIGIN;
    let header = view()
        .test_id(&format!("{ID}-header"))
        .absolute()
        .left(px(left))
        .top(px(top))
        .max_w(move || px((size.get().0 - (left - area_left)).max(0.0)))
        .flex_row()
        .items_center()
        .gap(px(GAP))
        .overflow_hidden()
        .child(account_badge(tab, &session.portfolio))
        .child(choice_badge(
            tab,
            &format!("{ID}-period"),
            &PERIOD,
            signal(false),
        ));
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .relative()
        .flex_col()
        .child(plot_view(&session.plotted.plot, look, over))
        .child(header)
}

/// What the window plotted made and traded, a line each under the header.
fn figures(readout: Signal<Readout>) -> View {
    let (left, top) = plot::UNDER_HEADER;
    let made = figure(
        "PnL",
        move || readout.with(|readout| readout.pnl.clone()),
        move || Tone::color(readout.with(|readout| readout.tone)),
    )
    .test_id(&format!("{ID}-pnl"));
    let traded = figure(
        "Volume",
        move || readout.with(|readout| readout.volume.clone()),
        || theme::TEXT.get(),
    )
    .test_id(&format!("{ID}-volume"));
    view()
        .absolute()
        .left(px(left))
        .top(px(top))
        .flex_col()
        .text_size(px(FIGURE_SIZE))
        .child(made)
        .child(traded)
}
