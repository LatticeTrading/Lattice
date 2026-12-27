//! The Funding Arb Finder: every base asset whose perpetual two exchanges
//! or more list, with the exchange it is cheapest to be long on (the lowest
//! funding), the one it pays most to be short on (the highest), what the
//! pair earns a year, what is left of that after costs, and how far apart
//! the two exchanges mark the asset (Lattice's own; the old app had none).
//!
//! What it compares: exchanges pay funding on different intervals
//! (Hyperliquid every hour, most others every eight), so a pair is made
//! from the rates a year. Those are the API's own restatements
//! (`equivalents.annualizedPercent`), the figure the Funding Rates' 1Y
//! column shows, written and colored by the Funding Rates' own code
//! ([`funding_rates::session`](super::funding_rates)); a perpetual the API
//! restates no yearly rate for is left out rather than worked out here.
//!
//! - Spread APR is the short leg's rate less the long leg's.
//! - Net APR is the spread less the fee: opening and closing both legs
//!   once (`feeBps`), spread over how long the pair is held (`holdDays`).
//! - Mark gap is the short exchange's mark price over the long exchange's,
//!   in basis points of the latter. Assets are grouped by the base their
//!   statistics name, as it is written: a contract of a thousand of a coin
//!   (`1000PEPE`) is not paired with one of the coin.
//!
//! Data (the widget's session, [`Arb`] in [`session`]):
//!
//! - It watches the capabilities and, for each exchange its settings take
//!   in, that exchange's perpetual statistics scopes, asking for `funding`
//!   and `markPrice` ([`Ferris::market_stats_query`](crate::data::ferris::Ferris::market_stats_query)):
//!   one shared request per scope, however many widgets watch it. An
//!   exchange that serves no funding for all its perpetuals at once is
//!   never a leg, and the settings say which those are. A hidden widget
//!   keeps its watches, so showing it again is instant.
//! - While it shows, each new snapshot makes the pairs again ([`calc`]):
//!   the hundred best, and the picked asset's whether it is among them or
//!   not. A hidden widget makes none.
//! - A leg's market is found in the app's market directory by the catalog
//!   id its statistics carry. A picked pair's leg that the directory does
//!   not list yet has its exchange's catalogs asked again
//!   ([`Markets::seek`](crate::data::Markets::seek)).
//!
//! Settings ([`FundingArbSettings`]: the fee, the holding period, the
//! exchanges left out, the assets shown) are saved in its tab record; the
//! pane's gear opens them ([`panel`]).
//!
//! Linking: the widget has a link color ([`Widget::LINKING`]), which its
//! pane header and its settings choose. A market sent to that color picks
//! the row of its base asset. Pressing a row picks it and shows its two
//! markets; sending them on to the widgets linked to the color is not done
//! yet: a widget can save its own tab's settings and nothing else, so that
//! needs the host to offer it ([`view`] has the one place it would go).

mod calc;
mod panel;
mod session;
mod settings;
#[cfg(test)]
mod tests;
mod view;

use std::rc::Rc;

use nsh_core::prelude::*;

use self::{session::Arb, settings::FundingArbSettings};
use crate::{
    data::{DataServices, SessionScope},
    widgets::{Category, Linking, TabContext, host::Widget},
};

/// The Funding Arb Finder, as the registry lists it.
pub(crate) struct FundingArb;

impl Widget for FundingArb {
    const ID: &'static str = "funding-arb";
    const TITLE: &'static str = "Funding Arb Finder";
    const DESCRIPTION: &'static str =
        "Find the widest funding spreads between exchanges, net of fees.";
    const CATEGORY: Category = Category::Market;

    type Settings = FundingArbSettings;
    type Session = Arb;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<FundingArbSettings>,
    ) -> Arb {
        Arb::new(scope, services.ferris.clone(), &services.markets, settings)
    }

    /// Its table, of the exchanges and assets its tab's settings say.
    fn view(arb: &Rc<Arb>, tab: &TabContext<FundingArbSettings>) -> View {
        view::arb_view(arb, tab)
    }

    fn panel(arb: &Rc<Arb>, tab: &TabContext<FundingArbSettings>) -> Option<Overlay> {
        Some(panel::panel(arb, tab.clone()))
    }

    const LINKING: Option<Linking<FundingArbSettings>> = Some(Linking {
        link: FundingArbSettings::link,
        with_link: FundingArbSettings::with_link,
        with_market: Some(FundingArbSettings::with_linked_market),
    });
}
