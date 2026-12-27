//! The Data Chart's picker ([`Picker`]), which the `+` over its plot opens to
//! add a line: a field, what is to be said of the list, and the lines there
//! are. With nothing typed it lists the market's price and what is known of
//! its coin, then every other series by its group; typed words find a series
//! by its name, its id or its coin, the market's coin's first ([`choices`]).
//!
//! A series of the market's coin is saved by its pattern, so it follows the
//! market; any other is charted as it is. What is charted already is not
//! listed.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    ID,
    session::{DataChartSession, price_name, short_name},
    settings::{DataChartSettings, PRICE},
};
use crate::{
    data::ferris::{
        MarketSelection,
        series::{SeriesCatalog, SeriesInfo},
    },
    widgets::{
        TabContext,
        common::search_picker::{Found, Line, Picker, Search},
    },
};

/// A line the picker offers.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct LineChoice {
    /// What the settings save of it.
    pub id: String,
    /// The series it is now; the same for one that follows no market.
    pub series: String,
    pub name: String,
    pub group: String,
}

impl From<LineChoice> for Line<String> {
    fn from(choice: LineChoice) -> Self {
        Self {
            key: choice.id,
            name: choice.name,
            note: choice.group,
            figure: None,
            exchange: None,
        }
    }
}

/// The price of `market`, when `wanted` finds it.
pub(super) fn price_choice(market: &MarketSelection, wanted: &str) -> Option<LineChoice> {
    let (name, group) = (price_name(market), short_name(market));
    finds(wanted, [&name, &group]).then(|| LineChoice {
        id: PRICE.to_owned(),
        series: PRICE.to_owned(),
        name,
        group,
    })
}

/// Whether every word of `wanted` is in one of `texts`.
fn finds<const N: usize>(wanted: &str, texts: [&str; N]) -> bool {
    let texts = texts.map(str::to_lowercase);
    wanted
        .to_lowercase()
        .split_whitespace()
        .all(|word| texts.iter().any(|text| text.contains(word)))
}

/// What there is to add for `wanted` (nothing typed: everything): the price of
/// `market`, the series of its coin (`own`), and those of `found`, by group.
pub(super) fn choices(
    market: &MarketSelection,
    own: Option<&SeriesCatalog>,
    found: &SeriesCatalog,
    wanted: &str,
) -> Vec<LineChoice> {
    let coin = own.and_then(|own| own.asset.as_deref());
    let choice = |info: &SeriesInfo| {
        let follows = coin.is_some() && info.asset.as_deref() == coin;
        LineChoice {
            id: match &info.pattern {
                Some(pattern) if follows => pattern.clone(),
                _ => info.id.clone(),
            },
            series: info.id.clone(),
            name: info.name.clone(),
            group: info.group.clone(),
        }
    };
    let own = own.map_or(&[][..], |own| &own.series);
    let wanted_own = own.iter().filter(|info| {
        let coin = info.asset.as_deref().unwrap_or_default();
        finds(wanted, [&info.name, &info.id, &info.group, coin])
    });
    let mut listed: Vec<LineChoice> = price_choice(market, wanted).into_iter().collect();
    listed.extend(wanted_own.map(choice));
    // The groups in the order they first come.
    let mut groups: Vec<&str> = Vec::new();
    let mut rest: Vec<(usize, LineChoice)> = Vec::new();
    for info in &found.series {
        if own.iter().any(|own| own.id == info.id) {
            continue;
        }
        let group = groups.iter().position(|group| *group == info.group);
        let group = group.unwrap_or_else(|| {
            groups.push(&info.group);
            groups.len() - 1
        });
        rest.push((group, choice(info)));
    }
    rest.sort_by_key(|(group, _)| *group);
    listed.extend(rest.into_iter().map(|(_, choice)| choice));
    listed
}

/// The picker of `session`'s widget, below `anchor` (the `+`).
pub(super) fn panel(
    session: &Rc<DataChartSession>,
    tab: &TabContext<DataChartSettings>,
    anchor: &ElementRef,
) -> Overlay {
    let Search { open, text, found } = session.search;
    let (saved, charted) = (tab.settings, session.charted);
    let trouble = session.search_trouble;
    let picker = Picker {
        id: ID,
        title: "Add line",
        placeholder: "Search series…",
        label: "Search series",
        open,
        text,
        current: computed(String::new),
        choices: computed(move || {
            let mut choices = found.with(Found::choices);
            charted.with(|charted| {
                choices.retain(|choice| {
                    let here = |id: &String| *id == choice.id || *id == choice.series;
                    !charted.iter().any(here)
                });
            });
            choices
        }),
    };
    let said = move || {
        let trouble = trouble.get().map(str::to_owned);
        trouble.or_else(|| found.with(|found| found.said("No series found.")))
    };
    let tab = tab.clone();
    picker.panel(anchor, said, move |id: &String| {
        tab.save(&saved.get_untracked().adding(id));
    })
}
