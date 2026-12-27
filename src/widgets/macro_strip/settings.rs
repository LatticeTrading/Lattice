//! The Macro Strip's settings, saved in its tab's record:
//!
//! - `cells`: the ids of its series, in their order (up to [`MOST`]); the
//!   nine of [`DEFAULTS`] while left out;
//! - `change`: how long ago they are compared with (`7d`, `90d`, `365d`); a
//!   month while left out.
//!
//! Each is left out of the saved form while it holds its default, and read
//! leniently: what it does not know is the default, and a list with no
//! series in it is the nine.

use serde::Serialize;
use serde_json::Value;

use crate::{
    data::ferris::series::MOST_LATEST,
    widgets::common::{
        choice::{self, Choice, Offer, save},
        latest::Since,
    },
};

/// The most cells: as many as one request answers.
pub(super) const MOST: usize = MOST_LATEST;

/// The cells of a strip nobody changed, and what each is called there: a
/// series' own name is longer than a cell.
pub(super) const DEFAULTS: [(&str, &str); 9] = [
    ("us.fed-target", "Fed target"),
    ("us.effr", "Effective rate"),
    ("us.yield.2y", "2Y"),
    ("us.yield.10y", "10Y"),
    ("us.spread.2y-10y", "2Y to 10Y"),
    ("us.real-yield.10y", "10Y real"),
    ("us.breakeven.10y", "10Y breakeven"),
    ("us.net-liquidity", "Net liquidity"),
    ("us.dollar-broad", "Broad dollar"),
];

/// One Macro Strip's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct MacroStripSettings {
    /// `None` is [`DEFAULTS`].
    #[serde(skip_serializing_if = "Option::is_none")]
    cells: Option<Vec<String>>,
    /// `None` is a month.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    change: Option<Since>,
}

impl From<Value> for MacroStripSettings {
    fn from(value: Value) -> Self {
        let saved = value.get("cells").and_then(Value::as_array);
        let ids = saved.into_iter().flatten().filter_map(Value::as_str);
        Self::default()
            .with_cells(ids.map(str::to_owned).collect())
            .with_change(choice::read(&value, "change", Since::DEFAULT))
    }
}

/// How long ago the cells are compared with, as the panel's row picks it.
pub(super) const CHANGE: Offer<MacroStripSettings, Since> = Offer {
    name: "Change since",
    choices: Since::ALL,
    read: MacroStripSettings::change,
    write: MacroStripSettings::with_change,
};

impl MacroStripSettings {
    /// The ids of its series, in their order.
    pub fn cells(&self) -> Vec<String> {
        self.cells
            .clone()
            .unwrap_or_else(|| DEFAULTS.map(|(id, _)| id.to_owned()).to_vec())
    }

    /// These cells: the first [`MOST`], each once, the nine if there are
    /// none.
    fn with_cells(mut self, ids: Vec<String>) -> Self {
        let mut cells: Vec<String> = Vec::new();
        for id in ids {
            let id = id.trim().to_owned();
            if cells.len() < MOST && !id.is_empty() && !cells.contains(&id) {
                cells.push(id);
            }
        }
        let default = cells.iter().eq(DEFAULTS.map(|(id, _)| id).iter());
        self.cells = (!cells.is_empty() && !default).then_some(cells);
        self
    }

    /// With the series `id` at the end, unless it has a cell.
    #[must_use]
    pub fn with(self, id: &str) -> Self {
        let mut cells = self.cells();
        cells.push(id.to_owned());
        self.with_cells(cells)
    }

    /// Without the series `id`; the last cell stays.
    #[must_use]
    pub fn without(self, id: &str) -> Self {
        let mut cells = self.cells();
        if cells.len() > 1 {
            cells.retain(|cell| cell != id);
        }
        self.with_cells(cells)
    }

    /// With the cell of `id` a place nearer the start, or the end if
    /// `later`; as it was where there is no such place.
    #[must_use]
    pub fn moved(self, id: &str, later: bool) -> Self {
        let mut cells = self.cells();
        let Some(at) = cells.iter().position(|cell| cell == id) else {
            return self;
        };
        let to = if later {
            Some(at + 1)
        } else {
            at.checked_sub(1)
        };
        if let Some(to) = to.filter(|to| *to < cells.len()) {
            cells.swap(at, to);
        }
        self.with_cells(cells)
    }

    /// How long ago its cells are compared with.
    pub fn change(&self) -> Since {
        self.change.unwrap_or(Since::DEFAULT)
    }

    #[must_use]
    pub fn with_change(mut self, since: Since) -> Self {
        self.change = choice::kept(since, Since::DEFAULT);
        self
    }
}
