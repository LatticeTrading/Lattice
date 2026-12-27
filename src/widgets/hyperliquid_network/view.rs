//! The Hyperliquid Network's view. From the top:
//!
//! - a strip that warns while the request failed, the server does not have
//!   the figures, or Ferris serves its last good copy;
//! - the figures, a cell each, four or two across, which scroll in a pane
//!   too short for them;
//! - its strip: when the figures are from, then the credits of Hyperliquid
//!   and of DefiLlama, which open their sites.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::session::{Figure, HyperliquidNetworkSession, UNSERVED, WORDS};
use crate::{
    data::ferris::{defillama, rankings},
    shell::clock::{self, Clock},
    theme,
    widgets::common::{
        access, credit_strip,
        request::{self, Standing},
        source_credit, stats, strip_cell,
        table::frame,
    },
};

/// What its test ids start with.
const ID: &str = "hyperliquid-network";
/// The narrowest pane the cells go four across in.
const WIDE: f32 = 720.0;

/// The Hyperliquid Network of `session`.
pub(super) fn network_view(session: &Rc<HyperliquidNetworkSession>) -> View {
    let standing = session.standing;
    let width = signal(0.0_f32);
    let said = move || {
        standing.with(|standing| match standing {
            Standing::Missing => Some(UNSERVED.to_owned()),
            standing => standing.warning(&WORDS, "figures"),
        })
    };
    let figures = view()
        .w_full()
        // The block over it ends in a line: the first cells' goes under it.
        .mt(px(-1.0))
        .border_b_1()
        .border_color(theme::BORDER)
        .child(figures(session, width));
    frame(ID)
        .child(access::warning(said).test_id(&format!("{ID}-warning")))
        .child(
            view()
                .flex_1()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .relative()
                .on_layout(move |bounds: &Bounds<Points>| width.set(bounds.size.width.0))
                .child(scroll().absolute().inset_0().child(figures)),
        )
        .child(strip(session))
}

/// The figures' cells.
fn figures(session: &Rc<HyperliquidNetworkSession>, width: Signal<f32>) -> AnyElement {
    let cells = session.cells;
    let seconds = clock::ticking_seconds();
    let columns = computed(move || if width.get() >= WIDE { 4 } else { 2 });
    stats::stat_grid(format!("{ID}-figures"), columns, move || {
        Figure::ALL
            .into_iter()
            .enumerate()
            .map(|(at, figure)| {
                stats::stat(
                    &format!("{ID}-{}", figure.id()),
                    figure.title(),
                    move || cells.with(|cells| cells[at].note(|| seconds.get())),
                    move || cells.with(|cells| cells[at].text.clone()),
                    move || {
                        if cells.with(|cells| cells[at].known) {
                            theme::TEXT.get()
                        } else {
                            theme::TEXT_FAINT.get()
                        }
                    },
                    move || cells.with(|cells| cells[at].hint.clone()),
                )
            })
            .collect()
    })
}

/// The strip under the figures: when they are from, then the credits.
fn strip(session: &Rc<HyperliquidNetworkSession>) -> View {
    let network = session.network;
    let clock = use_context::<Clock>();
    let says = move || {
        let prefs = clock.map(Clock::get).unwrap_or_default();
        network.with(|state| {
            let network = state.data.as_ref();
            network
                .and_then(|network| request::as_of(&network.credit, prefs))
                .unwrap_or_default()
        })
    };
    let page = move || {
        network.with_untracked(|state| {
            state.data.as_ref().map_or_else(
                || rankings::SOURCE_URL.to_owned(),
                |network| network.credit.source_url.clone(),
            )
        })
    };
    credit_strip(
        strip_cell(text(says).tabular_nums()).test_id(&format!("{ID}-summary")),
        source_credit("Hyperliquid", page).test_id(&format!("{ID}-credit")),
    )
    .child(
        source_credit("DefiLlama", || defillama::SOURCE_URL.to_owned())
            .test_id(&format!("{ID}-credit-defillama")),
    )
}
