//! The Relative Performance: how two to ten markets did against each
//! other over a range of time, as a line each on one plot. Every line is
//! its market's change in percent since a start they share, so markets
//! priced far apart are told apart by what they made, not by what they
//! cost. It is drawn with the GPU plot the charts share
//! ([`crate::widgets::common::plot`]: the scene, the viewport and the view
//! with its axes, crosshair and pointer handling).
//!
//! What a line is ([`performance`], pure arithmetic on closes):
//!
//! - the range ([`settings::Range`]: a day, a week, a month, three months,
//!   or a number of days) picks the candles the lines are made of
//!   ([`performance::timeframe_for`]): the finest interval that keeps a
//!   line within [`performance::MAX_POINTS`] points (5m for a day, 1h for a
//!   week, 4h for a month, 1d for three);
//! - the start is the first time in the range at which every market that
//!   has candles has one ([`performance::common_start`]), so no line begins
//!   before another could;
//! - a line's value at a bar is its close there over its close at the
//!   start, less one ([`performance::normalised`]). A market with no bar at
//!   a time the others have one has no point there, and its line runs
//!   straight on to its next one.
//!
//! What is drawn: the plot's own line is the start's level, 0%. The
//! markets' lines are painted over it on one canvas ([`view`]), each in its
//! market's link color, or for a market with none in a color of the theme
//! that stays the market's ([`session::Tint`]). At the plot's right edge
//! each line has a label, its market's name and what it made so far, moved
//! apart down the plot where lines end too near each other
//! ([`performance::spread`]).
//!
//! Its other view, Rotation ([`settings::Compared`], picked by the badge the
//! header begins with), has a dot a market instead of a line, on a plot whose
//! x axis is not time ([`crate::widgets::common::xy_plot`]): across, how
//! strong the market is against a benchmark (one of the markets) by its own
//! average; up, whether that is growing; behind it a tail of where it was
//! over the range ([`rotation`], which has the arithmetic, and counts in
//! bars of its own: 1h, 4h, 1d or 1w). It needs more than twice the range's
//! bars, which a feed's first history holds; a market with fewer is named. A
//! press on a dot sends its market to the widget's link color.
//!
//! Data (the widget's session, [`RelativePerformanceSession`] in
//! [`session`]), as the Correlation Matrix loads its candles:
//!
//! - It holds one lease per market on the market's candles at the range's
//!   interval ([`Ferris::candles`](crate::data::ferris::Ferris::candles)):
//!   the shared feed a Chart of the same market and interval draws from. A
//!   feed's first history reaches further back than any range asks, so a
//!   range is whole after it. A hidden widget keeps its leases.
//! - It watches the capabilities: a market whose exchange is known to
//!   publish no candle history for its kind is not asked for, and the
//!   widget says so. One whose candles do not come at the range's interval
//!   is named too, and the others are not held up.
//! - Feeds tell it of each change from the socket's callback, where it only
//!   marks its plot. While it shows, the lines are worked out again at most
//!   once a frame, and at once when the viewport moves or the plot is
//!   resized. A hidden widget works nothing out.
//! - The viewport lives in the session. It shows the whole range, with room
//!   for the labels right of the newest bar, until the user moves it, and
//!   starts over when the markets or the range change.
//!
//! Settings ([`RelativePerformanceSettings`]: the markets and their link
//! colors, the range, the view and its benchmark, the grid and the widget's link color) are saved in
//! its tab record; the pane's gear opens its settings panel ([`panel`]),
//! and the range is changed over the plot too.
//!
//! Linking: the widget has a link color ([`Widget::LINKING`]), and each of
//! its markets may have one, which its line is drawn in. A market sent to
//! the widget's color takes the place of the market that has that color
//! (the first market when none has), and is drawn in it
//! ([`RelativePerformanceSettings::with_linked_market`]).

mod controls;
mod panel;
mod performance;
mod rotation;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::RelativePerformanceSession, settings::RelativePerformanceSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// The Relative Performance, as the registry lists it.
pub(crate) struct RelativePerformance;

impl Widget for RelativePerformance {
    const ID: &'static str = "relative-performance";
    const TITLE: &'static str = "Relative Performance";
    const DESCRIPTION: &'static str =
        "Compare what several markets made over a range, as percent change from a shared start.";
    const CATEGORY: Category = Category::Charts;

    type Settings = RelativePerformanceSettings;
    type Session = RelativePerformanceSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<RelativePerformanceSettings>,
    ) -> RelativePerformanceSession {
        RelativePerformanceSession::new(scope, services.ferris.clone(), settings)
    }

    /// Its plot of the markets its tab's settings compare.
    fn view(
        session: &Rc<RelativePerformanceSession>,
        tab: &TabContext<RelativePerformanceSettings>,
    ) -> View {
        view::performance_view(session, tab)
    }

    fn panel(
        session: &Rc<RelativePerformanceSession>,
        tab: &TabContext<RelativePerformanceSettings>,
    ) -> Option<Overlay> {
        Some(panel::panel(session, tab.clone()))
    }

    const LINKING: Option<Linking<RelativePerformanceSettings>> = Some(Linking {
        link: RelativePerformanceSettings::link,
        with_link: RelativePerformanceSettings::with_link,
        with_market: Some(RelativePerformanceSettings::with_linked_market),
    });
}
