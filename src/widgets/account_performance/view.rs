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
//!   red below) and traded; or, of a return against BTC's, the account's
//!   return, BTC's in the color of its line, and the account's beta to it
//!   and correlation with it.
//!
//! BTC's return is a line over the plot, thinner than the account's
//! ([`btc_line`]).
//!
//! What is plotted (the account's value, its profit and loss or its return)
//! and of which part of the account (all of it or its perpetuals) are the
//! settings panel's.

use std::rc::Rc;

use nsh_core::{element::color, prelude::*};

use super::{
    session::{AccountPerformanceSession, Compared, Readout},
    settings::{AccountPerformanceSettings, PERIOD},
};
use crate::{
    data::portfolio::Period,
    theme::{self, Role},
    ui,
    widgets::{
        TabContext,
        common::{
            Pen, Shared,
            accounts::{Tone, account_badge, bare_account_frame},
            choice::choice_badge,
            plot::{self, LINE, PlotLook, Times, UNDER_HEADER, figure, plot_block},
        },
    },
};

/// What its test ids start with.
const ID: &str = "account-performance";
/// BTC's line: how wide it is, thinner than the plot's own, and its color,
/// which its figure is drawn in too.
const BTC_WIDTH: f32 = 1.0;
const BTC_COLOR: Role = theme::ACCENT;
/// How the return is counted.
const RETURN_HINT: &str = "Deposits count from the start of the step they came in.";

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
        body(session, tab),
    )
}

/// The plot: of an amount, or of a return against BTC's, which writes its
/// axis in percent and says other figures. Which one follows what is drawn,
/// not what was just picked, so no amount is ever written as a percentage.
fn body(
    session: &Rc<AccountPerformanceSession>,
    tab: &TabContext<AccountPerformanceSettings>,
) -> View {
    let readout = session.plotted.readout;
    let compares = computed(move || readout.with(|readout| readout.compared.is_some()));
    let (session, tab) = (session.clone(), tab.clone());
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .child(dynamic(move || {
            let compares = compares.get();
            untracked(|| plot(&session, &tab, compares))
        }))
}

/// The plot, with its badges and the figures under them; `compares` is
/// whether it is of a return against BTC's.
fn plot(
    session: &Rc<AccountPerformanceSession>,
    tab: &TabContext<AccountPerformanceSettings>,
    compares: bool,
) -> View {
    let saved = tab.settings;
    let readout = session.plotted.readout;
    let (layers, figures) = if compares {
        let line = view().h(px(LINE)).flex_none();
        let mut figures = compared_figures(readout);
        figures.insert(0, line);
        (vec![btc_line(session)], figures)
    } else {
        (Vec::new(), figures(readout))
    };
    let legend = figures.len() as f32 * LINE;
    let status = session.plotted.status;
    let look = PlotLook {
        id: ID,
        grid: computed(move || saved.with(AccountPerformanceSettings::grid)),
        // A point is one value, which the crosshair's tag on the axis
        // names.
        bar_prices: computed(|| false),
        status: computed(move || status.get().into()),
        pointer: None,
        legend: computed(move || legend),
        // Samples are hours or days apart: a time of day alone says
        // nothing, and all time runs over years.
        times: computed(
            move || match saved.with(AccountPerformanceSettings::period) {
                Period::AllTime => Times::Date,
                _ => Times::DayTime,
            },
        ),
        values: if compares {
            crate::format::signed_percent
        } else {
            crate::format::price_text
        },
    };
    let period_badge = choice_badge(tab, &format!("{ID}-period"), &PERIOD, signal(false));
    plot_block(
        &session.plotted.plot,
        look,
        layers,
        vec![account_badge(tab, &session.portfolio), period_badge],
        figures,
    )
    .children(compares.then(|| returned(readout)))
}

/// The account's return, on the first line under the header: over the
/// plot's surfaces, as its badges are, so the pointer over it is told how it
/// is counted.
fn returned(readout: Signal<Readout>) -> View {
    let made = move || {
        readout.with(|readout| {
            let compared = readout.compared.as_ref();
            compared.map_or_else(String::new, |compared| compared.made.clone())
        })
    };
    let tone = move || Tone::color(readout.with(|readout| readout.compared.as_ref()?.tone));
    let (left, top) = UNDER_HEADER;
    view()
        .absolute()
        .left(px(left))
        .top(px(top))
        .text_size(px(11.0))
        .child(
            figure("Return", made, tone)
                .test_id(&format!("{ID}-return"))
                .tooltip(ui::hint(|| RETURN_HINT.to_owned())),
        )
}

/// BTC's return over the plot's area, at each of the account's samples:
/// painted again when the plot moves, the line changes or the theme does.
fn btc_line(session: &Rc<AccountPerformanceSession>) -> View {
    let (scene, readout) = (session.plotted.plot.scene, session.plotted.readout);
    let line = computed(move || {
        readout.with(|readout| {
            let compared = readout.compared.as_ref();
            compared.map(|compared| Shared(compared.line.clone()))
        })
    });
    let painted = computed(move || {
        let ink = color(BTC_COLOR.get());
        let line = line.get();
        scene.with(|scene| {
            let scene = &scene.0;
            let mut pen = Pen(Painter::new());
            pen.save();
            pen.clip(0.0, 0.0, f64::from(scene.width), f64::from(scene.height));
            if let Some(line) = &line {
                plot::stroke(&mut pen, scene, scene.prices, &line.0, ink, BTC_WIDTH);
            }
            pen.restore();
            Shared::new(pen.0)
        })
    });
    plot::area().child(
        canvas(move || painted.with(|painted| painted.0.as_ref().clone()))
            .absolute()
            .size_full()
            .test_id(&format!("{ID}-btc-line")),
    )
}

/// What BTC returned over the window, and the account's beta and correlation,
/// a line each under the account's return ([`returned`]).
fn compared_figures(readout: Signal<Readout>) -> Vec<View> {
    let read = move |of: fn(&Compared) -> &String| {
        move || {
            readout
                .with(|readout| {
                    let compared = readout.compared.as_ref();
                    compared.map(|compared| of(compared).clone())
                })
                .unwrap_or_default()
        }
    };
    let text = || theme::TEXT.get();
    vec![
        figure("BTC", read(|compared| &compared.btc), || BTC_COLOR.get())
            .test_id(&format!("{ID}-btc")),
        figure("Beta", read(|compared| &compared.beta), text).test_id(&format!("{ID}-beta")),
        figure("Correlation", read(|compared| &compared.correlation), text)
            .test_id(&format!("{ID}-correlation")),
    ]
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
