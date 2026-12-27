//! The telling of what followed wallets do ([`super::changes`]): which
//! reports it is measured between, whether what closed was liquidated, and
//! that it is told once however many widgets watch the wallet.
//!
//! What was last seen of a wallet is kept for the app ([`Alerts`]), not by a
//! widget: widgets that ask for the same are answered from one
//! [`Tracker`], and what one told of a report no other tells again.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use nsh_core::{prelude::*, time::unix_ms};

use super::{
    changes::{Change, Did, Tracker, notice},
    settings::{Notify, PositionsSettings},
};
use crate::{
    data::{
        Portfolio,
        net::{TaskSet, Urgency, deadline},
        portfolio::{Account, Direction, Fills, MarginAccount},
    },
    notify::Notifications,
    widgets::common::accounts::{Reports, WalletNames, venue_name},
};

/// How long the trades that closed a position are waited for before they are
/// asked for more urgently, and then before the close is told without them.
const FILLS_WITHIN: Duration = Duration::from_secs(20);
/// How long before the report a change is measured from its trades are read:
/// what the exchange lists may be moments behind, and a clock here off.
const FILLS_BEFORE_MS: f64 = 60_000.0;

/// One of an account's reports: which account, and which of the two that
/// [`tell_changes`] reads it is.
type Report = (Account, usize);
/// What a [`Tracker`] is kept for: a report, and what is asked for of it.
type Asked = (Report, Notify, u64);

/// A report something was told of, and the positions that was about.
type Told = (Rc<MarginAccount>, HashSet<(String, Direction)>);

/// The report changes since are measured from.
struct Seen {
    tracker: Tracker,
    report: Rc<MarginAccount>,
    /// When it was made: as it says itself, or when it came.
    at_ms: f64,
}

#[derive(Default)]
struct Kept {
    /// How many widgets ask for each.
    asked: HashMap<Asked, usize>,
    seen: HashMap<Asked, Seen>,
    /// The latest anything was told of.
    told: HashMap<Report, Told>,
}

/// What was seen and told of followed wallets, one copy for the app, which
/// the shell provides. Cloning is cheap: every clone is the same.
#[derive(Clone, Default)]
pub(crate) struct Alerts {
    kept: Rc<RefCell<Kept>>,
    /// The closes whose trades are being read. The app's, so that a widget
    /// that goes takes no notification with it.
    tasks: TaskSet,
}

impl Alerts {
    /// The app's, provided to everything under the current owner (the
    /// shell).
    pub(crate) fn provide() {
        provide_context(Self::default());
    }

    /// What the wallet of `asked` did since the report before `report`, made
    /// at `at_ms`, that nobody was told of yet, and when that one was made.
    /// `None` for one that was read already, whichever widget did, and for
    /// the first.
    fn read(
        &self,
        asked: &Asked,
        report: &Rc<MarginAccount>,
        at_ms: f64,
    ) -> Option<(Vec<Change>, f64)> {
        let (of, notify, least) = asked;
        // A sum of dollars is far below what a float counts exactly.
        #[expect(clippy::cast_precision_loss)]
        let least = *least as f64;
        let mut kept = self.kept.borrow_mut();
        let Kept { seen, told, .. } = &mut *kept;
        let Some(seen) = seen.get_mut(asked) else {
            let mut tracker = Tracker::default();
            tracker.read(&report.positions, *notify, least);
            let first = Seen {
                tracker,
                report: report.clone(),
                at_ms,
            };
            seen.insert(asked.clone(), first);
            return None;
        };
        if Rc::ptr_eq(&seen.report, report) || at_ms < seen.at_ms {
            return None;
        }
        let since_ms = seen.at_ms;
        let mut changes = seen.tracker.read(&report.positions, *notify, least);
        (seen.report, seen.at_ms) = (report.clone(), at_ms);
        if changes.is_empty() {
            return None;
        }
        let (of_report, already) = told
            .entry(of.clone())
            .or_insert_with(|| (report.clone(), HashSet::new()));
        if !Rc::ptr_eq(of_report, report) {
            (*of_report, *already) = (report.clone(), HashSet::new());
        }
        changes.retain(|change| already.insert((change.instrument.clone(), change.direction)));
        (!changes.is_empty()).then_some((changes, since_ms))
    }
}

/// What one widget asks for, let go with it.
struct Asking {
    alerts: Alerts,
    held: RefCell<HashSet<Asked>>,
}

impl Asking {
    /// Asks for `wanted`, and for nothing else any more. What nobody asks for
    /// is forgotten: asked for again, it starts anew.
    fn ask(&self, wanted: HashSet<Asked>) {
        let mut held = self.held.borrow_mut();
        let mut kept = self.alerts.kept.borrow_mut();
        for new in wanted.difference(&held) {
            *kept.asked.entry(new.clone()).or_default() += 1;
        }
        for gone in held.difference(&wanted) {
            let Some(asking) = kept.asked.get_mut(gone) else {
                continue;
            };
            *asking -= 1;
            if *asking == 0 {
                kept.asked.remove(gone);
                kept.seen.remove(gone);
                if !kept.asked.keys().any(|(report, ..)| *report == gone.0) {
                    kept.told.remove(&gone.0);
                }
            }
        }
        *held = wanted;
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        self.ask(HashSet::new());
    }
}

/// Who is told, and what they are told with.
#[derive(Clone)]
pub(super) struct Tells {
    center: Notifications,
    names: WalletNames,
    alerts: Alerts,
}

impl Tells {
    /// The app's, or `None` where there is nobody to tell (a component
    /// rendered on its own).
    pub(super) fn try_get() -> Option<Self> {
        Some(Self {
            center: Notifications::try_get()?,
            names: WalletNames::get(),
            alerts: use_context::<Alerts>().unwrap_or_default(),
        })
    }

    /// What the wallet of `account` is called: by the user, or its address
    /// in short.
    fn who(&self, account: &Account) -> String {
        let name = untracked(|| self.names.name_of(&account.address));
        name.unwrap_or_else(|| account.short_address())
    }
}

/// `account`'s trades from `since_ms` on: asked for as a poll is, and once
/// more ahead of the polls when that failed or took too long, as it may
/// while many wallets are closing at once. `None` when neither brought them.
async fn fills_of(portfolio: &Portfolio, account: &Account, since_ms: f64) -> Option<Rc<Fills>> {
    // Whole milliseconds since 1970 fit a `u64` for good.
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let since = since_ms as u64;
    for urgency in [Urgency::Poll, Urgency::Trading] {
        let asked = portfolio.fills_since(account, since, urgency);
        if let Some(Some(fills)) = deadline(FILLS_WITHIN, asked).await {
            return Some(fills);
        }
    }
    None
}

/// Has `tells` told what the accounts `followed` do to their positions, as
/// each of their `reports` says it, while the current owner lives: what
/// `settings` ask for, one notification an account and report. The first
/// report of each says where it stands, and so does the one held when the
/// settings change.
pub(super) fn tell_changes(
    portfolio: &Portfolio,
    tells: &Tells,
    followed: Memo<Vec<Account>>,
    reports: [Reports<MarginAccount>; 2],
    settings: Signal<PositionsSettings>,
) {
    let wanted = computed(move || settings.with(|settings| (settings.notify(), settings.least())));
    let (portfolio, tells) = (portfolio.clone(), tells.clone());
    let asking = Rc::new(Asking {
        alerts: tells.alerts.clone(),
        held: RefCell::default(),
    });
    {
        let asking = asking.clone();
        cleanup(move || asking.ask(HashSet::new()));
    }
    effect(move || {
        let ((notify, least), followed) = (wanted.get(), followed.get());
        let of = |account: &Account, which| ((account.clone(), which), notify, least);
        let asked = followed.iter();
        asking.ask(
            asked
                .flat_map(|account| [of(account, 0), of(account, 1)])
                .collect(),
        );
        for (which, reports) in reports.iter().enumerate() {
            for (account, report) in reports.arrived().unwrap_or_default() {
                if !followed.contains(&account) {
                    continue;
                }
                // One that does not say when it was made may have come long
                // before it is read here.
                let came = || reports.updated_at_ms(&account).unwrap_or_else(unix_ms);
                let at_ms = report.time_ms.unwrap_or_else(came);
                let read = tells.alerts.read(&of(&account, which), &report, at_ms);
                let Some((changes, before_ms)) = read else {
                    continue;
                };
                let since_ms = (before_ms - FILLS_BEFORE_MS).max(0.0);
                let (center, who) = (tells.center, tells.who(&account));
                let venue = venue_name(&portfolio, &account.venue);
                if !changes.iter().any(|change| change.did == Did::Closed) {
                    if let Some(notice) = notice(&who, &venue, &changes, None, since_ms) {
                        center.post(notice);
                    }
                    continue;
                }
                let portfolio = portfolio.clone();
                tells.alerts.tasks.spawn(async move {
                    let fills = fills_of(&portfolio, &account, since_ms).await;
                    let fills = fills.as_deref().map(|fills| &fills.0[..]);
                    if let Some(notice) = notice(&who, &venue, &changes, fills, since_ms) {
                        center.post(notice);
                    }
                });
            }
        }
    });
}
