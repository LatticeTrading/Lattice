//! Whose a row is ([`Mark`]), in a widget that lists what several accounts
//! hold side by side (their positions, their balances, their trades): the
//! account's exchange's logo at the start of the row, whose tooltip names
//! the account and which opens the wallet's card ([`mark_view`]). A widget
//! showing one account marks nothing: its strip says whose everything is.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{card::opens_card, frame::venue_name, groups::WalletNames, settings::AccountSettings};
use crate::{
    data::{Portfolio, portfolio::Account},
    theme, ui,
    widgets::common::{LogoStyle, exchange_logo},
};

/// How a mark draws its exchange's logo.
const LOGO: LogoStyle = LogoStyle {
    size: 13.0,
    color: theme::TEXT,
    initials_size: 6.5,
    boxed: true,
};

/// How far past its logo a mark takes presses: to the edge of its cell on
/// the left (what the tables pad their cells by), and into the gap
/// before what the row says on the right.
const REACH_LEFT: f32 = 10.0;
const REACH_RIGHT: f32 = 4.0;

/// The account a row is of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    /// Its exchange's logo is the mark, and its card what a press opens.
    pub account: Account,
    /// What its exchange is called.
    pub exchange: String,
    /// What tells its rows from another account's.
    key: String,
}

impl Mark {
    /// The mark of `account`.
    pub fn of(portfolio: &Portfolio, account: &Account) -> Rc<Self> {
        Rc::new(Self {
            account: account.clone(),
            exchange: venue_name(portfolio, &account.venue),
            key: format!("{}\n{}", account.venue, account.address),
        })
    }

    /// What it is called (tracked): its exchange and what `names` call its
    /// wallet (`Lighter 0x1234…cdef`).
    pub fn called(&self, names: WalletNames) -> String {
        let wallet = names.called(&self.account.address).text;
        format!("{} {wallet}", self.exchange)
    }

    /// [`Self::called`] of a wallet nobody named.
    #[cfg(test)]
    pub fn unnamed(&self) -> &'static str {
        format!("{} {}", self.exchange, self.account.short_address()).leak()
    }

    /// The mark of `account` when the widget shows `several` accounts;
    /// none when it shows one.
    pub fn when(several: bool, portfolio: &Portfolio, account: &Account) -> Option<Rc<Self>> {
        several.then(|| Self::of(portfolio, account))
    }

    /// The key of a row that `own` tells apart among its account's: that,
    /// after the account when the row is marked, so two accounts' rows of
    /// one name are two rows.
    pub fn key(mark: Option<&Rc<Self>>, own: &str) -> Rc<str> {
        match mark {
            Some(mark) => format!("{}\n{own}", mark.key).into(),
            None => own.into(),
        }
    }
}

/// The exchange a row of `saved`'s widget is on (tracked): its `owner`'s, or
/// that of the one account watched, whose rows are not marked.
pub(crate) fn venue_of<S: AccountSettings>(
    owner: Option<&Rc<Mark>>,
    saved: Memo<S>,
) -> Option<String> {
    match owner {
        Some(owner) => Some(owner.account.venue.clone()),
        None => saved.with(|saved| Some(saved.accounts().first()?.venue.clone())),
    }
}

/// `mark`'s logo, which names its account for assistive tech and in its
/// tooltip, and opens the wallet's card. What it takes presses on is as
/// high as its row, and reaches past the logo on either side.
pub(crate) fn mark_view(mark: &Rc<Mark>) -> View {
    let names = WalletNames::get();
    let called = {
        let mark = mark.clone();
        move || mark.called(names)
    };
    let hinted = mark.clone();
    let block = view()
        .h_full()
        .flex_none()
        .flex_row()
        .items_center()
        .pl(px(REACH_LEFT))
        .pr(px(REACH_RIGHT))
        // Into the row's own padding and gap: the logo stays where it is.
        .ml(px(-REACH_LEFT))
        .mr(px(-REACH_RIGHT))
        .child(mark_logo(mark));
    opens_card(block, &mark.account, called).tooltip(ui::hint(move || {
        let address = names.spelled(&hinted.account.address);
        format!("{}\n{address}", hinted.called(names))
    }))
}

/// `mark`'s logo alone, for a cell that names the account itself.
pub(crate) fn mark_logo(mark: &Mark) -> View {
    exchange_logo(&mark.account.venue, LOGO)
}
