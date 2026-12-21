//! The Protocol TVL's picker ([`Picker`]): the panel its
//! protocol's badge opens below itself. Its field asks DefiLlama's list
//! (through Ferris) once typing has stopped ([`Search`]); its strip says
//! that it is asking, that it found nothing, or why it failed. A line is a
//! protocol: its name, what it is and its TVL. A parent protocol leads its
//! products ("All products"); before anything is typed the lines are the
//! exchanges Lattice shows, each with its logo.
//!
//! A pick charts the protocol, saved in the tab record.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    session::{Choice, Found, ProtocolTvlSession, Search, venue_choices},
    settings::ProtocolTvlSettings,
};
use crate::{
    format,
    widgets::{
        TabContext,
        common::search_picker::{Line, Picker},
    },
};

impl From<Choice> for Line<String> {
    fn from(choice: Choice) -> Self {
        Self {
            key: choice.slug,
            name: choice.name,
            note: choice.note,
            figure: choice.tvl.map(format::compact_usd),
            exchange: choice.exchange,
        }
    }
}

/// The picker of `session`'s widget, below `anchor` (its badge).
pub(super) fn panel(
    session: &Rc<ProtocolTvlSession>,
    tab: &TabContext<ProtocolTvlSettings>,
    anchor: &ElementRef,
) -> Overlay {
    let Search { open, text, found } = session.search;
    let saved = tab.settings;
    let picker = Picker {
        id: "protocol-tvl",
        title: "Protocol",
        placeholder: "Search DefiLlama protocols…",
        label: "Search protocols",
        open,
        text,
        current: computed(move || saved.with(|settings| settings.protocol().to_owned())),
        choices: computed(move || match found.get() {
            Found::Venues => venue_choices(),
            Found::Listed(choices) => choices,
            Found::Searching | Found::Failed(_) => Vec::new(),
        }),
    };
    let said = move || match found.get() {
        Found::Searching => Some("Searching…".to_owned()),
        Found::Failed(error) => Some(format!("Could not search: {error}")),
        Found::Listed(choices) if choices.is_empty() => Some("No protocol found.".to_owned()),
        Found::Venues | Found::Listed(_) => None,
    };
    let tab = tab.clone();
    picker.panel(anchor, said, move |slug: &String| {
        tab.save(&saved.get_untracked().with_protocol(slug));
    })
}
