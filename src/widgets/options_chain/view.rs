//! The Options Chain's view, a column of full-width blocks:
//!
//! - the bar: the selects of the chain, the expiry and the view;
//! - what is wrong with the chain, as a warning strip, hidden while nothing
//!   is;
//! - in the open interest view, its plot ([`super::interest_view`]); in the
//!   table's, what the two sides of the table are, with the forward and the
//!   volatility at it between them;
//! - the table ([`Fitted`]): a row a strike, the calls at the left. It opens
//!   with the strike and the forward in the middle; a pane narrower than its
//!   columns scrolls sideways;
//! - a strip: when the open interest is from and how many contracts did not
//!   say theirs, then the venue's credit.

use std::rc::Rc;

use nsh_base::SelectItem;
use nsh_core::prelude::*;

use super::{
    board::{Place, Row, expiry_of, expiry_text},
    interest::Interest,
    interest_view::interest_view,
    session::OptionsChainSession,
    settings::{ARRANGING, BarMeasure, Column, OptionsChainSettings, Shows},
};
use crate::{
    data::ferris::options::{OptionSide, OptionsChain},
    format,
    shell::clock::{self, Clock, ClockPrefs},
    theme::{self, Role},
    ui,
    widgets::{
        TabContext,
        common::{
            Shared,
            access::warning,
            choice::Choice,
            credit_strip,
            options::{Listing, bar_select, coin_select},
            source_credit, strip_cell,
            table::{
                self,
                columns::HOW_TO_MOVE,
                fitted::{Columns, Fitted, Moved, Start, breadth},
            },
        },
    },
};

/// What its test ids start with.
const ID: &str = "options-chain";
/// The height of what names the sides, of a title and of a row, each with
/// the line under it.
const SIDES_HEIGHT: f32 = 24.0;
const TITLE_HEIGHT: f32 = 25.0;
const ROW_HEIGHT: f32 = 24.0;
/// A cell's side padding.
const PADDING: f32 = 8.0;
/// The line at the forward.
const LINE: f32 = 2.0;
/// How much of the accent what is in the money is tinted with.
const TINT: f32 = 0.08;

/// The Options Chain of `session`, as its tab's settings say.
pub(super) fn chain_view(
    session: &Rc<OptionsChainSession>,
    tab: &TabContext<OptionsChainSettings>,
) -> View {
    let (feed, saved) = (session.feed, tab.settings);
    let shows = computed(move || saved.with(OptionsChainSettings::view));
    let (shown, of) = (session.clone(), tab.clone());
    table::frame(ID)
        .child(bar(session, tab))
        .child(warning(move || feed.warning()).test_id(&format!("{ID}-warning")))
        .child(dynamic(move || match shows.get() {
            Shows::Table => view()
                .flex_1()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .flex_col()
                .child(sides(&shown))
                .child(rows(&shown, &of)),
            Shows::OpenInterest => interest_view(&shown, &of),
        }))
        .child(strip(session, shows))
}

/// What the select of the expiry knows every one of them by.
const EVERY: &str = "all";

/// The bar: the chain, the expiry, the view.
fn bar(session: &Rc<OptionsChainSession>, tab: &TabContext<OptionsChainSettings>) -> View {
    let (feed, saved) = (session.feed, tab.settings);
    let coin = {
        let tab = tab.clone();
        coin_select(feed, session.pick, move |pick| {
            tab.save(&saved.get_untracked().with_pick(pick));
        })
    };
    let shows = {
        let tab = tab.clone();
        bar_select(
            "View",
            1.1,
            move || saved.with(|settings| settings.view().label().to_owned()),
            || {
                let item = |view: &Shows| SelectItem::new(view.id(), view.label());
                Shows::ALL.iter().map(item).collect()
            },
            move || saved.with(|settings| settings.view().id().to_owned()),
            move |id| {
                if let Some(view) = Shows::from_id(id) {
                    tab.save(&saved.get_untracked().with_view(view));
                }
            },
        )
    };
    table::bar()
        .child(coin)
        .child(expiry_select(session, tab))
        .child(shows)
}

/// The select of the chain's expiries, and in the open interest view of all
/// of them together.
fn expiry_select(
    session: &Rc<OptionsChainSession>,
    tab: &TabContext<OptionsChainSettings>,
) -> impl IntoElement + use<> {
    let (chain, saved, tab) = (session.feed.chain, tab.settings, tab.clone());
    let interest = computed(move || saved.with(|settings| settings.view() == Shows::OpenInterest));
    let every = computed(move || interest.get() && saved.with(OptionsChainSettings::all_expiries));
    let current = computed(move || {
        if every.get() {
            return Some((EVERY.to_owned(), "All expiries".to_owned()));
        }
        let picked = saved.with(OptionsChainSettings::expiry);
        chain.with(|chain| {
            let expiry = expiry_of(&chain.as_ref()?.0, picked)?;
            let id = (expiry.expiry_ms as u64).to_string();
            Some((id, expiry_text(expiry)))
        })
    });
    bar_select(
        "Expiry",
        1.2,
        move || current.with(|current| current.as_ref().map_or_else(String::new, |c| c.1.clone())),
        move || {
            chain.with(|chain| {
                let every = SelectItem::new(EVERY, "All expiries");
                let expiries = chain.iter().flat_map(|chain| &chain.0.expiries);
                let expiries = expiries.map(|expiry| {
                    let id = (expiry.expiry_ms as u64).to_string();
                    SelectItem::new(id, expiry_text(expiry))
                });
                let every = interest.get().then_some(every);
                every.into_iter().chain(expiries).collect()
            })
        },
        move || {
            current.with(|current| {
                let id = current.as_ref().map(|(id, _)| id.clone());
                id.unwrap_or_default()
            })
        },
        move |id| {
            let settings = saved.get_untracked();
            if id == EVERY {
                tab.save(&settings.with_all_expiries(true));
            } else if let Ok(expiry) = id.parse() {
                tab.save(&settings.with_expiry(expiry));
            }
        },
    )
}

/// What names the table's sides, with the forward between them; hidden while
/// there is no row.
fn sides(session: &Rc<OptionsChainSession>) -> View {
    let board = session.board;
    let side = |name: &'static str| {
        text(name)
            .flex_1()
            .number_of_lines(1)
            .font_weight(FontWeight::MEDIUM)
    };
    let forward = move || {
        board.with(|board| {
            let forward = board.forward.map(|forward| {
                let places = format::price_places(forward);
                format!("Forward {}", format::grouped(forward, places))
            });
            let atm = board
                .atm_iv
                .map(|iv| format!("ATM {}%", format::grouped(iv, 1)));
            let said: Vec<String> = [forward, atm].into_iter().flatten().collect();
            said.join(" · ")
        })
    };
    view()
        .h(px(SIDES_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .items_center()
        .px(px(PADDING))
        .border_b_1()
        .border_color(theme::BORDER)
        .text_color(theme::TEXT_MUTED)
        .test_id(&format!("{ID}-sides"))
        .style_when(
            move || board.with(|board| board.rows.is_empty()),
            |s| s.hidden(),
        )
        .child(side("Calls"))
        .child(
            text(forward)
                .flex_none()
                .number_of_lines(1)
                .tabular_nums()
                .text_color(theme::ACCENT)
                .tooltip(ui::hint(|| {
                    "What the coin is priced at for the expiry, which the line between two \
                     strikes marks, and the volatility there"
                        .to_owned()
                })),
        )
        .child(side("Puts").text_right())
}

/// The table.
fn rows(session: &Rc<OptionsChainSession>, tab: &TabContext<OptionsChainSettings>) -> View {
    let (feed, board) = (session.feed, session.board);
    let side = ARRANGING.columns(tab);
    let places = computed(move || side.with(|side| Place::all(side)));
    let columns = Columns {
        columns: places,
        moved: Some(Moved {
            movable: |place| place != Place::Strike,
            save: Place::mover(ARRANGING.mover(tab)),
        }),
        rows: computed(move || board.with(|board| Shared(board.rows.clone()))),
        key: |row: &Row| row.key.clone(),
        template: Rc::new(move || {
            let columns = places.with(Vec::len);
            vec!["minmax(max-content,1fr)"; columns].join(" ")
        }),
        title: Rc::new(title),
        cell: Rc::new(cell),
        breadth: |place, row| Some(breadth(&row.reads(place), 1.0)),
    };
    let start = computed(move || {
        board.with(|board| {
            (!board.rows.is_empty()).then(|| Start {
                of: board.expiry.to_string(),
                row: board.start,
                column: Place::Strike,
            })
        })
    });
    let said = move || {
        feed.said().or_else(|| {
            let none = board.with(|board| board.rows.is_empty());
            none.then(|| "No contracts at this expiry.".to_owned())
        })
    };
    let empty = view()
        .test_id(&format!("{ID}-status"))
        .px(px(PADDING))
        .py(px(10.0))
        .text_color(theme::TEXT_MUTED)
        .role(AccessibilityRole::Text)
        .child(text(move || said().unwrap_or_default()));
    Fitted {
        id: format!("{ID}-table"),
        label: "Strikes",
        scrollbar: "Scroll strikes",
        columns,
        row_id: Some(|row| format!("{ID}-{}", row.strike)),
        row_height: ROW_HEIGHT,
        title_height: TITLE_HEIGHT,
        empty,
        above: None,
        below: None,
        untitled: true,
    }
    .opened_at(start)
}

/// What every cell of the table is: as high as its row, with a line under it
/// and one between it and the next. The strikes are in the middle of theirs.
fn boxed(height: f32, place: Place) -> View {
    let cell = view()
        .h(px(height))
        .flex_row()
        .items_center()
        .px(px(PADDING))
        .border_b_1()
        .border_r_1()
        .border_color(theme::BORDER);
    match place {
        Place::Strike => cell.justify_center().bg(theme::SURFACE),
        _ => cell.justify_end(),
    }
}

/// The title of the column at `place`.
fn title(place: Place) -> View {
    let (name, spoken, hint) = match place {
        Place::Strike => ("Strike", "Strike".to_owned(), "The strike".to_owned()),
        Place::Call(column) | Place::Put(column) => {
            let side = if matches!(place, Place::Call(_)) {
                "Call"
            } else {
                "Put"
            };
            let hint = format!("{}. {HOW_TO_MOVE}", column.hint());
            (column.label(), format!("{side} {}", column.label()), hint)
        }
    };
    boxed(TITLE_HEIGHT, place)
        .bg(theme::SURFACE)
        .role(AccessibilityRole::Header)
        .label(spoken)
        .test_id(&format!("{ID}-title-{}", place_id(place)))
        .tooltip(ui::hint(move || hint.clone()))
        .child(
            text(name)
                .number_of_lines(1)
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::TEXT_MUTED),
        )
}

fn place_id(place: Place) -> String {
    match place {
        Place::Call(column) => format!("call-{}", column.id()),
        Place::Strike => "strike".to_owned(),
        Place::Put(column) => format!("put-{}", column.id()),
    }
}

/// The color of the figure at `place` of `row`.
fn ink_of(row: &Row, place: Place) -> Role {
    match (place, row.figure(place)) {
        (_, None) => theme::TEXT_FAINT,
        (Place::Call(Column::Bid) | Place::Put(Column::Bid), _) => theme::BID,
        (Place::Call(Column::Ask) | Place::Put(Column::Ask), _) => theme::ASK,
        // Nobody holds one, or nothing was traded.
        (Place::Call(_) | Place::Put(_), Some(0.0)) => theme::TEXT_FAINT,
        _ => theme::TEXT,
    }
}

/// The cell of the strike `row` at `place`.
fn cell(place: Place, row: ReadSignal<Row>) -> View {
    let side = match place {
        Place::Call(_) => Some(OptionSide::Call),
        Place::Put(_) => Some(OptionSide::Put),
        Place::Strike => None,
    };
    let read = computed(move || row.with(|row| row.reads(place)));
    let ink = computed(move || row.with(|row| ink_of(row, place)));
    let figure = text(move || read.get())
        .number_of_lines(1)
        .tabular_nums()
        .text_color(move || ink.get().get());
    let figure = match place {
        Place::Strike => figure.font_weight(FontWeight::MEDIUM),
        _ => figure,
    };
    boxed(ROW_HEIGHT, place)
        .relative()
        .style_when(
            move || side.is_some() && row.with(|row| row.in_money == side),
            |s| s.bg(theme::ACCENT.opacity(TINT)),
        )
        .child(figure)
        .child(
            view()
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                // Over the line between two cells.
                .right(px(-1.0))
                .h(px(LINE))
                .bg(theme::ACCENT)
                .style_when(move || !row.with(|row| row.at_forward), |s| s.hidden()),
        )
}

/// What the strip says of the open interest of `chain`, on the clock `prefs`
/// set: when it is from, and how old it is once that is hours.
pub(super) fn dated(chain: &OptionsChain, prefs: ClockPrefs) -> String {
    let Some(at) = chain.open_interest_at_ms else {
        return "Open interest could not be read".to_owned();
    };
    let day = clock::format_day_time((at / 1000.0).floor() as i64, prefs);
    let hours = chain
        .credit
        .fetched_at_ms
        .map_or(0.0, |fetched| ((fetched - at) / 3_600_000.0).round());
    match hours {
        hours if hours < 1.0 => format!("Open interest as of {day}"),
        1.0 => format!("Open interest is 1 hour old: {day}"),
        hours => format!("Open interest is {hours:.0} hours old: {day}"),
    }
}

/// How many contracts are in no sum of `interest`; nothing while each is.
pub(super) fn left_out(interest: &Interest) -> Option<String> {
    let what = match interest.measure {
        BarMeasure::OpenInterest => "open interest",
        BarMeasure::Volume => "volume",
    };
    match interest.unknown {
        0 => None,
        1 => Some(format!("1 contract without {what} left out")),
        count => Some(format!("{count} contracts without {what} left out")),
    }
}

/// The strip: when the open interest is from and what the sums leave out,
/// then the venue's credit.
fn strip(session: &Rc<OptionsChainSession>, shows: Memo<Shows>) -> View {
    let (feed, interest) = (session.feed, session.interest);
    let clock = use_context::<Clock>();
    let said = move || {
        let prefs = clock.map(Clock::get).unwrap_or_default();
        feed.chain.with(|chain| {
            let chain = chain.as_ref();
            chain.map_or_else(String::new, |chain| {
                let dated = dated(&chain.0, prefs);
                let out = (shows.get() == Shows::OpenInterest)
                    .then(|| interest.with(|interest| left_out(&interest.0)))
                    .flatten();
                out.map_or_else(|| dated.clone(), |out| format!("{dated} · {out}"))
            })
        })
    };
    let venue = computed(move || match feed.listing.get() {
        Listing::On(venue, _) => Some(venue),
        _ => None,
    });
    let page = move || {
        feed.chain.with_untracked(|chain| {
            let chain = chain.as_ref();
            chain.map_or_else(String::new, |chain| chain.0.credit.source_url.clone())
        })
    };
    credit_strip(
        strip_cell(text(said))
            .tooltip(ui::hint(said))
            .test_id(&format!("{ID}-dated")),
        view().h_full().flex_none().child(dynamic(move || {
            venue.get().map(|venue| source_credit(venue.name(), page))
        })),
    )
}
