//! The lists under the Ethos Market's plot: what was bought and sold in the
//! market, and who holds its shares, under a tab each.
//!
//! Ethos's limit is shared by everyone on the server, so little is asked:
//! only the list that shows is watched ([`Paged`]), the next page of it
//! ([`Paged::more`]) once the last row shows. With the other tab open, the
//! lists turned off, the widget hidden or its pane too short for a list
//! ([`MIN_HEIGHT`]) its watches are let go; what it had is shown again at
//! once by the request's cache.
//!
//! - [`columns`]: both tables' columns and what their cells read;
//! - [`view`]: the tabs and the tables.

mod columns;
mod view;

use std::{cell::RefCell, collections::HashSet, rc::Rc};

use nsh_core::prelude::*;

pub(super) use self::view::lists;
use super::settings::{Below, EthosMarketSettings};
use crate::{
    data::{
        SessionScope,
        ferris::{
            Ferris,
            ethos::{Holder, Page, Trade},
        },
        net::{QueryState, Watch},
    },
    widgets::common::{
        Shared, ethos,
        request::Standing,
        table::{self, Table},
    },
};

/// The least height of the widget its lists show in: a pane of 320 points
/// less its header (32) and its edges. In a shorter one it is all plot.
const MIN_HEIGHT: f32 = 320.0 - 34.0;

/// A row of one of the lists.
pub(super) trait Row: Clone + 'static {
    /// What they are called in a warning.
    const WHAT: &'static str;

    /// Watches the page of `market`'s list that `cursor` names.
    fn watch(ferris: &Ferris, market: u64, cursor: Option<u64>) -> Watch<Page<Self>>;

    /// The rows to show of `pages`, the first page first, after `kept`
    /// did; `None` when rows between the first page and those kept may
    /// never have been seen.
    fn joined(kept: &[Self], pages: &[Shared<Page<Self>>]) -> Option<Vec<Self>>;
}

impl Row for Trade {
    const WHAT: &'static str = "trades";

    fn watch(ferris: &Ferris, market: u64, cursor: Option<u64>) -> Watch<Page<Self>> {
        ferris.watch_ethos_trades(market, cursor)
    }

    /// New trades push others off the first page, which the older pages,
    /// asked for before, do not have: those are kept.
    fn joined(kept: &[Self], pages: &[Shared<Page<Self>>]) -> Option<Vec<Self>> {
        let first = &pages.first()?.0;
        if let (Some(newest), Some(oldest)) = (kept.first(), first.rows.last())
            && oldest.id > newest.id
            && first.next.is_some()
        {
            return None;
        }
        let mut rows: Vec<Self> = pages
            .iter()
            .flat_map(|page| &page.0.rows)
            .chain(kept)
            .cloned()
            .collect();
        // Of one trade the copy that came last stays, its trader's score
        // with it.
        rows.sort_by_key(|trade| std::cmp::Reverse(trade.id));
        rows.dedup_by_key(|trade| trade.id);
        Some(rows)
    }
}

impl Row for Holder {
    const WHAT: &'static str = "holders";

    fn watch(ferris: &Ferris, market: u64, cursor: Option<u64>) -> Watch<Page<Self>> {
        ferris.watch_ethos_holders(market, cursor)
    }

    /// The pages are asked for apart, so a holder whose rank changed
    /// between may be on two of them: the first counts.
    fn joined(_: &[Self], pages: &[Shared<Page<Self>>]) -> Option<Vec<Self>> {
        let mut seen = HashSet::new();
        let mut rows: Vec<Self> = pages
            .iter()
            .flat_map(|page| &page.0.rows)
            .filter(|holder| seen.insert((&holder.address, holder.side)))
            .cloned()
            .collect();
        let shares = |holder: &Self| holder.shares.unwrap_or(f64::NEG_INFINITY);
        rows.sort_by(|a, b| shares(b).total_cmp(&shares(a)));
        Some(rows)
    }
}

/// The rows of a list as its table takes them.
pub(super) struct Rows<R>(Vec<R>);

impl<R: 'static> table::Rows for Rows<R> {
    type Row = R;

    fn rows(&self) -> &[R] {
        &self.0
    }
}

type States<R> = Vec<ReadSignal<QueryState<Page<R>>>>;
/// The pages watched, each under the cursor that names it.
type Held<R> = RefCell<Vec<(Option<u64>, Watch<Page<R>>)>>;

/// A list, watched a page at a time while it is wanted.
pub(super) struct Paged<R: Row> {
    /// Its rows in order, as its table shows them.
    pub table: Signal<Shared<Table<Rows<R>>>>,
    /// How its first page stands.
    pub standing: Memo<Standing>,
    /// Whether a page after the first is on its way.
    pub loading_more: Memo<bool>,
    /// What is wrong with it; nothing while it is not wanted.
    pub warning: Memo<Option<String>>,
    scope: SessionScope,
    ferris: Ferris,
    /// The market whose list is wanted; none while it is not.
    wanted: Memo<Option<u64>>,
    held: Rc<Held<R>>,
    /// The state of each page watched, the first page first.
    states: Signal<States<R>>,
    /// The pages that came, up to the first that has not.
    pages: Memo<Vec<Shared<Page<R>>>>,
}

impl<R: Row> Paged<R> {
    fn new(scope: SessionScope, ferris: Ferris, wanted: Memo<Option<u64>>) -> Self {
        let held: Rc<Held<R>> = Rc::default();
        let states = signal(States::<R>::new());
        let rows = signal(None::<Shared<Rows<R>>>);
        {
            let (held, ferris) = (held.clone(), ferris.clone());
            effect(move || {
                let market = wanted.get();
                untracked(|| {
                    let first: Vec<_> = market
                        .map(|market| (None, scope.run(|| R::watch(&ferris, market, None))))
                        .into_iter()
                        .collect();
                    states.set(first.iter().map(|(_, watch)| watch.state()).collect());
                    rows.set(None);
                    // The last ones go once nothing reads their states.
                    drop(held.replace(first));
                });
            });
        }
        let pages = computed(move || {
            states.with(|states| {
                states
                    .iter()
                    .map_while(|state| state.with(|state| state.data.clone()))
                    .map(Shared)
                    .collect::<Vec<_>>()
            })
        });
        {
            let held = held.clone();
            effect(move || {
                let pages = pages.get();
                if pages.is_empty() {
                    return;
                }
                untracked(|| {
                    let kept = rows.get();
                    let kept = kept.as_ref().map_or(&[][..], |kept| &kept.0.0);
                    let joined = R::joined(kept, &pages).unwrap_or_else(|| {
                        // Rows were missed: the list starts over.
                        states.update(|states| states.truncate(1));
                        let past = held.borrow_mut().split_off(1);
                        drop(past);
                        pages[0].0.rows.clone()
                    });
                    rows.set(Some(Shared::new(Rows(joined))));
                });
            });
        }

        let standings = computed(move || {
            states.with(|states| {
                states
                    .iter()
                    .map(|state| Standing::read(Some(*state), |page: &Page<R>| page.stale))
                    .collect::<Vec<_>>()
            })
        });
        let standing = computed(move || {
            standings.with(|standings| standings.first().cloned().unwrap_or(Standing::Loading))
        });
        let warning = computed(move || {
            standings.with(|standings| {
                standings
                    .iter()
                    .enumerate()
                    .find_map(|(at, standing)| match standing {
                        Standing::Failed(error) if at > 0 => {
                            Some(format!("Could not load more {}: {error}", R::WHAT))
                        }
                        standing => standing.warning(&ethos::WORDS, R::WHAT),
                    })
            })
        });
        let loading_more = computed(move || {
            standings.with(|standings| standings.iter().skip(1).any(|at| *at == Standing::Loading))
        });
        let table = table::kept(
            scope,
            move || rows.get().map(|rows| rows.0),
            |list| (0..list.0.len()).collect(),
        );
        Self {
            table,
            standing,
            loading_more,
            warning,
            scope,
            ferris,
            wanted,
            held,
            states,
            pages,
        }
    }

    /// Asks for the page after the last, when there is one and every page
    /// before it came.
    pub fn more(&self) {
        untracked(|| {
            let Some(market) = self.wanted.get() else {
                return;
            };
            let watched = self.states.with(Vec::len);
            let next = self.pages.with(|pages| {
                (pages.len() == watched).then_some(())?;
                pages.last()?.0.next
            });
            let Some(next) = next else {
                return;
            };
            if self.held.borrow().iter().any(|(at, _)| *at == Some(next)) {
                return;
            }
            let watch = self
                .scope
                .run(|| R::watch(&self.ferris, market, Some(next)));
            let state = watch.state();
            self.held.borrow_mut().push((Some(next), watch));
            self.states.update(|states| states.push(state));
        });
    }
}

/// Both lists, of which at most one is watched.
pub(super) struct Lists {
    /// How tall the widget is, as its view was laid out.
    pub height: Signal<f32>,
    /// What shows under the plot: what the settings say, and nothing in a
    /// pane too short for a list.
    pub shown: Memo<Below>,
    pub trades: Rc<Paged<Trade>>,
    pub holders: Rc<Paged<Holder>>,
}

impl Lists {
    /// The lists of the market `settings` name.
    pub fn new(
        scope: SessionScope,
        ferris: &Ferris,
        settings: Signal<EthosMarketSettings>,
    ) -> Self {
        let height = signal(0.0_f32);
        let shown = computed(move || {
            if height.get() < MIN_HEIGHT {
                Below::Nothing
            } else {
                settings.with(EthosMarketSettings::below)
            }
        });
        let wanted = |list: Below| {
            computed(move || {
                (scope.is_visible() && shown.get() == list)
                    .then(|| settings.with(EthosMarketSettings::market))
            })
        };
        Self {
            height,
            shown,
            trades: Rc::new(Paged::new(scope, ferris.clone(), wanted(Below::Trades))),
            holders: Rc::new(Paged::new(scope, ferris.clone(), wanted(Below::Holders))),
        }
    }

    /// What is wrong with the list that shows (tracked).
    pub fn warning(&self) -> Option<String> {
        self.trades
            .warning
            .get()
            .or_else(|| self.holders.warning.get())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trade(id: u64) -> Trade {
        Trade {
            id,
            time_ms: None,
            trader: None,
            address: None,
            bought: Some(true),
            side: None,
            amount: None,
            price: None,
        }
    }

    fn page<R>(rows: Vec<R>, next: Option<u64>) -> Shared<Page<R>> {
        Shared::new(Page {
            rows,
            next,
            stale: false,
        })
    }

    #[test]
    fn trades_pushed_off_the_first_page_are_kept_and_a_gap_starts_the_list_over() {
        let trades = |ids: &[u64]| ids.iter().copied().map(trade).collect::<Vec<_>>();
        let ids = |rows: Vec<Trade>| rows.iter().map(|trade| trade.id).collect::<Vec<_>>();
        let older = page(trades(&[5, 4]), None);
        let kept = Trade::joined(&[], &[page(trades(&[9, 7]), Some(7)), older.clone()]).unwrap();
        // Two new ones leave the first page with neither 9 nor 7.
        let kept = Trade::joined(&kept, &[page(trades(&[11, 9]), Some(9)), older.clone()]);
        assert_eq!(ids(kept.clone().unwrap()), [11, 9, 7, 5, 4]);
        // More new ones than a page holds: what lies between is not known.
        let gap = [page(trades(&[21, 20]), Some(20)), older];
        assert!(Trade::joined(&kept.unwrap(), &gap).is_none());
    }

    #[test]
    fn holders_are_listed_once_a_side_the_most_shares_first() {
        use crate::data::ferris::ethos::Side;
        let holder = |address: &str, side, shares| Holder {
            address: address.to_owned(),
            person: None,
            side: Some(side),
            shares,
        };
        let pages = [
            page(
                vec![
                    holder("a", Side::Trust, Some(9.0)),
                    holder("b", Side::Trust, Some(4.0)),
                ],
                Some(2),
            ),
            page(
                vec![
                    holder("a", Side::Distrust, Some(6.0)),
                    holder("c", Side::Trust, None),
                    holder("b", Side::Trust, Some(3.0)),
                ],
                None,
            ),
        ];
        let rows = Holder::joined(&[], &pages).unwrap();
        let read: Vec<_> = rows
            .iter()
            .map(|holder| (holder.address.as_str(), holder.shares))
            .collect();
        assert_eq!(
            read,
            [
                ("a", Some(9.0)),
                ("a", Some(6.0)),
                ("b", Some(4.0)),
                ("c", None)
            ]
        );
    }
}
