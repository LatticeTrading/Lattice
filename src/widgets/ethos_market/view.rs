//! The Ethos Market's view, a column of full-width blocks:
//!
//! - what is wrong with its data, as a warning strip, hidden while nothing
//!   is: Ethos not answering the backend, a refresh that failed (the last
//!   bars stay plotted), or nothing to plot at all;
//! - the plot, which is the shared one ([`plot_view`]: the series on
//!   shader tiles, the axes, the newest price's tag, the status, the
//!   crosshair and the pointer's handling, all as the Chart's), with in
//!   its top left corner its header: the person's badge, which opens the
//!   picker of the markets ([`super::picker`]), then the interval's and
//!   the side's, which say what is plotted (`1H`, `Trust`) and open the
//!   menus of them, as the Chart's timeframe badge does; and under it, a
//!   line each: the latest price and how far it moved over the series
//!   (green up, red down);
//! - a strip: what was traded in the market over the day, what it holds
//!   and its person's score (its prices and amounts, in dollars too, in
//!   its tooltip), then Ethos's credit, which opens the person's page
//!   there.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    picker,
    session::{self, EthosMarketSession, Readout},
    settings::EthosMarketSettings,
};
use crate::{
    data::ferris::ethos::{Interval, SITE_URL, Side},
    theme, ui,
    widgets::{
        TabContext,
        common::{
            access,
            accounts::menu_badge,
            ethos::{self, CREDIT, choice_badge, figure, price_text},
            plot::{self, PlotLook, Times, plot_view},
            request::Standing,
            source_credit,
        },
    },
};

/// What its test ids start with.
const ID: &str = "ethos-market";
/// How far apart the header's badges are.
const GAP: f32 = 6.0;
/// A figure's line under the header, its text's size, and how many there
/// are.
const LINE: f32 = 15.0;
const FIGURE_SIZE: f32 = 11.0;
const FIGURES: usize = 2;
/// The strip under the plot: 28 and its line.
const STRIP_HEIGHT: f32 = 29.0;
/// The intervals and the sides as their menus list them: each one's id
/// and what the controls call it.
const INTERVALS: [(&str, &str); 5] = [
    ("5m", "5M"),
    ("15m", "15M"),
    ("1h", "1H"),
    ("1d", "1D"),
    ("1w", "1W"),
];
const SIDES: [(&str, &str); 2] = [("trust", "Trust"), ("distrust", "Distrust")];

/// What the controls call `interval`.
pub(super) fn interval_label(interval: Interval) -> &'static str {
    INTERVALS
        .iter()
        .find(|(id, _)| *id == interval.id())
        .map_or(interval.id(), |(_, label)| label)
}

/// The Ethos Market of `session`, as its tab's settings say.
pub(super) fn market_view(
    session: &Rc<EthosMarketSession>,
    tab: &TabContext<EthosMarketSettings>,
) -> View {
    let (standing, listing) = (session.standing, session.listing);
    // A tab that is not shown has no picker open.
    let (shown, open) = (tab.shown, session.picking.open);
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
        // The history's trouble first; the markets' only while it has none.
        .child(
            access::warning(move || {
                standing
                    .with(|standing| standing.warning(&ethos::WORDS, "price history"))
                    .or_else(|| listing.with(|listing| listing.warning(&ethos::WORDS, "markets")))
            })
            .test_id(&format!("{ID}-warning")),
        )
        .child(plot(session, tab))
        .child(strip(session, tab))
}

/// The plot, with the figures over it and, laid over its view (after it,
/// so over its surfaces: a press on a badge is its own), the header.
fn plot(session: &Rc<EthosMarketSession>, tab: &TabContext<EthosMarketSettings>) -> View {
    let saved = tab.settings;
    let status = session.status;
    let look = PlotLook {
        id: ID,
        grid: computed(move || saved.with(EthosMarketSettings::grid)),
        // Only a candle has four prices to name.
        bar_prices: computed(move || {
            saved.with(|settings| settings.style() == super::settings::Style::Candles)
        }),
        status: computed(move || status.get()),
        pointer: None,
        legend: computed(|| FIGURES as f32 * LINE),
        // A bar of a day or more has no time of day.
        times: computed(move || {
            if saved.with(|settings| settings.interval().is_daily()) {
                Times::Date
            } else {
                Times::DayTime
            }
        }),
        values: price_text,
    };
    let over = view()
        .absolute()
        .size_full()
        .child(figures(session.readout));
    // The header stays inside the plot's area in a pane too narrow for it.
    let size = session.plot.size;
    let (area_left, _) = plot::AREA_ORIGIN;
    let (left, top) = plot::HEADER_ORIGIN;
    let interval = {
        let tab = tab.clone();
        choice_badge(
            "ethos-market-interval",
            "Interval",
            &INTERVALS,
            move || saved.with(|settings| settings.interval().id()),
            Rc::new(move |id| {
                if let Some(interval) = Interval::from_id(id) {
                    tab.save(&saved.get_untracked().with_interval(interval));
                }
            }),
        )
    };
    let side = {
        let tab = tab.clone();
        choice_badge(
            "ethos-market-side",
            "Price",
            &SIDES,
            move || saved.with(|settings| settings.side().id()),
            Rc::new(move |id| {
                if let Some(side) = Side::from_id(id) {
                    tab.save(&saved.get_untracked().with_side(side));
                }
            }),
        )
    };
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
        .child(market_badge(session, tab))
        .child(interval)
        .child(side);
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .relative()
        .flex_col()
        .child(plot_view(&session.plot, look, over))
        .child(header)
}

/// The latest price and how far it moved over the series, a line each
/// under the header.
fn figures(readout: Signal<Readout>) -> View {
    let (left, top) = plot::UNDER_HEADER;
    let latest = figure(
        LINE,
        || "WHUF".to_owned(),
        move || readout.with(|readout| readout.price.clone()),
        || theme::TEXT.get(),
    )
    .test_id(&format!("{ID}-value"));
    let moved = figure(
        LINE,
        move || readout.with(|readout| readout.reach.clone()),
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

/// The badge that names the person whose market is charted and opens the
/// picker of the markets: the market's number until Ethos's list has
/// named it.
fn market_badge(session: &Rc<EthosMarketSession>, tab: &TabContext<EthosMarketSettings>) -> View {
    let (saved, markets) = (tab.settings, session.markets);
    let name = computed(move || {
        let id = saved.with(EthosMarketSettings::market);
        markets
            .with(|markets| Some(markets.as_ref()?.0.market(id)?.name()))
            .unwrap_or_else(|| format!("Market {id}"))
    });
    let open = session.picking.open;
    let anchor = element_ref();
    let panel = {
        let (session, tab) = (session.clone(), tab.clone());
        dynamic(move || open.get().then(|| picker::panel(&session, &tab, &anchor)))
    };
    menu_badge(open)
        .element_ref(&anchor)
        .label(move || format!("Change market: {}", name.get()))
        .test_id(&format!("{ID}-market"))
        .tooltip(ui::hint(|| "Market".to_owned()))
        .child(text(move || name.get()).number_of_lines(1))
        .child(panel)
}

/// The strip under the plot: what Ethos's list says of the market, which
/// takes what room there is, then Ethos's credit.
fn strip(session: &Rc<EthosMarketSession>, tab: &TabContext<EthosMarketSettings>) -> View {
    let (saved, markets, listing) = (tab.settings, session.markets, session.listing);
    let line = move || {
        let id = saved.with(EthosMarketSettings::market);
        markets.with(|markets| match markets {
            Some(markets) => match markets.0.market(id) {
                Some(market) => session::market_line(market),
                None => "Ethos lists no such market".to_owned(),
            },
            None if listing.with(|listing| matches!(listing, Standing::Loading)) => String::new(),
            None => "Market details are unavailable".to_owned(),
        })
    };
    let detail = move || {
        let id = saved.with(EthosMarketSettings::market);
        markets
            .with(|markets| {
                let markets = &markets.as_ref()?.0;
                Some(session::market_detail(
                    markets.market(id)?,
                    markets.whuf_usd,
                ))
            })
            .unwrap_or_else(|| "Ethos gives no details of this market.".to_owned())
    };
    // The person's page; Ethos's markets while they are not known.
    let page = move || {
        let id = saved.with_untracked(EthosMarketSettings::market);
        markets.with_untracked(|markets| {
            let Some(markets) = markets else {
                return SITE_URL.to_owned();
            };
            markets
                .0
                .market(id)
                .and_then(|market| market.subject.as_ref()?.profile_url.clone())
                .unwrap_or_else(|| markets.0.credit.source_url.clone())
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
                .test_id(&format!("{ID}-details"))
                .child(text(line).min_w(px(0.0)).truncate().tabular_nums()),
        )
        .child(source_credit(CREDIT, page).test_id(&format!("{ID}-credit")))
}
