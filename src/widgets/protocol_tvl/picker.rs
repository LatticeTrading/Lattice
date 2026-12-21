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
    session::{ProtocolChoice, ProtocolTvlSession},
    settings::ProtocolTvlSettings,
};
use crate::{
    format,
    widgets::{
        TabContext,
        common::search_picker::{Found, Line, Picker, Search},
    },
};

impl From<ProtocolChoice> for Line<String> {
    fn from(choice: ProtocolChoice) -> Self {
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
        choices: computed(move || found.with(Found::choices)),
    };
    let said = move || found.with(|found| found.said("No protocol found."));
    let tab = tab.clone();
    picker.panel(anchor, said, move |slug: &String| {
        tab.save(&saved.get_untracked().with_protocol(slug));
    })
}
