//! The Futures Curve's picker ([`Picker`]): the panel its coin's badge opens
//! below itself. A line is a coin with dated futures, the most traded first:
//! its name, how many contracts it has and what traded of them in 24 hours.
//! Its field narrows them; it asks for nothing.
//!
//! A pick is saved in the tab record.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    curve::Coin,
    session::{CurveSession, LOADING},
    settings::CurveSettings,
};
use crate::{
    format,
    widgets::{
        TabContext,
        common::{
            request::Standing,
            search_picker::{Line, Picker},
        },
    },
};

impl From<Coin> for Line<String> {
    fn from(coin: Coin) -> Self {
        Self {
            note: match coin.contracts {
                1 => "1 contract".to_owned(),
                count => format!("{count} contracts"),
            },
            figure: Some(format::compact_usd(coin.volume)),
            exchange: None,
            name: coin.base.clone(),
            key: coin.base,
        }
    }
}

/// The coins of `all` whose name has what is `typed` in it.
pub(super) fn matching(all: &[Coin], typed: &str) -> Vec<Coin> {
    let typed = typed.trim().to_ascii_uppercase();
    let named = all.iter().filter(|coin| coin.base.contains(&typed));
    named.cloned().collect()
}

/// The picker of `session`'s widget, below `anchor` (its badge).
pub(super) fn panel(
    session: &Rc<CurveSession>,
    tab: &TabContext<CurveSettings>,
    anchor: &ElementRef,
) -> Overlay {
    let (curve, typed, standing) = (session.curve, session.typed, session.standing);
    let saved = tab.settings;
    let choices =
        computed(move || curve.with(|curve| typed.with(|typed| matching(&curve.0.coins, typed))));
    let said = move || {
        let none = curve.with(|curve| curve.0.coins.is_empty());
        match standing.get() {
            Standing::Loading if none => Some(LOADING.to_owned()),
            _ if choices.with(Vec::is_empty) => Some("No coin with dated futures.".to_owned()),
            _ => None,
        }
    };
    let picker = Picker {
        id: "futures-curve",
        title: "Coin",
        placeholder: "Search coins…",
        label: "Search coins",
        open: session.picking,
        text: typed,
        current: computed(move || saved.with(|settings| settings.asset().to_owned())),
        choices,
    };
    let tab = tab.clone();
    picker.panel(anchor, said, move |coin: &String| {
        tab.save(&saved.get_untracked().with_asset(coin));
    })
}
