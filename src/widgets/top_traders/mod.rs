//! The Top Traders: who earns on Hyperliquid. One table under a search field
//! and two selects, of its wallets (what each is worth, and what it made,
//! returned and traded over a period) or of its vaults (what is in each, its
//! yearly return, what it made over the period, how old it is and who runs
//! it). A press on a row opens the wallet's card; a vault is an address like
//! any other.
//!
//! Data (the widget's session, [`TopTradersSession`] in [`session`]):
//!
//! - It watches the top 500 of the list shown, in the order its titles say,
//!   from Ferris ([`crate::data::ferris::rankings`]): one request every
//!   widget showing the same shares, asked again every ten minutes.
//! - Another order, period or search is another request, since the 500 rows
//!   held are the top of one order alone: ordering them another way would
//!   rank the wrong wallets. A search is asked once typing has stopped.
//! - The rows shown stay until the next ones come, but for another
//!   period's, whose titles would then be wrong of them.
//! - While it shows, a new list makes its table again. A hidden widget keeps
//!   its watch and makes none.
//!
//! Settings ([`TopTradersSettings`]: the list, the period, the least a row is
//! worth, and an order for each list) are saved in its tab record. Its bar
//! has the first two, its titles the orders, and the pane's gear opens the
//! rest ([`panel`]).

mod panel;
pub(in crate::widgets) mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::TopTradersSession, settings::TopTradersSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, TabContext, host::Widget},
};

/// The Top Traders, as the registry lists it.
pub(crate) struct TopTraders;

impl Widget for TopTraders {
    const ID: &'static str = "top-traders";
    const TITLE: &'static str = "Top Traders";
    const DESCRIPTION: &'static str =
        "Rank Hyperliquid's traders and vaults by what they made, returned or hold.";
    const CATEGORY: Category = Category::Portfolio;

    type Settings = TopTradersSettings;
    type Session = TopTradersSession;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<TopTradersSettings>,
    ) -> TopTradersSession {
        TopTradersSession::new(scope, services.ferris.clone(), settings)
    }

    /// Its bar, its table and its strip, for the list its tab's settings
    /// name.
    fn view(session: &Rc<TopTradersSession>, tab: &TabContext<TopTradersSettings>) -> View {
        view::ranking_view(session, tab)
    }

    fn panel(
        _session: &Rc<TopTradersSession>,
        tab: &TabContext<TopTradersSettings>,
    ) -> Option<Overlay> {
        Some(panel::panel(tab))
    }
}
