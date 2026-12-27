//! A list's rows in the order a table shows them ([`order_of`],
//! [`Table`]), and the table a widget's session keeps of its list while
//! the widget shows ([`kept`]).

use std::{borrow::Cow, cmp::Ordering, rc::Rc};

use nsh_core::prelude::*;

use super::{By, Column};
use crate::{
    data::{SessionScope, Shared},
    format,
};

/// A list a table shows: where its rows are, in the order its source
/// ranks them.
pub(crate) trait Rows: 'static {
    type Row: 'static;

    fn rows(&self) -> &[Self::Row];
}

/// `a` against `b` as `compare` orders what each has; one with nothing
/// comes last, whichever way `compare` runs.
pub(crate) fn lacking_last<T>(
    a: Option<T>,
    b: Option<T>,
    compare: impl FnOnce(T, T) -> Ordering,
) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => compare(a, b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// The rows of `list` that `shown` keeps, in the order `column` and its
/// direction give them, as places in the list (which is by its default
/// column, so a place is a rank less one). A row with nothing in the
/// column comes last either way, rows that tie keep the list's order, and
/// a column the rows cannot be ordered by leaves them in it.
pub(crate) fn order_of<L, C>(
    list: &L,
    column: C,
    descending: bool,
    shown: impl Fn(&L::Row) -> bool,
) -> Vec<usize>
where
    L: Rows,
    C: Column<Row = L::Row>,
{
    let rows = list.rows();
    let mut order: Vec<usize> = (0..rows.len())
        .filter(|place| shown(&rows[*place]))
        .collect();
    // The list's own order, largest first.
    if column == C::DEFAULT && descending {
        return order;
    }
    let directed = |ordering: Ordering| {
        if descending {
            ordering.reverse()
        } else {
            ordering
        }
    };
    match column.by() {
        None => {}
        Some(By::Figure(figure)) => order.sort_by(|a, b| {
            lacking_last(figure(&rows[*a]), figure(&rows[*b]), |a, b| {
                directed(a.total_cmp(&b))
            })
        }),
        Some(By::Text(text)) => {
            // Read once a row: a text may be made for it.
            let texts: Vec<Option<Cow<'_, str>>> = rows.iter().map(text).collect();
            order.sort_by(|a, b| {
                lacking_last(texts[*a].as_deref(), texts[*b].as_deref(), |a, b| {
                    directed(format::compare_text(a, b))
                })
            });
        }
    }
    order
}

/// A row as its table shows it.
pub(crate) struct Listed<'a, L: Rows> {
    /// The list it is of.
    pub list: &'a L,
    /// Its rank in the list, whatever the order shown.
    pub rank: usize,
    pub row: &'a L::Row,
}

/// What a table shows: a list, and its rows in order.
pub(crate) struct Table<L: Rows> {
    /// The list shown; none until one came.
    pub list: Option<Rc<L>>,
    /// Places in the list, in the order shown.
    order: Vec<usize>,
}

impl<L: Rows> Default for Table<L> {
    fn default() -> Self {
        Self {
            list: None,
            order: Vec::new(),
        }
    }
}

impl<L: Rows> Table<L> {
    /// `list`, its rows at the places `order` gives, in that order.
    #[cfg(test)]
    pub fn listing(list: Rc<L>, order: Vec<usize>) -> Self {
        Self {
            list: Some(list),
            order,
        }
    }

    /// How many rows it shows.
    pub fn len(&self) -> usize {
        self.order.len()
    }

    /// The row shown at `at`.
    pub fn row(&self, at: usize) -> Option<Listed<'_, L>> {
        let place = *self.order.get(at)?;
        let list = self.list.as_deref()?;
        let row = list.rows().get(place)?;
        Some(Listed {
            list,
            rank: place + 1,
            row,
        })
    }
}

/// The table of what `list` gives, its rows in the order `order` gives
/// them (both tracked; [`order_of`], by what the widget's settings say),
/// made again while `scope`'s widget shows: a hidden one keeps its list
/// and makes nothing. A list is another only when it is another reply, so
/// a refresh, which changes its request's state when it is asked and
/// again when it is answered, orders the rows once.
pub(crate) fn kept<L: Rows>(
    scope: SessionScope,
    list: impl Fn() -> Option<Rc<L>> + 'static,
    order: impl Fn(&L) -> Vec<usize> + 'static,
) -> Signal<Shared<Table<L>>> {
    let list = computed(move || list().map(Shared));
    let order = Rc::new(order);
    let table = signal(Shared::new(Table::default()));
    scope.while_visible(move || {
        let order = order.clone();
        effect(move || {
            let list = list.get().map(|list| list.0);
            let order = list.as_deref().map_or_else(Vec::new, |list| order(list));
            table.set(Shared::new(Table { list, order }));
        });
    });
    table
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use nsh_engine::EngineConfig;
    use nsh_testing::Headless;

    use super::*;
    use crate::{
        data::{Sessions, WidgetId, net::QueryState},
        ui,
        widgets::common::choice::Choice,
    };

    /// A row of a list of holdings: its name, what it holds, its kind.
    struct Holding(&'static str, Option<f64>, Option<&'static str>);

    /// Holdings, the largest first.
    struct Holdings(Vec<Holding>);

    impl Rows for Holdings {
        type Row = Holding;

        fn rows(&self) -> &[Holding] {
            &self.0
        }
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Of {
        Rank,
        Name,
        Held,
        Kind,
    }

    impl Choice for Of {
        const ALL: &'static [Self] = &[Self::Rank, Self::Name, Self::Held, Self::Kind];

        fn id(self) -> &'static str {
            self.label()
        }

        fn label(self) -> &'static str {
            match self {
                Self::Rank => "#",
                Self::Name => "Name",
                Self::Held => "Held",
                Self::Kind => "Kind",
            }
        }
    }

    impl Column for Of {
        type Row = Holding;

        const DEFAULT: Self = Self::Held;
        const NAME: Self = Self::Name;

        fn hint(self) -> &'static str {
            self.label()
        }

        fn width(self) -> f32 {
            80.0
        }

        fn numeric(self) -> bool {
            matches!(self, Self::Rank | Self::Held)
        }

        fn by(self) -> Option<By<Holding>> {
            match self {
                Self::Rank => None,
                Self::Name => Some(By::Text(|row| Some(Cow::Borrowed(row.0)))),
                Self::Held => Some(By::Figure(|row| row.1)),
                Self::Kind => Some(By::Text(|row| row.2.map(Cow::Borrowed))),
            }
        }
    }

    fn holdings() -> Holdings {
        Holdings(vec![
            Holding("lido", Some(30.0), Some("Staking")),
            Holding("Aave", Some(20.0), None),
            Holding("Binance", Some(20.0), Some("cex")),
            Holding("aave", None, Some("Lending")),
        ])
    }

    #[test]
    fn rows_are_ordered_by_a_column_with_what_it_lacks_last() {
        let list = holdings();
        let names = |column: Of, descending: bool| -> Vec<&str> {
            order_of(&list, column, descending, |_| true)
                .into_iter()
                .map(|place| list.0[place].0)
                .collect()
        };
        // The list's own order is its default column's, largest first.
        const LISTED: [&str; 4] = ["lido", "Aave", "Binance", "aave"];
        assert_eq!(names(Of::Held, true), LISTED);
        // The other way round, rows that tie keep the list's order and
        // the row with no figure is still last.
        assert_eq!(names(Of::Held, false), ["Aave", "Binance", "lido", "aave"]);
        // Text reads regardless of case, from A or from Z.
        assert_eq!(names(Of::Name, false), ["Aave", "aave", "Binance", "lido"]);
        assert_eq!(names(Of::Name, true), ["lido", "Binance", "aave", "Aave"]);
        assert_eq!(names(Of::Kind, false), ["Binance", "aave", "lido", "Aave"]);
        assert_eq!(names(Of::Kind, true), ["lido", "aave", "Binance", "Aave"]);
        // A column the rows cannot be ordered by leaves them as listed.
        assert_eq!(names(Of::Rank, false), LISTED);

        // Only the rows asked for are ordered: they keep their places.
        let lower = |row: &Holding| row.0.starts_with(char::is_lowercase);
        assert_eq!(order_of(&list, Of::Held, true, lower), [0, 3]);
        assert_eq!(order_of(&list, Of::Name, false, lower), [3, 0]);
        assert!(order_of(&list, Of::Name, false, |_| false).is_empty());
    }

    #[test]
    fn a_table_shows_its_rows_in_order_with_their_rank_in_the_list() {
        let list = Rc::new(holdings());
        let order = order_of(&*list, Of::Name, false, |_| true);
        let table = Table {
            list: Some(list),
            order,
        };
        assert_eq!(table.len(), 4);
        let second = table.row(1).unwrap();
        assert_eq!((second.rank, second.row.0), (4, "aave"));
        assert!(table.row(4).is_none());
        assert_eq!(Table::<Holdings>::default().len(), 0);
    }

    /// A table kept of a request's state, which says how many rows it
    /// shows and how many times they were ordered, under what the request
    /// does: it is asked, it is answered.
    #[component]
    fn Refreshed() -> impl IntoElement {
        let widget = Sessions::new().attach(WidgetId::fresh(), true);
        let scope = widget.scope();
        widget.release_on_cleanup();
        let state = signal(QueryState::<Holdings>::default());
        let ordered = Rc::new(Cell::new(0_u32));
        let table = {
            let ordered = ordered.clone();
            kept(
                scope,
                move || state.with(|state| state.data.clone()),
                move |list| {
                    ordered.set(ordered.get() + 1);
                    order_of(list, Of::Held, true, |_| true)
                },
            )
        };
        let says = move || {
            let rows = table.with(|table| table.0.len());
            format!("{rows} rows, ordered {}", ordered.get())
        };
        let does = |name: &'static str, change: fn(&mut QueryState<Holdings>)| {
            ui::button(name, ui::Tone::Normal).on_press(move || state.update(change))
        };
        view()
            .child(text(says))
            .child(does("Ask", |state| state.fetching = true))
            .child(does("Answer", |state| {
                state.data = Some(Rc::new(holdings()));
                state.fetching = false;
            }))
    }

    #[test]
    fn a_refresh_orders_the_rows_once() {
        let root = nsh_testing::windowed_root::<Refreshed>();
        let mut app = Headless::start(EngineConfig::new(root)).unwrap();
        app.wait_for("0 rows, ordered 0").unwrap();
        app.press("Answer").unwrap();
        app.wait_for("4 rows, ordered 1").unwrap();
        // Asked again, the request's state changes and its list does not:
        // the table is not made again.
        app.press("Ask").unwrap();
        app.wait(std::time::Duration::from_millis(100)).unwrap();
        assert!(app.shows("4 rows, ordered 1"));
        app.press("Answer").unwrap();
        app.wait_for("4 rows, ordered 2").unwrap();
    }
}
