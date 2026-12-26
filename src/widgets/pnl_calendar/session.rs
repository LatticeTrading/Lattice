//! The PnL Calendar's session ([`PnlCalendarSession`]): the trades of each
//! account its settings name, the month it shows, and that month's page
//! (the widget's data, described in the parent module).

use std::time::Duration;

use nsh_core::{element::timer, prelude::*, time::unix_ms};

use super::{
    calendar::{DAY_MS, Ledger, Month, Page, day_of},
    settings::PnlCalendarSettings,
};
use crate::{
    data::{Portfolio, SessionScope, portfolio::Fills},
    widgets::common::accounts::{AccountSettings, Reports, follow_all},
};

/// A PnL Calendar's session state: its accounts' trades, and what its view
/// shows of them (its watches live in the effect `follow_all` starts).
pub(crate) struct PnlCalendarSession {
    /// The exchanges that report accounts, which its account's rows list.
    pub(super) portfolio: Portfolio,
    /// The trades of each account the settings name, and where they stand
    /// as one.
    pub(super) reports: Reports<Fills>,
    /// How many minutes east of UTC the days start at midnight: the
    /// Everything Bar's clock's offset, which the view brings.
    pub(super) offset: Signal<i16>,
    /// The month shown, updated while the widget is visible.
    pub(super) page: Signal<Page>,
    /// The month the user went to; none while the calendar shows today's,
    /// which it then follows into the next.
    picked: Signal<Option<Month>>,
}

impl PnlCalendarSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        portfolio: Portfolio,
        settings: Signal<PnlCalendarSettings>,
    ) -> Self {
        let accounts = computed(move || settings.with(|settings| settings.accounts().to_vec()));
        let reports = {
            let portfolio = portfolio.clone();
            follow_all(scope, accounts, move |account| {
                portfolio.watch_fills(account)
            })
        };
        let offset = signal(0_i16);
        let picked = signal(None::<Month>);
        let today = day_of(unix_ms(), 0);
        let page = signal(Page::of(None, false, Month::of(today), today, false));
        scope.while_visible(move || {
            // Bumped as each day begins, so today's cell and month move on.
            let midnight = signal(0_u64);
            effect(move || {
                let offset = offset.get();
                midnight.get();
                let today = day_of(unix_ms(), offset);
                let month = picked.get().unwrap_or_else(|| Month::of(today));
                let several = accounts.with(|accounts| accounts.len() > 1);
                let ledger = reports.arrived().map(|arrived| {
                    let parts: Vec<&Fills> = arrived.iter().map(|(_, fills)| &**fills).collect();
                    let mut ledger = Ledger::of(&parts, offset);
                    ledger.filling = reports.filling();
                    ledger
                });
                let settled = reports.settled();
                page.set(Page::of(ledger.as_ref(), settled, month, today, several));
            });
            spawn(async move {
                let mut days = 0_u64;
                loop {
                    let shift = f64::from(offset.get_untracked()) * 60_000.0;
                    let into_day = (unix_ms() + shift).rem_euclid(DAY_MS);
                    // A hair past the boundary, so the read lands in the new
                    // day.
                    timer(Duration::from_millis((DAY_MS - into_day) as u64 + 50)).await;
                    days = days.wrapping_add(1);
                    midnight.try_set(days);
                }
            });
        });
        Self {
            portfolio,
            reports,
            offset,
            page,
            picked,
        }
    }

    /// Shows the month after the one shown (`forward`) or the one before
    /// it, when there is one to show.
    pub(super) fn step(&self, forward: bool) {
        let (month, earlier, later) = self
            .page
            .with_untracked(|page| (page.month, page.earlier, page.later));
        match forward {
            true if later => self.show(month.next()),
            false if earlier => self.show(month.previous()),
            _ => {}
        }
    }

    /// Shows `month`.
    pub(super) fn show(&self, month: Month) {
        let today = day_of(unix_ms(), self.offset.get_untracked());
        // Today's month is followed rather than held.
        self.picked
            .set((month != Month::of(today)).then_some(month));
    }

    /// Shows the month today is in.
    pub(super) fn show_today(&self) {
        self.picked.set(None);
    }
}
