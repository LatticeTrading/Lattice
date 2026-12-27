//! What the widgets that list an outside source's data in a sortable
//! table share (the DeFi Protocols, the Ethos Markets and the Bitcoin
//! Mining Pools), so that it exists once. A widget states its columns
//! ([`Column`]: what each is called, how wide it is, what its rows are
//! ordered by), where its list's rows are ([`Rows`]) and what a cell
//! reads ([`Tone`], [`none`], [`change`]); the rest is here:
//!
//! - [`sort`]: the order as settings save it ([`Sort`]), and how a
//!   widget's settings hold it ([`TableSettings`]);
//! - [`columns`]: which columns show and in what order, as settings save
//!   it, and the titles that move them, for a table that states an
//!   [`Arranging`](columns::Arranging);
//! - [`order`]: a list's rows in order ([`order_of`], [`Table`]), made
//!   again while the widget shows, once a reply ([`kept`]);
//! - [`view`]: the table's view ([`Shown`]): titles that order the rows on
//!   a press over a virtualized list of rows, with what a column's cells
//!   have besides their text ([`Extra`]) and what a press on a row does
//!   ([`RowPress`]), in the view of a widget that is its table ([`frame`],
//!   with its [`bar`]).
//!
//! The widgets that list an account's own (the Positions, the Open Orders,
//! the Trade History and the Risk Monitor) and the Funding Rates have rows
//! made of more than text and columns as wide as what they hold: their
//! tables are [`fitted`]'s.

pub(crate) mod columns;
pub(crate) mod fitted;
mod order;
mod sort;
mod view;

use std::borrow::Cow;

use nsh_core::prelude::*;

#[allow(unused_imports, reason = "no table's rows do anything on a press yet")]
pub(crate) use self::view::RowPress;
pub(crate) use self::{
    order::{Listed, Rows, Table, kept, order_of},
    sort::{Sort, TableSettings},
    view::{Extra, Shown, bar, frame},
};
use super::{
    choice::Choice,
    figures::{NONE, Sign},
};
use crate::{format, theme};

/// A column of a widget's table, as the widget states it. It is a
/// [`Choice`] of the widget's settings, the one the rows are ordered by:
/// every one of them is a column, in the order the table shows them, its
/// id is what its title's test id ends with too, and its label is its
/// title.
pub(crate) trait Column: Choice {
    /// A row of the list it is a column of.
    type Row: 'static;

    /// The one the list comes ordered by, largest first: the rows are
    /// ordered by it until told otherwise.
    const DEFAULT: Self;
    /// The one that names a row: it takes the room the others leave, in
    /// medium weight.
    const NAME: Self;

    /// What its title says on hover.
    fn hint(self) -> &'static str;

    /// Its width, which fits its widest figure in the table's 11pt text;
    /// the name's at its narrowest.
    fn width(self) -> f32;

    /// Whether its cells are figures: set against its right edge.
    fn numeric(self) -> bool;

    /// What the rows are ordered by under it; nothing for one they cannot
    /// be ordered by.
    fn by(self) -> Option<By<Self::Row>>;

    /// Whether the rows can be ordered by it.
    fn sorts(self) -> bool {
        self.by().is_some()
    }
}

/// What a column orders rows `R` by. A row with none of it comes last
/// either way.
pub(crate) enum By<R> {
    /// A figure, the largest first until reversed.
    Figure(fn(&R) -> Option<f64>),
    /// Text, from A until reversed, read regardless of case.
    Text(fn(&R) -> Option<Cow<'_, str>>),
}

/// What colors a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    Plain,
    Muted,
    Faint,
    Up,
    Down,
}

impl Tone {
    fn color(self) -> AdaptiveColor {
        match self {
            Self::Plain => theme::TEXT.get(),
            Self::Muted => theme::TEXT_MUTED.get(),
            Self::Faint => theme::TEXT_FAINT.get(),
            Self::Up => theme::POSITIVE.get(),
            Self::Down => theme::NEGATIVE.get(),
        }
    }
}

impl From<Sign> for Tone {
    fn from(sign: Sign) -> Self {
        match sign {
            Sign::Up => Self::Up,
            Sign::Down => Self::Down,
            Sign::Flat => Self::Muted,
        }
    }
}

/// What a cell with nothing to show reads.
pub(crate) fn none() -> (String, Tone) {
    (NONE.to_owned(), Tone::Faint)
}

/// A change as a cell writes it, `fraction` in percent, toned by what
/// shows of it: one that rounds to nothing has no color.
pub(crate) fn change(fraction: Option<f64>) -> (String, Tone) {
    match fraction {
        Some(fraction) => (
            format::signed_percent(fraction),
            Sign::of_percent(fraction).into(),
        ),
        None => none(),
    }
}
