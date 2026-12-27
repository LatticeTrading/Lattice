//! The Ethos Score's picker ([`Picker`]): the panel its person's
//! badge opens below itself. Its field asks Ethos's people (through
//! Ferris) once typing has stopped, from two characters on ([`Search`]);
//! its strip says that it is asking, that it needs more to go by, that it
//! found nobody, or why it failed. A line is a person: their name, their
//! handle and their score. Before anything is typed the lines are the
//! people Ethos has a market on, after the accounts of the coin the widget
//! follows, whose lines say what they are to it.
//!
//! A pick charts the person, saved in the tab record. An account of the
//! coin is saved with its role, which the coins to come are charted by;
//! anybody else ends the coin until the next market.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    coin::Charted,
    session::{EthosScoreSession, PersonChoice},
    settings::EthosScoreSettings,
};
use crate::widgets::{
    TabContext,
    common::{
        ethos::score_text,
        search_picker::{Line, Picker, Search},
    },
};

impl From<PersonChoice> for Line<String> {
    fn from(choice: PersonChoice) -> Self {
        let note = match choice.role {
            Some((_, role)) if choice.handle.is_empty() => role,
            Some((_, role)) => format!("{role} · {}", choice.handle),
            None => choice.handle,
        };
        Self {
            key: choice.userkey,
            name: choice.name,
            note,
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
    let (saved, charted, choices) = (tab.settings, session.coin.charted, session.choices);
    let picker = Picker {
        id: "ethos-score",
        title: "Person",
        placeholder: "Search Ethos people…",
        label: "Search people",
        open,
        text,
        current: computed(move || match charted.get() {
            Charted::Person(userkey) => userkey,
            Charted::Nobody(_) => String::new(),
        }),
        choices,
    };
    let said = move || found.with(|found| found.said("Nobody found."));
    let tab = tab.clone();
    picker.panel(anchor, said, move |userkey: &String| {
        let settings = saved.get_untracked();
        let role = choices.with_untracked(|choices| {
            let picked = choices.iter().find(|choice| choice.userkey == *userkey);
            picked.and_then(|choice| Some(choice.role.as_ref()?.0))
        });
        tab.save(&match role {
            Some(role) => settings.with_account(userkey, role),
            None => settings.with_user(userkey),
        });
    })
}
