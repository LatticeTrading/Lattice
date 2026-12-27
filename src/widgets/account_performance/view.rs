//! The Account Performance's view: the frame every account widget has
//! (what could not be read, the form while no account is set), without the
//! account's strip ([`bare_account_frame`]), around the plot, which is all
//! of it. The plot is the shared one ([`plot_block`]: the line on shader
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
            plot::{LINE, PlotLook, Times, figure, plot_block},
        },
    },
};

/// What its test ids start with.
const ID: &str = "account-performance";
/// How many figures' lines are under the header.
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

/// The plot, with its badges and the figures under them.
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
        status: computed(move || status.get().into()),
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
    let period_badge = choice_badge(tab, &format!("{ID}-period"), &PERIOD, signal(false));
    plot_block(
        &session.plotted.plot,
        look,
        Vec::new(),
        vec![account_badge(tab, &session.portfolio), period_badge],
        figures(session.plotted.readout),
    )
}

/// What the window plotted made and traded, a line each under the header.
fn figures(readout: Signal<Readout>) -> Vec<View> {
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
    vec![made, traded]
}
