//! The Bitcoin Mempool's view. From the top:
//!
//! - a strip that warns while the request failed or Ferris serves its
//!   last good copy;
//! - the shared plot of a measure over a period ([`period_plot::block`]),
//!   which draws the measure as a line. Over it, a badge each for the
//!   period and the measure, which open their menus; under them, the
//!   latest figure and how far it moved over the period;
//! - a strip: how many points show and when they are from, then the
//!   credit mempool.space is given, which opens its own chart.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{session::BitcoinMempoolSession, settings::BitcoinMempoolSettings};
use crate::{
    data::ferris::bitcoin::{MempoolHistory, Period},
    shell::clock::ClockPrefs,
    theme,
    widgets::{
        TabContext,
        common::{
            access,
            bitcoin::{
                self as common, count,
                period_plot::{self, PeriodSettings},
            },
            plot::Times,
            request,
        },
    },
};

/// What its test ids start with.
const ID: &str = BitcoinMempoolSettings::TEST_ID;

/// How the plot names the times of `period`'s points: the day and the
/// time while they are minutes or hours apart, the day from there.
pub(super) fn times_of(period: Period) -> Times {
    match period {
        Period::H2 | Period::H24 | Period::D3 | Period::W1 | Period::M1 => Times::DayTime,
        _ => Times::Date,
    }
}

/// What the strip says of `history`, `points` of which are plotted: how
/// many points show, and when Ferris got them, on the clock `prefs` set.
fn summary(history: &MempoolHistory, points: usize, prefs: ClockPrefs) -> String {
    let points = match points {
        1 => "1 point".to_owned(),
        points => format!("{} points", count(points as f64)),
    };
    match request::as_of(&history.credit, prefs) {
        Some(at) => format!("{points} · {at}"),
        None => points,
    }
}

/// The Bitcoin Mempool of `session`, as its tab's settings say.
pub(super) fn mempool_view(
    session: &Rc<BitcoinMempoolSession>,
    tab: &TabContext<BitcoinMempoolSettings>,
) -> View {
    let (standing, readout) = (session.standing, session.plotted.readout);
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
        .child(period_plot::block(session, tab, times_of))
        .child(period_plot::strip(ID, session, move |history, prefs| {
            summary(history, readout.with(|readout| readout.points), prefs)
        }))
}
