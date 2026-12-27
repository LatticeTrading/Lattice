//! The Hyperliquid Apps: who brings Hyperliquid its trades. A row an app
//! that people trade there through (a wallet, a terminal, a bot): what was
//! traded through it, its share of Hyperliquid, what it charged and at what
//! rate, the wallets that used it a day, the part it traded on the exchanges
//! others built there (HIP-3), and how its volume moved from the period
//! before.
//!
//! Over the table, a bar: how many apps there are and what they traded
//! together, and the period; a title orders the rows by its column, and
//! again the other way round. Under it, a strip: the days shown, which end
//! two days back, as Hyperliquid publishes them, that only known apps are
//! listed, and the credit.
//!
//! Data (the widget's session, [`HyperliquidAppsSession`] in [`session`]):
//! one watched request of its period
//! ([`Ferris::watch_hyperliquid_apps`](crate::data::ferris::Ferris::watch_hyperliquid_apps)),
//! shared by every widget showing the same and asked again every hour. While
//! it shows, a new reply or another order makes its table again; a hidden
//! widget keeps its watch and makes none.
//!
//! Settings ([`HyperliquidAppsSettings`]: the period and the order) are
//! saved in its tab record; its controls are its own bar and titles, so it
//! has no settings panel.

mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::HyperliquidAppsSession, settings::HyperliquidAppsSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, TabContext, host::Widget},
};

/// The Hyperliquid Apps, as the registry lists it.
pub(crate) struct HyperliquidApps;

impl Widget for HyperliquidApps {
    const ID: &'static str = "hyperliquid-apps";
    const TITLE: &'static str = "Hyperliquid Apps";
    const DESCRIPTION: &'static str = "Rank the wallets, terminals and bots people trade on Hyperliquid through, by volume, fees and users.";
    const CATEGORY: Category = Category::Market;

    type Settings = HyperliquidAppsSettings;
    type Session = HyperliquidAppsSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<HyperliquidAppsSettings>,
    ) -> HyperliquidAppsSession {
        HyperliquidAppsSession::new(scope, services.ferris.clone(), settings)
    }

    fn view(
        session: &Rc<HyperliquidAppsSession>,
        tab: &TabContext<HyperliquidAppsSettings>,
    ) -> View {
        view::apps_view(session, tab)
    }
}
