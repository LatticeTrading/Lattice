//! The Funding Arb Finder: every base asset whose perpetual two exchanges
//! or more list, with the exchange to be long on and the one to be short on
//! that leave the most of the difference in funding once both exchanges'
//! fees are paid, what the pair earns a year, what it costs, what is left,
//! and how far apart the two exchanges mark the asset (Lattice's own; the old
//! app had none).
//!
//! What it compares: exchanges pay funding on different intervals
//! (Hyperliquid every hour, most others every eight), so a pair is made
//! from the rates a year. Those are the API's own restatements
//! (`equivalents.annualizedPercent`), the figure the Funding Rates' 1Y
//! column shows, written and colored by the Funding Rates' own code
//! ([`funding_rates::session`](super::funding_rates)); a perpetual the API
//! restates no yearly rate for is left out rather than worked out here.
//!
//! - The long leg can be the coin itself (`pairs`): bought on the spot market
//!   where it is cheapest with its fee, or on the short leg's own exchange
//!   when that is within five basis points, against the perpetual that pays
//!   its shorts the most. Spot pays no funding, so its rate is a dash, what
//!   the pair paid is the short leg's alone, and only a perpetual whose
//!   shorts are paid is offered. `both` shows the better of the two kinds of
//!   pair for each asset.
//! - Spread APR is the short leg's rate less the long leg's.
//! - Cost is opening and closing both legs once, in basis points of one leg:
//!   four taker fees, each exchange's own for that market as its catalog has
//!   it (on Hyperliquid the connected wallet's, or for all of them the user's
//!   own total, `feeBps`), and the slippage of a buy and a sell of the size
//!   held (`sizeUsd`) in each leg's order book.
//! - Net APR is the spread less the cost, spread over how long the pair is
//!   held (`holdDays`).
//! - What is not known never reads as cheap. The books of the best 25 pairs
//!   after fees are read; a cost without its slippage says so (`+`, or `…`
//!   while it is on its way), its net is the most the pair can pay (`≤`), and
//!   it comes after those measured. A size that does not fit or loses over
//!   200 bps to a leg's book, a fee nobody says or a book that could not be
//!   read is no net, and is last. An asset whose best pair has a leg that
//!   is too thin shows its best pair without that leg, and says so; it is too
//!   thin itself only when two more pairs are.
//! - Paid 7D and Paid 30D are what holding the pair really paid over those
//!   days, before costs, in percent of one leg: the short leg's settled rates
//!   added up less the long leg's. Today's rates seldom last, so this is what
//!   a spread is to be held against; the table can be ranked by it. The pair
//!   of an asset is still the best by today's rates.
//! - Mark gap is the short exchange's mark price over the long exchange's,
//!   in basis points of the latter. Assets are grouped by what
//!   their markets hold one unit of ([`unit_name`](crate::data::ferris::coin::unit_name)):
//!   Hyperliquid's `xyz:GOLD` is paired with Binance's XAU, and a contract of
//!   a thousand of a coin (`1000PEPE`) is not with one of the coin.
//! - Left out, and counted under the table: legs not quoted in dollars or
//!   that trade less than `minVolume` a day (one whose volume nobody says
//!   too), and pairs whose mark prices are further apart than `maxGap` or
//!   not both known, which are often two coins of one name.
//!
//! Data (the widget's session, [`Arb`] in [`session`]):
//!
//! - It watches the capabilities and, for each exchange its settings take
//!   in, that exchange's perpetual statistics scopes, asking for `funding`,
//!   `markPrice` and `volume24h` ([`Ferris::market_stats_query`](crate::data::ferris::Ferris::market_stats_query)):
//!   one shared request per scope, however many widgets watch it. An
//!   exchange that serves no funding for all its perpetuals at once is
//!   never a leg, and the settings say which those are. A hidden widget
//!   keeps its watches, so showing it again is instant.
//! - While it shows, each new snapshot makes the pairs again ([`calc`]):
//!   the hundred best, and the picked asset's whether it is among them or
//!   not. A hidden widget makes none.
//! - What the markets paid comes a summary per exchange taken in, while
//!   something shown needs it
//!   ([`funding_paid`](super::common::funding_paid)). The picked pair's days
//!   are added up from both legs' own settled rates ([`record`]).
//! - With spot it also watches the exchanges' spot scopes, for `lastPrice` and
//!   `volume24h`. Hyperliquid's have no last price there (its ticker gives the
//!   middle of the book), so its spot markets are priced by the mid prices
//!   its own API answers.
//! - The books are read through Ferris a market at a time as one falls due
//!   ([`slippage`]), only while the widget shows.
//! - A leg's market is found in the app's market directory by the catalog
//!   id its statistics carry. A picked pair's leg that the directory does
//!   not list yet has its exchange's catalogs asked again
//!   ([`Markets::seek`](crate::data::Markets::seek)).
//!
//! Settings ([`FundingArbSettings`]: the fees, the size, the holding period,
//! the least volume, the largest price gap, the exchanges left out, the
//! assets shown, what the pairs are ranked by, the columns' places) are saved in its tab record; the
//! pane's gear opens them ([`panel`]).
//!
//! Linking: the widget has a link color ([`Widget::LINKING`]), which its
//! pane header and its settings choose. A market sent to that color picks
//! the row of its base asset. Pressing a row picks it, shows its two
//! markets and sends one of them to the color: the leg's whose cell was
//! pressed, else the one to go long on. In the row picked a leg's cell sends
//! that leg, and any other cell lets the row go.

mod calc;
mod panel;
mod record;
pub(in crate::widgets) mod session;
mod settings;
mod slippage;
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
        "Find the best funding spreads between exchanges, net of fees and slippage.";
    const CATEGORY: Category = Category::Market;

    type Settings = FundingArbSettings;
    type Session = Arb;

    fn session(
        scope: SessionScope,
        services: &DataServices,
        settings: Signal<FundingArbSettings>,
    ) -> Arb {
        Arb::new(scope, services, settings)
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
