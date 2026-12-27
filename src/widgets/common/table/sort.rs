//! The order of a table's rows, as its widget's settings save it:
//!
//! - `sort`: the column the rows are ordered by, under its id (`"name"`);
//!   the table's default column while left out;
//! - `reversed`: `true` for the column's other direction (a figure's
//!   smallest first, a text's last first); left out otherwise.
//!
//! The column is saved and read as any [`choice`] of settings is, and both
//! are read leniently: a column the table does not have, or one its rows
//! cannot be ordered by, is the default.

use serde::Serialize;
use serde_json::Value;

use super::{By, Column, columns::Arranging};
use crate::widgets::{
    common::choice::{self, Choice},
    host::KindSettings,
};

fn is_false(value: &bool) -> bool {
    !*value
}

/// How a table's rows are ordered: by which column, and which way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(bound = "C: Choice")]
pub(crate) struct Sort<C> {
    /// `None` is the default column.
    #[serde(
        rename = "sort",
        skip_serializing_if = "Option::is_none",
        serialize_with = "choice::save"
    )]
    column: Option<C>,
    /// The column's other direction.
    #[serde(skip_serializing_if = "is_false")]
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

impl<C: Column> Sort<C> {
    /// The order saved in `saved`, a widget's settings, read leniently.
    pub fn read(saved: &Value) -> Self {
        Self::read_as(saved, "sort", "reversed")
    }

    /// [`Self::read`] of an order saved under other names, beside another
    /// table's.
    pub fn read_as(saved: &Value, sort: &str, reversed: &str) -> Self {
        let column: C = choice::read(saved, sort, C::DEFAULT);
        let reversed = saved.get(reversed).and_then(Value::as_bool) == Some(true);
        Self::of(if column.sorts() { column } else { C::DEFAULT }, reversed)
    }

    /// By `column`, the other way round when `reversed`.
    pub fn of(column: C, reversed: bool) -> Self {
        Self {
            column: choice::kept(column, C::DEFAULT),
            reversed,
        }
    }

    pub fn column(self) -> C {
        self.column.unwrap_or(C::DEFAULT)
    }

    /// Whether it is the column's other direction.
    pub fn reversed(self) -> bool {
        self.reversed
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

    /// Where they hold the columns shown, for a table that does not show
    /// every one in the order they start in.
    const ARRANGING: Option<Arranging<Self, Self::Column>> = None;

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
