//! The Large Positions' view, a column of full-width blocks:
//!
//! - its bar: the coin shown, or all of them, which opens the picker of those
//!   there are, then what the table is of;
//! - the lean: what part of all the wallets followed hold is long, the same
//!   of those in profit, and what part of the open interest that is. Its
//!   tooltip says how many wallets each rests on;
//! - what is to be said, as strips hidden while there is nothing to say: that
//!   an exchange is still being read or lacks the coin, and what is wrong;
//! - the table ([`table`], the widgets' shared one), of the positions or of
//!   the changes. Its titles order the rows and move the columns, a press on
//!   a row sends its market, and one on its wallet opens the wallet's card;
//! - its strip: how many rows show, and what is left out of them.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    session::{
        self, Board, Followed, Holding, Holdings, LargeSession, Moved, Moves, change_cell,
        change_says, position_cell, position_says, wallet_cell,
    },
    settings::{ChangeColumn, LIST, LargePositionsSettings, Least, List, PositionColumn},
};
use crate::{
    format,
    shell::clock::{Clock, ClockPrefs},
    theme, ui,
    widgets::{
        TabContext,
        common::{
            LogoStyle, Shared,
            access::{Voice, said_strip, strip_when, warning},
            accounts::{WalletCard, WalletNames},
            bound_exchange_logo,
            choice::{Choice, choice_select},
            foot_strip,
            search_picker::{Line, Picker},
            strip_cell,
            table::{self, Extra, RowPress, Rows, Shown, Table},
        },
        liquidation_map::session::{Asset, found},
    },
};

/// What its test ids start with.
const ID: &str = "large-positions";
/// The select's width in the bar: `View Positions` and its padding.
const SELECT_WIDTH: f32 = 116.0;
/// The lean's strip: 28 and its line.
const LEAN_HEIGHT: f32 = 29.0;
/// What the picker calls every coin.
const EVERY: &str = "All assets";
/// How the rows draw an exchange's logo.
const LOGO: LogoStyle = LogoStyle {
    size: 12.0,
    color: theme::TEXT,
    initials_size: 6.0,
    boxed: true,
};

/// What the strip under the positions says: how many show, and what those
/// left out come to.
pub(super) fn held_summary(list: &Holdings, least: Least) -> String {
    let count = |count: f64| format::grouped(count, 0);
    let shown = list.rows.len();
    let s = if shown == 1 { "" } else { "s" };
    let mut said = format!(
        "{} position{s} of {} or more",
        count(shown as f64),
        least.label()
    );
    let rest = &list.rest;
    if rest.positions > 0.0 {
        said.push_str(&format!(
            " · {} smaller: {} long, {} short",
            count(rest.positions),
            format::compact_usd(rest.long),
            format::compact_usd(rest.short)
        ));
    }
    said
}

/// The same of the changes.
pub(super) fn moved_summary(list: &Moves, least: Least) -> String {
    let shown = list.rows.len();
    let s = if shown == 1 { "" } else { "s" };
    let said = format!(
        "{} change{s} of {} or more in 24 hours",
        format::grouped(shown as f64, 0),
        least.label()
    );
    if list.cut {
        format!("{said}, the newest: there were more")
    } else {
        said
    }
}

/// The Large Positions of `session`, as its tab's settings say.
pub(super) fn large_view(
    session: &Rc<LargeSession>,
    tab: &TabContext<LargePositionsSettings>,
) -> View {
    let (saved, picking) = (tab.settings, session.picking);
    // A tab that is not shown has no picker open.
    let shown = tab.shown;
    effect(move || {
        if !shown.get() && picking.get_untracked() {
            picking.set(false);
        }
    });
    let list = computed(move || saved.with(LargePositionsSettings::list));
    let clock = use_context::<Clock>();
    let prefs = move || clock.map(Clock::get).unwrap_or_default();

    let (leaning, census) = (session.leaning, session.census);
    let lean = view()
        .h(px(LEAN_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .bg(theme::SURFACE)
        .role(AccessibilityRole::Text)
        .test_id(&format!("{ID}-lean"))
        .style_when(move || leaning.with(Option::is_none), |s| s.hidden())
        .tooltip(ui::hint(move || {
            let said = leaning.with(|lean| lean.as_ref().map(|lean| (lean.says(), lean.detail())));
            said.map_or_else(String::new, |(says, detail)| format!("{says}\n\n{detail}"))
        }))
        .child(strip_cell(
            text(move || {
                leaning.with(|lean| {
                    lean.as_ref()
                        .map(session::Leaning::says)
                        .unwrap_or_default()
                })
            })
            .tabular_nums(),
        ));

    let notes = {
        let session = session.clone();
        move || {
            if session.is_loading() {
                return Some("Loading positions…".to_owned());
            }
            let said = census.with(|census| {
                let Shared(census) = census.as_ref()?;
                Some(saved.with(|s| session::notes(census, s.venues(), s.asset())))
            })?;
            (!said.is_empty()).then(|| said.join(" "))
        }
    };
    let (held, moved) = (session.positions.troubles, session.changes.troubles);
    let troubles = {
        let session = session.clone();
        move || {
            let mut said: Vec<String> = session.trouble().into_iter().collect();
            census.with(|census| {
                if let Some(Shared(census)) = census {
                    said.extend(saved.with(|s| session::old(census, s.venues(), prefs())));
                }
            });
            said.extend(match list.get() {
                List::Positions => held.get(),
                List::Changes => moved.get(),
            });
            (!said.is_empty()).then(|| said.join(" "))
        }
    };
    let rows = {
        let (session, tab) = (session.clone(), tab.clone());
        dynamic(move || {
            Some(match list.get() {
                List::Positions => positions(&session, &tab),
                List::Changes => changes(&session, &tab, clock),
            })
        })
    };

    table::frame(ID)
        .child(
            table::bar()
                .child(asset_cell(session, tab))
                .child(choice_select(tab, &LIST, SELECT_WIDTH)),
        )
        .child(lean)
        .child(warning(troubles).test_id(&format!("{ID}-warning")))
        .child(strip_when(notes, Voice::Plain).test_id(&format!("{ID}-notes")))
        .child(said_strip(session.traders.said, ID))
        // Without a count there is neither a table nor a sum of one.
        .child(
            view()
                .flex_1()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .flex_col()
                .style_when(move || census.with(Option::is_none), |s| s.hidden())
                .child(rows),
        )
}

/// The positions, over what they come to.
fn positions(session: &Rc<LargeSession>, tab: &TabContext<LargePositionsSettings>) -> View {
    let own = tab.project(
        |settings: &LargePositionsSettings| settings.positions().clone(),
        LargePositionsSettings::with_positions,
    );
    let names = WalletNames::get();
    let (traders, wallets, board) = (session.traders.clone(), session.clone(), &session.positions);
    let table = board.table;
    let rows = Shown {
        id: ID,
        label: "Positions",
        scrollbar: "Scroll positions",
        table,
        standing: board.standing,
        says: ["Loading positions…", "", "No positions this large."],
        press: Some(sends(session, tab)),
    }
    .view(
        &own,
        anew(tab),
        move |listed, column| match column {
            PositionColumn::Wallet => wallet_cell(listed.row, &traders, names),
            _ => position_cell(listed.row, column),
        },
        move |column, at| match column {
            PositionColumn::Wallet => wallet(&wallets, names),
            PositionColumn::Market => Extra::Lead(logo(table, at)),
            _ => Extra::Says(Box::new(move |row: &Holding| position_says(row, column))),
        },
    );
    listed(board, rows, tab, held_summary)
}

/// The changes, likewise.
fn changes(
    session: &Rc<LargeSession>,
    tab: &TabContext<LargePositionsSettings>,
    clock: Option<Clock>,
) -> View {
    let own = tab.project(
        |settings: &LargePositionsSettings| settings.changes().clone(),
        LargePositionsSettings::with_changes,
    );
    let prefs = move || -> ClockPrefs { clock.map(Clock::get).unwrap_or_default() };
    let names = WalletNames::get();
    let (traders, wallets, board) = (session.traders.clone(), session.clone(), &session.changes);
    let table = board.table;
    let rows = Shown {
        id: ID,
        label: "Changes",
        scrollbar: "Scroll changes",
        table,
        standing: board.standing,
        says: ["Loading changes…", "", "No changes this large in 24 hours."],
        press: Some(sends(session, tab)),
    }
    .view(
        &own,
        anew(tab),
        move |listed, column| match column {
            ChangeColumn::Wallet => wallet_cell(listed.row, &traders, names),
            _ => change_cell(listed.row, column, prefs()),
        },
        move |column, at| match column {
            ChangeColumn::Wallet => wallet(&wallets, names),
            ChangeColumn::Market => Extra::Lead(logo(table, at)),
            _ => Extra::Says(Box::new(move |row: &Moved| {
                change_says(row, column, prefs())
            })),
        },
    );
    listed(board, rows, tab, moved_summary)
}

/// `rows`, over the strip that says what `summary` does of `board`'s list.
fn listed<L: Rows>(
    board: &Board<L>,
    rows: View,
    tab: &TabContext<LargePositionsSettings>,
    summary: fn(&L, Least) -> String,
) -> View {
    let (table, standing, saved) = (board.table, board.standing, tab.settings);
    let says = move || {
        let least = saved.with(LargePositionsSettings::least);
        table.with(|table| {
            let list = table.0.list.as_deref();
            list.map_or_else(String::new, |list| summary(list, least))
        })
    };
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .child(rows)
        .child(
            foot_strip(
                strip_cell(text(says).tabular_nums())
                    .tooltip(ui::hint(says))
                    .test_id(&format!("{ID}-summary")),
            )
            // Nothing came yet, or nothing will.
            .style_when(
                move || !standing.with(|standing| standing.has_data()),
                |s| s.hidden(),
            ),
        )
}

/// What starts the rows at the top again besides their order: other
/// positions.
fn anew(tab: &TabContext<LargePositionsSettings>) -> impl Fn() + 'static {
    let saved = tab.settings;
    let asked = computed(move || {
        saved.with(|settings| {
            (
                settings.asset().map(str::to_owned),
                settings.venues().to_vec(),
                settings.least(),
            )
        })
    });
    move || asked.with(|_| ())
}

/// What a wallet's cell has besides its name: a press opens its card.
fn wallet<R: Followed + 'static>(session: &Rc<LargeSession>, names: WalletNames) -> Extra<R> {
    let (opens, says) = (session.traders.clone(), session.traders.clone());
    let card = WalletCard::try_get();
    let asks = opens.clone();
    Extra::Press(
        RowPress {
            chosen: None,
            offered: Box::new(move |row: &R| card.is_some() && row.who().opens(&asks)),
            press: Box::new(move |row: &R| {
                if let Some(card) = card {
                    row.who().open(&opens, card);
                }
            }),
        },
        Box::new(move |row: &R| row.who().spelled(&says, names)),
    )
}

/// A press on a row sends its market to `tab`'s link color.
fn sends<R: Followed + 'static>(
    session: &Rc<LargeSession>,
    tab: &TabContext<LargePositionsSettings>,
) -> RowPress<R> {
    let (finds, session) = (session.clone(), session.clone());
    let (linked, tab) = (tab.clone(), tab.clone());
    RowPress {
        chosen: None,
        offered: Box::new(move |row: &R| {
            linked.link_color().is_some() && finds.market(row).is_some()
        }),
        press: Box::new(move |row: &R| {
            if let Some(market) = untracked(|| session.market(row)) {
                tab.link_market(&market);
            }
        }),
    }
}

/// The logo of the exchange the row at `at` is on, before its market.
fn logo<L>(table: Signal<Shared<Table<L>>>, at: Position) -> View
where
    L: Rows,
    L::Row: Followed,
{
    let exchange = computed(move || {
        table.with(|table| {
            let row = table.0.row(at.index())?.row;
            Some(row.market().0.to_owned())
        })
    });
    let (logo, initials) = bound_exchange_logo(move || exchange.get(), LOGO);
    view().flex_none().pl(px(8.0)).child(logo).child(initials)
}

/// The coin shown, or that all are, which opens the picker of them.
fn asset_cell(session: &Rc<LargeSession>, tab: &TabContext<LargePositionsSettings>) -> View {
    let (saved, picking) = (tab.settings, session.picking);
    let asset = computed(move || saved.with(|s| s.asset().unwrap_or(EVERY).to_owned()));
    let anchor = element_ref();
    let panel = {
        let (session, tab) = (session.clone(), tab.clone());
        dynamic(move || picking.get().then(|| picker(&session, &tab, &anchor)))
    };
    view()
        .element_ref(&anchor)
        .h_full()
        .flex_1()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .gap(px(7.0))
        .px(px(10.0))
        .role(AccessibilityRole::Button)
        .label(move || format!("Change asset: {}", asset.get()))
        .accessibility_state(move || AccessibilityState {
            expanded: Some(picking.get()),
            has_popup: true,
            ..Default::default()
        })
        .test_id(&format!("{ID}-asset"))
        .hover(|s| s.bg(theme::PANEL))
        .active(|s| s.bg(theme::BORDER))
        .on_press(move || picking.set(true))
        .child(
            text(move || asset.get())
                .min_w(px(0.0))
                .truncate()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(text("▾").flex_none().text_color(theme::TEXT_FAINT))
        .child(panel)
}

/// A line of the picker: every coin, or one.
#[derive(Clone, Debug, PartialEq)]
enum Picked {
    Every,
    One(Asset),
}

impl From<Picked> for Line<String> {
    fn from(picked: Picked) -> Self {
        match picked {
            Picked::Every => Self {
                key: EVERY.to_owned(),
                name: EVERY.to_owned(),
                note: String::new(),
                figure: None,
                exchange: None,
            },
            Picked::One(asset) => asset.into(),
        }
    }
}

/// The picker: every coin first, while nothing is typed, then each.
fn picker(
    session: &Rc<LargeSession>,
    tab: &TabContext<LargePositionsSettings>,
    anchor: &ElementRef,
) -> Overlay {
    let (saved, assets, typed) = (tab.settings, session.assets, session.typed);
    let choices = computed(move || {
        typed.with(|typed| {
            let every = typed.trim().is_empty().then_some(Picked::Every);
            let coins = assets.with(|assets| found(assets, typed));
            every
                .into_iter()
                .chain(coins.into_iter().map(Picked::One))
                .collect::<Vec<_>>()
        })
    });
    let picker = Picker {
        id: ID,
        title: "Asset",
        placeholder: "Search assets…",
        label: "Search assets",
        open: session.picking,
        text: typed,
        current: computed(move || saved.with(|s| s.asset().unwrap_or(EVERY).to_owned())),
        choices,
    };
    let said = move || {
        choices
            .with(Vec::is_empty)
            .then(|| "No asset found.".to_owned())
    };
    let tab = tab.clone();
    picker.panel(anchor, said, move |coin: &String| {
        let asset = (coin != EVERY).then_some(coin.as_str());
        tab.save(&saved.get_untracked().with_asset(asset));
    })
}
