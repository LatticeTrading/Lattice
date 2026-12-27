//! The Yield Curve: what US Treasuries yield by maturity, one month to
//! thirty years, now and some time ago.
//!
//! From the top: the plot, its maturities side by side rather than to scale,
//! so the short end is readable: the latest curve as a solid line, the one
//! it is compared with faint; a cell each for the 2-year and the 10-year
//! yield and what the 10-year is over the 2-year and the 3-month, with how
//! far each moved since then; and a strip with the days of both curves and
//! the Treasury's credit.
//!
//! A curve is of one day ([`curve`]): a maturity not published that day is
//! left out of it, never filled in from another day, and the line runs
//! straight on past it. The real curve, of inflation-protected Treasuries,
//! has five maturities and is a setting.
//!
//! Data (the widget's session, [`YieldCurveSession`] in [`session`]): one
//! watched request for the newest yields and what they were a week, a month,
//! a quarter and a year before
//! ([`Ferris::series_latest_query`](crate::data::ferris::Ferris::series_latest_query)),
//! the same whatever the settings say, so a choice asks nothing. A server
//! from before it had them is said plainly. A hidden widget keeps its watch
//! and makes nothing of it.
//!
//! Settings ([`YieldCurveSettings`]: what to compare with, the real curve,
//! the grid) are saved in its tab record. The badge over the plot picks the
//! first, the pane's gear opens all three ([`panel`]).

mod curve;
mod panel;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::YieldCurveSession, settings::YieldCurveSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, TabContext, host::Widget},
};

/// The Yield Curve, as the registry lists it.
pub(crate) struct YieldCurve;

impl Widget for YieldCurve {
    const ID: &'static str = "yield-curve";
    const TITLE: &'static str = "Yield Curve";
    const DESCRIPTION: &'static str =
        "US Treasury yields from one month to thirty years, now and a week to a year ago.";
    const CATEGORY: Category = Category::Market;

    type Settings = YieldCurveSettings;
    type Session = YieldCurveSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<YieldCurveSettings>,
    ) -> YieldCurveSession {
        YieldCurveSession::new(scope, &services.ferris, settings)
    }

    fn view(session: &Rc<YieldCurveSession>, tab: &TabContext<YieldCurveSettings>) -> View {
        view::yields_view(session, tab)
    }

    fn panel(
        _session: &Rc<YieldCurveSession>,
        tab: &TabContext<YieldCurveSettings>,
    ) -> Option<Overlay> {
        Some(panel::panel(tab))
    }
}
