//! The order of a table's rows, as its widget's settings save it:
//!
//! - `sort`: the column the rows are ordered by, under its id (`"name"`);
//!   the table's default column while left out;
//! - `reversed`: `true` for the column's other direction (a figure's
//!   smallest first, a text's last first); left out otherwise.
//!
//! Both are read leniently: a column the table does not have, or one its
//! rows cannot be ordered by, is the default.

use serde::{Serialize, Serializer, ser::SerializeMap};
use serde_json::Value;

use super::{By, Column};
use crate::widgets::host::KindSettings;

/// How a table's rows are ordered: by which column, and which way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Sort<C> {
    /// `None` is the default column.
    column: Option<C>,
    /// The column's other direction.
    reversed: bool,
}

impl<C> Default for Sort<C> {
    fn default() -> Self {
        Self {
            column: None,
            reversed: false,
        }
    }
}

impl<C: Column> Serialize for Sort<C> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut members = serializer.serialize_map(None)?;
        if let Some(column) = self.column {
            members.serialize_entry("sort", column.id())?;
        }
        if self.reversed {
            members.serialize_entry("reversed", &true)?;
        }
        members.end()
    }
}

impl<C: Column> Sort<C> {
    /// The order saved in `saved`, a widget's settings, read leniently.
    pub fn read(saved: &Value) -> Self {
        let column = saved
            .get("sort")
            .and_then(Value::as_str)
            .and_then(C::from_id)
            .filter(|column| column.sorts())
            .unwrap_or(C::DEFAULT);
        let reversed = saved.get("reversed").and_then(Value::as_bool) == Some(true);
        Self::of(column, reversed)
    }

    /// By `column`, the other way round when `reversed`.
    fn of(column: C, reversed: bool) -> Self {
        Self {
            column: (column != C::DEFAULT).then_some(column),
            reversed,
        }
    }

    fn column(self) -> C {
        self.column.unwrap_or(C::DEFAULT)
    }
}

/// The settings of a widget that shows a table: where its [`Sort`] is,
/// which is what the table's titles read and a press on one saves. A
/// widget's settings hold one with `#[serde(flatten)]` beside their own
/// members.
pub(crate) trait TableSettings: KindSettings {
    /// The table's columns.
    type Column: Column;

    fn sorting(&self) -> Sort<Self::Column>;

    /// These settings ordered as `sorting` says.
    #[must_use]
    fn with_sorting(self, sorting: Sort<Self::Column>) -> Self;

    /// The column the rows are ordered by.
    fn sort(&self) -> Self::Column {
        self.sorting().column()
    }

    /// Whether the rows run largest (or last, for text) first: a figure's
    /// do until reversed, text reads from A.
    fn descending(&self) -> bool {
        let sorting = self.sorting();
        matches!(sorting.column().by(), Some(By::Figure(_))) != sorting.reversed
    }

    /// These settings after a press on `column`'s title: ordered by it,
    /// the other way round when they already were. A column the rows
    /// cannot be ordered by changes nothing.
    #[must_use]
    fn sorted_by(self, column: Self::Column) -> Self {
        if !column.sorts() {
            return self;
        }
        let sorting = self.sorting();
        let reversed = sorting.column() == column && !sorting.reversed;
        self.with_sorting(Sort::of(column, reversed))
    }
}
