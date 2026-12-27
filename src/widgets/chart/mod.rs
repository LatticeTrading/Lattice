//! The Chart: one market's candles at a timeframe, or its trades as a tick
//! line, drawn on the GPU (the old app's `AdvancedChart` and its WebGL
//! `chart-gl` engine, moved to WebGPU's shading language). The plot itself
//! (its scene, shader, viewport and view) is the shared one
//! ([`crate::widgets::common::plot`]), which the Premium/Arb Chart draws
//! with too; this folder is what charts one market with it.
//!
//! Data (the widget's session, [`ChartSession`] in [`session`]):
//!
//! - It holds one lease on what its settings chart: the market's shared
//!   candle feed for the timeframe, whether its exchange has such bars or not
//!   ([`Ferris::candles`](crate::data::ferris::Ferris::candles)), or for a
//!   tick chart its shared trade feed
//!   ([`Ferris::trades`](crate::data::ferris::Ferris::trades)), whose
//!   prints it keeps as ticks; in fast mode a candle chart holds both
//!   ([`fast`]). Two charts of one market and timeframe
//!   share one topic and one history. A hidden chart keeps streaming, so
//!   showing it again is instant.
//! - Feeds tell it of each change from the socket's callback; it only
//!   marks its plot there. While it shows, it makes the scene its view
//!   draws at most once a frame, and at once when the viewport moves or the
//!   plot is resized. A hidden chart does none of it.
//! - The viewport lives in the session, so a chart is where it was left
//!   when its page shows again; it starts over when the market or the
//!   timeframe changes. The slots it shows before the oldest candle, and
//!   half a plot more, are filled as the feed gets them, whether or not the
//!   user goes on moving it.
//!
//! Settings ([`ChartSettings`]: the market, the timeframe, the grid, the
//! hovered bar's prices, the link color, its drawings, whether their
//! toolbar is open, its indicators, fast mode, and the style its candles
//! are drawn in) are saved in its tab record; the pane's gear opens its
//! settings panel ([`panel`]).
//!
//! Drawings ([`drawings`]): a toolbar down the plot's left side has the
//! tools (a trend line, a horizontal line, a parallel channel, a
//! rectangle, a Fibonacci retracement, a long or short position, a
//! measurement), and what is drawn with them is fixed to its times and
//! prices on the market it
//! was drawn on, over the plot. Closed, the toolbar takes no room: a thin
//! badge floating on the plot, just inside its left edge and halfway down
//! it, brings it out again. The plot is still the shared one: it asks the
//! chart's editor about the pointer before it pans.
//!
//! The timeframe ([`timeframe`]): the plot's header says the market and
//! its exchange, and the first badge floating beside it ([`badges`]) says
//! the interval charted and opens the menu of them, a line a unit, with a
//! field for one of the user's own, so it is changed without the settings
//! panel.
//!
//! Indicators ([`indicators`]): the badge right of the timeframe's, which
//! says `INDICATORS`, opens the menu of them: overlays, oscillators, and
//! what shows volume and volatility ([`indicators::Kind`]), under a search
//! field. Each one added is computed from the bars
//! charted, whatever the market, and drawn over them in its color (a
//! trend's line in the bars' colors, by the side of them it is on) or in a
//! pane of its own under them, as its settings say; the prices fitted to
//! the bars make room for the lines that are on them. A line may be
//! displaced in time, past the newest bar too, and the area between two
//! lines filled (the cloud). An anchored one starts at the bar the next
//! click on the plot picks, and says in its row why it draws nothing
//! where it cannot. A legend lists them, under the header or in their
//! panes, each with its values at the bar under the pointer and, with the
//! pointer over its row, its controls: hiding it, its settings (its
//! inputs, its anchor, its color and where it is drawn), removing it.
//! Some show what the exchange says of the market beside its price
//! ([`histories`]: funding, open interest, the premium, long/short ratios,
//! margin positions, liquidations), which the session leases as it does the
//! candles, as far back as the plot shows. Volume is not on a chart until it is added, and says so in its row
//! where the chart has none. The session computes them with the scene, again only when a bar or
//! an indicator changed.
//!
//! Key levels and sessions ([`key_levels`]): off until the settings turn
//! them on. The last UTC day's, week's and month's highs and lows and the
//! current ones' opens, from the market's daily candles, as labeled lines
//! from where the current period began; and on bars of an hour or less a
//! faint line down the plot at each UTC midnight and at the opens of Tokyo,
//! London and New York ([`sessions`]). Both are plain data the plot's marks
//! layer paints ([`marks`]), which knows nothing of what they are.
//!
//! Events ([`events`]): off until the settings turn them on. Economic releases
//! and the Fed's dates, and with them what is dated of the coin charted, each
//! a dashed line down the bar it falls on with a tag at the bottom, which says
//! what it is with the pointer over it.
//!
//! Fast mode ([`fast`]): the badge right of the indicators', which says
//! `FAST MODE`, turns it on and off. On, a candle chart leases its
//! market's trade feed beside its candle feed and makes its newest candle
//! from the prints, which come sooner and more often than the venue's
//! candle does: its high, low and close follow each print, and a candle
//! the venue has not opened yet is made of its prints alone. Older candles
//! stay the venue's.
//!
//! The style ([`style`]): the badge right of fast mode's says how a
//! candle chart draws its candles and opens the menu of the ways: plain
//! candles, Heikin-Ashi, hollow candles, bars, or their closes as a line
//! or an area. It changes only what the bars look like: the indicators
//! are computed from the venue's candles, the drawings stay on their
//! times and prices, and the newest price's line and the hovered bar's
//! prices are the venue's, which the hovered bar's box says under
//! Heikin-Ashi. Fast mode's newest candle is drawn in the style as any
//! other.
//!
//! A second market ([`compare`]): its closes as a line over the bars, both
//! starting together at the plot's left edge, wherever that is, with a row
//! over the indicators' that says how far each moved since. It leases that
//! market's candles beside the chart's own; the prices, the drawings and the
//! indicators stay the first market's.
//!
//! The same market as a series with the first ([`pair`]): their ratio, their
//! spread or the premium of one over the other as candles, on which the
//! indicators, the styles, the panes and the drawings work as on a market's.
//! What is drawn on one stays with it, and never shows on either market alone.
//!
//! The chart can be linked ([`crate::link`]): its pane header's link button
//! picks a color (blue at first), and a market picked in the Everything
//! Bar's search while the bar has that color becomes the chart's market
//! setting, which the session follows as any other change of it.
//!
//! Not ported yet from the old chart: the placeholder space it reserved
//! while older candles loaded. Its indicators are Lattice's own, as its
//! drawings are: the old chart had neither beyond a roadmap. Ones that
//! need a plot of their own under the bars (an oscillator, volume) have
//! none yet.

mod badges;
mod compare;
mod drawings;
mod events;
mod fast;
mod histories;
mod implied;
mod indicators;
mod key_levels;
mod marks;
mod oi_profile;
mod pair;
mod panel;
mod session;
mod sessions;
mod settings;
mod style;
#[cfg(test)]
mod tests;
mod timeframe;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::ChartSession, settings::ChartSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// The Chart, as the registry lists it.
pub(crate) struct Chart;

impl Widget for Chart {
    const ID: &'static str = "chart";
    const TITLE: &'static str = "Chart";
    const DESCRIPTION: &'static str =
        "Follow price action with candles and configurable timeframes.";
    const CATEGORY: Category = Category::Charts;

    type Settings = ChartSettings;
    type Session = ChartSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<ChartSettings>,
    ) -> ChartSession {
        ChartSession::new(scope, services.ferris.clone(), &services.markets, settings)
    }

    /// Its plot, for the market and timeframe its tab's settings chart,
    /// with its indicators and its drawing tools.
    fn view(session: &Rc<ChartSession>, tab: &TabContext<ChartSettings>) -> View {
        view::chart_view(session, tab)
    }

    fn panel(_session: &Rc<ChartSession>, tab: &TabContext<ChartSettings>) -> Option<Overlay> {
        Some(panel::panel(tab.clone()))
    }

    const LINKING: Option<Linking<ChartSettings>> = Some(Linking {
        link: ChartSettings::link,
        with_link: ChartSettings::with_link,
        with_market: Some(ChartSettings::with_linked_market),
    });
}
