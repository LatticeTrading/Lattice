//! The Risk Monitor: how near liquidation an account's open positions are.
//! A row per position with how far its mark is from its liquidation price,
//! in percent of the mark, tinted by the band that puts it in (a warning
//! within 15%, danger within 7.5%, until the settings say otherwise); and a
//! line per account with the margin it uses, its effective leverage (what
//! its positions are worth over its equity) and its free collateral. Of one
//! account or of several, on one exchange or on several (Hyperliquid,
//! Lighter, TxFlow), an address group among them.
//!
//! Data (the widget's session, [`RiskSession`] in [`session`]):
//!
//! - It watches its accounts' margin reports
//!   ([`Portfolio::watch_margin`](crate::data::Portfolio::watch_margin)),
//!   the same request the Positions and the Account Summary share: it asks
//!   an exchange for nothing of its own. The watches follow the settings,
//!   and a hidden widget keeps them, so showing it again is instant.
//! - While its tab is the one shown, and while it notifies whichever is, it
//!   follows the mark price of the instrument of every position, where the
//!   exchange streams it
//!   ([`Prices::follow`](crate::data::Prices::follow), through the
//!   Positions' own `follow_prices`): a position is measured as it stands
//!   at the mark heard since its report, so its distance moves with the
//!   market between two reports, and so do its account's equity and
//!   leverage. A price whose stream stops is forgotten: the row is its
//!   report again.
//! - The figures are made again with each report and, a few times a second
//!   at most, with the prices heard since; what shows is set only when it
//!   changed. A hidden widget that notifies nobody makes none, nor does
//!   one whose window is out of sight.
//! - A position that crosses into a tighter band is told through the app's
//!   notifications ([`crate::notify`]) while the settings say so: once per
//!   crossing, and again only after it has moved back out of the band
//!   ([`risk::Tracker`]). It is told by the session, shown or not, as long
//!   as the widget is anywhere in the workspace.
//!
//! What it works out (the distance, the bands, the crossings, an account's
//! margin, leverage and free collateral) is in [`risk`], as plain
//! functions.
//!
//! Settings ([`RiskMonitorSettings`]: the accounts, the two thresholds,
//! whether it notifies, the linked market and its color) are saved in its
//! tab record; the session keeps a copy the host brings up to date. The
//! pane's gear opens them ([`panel`]), and so does the accounts' strip;
//! with no account the widget asks for one itself ([`view`]).
//!
//! Linking: a market sent to the widget's link color ([`crate::link`]) is
//! its linked market, whose positions show first and marked. A widget
//! cannot send a market to a color itself (only the Everything Bar's search
//! does, [`crate::layout::link_market`]), so its rows send none.
//!
//! It knows no exchange: what it shows is the portfolio's
//! ([`crate::data::portfolio`]), and what every account widget shares is
//! in [`crate::widgets::common::accounts`].

mod panel;
mod risk;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::RiskSession, settings::RiskMonitorSettings};
use crate::{
    data::{DataServices, SessionScope},
    notify::Notifications,
    widgets::{
        Category, Linking, TabContext,
        common::accounts::AccountSettings,
        host::{Widget, WithAccount},
    },
};

/// The Risk Monitor, as the registry lists it.
pub(crate) struct RiskMonitor;

impl Widget for RiskMonitor {
    const ID: &'static str = "risk-monitor";
    const TITLE: &'static str = "Risk Monitor";
    const DESCRIPTION: &'static str = "Watch how far each open position is from liquidation, with \
                                       accounts' margin used, leverage and free collateral.";
    const CATEGORY: Category = Category::Portfolio;

    type Settings = RiskMonitorSettings;
    type Session = RiskSession;

    /// Its session, which tells the app's notification center of each
    /// position that crosses into a tighter band: it is the one place that
    /// knows of one, once, whatever shows the widget.
    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<RiskMonitorSettings>,
    ) -> RiskSession {
        RiskSession::new(
            scope,
            services.portfolio.clone(),
            services.prices.clone(),
            Notifications::try_get(),
            settings,
        )
    }

    /// Its two tables, for the accounts its tab's settings name.
    fn view(session: &Rc<RiskSession>, tab: &TabContext<RiskMonitorSettings>) -> View {
        view::risk_view(session, tab)
    }

    fn panel(session: &Rc<RiskSession>, tab: &TabContext<RiskMonitorSettings>) -> Option<Overlay> {
        Some(panel::panel(tab, &session.portfolio))
    }

    const LINKING: Option<Linking<RiskMonitorSettings>> = Some(Linking {
        link: RiskMonitorSettings::link,
        with_link: RiskMonitorSettings::with_link,
        with_market: RiskMonitorSettings::with_linked_market,
    });

    const WITH_ACCOUNT: Option<WithAccount<RiskMonitorSettings>> =
        Some(RiskMonitorSettings::with_account);
}
