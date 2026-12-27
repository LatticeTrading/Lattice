//! A report of each of the accounts a widget's settings name, kept in step
//! with them ([`follow_all`], [`Reports`]), and where they stand as one
//! ([`Standing`]).
//!
//! The session holds the watches: they are made under the session's owner,
//! so the accounts are polled for as long as the widget is in the
//! workspace, shown or not, and showing it again is instant. An account
//! that stays keeps its watch as others come and go, and a new one is
//! watched before those no longer named are let go. Every widget watching
//! one account shares one request (the source's hub does that).
//!
//! Several accounts stand as one ([`together`]), and none waits for
//! another: each shows as soon as its own report arrives, whichever
//! exchange it is on and however long the others take.
//!
//! - Until one has arrived they are loading.
//! - With some arrived and others still on their way, those show, under a
//!   count of how many of them do ([`Standing::Arriving`]): what they add
//!   up to is not yet the whole, and says so.
//! - Once each has arrived or failed they are ready with all of them, and
//!   with only some say which are missing and why ([`Standing::Partial`])
//!   over what the others add up to.
//!
//! One account stands as itself.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use nsh_core::prelude::*;

use super::WalletNames;
use crate::{
    data::{
        SessionScope,
        net::{QueryState, Watch},
        portfolio::{Account, Unavailable},
    },
    exchanges,
};

/// Where a report of a widget's account stands: what the widget says
/// instead of, or above, its figures.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Standing {
    /// The settings name no account.
    Unset,
    /// The report cannot be asked for, and why.
    Unavailable(Unavailable),
    /// Nothing has arrived yet.
    Loading,
    /// Nothing has arrived, and the latest request failed: why.
    Failed(String),
    /// A report shows of some of the accounts a widget shows together
    /// while the others' are still on their way: of how many, out of how
    /// many.
    Arriving { arrived: usize, total: usize },
    /// A report shows.
    Ready,
    /// A report shows, and the latest request for a newer one failed: why.
    Stale(String),
    /// A report shows of some of the accounts a widget shows together, and
    /// not of the others: which, and why (`Lighter 0x1234…cdef: offline`).
    Partial(String),
}

impl Standing {
    /// Where a watch whose state is `state` stands.
    pub(super) fn of<T>(state: &QueryState<T>) -> Self {
        match (&state.data, &state.error) {
            (None, None) => Self::Loading,
            (None, Some(error)) => Self::Failed(error.message.clone()),
            (Some(_), None) => Self::Ready,
            (Some(_), Some(error)) => Self::Stale(error.message.clone()),
        }
    }
}

/// What the watch of one account gives: its state, or why there is none.
type Made<T> = Result<ReadSignal<QueryState<T>>, Unavailable>;

/// The watches held of several accounts: each account's, with what it
/// gives (none of an account that cannot be watched).
type Held<T> = HashMap<Account, (Made<T>, Option<Watch<T>>)>;

/// One of the accounts a widget shows together: its latest report, and
/// where it stands.
struct Part<T> {
    account: Account,
    /// Its latest report, kept through later failures.
    data: Option<Rc<T>>,
    /// When that arrived, in Unix milliseconds.
    updated_at_ms: Option<f64>,
    /// Whether that is only a part of it, the rest being on its way.
    partial: bool,
    standing: Standing,
}

impl<T> Clone for Part<T> {
    fn clone(&self) -> Self {
        Self {
            account: self.account.clone(),
            data: self.data.clone(),
            updated_at_ms: self.updated_at_ms,
            partial: self.partial,
            standing: self.standing.clone(),
        }
    }
}

/// The same account, standing the same, with the very same report, as whole.
impl<T> PartialEq for Part<T> {
    fn eq(&self, other: &Self) -> bool {
        let same = match (&self.data, &other.data) {
            (None, None) => true,
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            _ => false,
        };
        same && self.partial == other.partial
            && self.account == other.account
            && self.standing == other.standing
    }
}

/// A report of each of the accounts a widget's settings name.
pub(crate) struct Reports<T: 'static> {
    /// Where they stand as one.
    pub standing: Memo<Standing>,
    parts: Memo<Vec<Part<T>>>,
}

impl<T> Clone for Reports<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Reports<T> {}

impl<T> Reports<T> {
    /// The reports that have arrived so far, each with its account, in the
    /// settings' order (tracked): what the widget shows and adds up, an
    /// account as soon as its own is there. `None` until one has arrived.
    pub fn arrived(&self) -> Option<Vec<(Account, Rc<T>)>> {
        self.parts.with(|parts| {
            let arrived: Vec<(Account, Rc<T>)> = parts
                .iter()
                .filter_map(|part| Some((part.account.clone(), part.data.clone()?)))
                .collect();
            (!arrived.is_empty()).then_some(arrived)
        })
    }

    /// When the report of `account` that has arrived did, in Unix
    /// milliseconds (tracked).
    pub fn updated_at_ms(&self, account: &Account) -> Option<f64> {
        self.parts.with(|parts| {
            let part = parts.iter().find(|part| part.account == *account)?;
            part.updated_at_ms
        })
    }

    /// Why `account` has no report to show (tracked); `None` while it has
    /// one, or may yet.
    pub fn missing(&self, account: &Account) -> Option<String> {
        self.parts.with(|parts| {
            let part = parts.iter().find(|part| part.account == *account)?;
            missing(&part.standing)
        })
    }

    /// Whether some of the accounts have no report to show, and will not
    /// unless something changes, while others do (tracked).
    pub fn lacks_some(&self) -> bool {
        matches!(self.standing.get(), Standing::Partial(_))
    }

    /// Whether a report that has arrived is only a part of it, the rest
    /// being on its way (tracked): what the widget adds up is not final.
    pub fn filling(&self) -> bool {
        self.parts
            .with(|parts| parts.iter().any(|part| part.partial))
    }

    /// Whether what shows is all there is to show: every account's report
    /// has arrived whole or failed, and one at least has arrived (tracked). What
    /// a widget says of having nothing (no positions, no trades) waits for
    /// it: accounts still on their way may have some.
    pub fn settled(&self) -> bool {
        !self.filling()
            && matches!(
                self.standing.get(),
                Standing::Ready | Standing::Stale(_) | Standing::Partial(_)
            )
    }
}

/// What a note calls an account whose wallet is called `wallet`.
fn named(account: &Account, wallet: &str) -> String {
    format!("{} {wallet}", exchanges::display_name(&account.venue))
}

/// Why an account standing as `standing` has no report to show, in a note
/// that names it; `None` while it has one, or may yet.
fn missing(standing: &Standing) -> Option<String> {
    Some(match standing {
        Standing::Unavailable(Unavailable::UnknownVenue) => {
            "its exchange is not available in this version of Lattice".to_owned()
        }
        Standing::Unavailable(Unavailable::NotReported) => {
            "its exchange does not report this".to_owned()
        }
        Standing::Failed(why) => why.clone(),
        _ => return None,
    })
}

/// Where accounts standing as `parts` say stand as one; `called` says what
/// the wallet at an address is called.
pub(super) fn together(
    parts: &[(&Account, &Standing)],
    called: impl Fn(&str) -> String,
) -> Standing {
    let named = |account: &Account| named(account, &called(&account.address));
    if let [(_, only)] = parts {
        return (*only).clone();
    }
    if parts.is_empty() {
        return Standing::Unset;
    }
    if parts
        .iter()
        .any(|(_, standing)| **standing == Standing::Loading)
    {
        // Those that have arrived show meanwhile.
        let arrived = parts
            .iter()
            .filter(|(_, standing)| matches!(standing, Standing::Ready | Standing::Stale(_)))
            .count();
        return match arrived {
            0 => Standing::Loading,
            arrived => Standing::Arriving {
                arrived,
                total: parts.len(),
            },
        };
    }
    let absent: Vec<String> = parts
        .iter()
        .filter_map(|(account, standing)| {
            Some(format!("{}: {}", named(account), missing(standing)?))
        })
        .collect();
    if absent.len() == parts.len() {
        // Nothing to show. Accounts of one exchange that cannot be asked
        // for one reason are said as one account would be; anything else
        // names each.
        let (first, standing) = parts[0];
        let alike = parts
            .iter()
            .all(|(account, other)| account.venue == first.venue && *other == standing);
        return match standing {
            Standing::Unavailable(unavailable) if alike => Standing::Unavailable(*unavailable),
            _ => Standing::Failed(absent.join("; ")),
        };
    }
    let mut stale = parts
        .iter()
        .filter_map(|(account, standing)| match standing {
            Standing::Stale(why) => Some((named(account), why)),
            _ => None,
        });
    if !absent.is_empty() {
        // What shows of the others may be old, which is said too.
        let stale = stale.map(|(account, why)| format!("{account} is not up to date: {why}"));
        let said: Vec<String> = absent.into_iter().chain(stale).collect();
        return Standing::Partial(said.join("; "));
    }
    stale.next().map_or(Standing::Ready, |(account, why)| {
        Standing::Stale(format!("{account}: {why}"))
    })
}

/// The report `watch` makes of each of `accounts`, followed as they
/// change: an account that stays keeps its watch, a new one is watched
/// before those no longer named are let go. Call it under the session's
/// owner (in the widget's session); `accounts` is read from the session's
/// copy of the settings, so the reports follow them while no view shows the
/// widget.
pub(crate) fn follow_all<T: 'static>(
    scope: SessionScope,
    accounts: Memo<Vec<Account>>,
    watch: impl Fn(&Account) -> Result<Watch<T>, Unavailable> + 'static,
) -> Reports<T> {
    let current = signal(Vec::<(Account, Made<T>)>::new());
    let held: Rc<RefCell<Held<T>>> = Rc::default();
    effect(move || {
        let accounts = accounts.get();
        untracked(|| {
            let mut previous = std::mem::take(&mut *held.borrow_mut());
            let mut kept = HashMap::with_capacity(accounts.len());
            let mut next = Vec::with_capacity(accounts.len());
            for account in accounts {
                // Under the session, not this run of the effect, which the
                // watch's state must outlive.
                let (made, watch) = previous.remove(&account).unwrap_or_else(|| {
                    match scope.run(|| watch(&account)) {
                        Ok(watch) => (Ok(watch.state()), Some(watch)),
                        Err(unavailable) => (Err(unavailable), None),
                    }
                });
                next.push((account.clone(), made));
                kept.insert(account, (made, watch));
            }
            // The new watches are held before the old ones go.
            *held.borrow_mut() = kept;
            current.set(next);
            drop(previous);
        });
    });
    let parts = computed(move || {
        current.with(|current| {
            current
                .iter()
                .map(|(account, made)| {
                    let account = account.clone();
                    match made {
                        Err(unavailable) => Part {
                            account,
                            data: None,
                            updated_at_ms: None,
                            partial: false,
                            standing: Standing::Unavailable(*unavailable),
                        },
                        Ok(state) => state.with(|state| Part {
                            account,
                            data: state.data.clone(),
                            updated_at_ms: state.updated_at_ms,
                            partial: state.partial,
                            standing: Standing::of(state),
                        }),
                    }
                })
                .collect::<Vec<_>>()
        })
    });
    let names = WalletNames::get();
    let standing = computed(move || {
        parts.with(|parts| {
            let parts: Vec<(&Account, &Standing)> = parts
                .iter()
                .map(|part| (&part.account, &part.standing))
                .collect();
            together(&parts, |address| names.called(address).text)
        })
    });
    Reports { standing, parts }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::portfolio::short_address;

    fn together(parts: &[(&Account, &Standing)]) -> Standing {
        super::together(parts, short_address)
    }

    #[test]
    fn several_accounts_stand_as_one() {
        let account = |venue: &str| Account {
            venue: venue.to_owned(),
            address: "0x0123456789abcdef0123456789abcdef01234567".to_owned(),
        };
        let (first, second) = (account("hyperliquid"), account("lighterxyz"));
        let of = |a: Standing, b: Standing| together(&[(&first, &a), (&second, &b)]);
        let failed = || Standing::Failed("offline".to_owned());
        let unknown = Standing::Unavailable(Unavailable::UnknownVenue);

        // None, and one alone, which stands as itself.
        assert_eq!(together(&[]), Standing::Unset);
        assert_eq!(together(&[(&first, &failed())]), failed());
        // Loading until one has arrived, which then shows while the others
        // are on their way.
        assert_eq!(of(Standing::Ready, Standing::Ready), Standing::Ready);
        assert_eq!(of(Standing::Loading, Standing::Loading), Standing::Loading);
        assert_eq!(of(failed(), Standing::Loading), Standing::Loading);
        let arriving = Standing::Arriving {
            arrived: 1,
            total: 2,
        };
        assert_eq!(of(Standing::Ready, Standing::Loading), arriving);
        assert_eq!(
            of(Standing::Loading, Standing::Stale("slow".to_owned())),
            arriving
        );
        // One that failed is said once none is still on its way.
        let third = account("bybit");
        assert_eq!(
            together(&[
                (&first, &Standing::Ready),
                (&second, &failed()),
                (&third, &Standing::Loading),
            ]),
            Standing::Arriving {
                arrived: 1,
                total: 3
            }
        );
        // Some of them: which are missing, and why.
        assert_eq!(
            of(Standing::Ready, failed()),
            Standing::Partial("Lighter 0x0123…4567: offline".to_owned())
        );
        let partial = of(unknown.clone(), Standing::Stale("slow".to_owned()));
        assert!(
            matches!(&partial, Standing::Partial(why)
                if why.starts_with("Hyperliquid 0x0123…4567: its exchange")
                    && why.ends_with("; Lighter 0x0123…4567 is not up to date: slow")),
            "{partial:?}"
        );
        // All of them, one not up to date.
        assert_eq!(
            of(Standing::Stale("slow".to_owned()), Standing::Ready),
            Standing::Stale("Hyperliquid 0x0123…4567: slow".to_owned())
        );
        // None of them: failed when one was asked for, else unavailable.
        assert_eq!(
            of(failed(), failed()),
            Standing::Failed(
                "Hyperliquid 0x0123…4567: offline; Lighter 0x0123…4567: offline".to_owned()
            )
        );
        assert!(matches!(of(unknown.clone(), failed()), Standing::Failed(_)));
        // Two exchanges this build does not know: each is named.
        assert!(matches!(
            of(unknown.clone(), unknown.clone()),
            Standing::Failed(_)
        ));
        // Two accounts of one: said as one would be.
        assert_eq!(together(&[(&first, &unknown), (&first, &unknown)]), unknown);
    }
}
