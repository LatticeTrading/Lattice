//! The Ethos Market's picker ([`Picker`]): the panel its person's
//! badge opens below itself. Its field narrows the markets listed to the
//! people it names (it asks for nothing: Ferris's one reply holds every
//! market); its strip says that the markets are loading, that nobody
//! matches, or why they failed. A line is a market, the most traded over
//! the day first: the person's name, their handle and what trust in them
//! costs.
//!
//! A pick charts the market, saved in the tab record.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    session::{EthosMarketSession, MarketChoice, Picking, choices_of},
    settings::EthosMarketSettings,
};
use crate::widgets::{
    TabContext,
    common::{
        ethos::price_text,
        request::Standing,
        search_picker::{Line, Picker},
    },
};

impl From<MarketChoice> for Line<u64> {
    fn from(choice: MarketChoice) -> Self {
        Self {
            key: choice.id,
            name: choice.name,
            note: choice.handle,
            figure: choice.trust.map(price_text),
            exchange: None,
        }
    }
}

/// The picker of `session`'s widget, below `anchor` (its badge).
pub(super) fn panel(
    session: &Rc<EthosMarketSession>,
    tab: &TabContext<EthosMarketSettings>,
    anchor: &ElementRef,
) -> Overlay {
    let Picking { open, text } = session.picking;
    let (markets, listing, saved) = (session.markets, session.listing, tab.settings);
    let choices = computed(move || {
        markets.with(|markets| {
            markets.as_ref().map_or_else(Vec::new, |markets| {
                text.with(|text| choices_of(&markets.0, text))
            })
        })
    });
    let said = move || match listing.get() {
        Standing::Failed(error) => Some(format!("Could not load the markets: {error}")),
        _ if markets.with(Option::is_none) => Some("Loading markets…".to_owned()),
        _ if choices.with(Vec::is_empty) => Some("No market found.".to_owned()),
        _ => None,
    };
    let picker = Picker {
        id: "ethos-market",
        title: "Market",
        placeholder: "Search Ethos markets…",
        label: "Search markets",
        open,
        text,
        current: computed(move || saved.with(EthosMarketSettings::market)),
        choices,
    };
    let tab = tab.clone();
    picker.panel(anchor, said, move |market: &u64| {
        tab.save(&saved.get_untracked().with_market(*market));
    })
}
