//! The Bitcoin Mempool's view. From the top:
//!
//! - a strip that warns while the request failed or Ferris serves its
//!   last good copy;
//! - the shared plot, which draws the measure over the period as a line.
//!   Over it, a badge each for the period and the measure, which open
//!   their menus; under them, the latest figure and how far it moved over
//!   the period;
//! - a strip: how many points show and when they are from, then the
//!   credit mempool.space is given, which opens its own chart.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    session::BitcoinMempoolSession,
    settings::{BitcoinMempoolSettings, Measure},
};
use crate::{
    data::ferris::bitcoin::Period,
    shell::clock::Clock,
    theme,
    widgets::{
        TabContext,
        common::{
            access,
            bitcoin::{self as common, Choice, count, short},
            plot::{self, LINE, PlotLook, Times},
            request,
        },
    },
};

/// What its test ids start with.
const ID: &str = "bitcoin-mempool";
/// How many figures' lines are under the header.
const FIGURES: usize = 2;

/// How the plot names the times of `period`'s points: the day and the
/// time while they are minutes or hours apart, the day from there.
pub(super) fn times_of(period: Period) -> Times {
    match period {
        Period::H2 | Period::H24 | Period::D3 | Period::W1 | Period::M1 => Times::DayTime,
        _ => Times::Date,
    }
}

/// The Bitcoin Mempool of `session`, as its tab's settings say.
pub(super) fn mempool_view(
    session: &Rc<BitcoinMempoolSession>,
    tab: &TabContext<BitcoinMempoolSettings>,
) -> View {
    let standing = session.standing;
    view()
        .test_id(ID)
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .overflow_hidden()
        .bg(theme::BACKGROUND)
        .text_color(theme::TEXT)
        .child(
            access::warning(move || {
                standing.with(|standing| standing.warning(&common::WORDS, "mempool history"))
            })
            .test_id(&format!("{ID}-warning")),
        )
        .child(plot(session, tab))
        .child(strip(session))
}

/// The plot, with its badges and the figures under them.
fn plot(session: &Rc<BitcoinMempoolSession>, tab: &TabContext<BitcoinMempoolSettings>) -> View {
    let saved = tab.settings;
    let (status, readout) = (session.status, session.readout);
    let period = computed(move || saved.with(BitcoinMempoolSettings::period));
    let measure = computed(move || saved.with(BitcoinMempoolSettings::measure));
    let look = PlotLook {
        id: ID,
        grid: computed(move || saved.with(BitcoinMempoolSettings::grid)),
        // A point is one value, which the crosshair's tag on the axis
        // names.
        bar_prices: computed(|| false),
        status: computed(move || status.get()),
        pointer: None,
        legend: computed(|| FIGURES as f32 * LINE),
        times: computed(move || times_of(period.get())),
        // Whatever the measure: its unit is in the figure under the header.
        values: short,
    };
    let period_badge = {
        let tab = tab.clone();
        common::choice_badge(
            format!("{ID}-period"),
            "Period",
            Choice::periods(&Period::MEMPOOL),
            move || period.get().id(),
            move |id| {
                if let Some(period) = Period::from_id(id) {
                    tab.save(&saved.get_untracked().with_period(period));
                }
            },
        )
    };
    let measure_badge = {
        let tab = tab.clone();
        common::choice_badge(
            format!("{ID}-measure"),
            "Measure",
            Measure::choices(),
            move || measure.get().id(),
            move |id| {
                if let Some(measure) = Measure::from_id(id) {
                    tab.save(&saved.get_untracked().with_measure(measure));
                }
            },
        )
    };
    let latest = plot::figure(
        move || measure.get().label().to_owned(),
        move || readout.with(|readout| readout.value.clone()),
        || theme::TEXT.get(),
    )
    .test_id(&format!("{ID}-value"));
    // A backlog that grew is not a gain: the change has no color.
    let moved = plot::figure(
        move || period.get().label().to_owned(),
        move || readout.with(|readout| readout.change.clone()),
        || theme::TEXT_MUTED.get(),
    )
    .test_id(&format!("{ID}-change"));
    plot::plot_block(
        &session.plot,
        look,
        vec![period_badge, measure_badge],
        vec![latest, moved],
    )
}

/// The strip under the plot: how many points show and when they are from,
/// then mempool.space's credit.
fn strip(session: &Rc<BitcoinMempoolSession>) -> View {
    let (history, readout) = (session.history, session.readout);
    let clock = use_context::<Clock>();
    let says = move || {
        let prefs = clock.map(Clock::get).unwrap_or_default();
        let Some(history) = request::data_of(history.get()) else {
            return String::new();
        };
        let points = match readout.with(|readout| readout.points) {
            1 => "1 point".to_owned(),
            points => format!("{} points", count(points as f64)),
        };
        match request::as_of(&history.credit, prefs) {
            Some(at) => format!("{points} · {at}"),
            None => points,
        }
    };
    let page = move || {
        untracked(|| request::data_of(history.get()))
            .map(|history| history.credit.source_url.clone())
    };
    common::strip(ID, says, page)
}
