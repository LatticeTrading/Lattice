//! The Unusual Activity's session ([`UnusualSession`]): its watch, how it
//! stands, the table its view shows and what it tells the user of (the
//! widget's data, described in the parent module).

use std::cell::RefCell;

use nsh_core::{prelude::*, time::unix_ms};

use super::{notices::Teller, settings::UnusualSettings};
use crate::{
    data::{
        SessionScope, Shared,
        ferris::{
            Ferris,
            recorder::Missing,
            unusual::{self, Deviation, Unusual},
        },
        markets::{Finder, Found},
    },
    notify::Notifications,
    widgets::common::{
        request::{self, Standing},
        table::{self, Rows, Table, TableSettings},
    },
};

/// The table's rows: what is unusual, the furthest from its usual first.
impl Rows for Unusual {
    type Row = Deviation;

    fn rows(&self) -> &[Deviation] {
        &self.rows
    }
}

/// What the request says now.
#[derive(Clone, PartialEq)]
pub(super) enum Said {
    Loading,
    /// Nothing for now, and why.
    Missing(Missing),
    Got(Shared<Unusual>),
}

/// An Unusual Activity widget's session state.
pub(crate) struct UnusualSession {
    /// Finds the market a row names.
    pub(super) finder: Finder,
    pub(super) said: Memo<Said>,
    /// How the list stands: with nothing to show for now, or while the
    /// markets are learned and nothing is unusual yet, it is missing.
    pub(super) standing: Memo<Standing>,
    /// The rows the settings let through, in the order they name, made again
    /// while the widget shows.
    pub(super) table: Signal<Shared<Table<Unusual>>>,
}

impl UnusualSession {
    /// A session following `settings`, the session's copy of the tab's, which
    /// tells `center` of what they say to tell.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        finder: Finder,
        center: Option<Notifications>,
        settings: Signal<UnusualSettings>,
    ) -> Self {
        let filter = computed(move || settings.with(UnusualSettings::filter));
        let from = computed(move || settings.with(|settings| settings.notify_from().times()));
        let wanted = computed(move || scope.is_visible() || from.get().is_some());
        let feed = request::follow_while(scope, wanted, move || {
            ferris.queries().watch(ferris.unusual_query())
        });
        let said = computed(move || {
            let Some(state) = feed.get() else {
                return Said::Loading;
            };
            match state.with(|state| unusual::answer(state, unix_ms())) {
                Ok(None) => Said::Loading,
                Ok(Some(unusual)) => Said::Got(Shared(unusual)),
                Err(missing) => Said::Missing(missing),
            }
        });

        // What is new, whether the widget shows or not.
        if let Some(center) = center {
            let teller = RefCell::new(Teller::default());
            effect(move || {
                let (Some(from), said) = (from.get(), said.get()) else {
                    teller.borrow_mut().rest();
                    return;
                };
                // A round that did not come changes nothing of what was told.
                if let Said::Got(unusual) = said {
                    let told = filter.with(|filter| {
                        let mut teller = teller.borrow_mut();
                        teller.read(&unusual.0, filter, from)
                    });
                    untracked(|| told.into_iter().for_each(|notice| center.post(notice)));
                }
            });
        }

        let sorting = computed(move || settings.with(|s| (s.sort(), s.descending())));
        let table = table::kept(
            scope,
            move || match said.get() {
                Said::Got(unusual) => Some(unusual.0),
                _ => None,
            },
            move |list| {
                let (column, descending) = sorting.get();
                filter.with(|filter| {
                    table::order_of(list, column, descending, |row| filter.takes(row))
                })
            },
        );
        let standing = computed(move || {
            said.with(|said| match said {
                Said::Loading => Standing::Loading,
                Said::Got(unusual) if unusual.0.learning_days().is_none() => Standing::Ready,
                Said::Got(_) | Said::Missing(_) => Standing::Missing,
            })
        });
        Self {
            finder,
            said,
            standing,
            table,
        }
    }

    /// The market `row` is of, when Lattice knows it (tracked).
    pub(super) fn market(&self, row: &Deviation) -> Option<Found> {
        self.finder.listed(&row.exchange, &row.market_id)
    }
}
