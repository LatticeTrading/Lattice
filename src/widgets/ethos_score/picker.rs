//! The Ethos Score's picker ([`Picker`]): the panel its person's
//! badge opens below itself. Its field asks Ethos's people (through
//! Ferris) once typing has stopped, from two characters on ([`Search`]);
//! its strip says that it is asking, that it needs more to go by, that it
//! found nobody, or why it failed. A line is a person: their name, their
//! handle and their score. Before anything is typed the lines are the
//! people Ethos has a market on.
//!
//! A pick charts the person, saved in the tab record.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    session::{EthosScoreSession, PersonChoice},
    settings::EthosScoreSettings,
};
use crate::widgets::{
    TabContext,
    common::{
        ethos::score_text,
        search_picker::{Found, Line, Picker, Search},
    },
};

impl From<PersonChoice> for Line<String> {
    fn from(choice: PersonChoice) -> Self {
        Self {
            key: choice.userkey,
            name: choice.name,
            note: choice.handle,
            figure: choice.score.map(score_text),
            exchange: None,
        }
    }
}

/// The picker of `session`'s widget, below `anchor` (its badge).
pub(super) fn panel(
    session: &Rc<EthosScoreSession>,
    tab: &TabContext<EthosScoreSettings>,
    anchor: &ElementRef,
) -> Overlay {
    let Search { open, text, found } = session.search;
    let saved = tab.settings;
    let picker = Picker {
        id: "ethos-score",
        title: "Person",
        placeholder: "Search Ethos people…",
        label: "Search people",
        open,
        text,
        current: computed(move || saved.with(|settings| settings.user().to_owned())),
        choices: computed(move || found.with(Found::choices)),
    };
    let said = move || found.with(|found| found.said("Nobody found."));
    let tab = tab.clone();
    picker.panel(anchor, said, move |userkey: &String| {
        tab.save(&saved.get_untracked().with_user(userkey));
    })
}
