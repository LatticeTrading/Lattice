//! The Protocol TVL's view, a column of full-width blocks:
//!
//! - what is wrong with its data, as a warning strip, hidden while nothing
//!   is: DefiLlama not answering the backend, a refresh that failed (the
//!   last data stays plotted), or nothing to plot at all;
//! - the plot, which is the shared one ([`plot_view`]: the line on shader
//!   tiles, the axes in short dollar figures, the newest value's tag, the
//!   status, the crosshair and the pointer's handling, all as the Chart's),
//!   with in its top left corner its header: the protocol's badge, which
//!   opens the picker ([`super::picker`]), then the range's badge, which
//!   says the range plotted (`1Y`) and opens the menu of them
//!   ([`choice_badge`]); and under it, a line each: the latest figure and
//!   how far it moved over the range (green up, red down);
//! - a strip: the chains the value is on, each with its share (all of
//!   them, in dollars, in its tooltip), then the credit DefiLlama asks for,
//!   which opens the protocol's page there.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    picker,
    session::{self, ProtocolTvlSession, Readout},
    settings::{ProtocolTvlSettings, RANGE},
};
use crate::{
    data::ferris::defillama::SOURCE_URL,
    format, theme, ui,
    widgets::{
        TabContext,
        common::{
            access,
            accounts::menu_badge,
            choice::{Choice, choice_badge},
            plot::{self, LINE, PlotLook, Range, Times, figure, plot_view},
            source_credit,
        },
    },
};

/// What its test ids start with.
const ID: &str = "protocol-tvl";
/// How far apart the header's badges are.
const GAP: f32 = 6.0;
/// The figures' text size under the header, and how many there are.
const FIGURE_SIZE: f32 = 11.0;
const FIGURES: usize = 2;
/// The strip under the plot: 28 and its line.
const STRIP_HEIGHT: f32 = 29.0;

/// The Protocol TVL of `session`, as its tab's settings say.
pub(super) fn tvl_view(
    session: &Rc<ProtocolTvlSession>,
    tab: &TabContext<ProtocolTvlSettings>,
) -> View {
    let standing = session.standing;
    // A tab that is not shown has no picker open.
    let (shown, open) = (tab.shown, session.search.open);
    effect(move || {
        if !shown.get() && open.get_untracked() {
            open.set(false);
        }
    });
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
                standing.with(|standing| standing.warning(&session::WORDS, "TVL"))
            })
            .test_id(&format!("{ID}-warning")),
        )
        .child(plot(session, tab))
        .child(strip(session))
}

/// The plot, with the figures over it and, laid over its view (after it,
/// so over its surfaces: a press on a badge is its own), the header.
fn plot(session: &Rc<ProtocolTvlSession>, tab: &TabContext<ProtocolTvlSettings>) -> View {
    let saved = tab.settings;
    let status = session.plotted.status;
    let look = PlotLook {
        id: ID,
        grid: computed(move || saved.with(ProtocolTvlSettings::grid)),
        // A point is one value, which the crosshair's tag on the axis
        // names.
        bar_prices: computed(|| false),
        status: computed(move || status.get()),
        pointer: None,
        legend: computed(|| FIGURES as f32 * LINE),
        // A point is a day: a time of day says nothing.
        times: computed(|| Times::Date),
        values: format::compact_usd,
    };
    let range = computed(move || saved.with(ProtocolTvlSettings::range));
    let over = view()
        .absolute()
        .size_full()
        .child(figures(session.plotted.readout, range));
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
        .child(protocol_badge(session, tab))
        .child(choice_badge(
            tab,
            &format!("{ID}-range"),
            &RANGE,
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

/// The latest figure and how far it moved over the range, a line each
/// under the header.
fn figures(readout: Signal<Readout>, range: Memo<Range>) -> View {
    let (left, top) = plot::UNDER_HEADER;
    let latest = figure(
        move || readout.with(|readout| readout.measure.to_owned()),
        move || readout.with(|readout| readout.value.clone()),
        || theme::TEXT.get(),
    )
    .test_id(&format!("{ID}-value"));
    let moved = figure(
        move || range.get().label().to_owned(),
        move || readout.with(|readout| readout.change.clone()),
        move || readout.with(|readout| readout.sign).color(),
    )
    .test_id(&format!("{ID}-change"));
    view()
        .absolute()
        .left(px(left))
        .top(px(top))
        .flex_col()
        .text_size(px(FIGURE_SIZE))
        .child(latest)
        .child(moved)
}

/// The badge that names the protocol charted and opens the picker of them:
/// the name DefiLlama gives it once it has answered, its slug's words
/// until then.
fn protocol_badge(session: &Rc<ProtocolTvlSession>, tab: &TabContext<ProtocolTvlSettings>) -> View {
    let (saved, tvl) = (tab.settings, session.tvl);
    let name = computed(move || {
        tvl.with(|tvl| tvl.as_ref().map(|tvl| tvl.0.protocol.name.clone()))
            .unwrap_or_else(|| saved.with(|settings| session::titled(settings.protocol())))
    });
    let open = session.search.open;
    let anchor = element_ref();
    let panel = {
        let (session, tab) = (session.clone(), tab.clone());
        dynamic(move || open.get().then(|| picker::panel(&session, &tab, &anchor)))
    };
    menu_badge(open)
        .element_ref(&anchor)
        .label(move || format!("Change protocol: {}", name.get()))
        .test_id(&format!("{ID}-protocol"))
        .tooltip(ui::hint(|| "Protocol".to_owned()))
        .child(text(move || name.get()).number_of_lines(1))
        .child(panel)
}

/// The strip under the plot: the chains the value is on, which take what
/// room there is, then DefiLlama's credit.
fn strip(session: &Rc<ProtocolTvlSession>) -> View {
    let tvl = session.tvl;
    let chains = move || {
        tvl.with(|tvl| match tvl {
            Some(tvl) => match session::chains_line(&tvl.0) {
                line if line.is_empty() => "No chain breakdown".to_owned(),
                line => line,
            },
            None => String::new(),
        })
    };
    let detail = move || {
        tvl.with(|tvl| {
            tvl.as_ref()
                .map(|tvl| session::chains_detail(&tvl.0))
                .filter(|detail| !detail.is_empty())
                .unwrap_or_else(|| "DefiLlama gives no chain breakdown.".to_owned())
        })
    };
    let page = move || {
        tvl.with_untracked(|tvl| {
            tvl.as_ref()
                .map_or_else(|| SOURCE_URL.to_owned(), |tvl| tvl.0.source_url.clone())
        })
    };
    view()
        .h(px(STRIP_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .border_t_1()
        .border_color(theme::BORDER)
        .bg(theme::SURFACE)
        .text_size(px(11.0))
        .text_color(theme::TEXT_MUTED)
        .child(
            view()
                .h_full()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .px(px(10.0))
                .tooltip(ui::hint(detail))
                .test_id(&format!("{ID}-chains"))
                .child(text(chains).min_w(px(0.0)).truncate()),
        )
        .child(source_credit("DefiLlama", page).test_id(&format!("{ID}-credit")))
}
