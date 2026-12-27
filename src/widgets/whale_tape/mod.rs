//! The Whale Tape: the large prints of the markets its settings watch,
//! newest first, each with when it printed, where, which side took it, its
//! size, its price and what it was worth (Lattice's own; the old app had
//! none).
//!
//! What it shows of a print:
//!
//! - it is one order: a venue prints an order that meets many others as as
//!   many fills, and where it says which order a fill is of (Hyperliquid
//!   and Lighter) they are one print, at their average price, until two
//!   seconds after the last of them. Elsewhere, and for a slice of a TWAP,
//!   which names no order, a fill is a print;
//! - on those two exchanges it is also of a wallet, the one that took it,
//!   named as the user named it ([`traders`]): a press opens its card, and
//!   the settings can keep the tape to the wallets the user named or
//!   grouped;
//! - what it is worth is its price times its amount, in its market's quote
//!   currency, which is dollars near enough while the markets are quoted in
//!   dollar stablecoins;
//! - it shows when it is worth its market's minimum or more: the tape's,
//!   or the market's own when the settings give it one (a small market's
//!   whale is a large one's ordinary print);
//! - with an alert set, a live print worth the alert or more (never less
//!   than its market's minimum) is told through the notifications
//!   ([`crate::notify`]), whether the tape shows or not: once an order,
//!   however it grows, and one notification a burst, naming the largest
//!   print.
//!
//! While the pointer is over the prints the list is paused: it stays as it
//! is, the bar counts the prints that wait, and they join it when the
//! pointer leaves. A change of the settings shows at once either way.
//!
//! Data (the widget's session, [`Whales`] in [`session`]):
//!
//! - It holds one lease per market on the market's shared trade feed
//!   ([`Ferris::trades`](crate::data::ferris::Ferris::trades)), so it
//!   shares each topic and snapshot with whatever else reads it (a Trade
//!   Stream, a Liquidation Feed). A market the settings drop is let go,
//!   with its prints; one they keep keeps its lease.
//! - It watches the capabilities: a market whose exchange does not stream
//!   the trades of its product gets no lease, and the tape says so (with
//!   every market so, in place of its prints).
//! - A feed holds its newest prints only, so the session reads the new
//!   ones as each change arrives, hidden or not, and keeps the large ones:
//!   the newest 200. It remembers the newest 200 orders of each market
//!   whatever they are worth, which a lower minimum is answered from.
//! - For each wallet named or grouped it asks once which accounts are the
//!   wallet's, on an exchange whose prints number them.
//! - While it shows, the rows are made again at most once a frame after a
//!   change; only what changed is set. A hidden tape makes none.
//!
//! Settings ([`WhaleTapeSettings`]: the markets and their minimums, the
//! tape's minimum, the alert, whether only followed wallets show, the link
//! color) are saved in its tab record;
//! the session keeps a copy the host brings up to date. The pane's gear
//! opens its settings panel ([`panel`]), whose markets come from the market
//! picker.
//!
//! Linking: the widget has a link color ([`Widget::LINKING`]). A market
//! sent to it takes the first market's place and the others stay, so a tape
//! of one market follows its color, and one of several keeps the rest. A
//! print pressed sends its market to the color.

mod panel;
mod session;
mod settings;
#[cfg(test)]
mod tests;
pub(in crate::widgets) mod traders;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::Whales, settings::WhaleTapeSettings};
use crate::{
    data::{DataServices, SessionScope},
    notify::Notifications,
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// The Whale Tape, as the registry lists it.
pub(crate) struct WhaleTape;

impl Widget for WhaleTape {
    const ID: &'static str = "whale-tape";
    const TITLE: &'static str = "Whale Tape";
    const DESCRIPTION: &'static str =
        "Watch the large trades on your selected markets, with an alert for the largest.";
    const CATEGORY: Category = Category::OrderFlow;

    type Settings = WhaleTapeSettings;
    type Session = Whales;

    /// Its session, which tells the app's notification center of the
    /// prints worth the alert: the session is the one place that knows of
    /// each print once, however many views show it.
    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<WhaleTapeSettings>,
    ) -> Whales {
        Whales::new(
            scope,
            services.ferris.clone(),
            services.portfolio.clone(),
            Notifications::try_get(),
            settings,
        )
    }

    /// Its large prints, for the markets and the levels its tab's settings
    /// say.
    fn view(whales: &Rc<Whales>, tab: &TabContext<WhaleTapeSettings>) -> View {
        view::tape_view(whales, tab)
    }

    fn panel(_whales: &Rc<Whales>, tab: &TabContext<WhaleTapeSettings>) -> Option<Overlay> {
        Some(panel::panel(tab.clone()))
    }

    const LINKING: Option<Linking<WhaleTapeSettings>> = Some(Linking {
        link: WhaleTapeSettings::link,
        with_link: WhaleTapeSettings::with_link,
        with_market: Some(WhaleTapeSettings::with_linked_market),
    });
}
