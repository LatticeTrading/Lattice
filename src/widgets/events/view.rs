//! The Events' view, a column of full-width blocks:
//!
//! - its bar: the next event of high importance and how long until it, the coin
//!   followed with its ×, then what the list is of;
//! - what is wrong, and which sources' dates end soon, as strips hidden while
//!   there is nothing to say;
//! - the list, a line an event: when, its kind, the exchange or the coins it is
//!   about, its title, and how long until it or since. Under a release a second
//!   line says its figures, and under the Fed's next decision its odds. A press opens the event's page;
//! - or, in their place, a line an exchange: how it says it is doing, since when
//!   and how many of its coins cannot be moved. A press opens those below it;
//! - its strip: how many show, and where they are from.
//!
//! Every line is as tall as the others, the second ones too: the list is a
//! virtual one ([`RowScroll`]).

use std::{collections::HashSet, rc::Rc};

use nsh_core::prelude::*;

use super::{
    ID,
    board::{
        Board, ago_text, ahead_text, countdown, figures_text, is_ahead, left_text, likeliest_text,
        odds_says, odds_text, said_text, time_text,
    },
    session::{EventsSession, ends_text},
    settings::{EventsSettings, LIST, List},
    status::{
        direction_text, halted_text, ordered, state_color, state_text, status_says, status_summary,
    },
};
use crate::{
    data::ferris::{
        events::{Event, Events, Importance, Kind, Precision},
        exchange_status::{ExchangeStatus, Halted},
    },
    exchanges, format,
    shell::clock::{self, Clock, ClockPrefs},
    theme,
    ui::{self, RowScroll, Tone},
    widgets::{
        TabContext,
        common::{
            Ground, LogoStyle, Shared,
            access::{Voice, strip_when, warning},
            choice::choice_select,
            exchange_logo, foot_strip, opens_page, pressable,
            request::{Standing, as_of_ms, data_of},
            strip_cell, table, tag_text,
        },
    },
};

/// The select's width in the bar: `View Exchanges` and its padding.
const SELECT_WIDTH: f32 = 122.0;
/// A line's height, with the line under it.
const LINE_HEIGHT: f32 = 30.0;
/// The widths of the columns beside the title: when, on a 24-hour clock and on
/// a 12-hour one, the kind, whose it is, and how long.
const TIME_WIDTH: f32 = 96.0;
const TIME_WIDTH_12H: f32 = 116.0;
const KIND_WIDTH: f32 = 78.0;
const WHO_WIDTH: f32 = 72.0;
const LEFT_WIDTH: f32 = 90.0;
/// How wide an exchange's state is, and `since` with a time on either clock.
const STATE_WIDTH: f32 = 104.0;
const SINCE_WIDTH: f32 = 40.0;
/// At or under these widths the lines have no kind, and no time left.
const NO_KIND_WIDTH: f32 = 520.0;
const NO_LEFT_WIDTH: f32 = 400.0;
const CELL_PADDING: f32 = 8.0;
const LOGO: LogoStyle = LogoStyle {
    size: 12.0,
    color: theme::TEXT,
    initials_size: 6.0,
    boxed: true,
};

/// What a kind is called.
pub(super) fn kind_label(kind: Kind) -> &'static str {
    match kind {
        Kind::Release => "Economic data",
        Kind::Fed => "Fed meetings",
        Kind::Speech => "Fed speeches",
        Kind::Regulator => "Fed and SEC news",
        Kind::Notice => "Exchange notices",
        Kind::Status => "Exchange status",
        Kind::Transfer => "Halted transfers",
        Kind::Upgrade => "Network upgrades",
        Kind::Vote => "Votes",
        Kind::Stablecoin => "Stablecoin issues",
    }
}

/// The same in a line.
fn kind_tag(kind: Kind) -> &'static str {
    match kind {
        Kind::Release => "Data",
        Kind::Fed => "Fed",
        Kind::Speech => "Speech",
        Kind::Regulator => "Press",
        Kind::Notice => "Notice",
        Kind::Status => "Status",
        Kind::Transfer => "Transfer",
        Kind::Upgrade => "Upgrade",
        Kind::Vote => "Vote",
        Kind::Stablecoin => "Issue",
    }
}

/// A line of the list.
#[derive(Clone, Debug)]
enum Line {
    Event(Rc<Event>),
    /// What a release says, under its event.
    Figures(Rc<Event>, String),
    /// The odds of a decision, under it.
    Odds(Rc<Event>, String),
    /// How an exchange is doing, and whether its halted coins show under it.
    Exchange(Rc<ExchangeStatus>, bool),
    Halted(Halted),
}

/// What the list shows of `board`.
fn lines(board: &Board, list: List, now: f64) -> Vec<Line> {
    let events = match list {
        List::Upcoming => &board.upcoming,
        List::Latest => &board.latest,
        List::Exchanges => return Vec::new(),
    };
    let lines = events.iter().flat_map(|event| {
        let figures = figures_text(event, now);
        let figures = figures.map(|figures| Line::Figures(event.clone(), figures));
        let odds = odds_text(event, now).map(|odds| Line::Odds(event.clone(), odds));
        std::iter::once(Line::Event(event.clone()))
            .chain(figures)
            .chain(odds)
    });
    lines.collect()
}

/// What `event` says on hover: all of it, with who says it.
pub(super) fn event_says(event: &Event, events: &Events, now: f64, prefs: ClockPrefs) -> String {
    let mut said = vec![event.title.clone()];
    if let Some(at) = event.at {
        let at_text = time_text(at, event.precision, prefs);
        let until = event.until.map(|until| {
            let until = time_text(until, event.precision, prefs);
            format!(" to {until}")
        });
        let zone = match event.precision {
            Precision::Day => ", the date alone is known",
            Precision::Minute => "",
        };
        let tentative = if event.tentative {
            ", which may still move"
        } else {
            ""
        };
        said.push(format!(
            "{at_text}{}{zone}{tentative}",
            until.unwrap_or_default()
        ));
    } else {
        said.push("It states no time.".to_owned());
    }
    let about: Vec<String> = event
        .exchange
        .iter()
        .map(|exchange| exchanges::display_name(exchange).to_owned())
        .chain(event.assets.iter().cloned())
        .collect();
    if !about.is_empty() {
        said.push(about.join(", "));
    }
    said.extend(event.detail.clone());
    said.extend(figures_text(event, now));
    said.extend(odds_text(event, now));
    said.extend(odds_says(event, now));
    let source = events.source(&event.source);
    let source = source.map_or(event.source.as_str(), |source| &source.name);
    let published = event.published_at.map(|at| {
        let at = time_text(at, Precision::Minute, prefs);
        format!(", {at}")
    });
    let opens = if event.page.is_some() {
        ". Opens its page in the browser."
    } else {
        "."
    };
    said.push(format!("{source}{}{opens}", published.unwrap_or_default()));
    said.join("\n")
}

/// What the strip under the list says.
pub(super) fn summary(events: &Events, shown: usize, list: List) -> String {
    let count = format::grouped(shown as f64, 0);
    let s = if shown == 1 { "" } else { "s" };
    let said = match list {
        List::Upcoming => format!("{count} event{s} ahead"),
        List::Latest => format!("{count} event{s} so far"),
        List::Exchanges => String::new(),
    };
    if events.cut {
        format!("{said}, the nearest: there are more")
    } else {
        said
    }
}

/// Where the events are from and when Ferris last had each.
fn sources_text(events: &Events, prefs: ClockPrefs) -> String {
    let sources = events.sources.iter().map(|source| {
        let as_of = as_of_ms(source.fetched_at, prefs);
        as_of.map_or_else(
            || source.name.clone(),
            |as_of| format!("{}, {as_of}", source.name),
        )
    });
    sources.collect::<Vec<_>>().join("\n")
}

/// The Events of `session`, as its tab's settings say.
pub(super) fn events_view(session: &Rc<EventsSession>, tab: &TabContext<EventsSettings>) -> View {
    let (saved, width) = (tab.settings, session.width);
    let clock = use_context::<Clock>();
    let prefs = move || clock.map(Clock::get).unwrap_or_default();
    let list = computed(move || saved.with(EventsSettings::list));
    let trouble = {
        let session = session.clone();
        move || match list.get() {
            List::Exchanges => session.status_trouble(),
            _ => session.trouble(),
        }
    };
    let (events, now) = (session.events, session.now);
    let ends = move || {
        if list.get() == List::Exchanges {
            return None;
        }
        let events = data_of(events.get())?;
        ends_text(&events, now.get(), |at| {
            clock::format_date((at / 1000.0) as i64, ClockPrefs::default())
        })
    };
    table::frame(ID)
        .on_layout(move |bounds: &Bounds<Points>| width.set(bounds.size.width.0))
        .child(
            table::bar()
                .child(next_cell(session))
                .child(coin_cell(tab))
                .child(choice_select(tab, &LIST, SELECT_WIDTH)),
        )
        .child(warning(trouble).test_id(&format!("{ID}-warning")))
        .child(strip_when(ends, Voice::Plain).test_id(&format!("{ID}-ends")))
        .child(event_list(session, list, clock))
        .child(foot(session, list, prefs))
}

/// The next event of high importance and how long until it, which opens its
/// page.
fn next_cell(session: &Rc<EventsSession>) -> View {
    let (board, now, events) = (session.board, session.now, session.events);
    let clock = use_context::<Clock>();
    let next = computed(move || {
        board.with(|board| board.as_ref().map(|board| board.0.next.clone()).map(Next))
    });
    let content = move || match next.get() {
        None => None,
        Some(Next(None)) => Some(
            view()
                .size_full()
                .flex()
                .items_center()
                .px(px(10.0))
                .text_color(theme::TEXT_FAINT)
                .child(
                    text("No event of high importance ahead")
                        .min_w(px(0.0))
                        .flex_shrink(1.0)
                        .truncate(),
                ),
        ),
        Some(Next(Some(event))) => {
            let (counted, said) = (event.clone(), event.clone());
            let likeliest = likeliest_text(&event, now.get_untracked()).map(|likeliest| {
                text(likeliest)
                    .flex_none()
                    .number_of_lines(1)
                    .text_color(theme::TEXT_MUTED)
            });
            let left = text(move || countdown(&counted, now.get()))
                .flex_none()
                .tabular_nums()
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::ACCENT);
            let cell = view()
                .size_full()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .px(px(10.0))
                .child(
                    text(event.title.clone())
                        .min_w(px(0.0))
                        .flex_shrink(1.0)
                        .truncate()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(left)
                .children(likeliest);
            Some(opening(cell, &event).tooltip(ui::hint(move || {
                let prefs = clock.map(Clock::get).unwrap_or_default();
                data_of(events.get()).map_or_else(String::new, |events| {
                    format!(
                        "Next of high importance: {}",
                        event_says(&said, &events, now.get(), prefs)
                    )
                })
            })))
        }
    };
    view()
        .test_id(&format!("{ID}-next"))
        .h_full()
        .flex_1()
        .min_w(px(0.0))
        .child(dynamic(content))
}

/// The next event, equal while it is the same one.
#[derive(Clone)]
struct Next(Option<Rc<Event>>);

impl PartialEq for Next {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

/// `cell` as what opens the page of `event`, where it has one.
fn opening(cell: View, event: &Event) -> View {
    match event.page.clone() {
        Some(page) => opens_page(cell, event.title.clone(), move || page.clone()),
        None => cell,
    }
}

/// The coin whose events show, and the × that shows every one's; hidden while
/// none is followed.
fn coin_cell(tab: &TabContext<EventsSettings>) -> View {
    let (saved, tab) = (tab.settings, tab.clone());
    let coin = computed(move || saved.with(EventsSettings::coin));
    let clear = ui::button("×", Tone::Quiet)
        .h_full()
        .flex_none()
        .justify_center()
        .label("Show every coin's events")
        .test_id(&format!("{ID}-coin-clear"))
        .on_press(move || tab.save(&saved.get_untracked().without_market()));
    view()
        .h_full()
        .flex_none()
        .flex_row()
        .border_l_1()
        .border_color(theme::BORDER)
        .style_when(move || coin.with(Option::is_none), |s| s.hidden())
        .test_id(&format!("{ID}-coin"))
        .tooltip(ui::hint(move || {
            let coin = coin.get().unwrap_or_default();
            format!("{coin}'s events and those that name no coin")
        }))
        .child(
            view().h_full().flex().items_center().pl(px(10.0)).child(
                text(move || coin.get().unwrap_or_default())
                    .number_of_lines(1)
                    .font_weight(FontWeight::MEDIUM),
            ),
        )
        .child(clear)
}

/// The lines, in the room there is.
fn event_list(session: &Rc<EventsSession>, list: Memo<List>, clock: Option<Clock>) -> View {
    let (board, now) = (session.board, session.now);
    let (statuses, opened) = (session.statuses, session.opened);
    let shown = computed(move || {
        if list.get() == List::Exchanges {
            let statuses = data_of(statuses.get())?;
            let lines = opened.with(|opened| exchange_lines(&ordered(&statuses), opened));
            return Some(Shared::new(lines));
        }
        board.with(|board| {
            let board = board.as_ref()?;
            // The figures under a release change as it is out, when the board
            // does too.
            let now = now.get_untracked();
            Some(Shared::new(lines(&board.0, list.get(), now)))
        })
    });
    let count = move || shown.with(|shown| shown.as_ref().map_or(0, |shown| shown.0.len()));
    let element = element_ref();
    let vertical = RowScroll::new(element, LINE_HEIGHT, count);
    // Another list starts at its top.
    effect(move || {
        list.get();
        untracked(|| vertical.to(0.0));
    });
    let hovered = signal(false);
    vertical.bind_keys(move || hovered.get());
    let standing = {
        let session = session.clone();
        computed(move || match list.get() {
            List::Exchanges => Standing::read(session.statuses.get(), |_| false),
            _ => session.standing(),
        })
    };
    let empty = move || {
        let (loading, none) = match list.get() {
            List::Upcoming => ("Loading events…", "Nothing ahead that shows here."),
            List::Latest => ("Loading events…", "Nothing so far that shows here."),
            List::Exchanges => ("Loading exchanges…", "No exchange says how it is doing."),
        };
        standing.with(|standing| standing.said(false, [loading, "", none]))
    };
    let made = session.clone();
    let rows = vertical
        .drive(nsh_core::element::list(count, move |at: Position| {
            let session = made.clone();
            let line = move || {
                let shown = shown.get()?;
                let line = shown.0.get(at.index())?.clone();
                Some(line_view(&session, line, list, clock))
            };
            view().h(px(LINE_HEIGHT)).w_full().child(dynamic(line))
        }))
        .estimated_item_size(px(LINE_HEIGHT))
        .element_ref(&element)
        .size_full()
        .label("Events")
        .empty(
            view()
                .p(px(CELL_PADDING))
                .text_color(theme::TEXT_FAINT)
                .role(AccessibilityRole::Text)
                .child(text(move || empty().to_owned())),
        );
    view()
        .test_id(&format!("{ID}-list"))
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .relative()
        .on_mouse_enter(move |_: &MouseEvent| hovered.set(true))
        .on_mouse_leave(move |_: &MouseEvent| hovered.set(false))
        .child(rows)
        .child(
            vertical
                .scrollbar("Scroll events")
                .absolute()
                .top(px(0.0))
                .bottom(px(0.0))
                .right(px(0.0)),
        )
}

/// A cell of a line, `width` points wide.
fn cell(content: Text, width: f32) -> Text {
    content
        .w(px(width))
        .flex_none()
        .px(px(CELL_PADDING))
        .number_of_lines(1)
}

/// How wide the times are on the user's clock.
fn time_width(prefs: ClockPrefs) -> f32 {
    if prefs.hour12 {
        TIME_WIDTH_12H
    } else {
        TIME_WIDTH
    }
}

fn line_view(
    session: &Rc<EventsSession>,
    line: Line,
    list: Memo<List>,
    clock: Option<Clock>,
) -> View {
    match line {
        Line::Event(event) => event_line(session, &event, list.get_untracked(), clock),
        Line::Figures(event, said) => {
            let hint = said.clone();
            lit(opening(under_line(session, said, clock), &event))
                .tooltip(ui::hint(move || hint.clone()))
        }
        Line::Odds(event, said) => {
            let hint = odds_says(&event, session.now.get_untracked()).unwrap_or_default();
            under_line(session, said, clock)
                .test_id(&format!("{ID}-odds"))
                .tooltip(ui::hint(move || hint.clone()))
        }
        Line::Exchange(status, open) => exchange_line(session, &status, open, clock),
        Line::Halted(halted) => halted_line(&halted),
    }
}

/// One event.
fn event_line(
    session: &Rc<EventsSession>,
    event: &Rc<Event>,
    list: List,
    clock: Option<Clock>,
) -> View {
    let (now, events, width) = (session.now, session.events, session.width);
    let prefs = move || clock.map(Clock::get).unwrap_or_default();
    let at = now.get_untracked();
    let more = figures_text(event, at).is_some() || odds_text(event, at).is_some();
    let (timed, left, said) = (event.clone(), event.clone(), event.clone());
    let time = cell(
        text(move || match list {
            List::Upcoming => ahead_text(&timed, now.get(), prefs()),
            _ => said_text(&timed, prefs()),
        }),
        0.0,
    )
    .w(move || px(time_width(prefs())))
    .tabular_nums()
    .text_color(theme::TEXT_MUTED);
    let kind = cell(text(kind_tag(event.kind)), KIND_WIDTH)
        .text_color(theme::TEXT_FAINT)
        .style_when(move || width.get() <= NO_KIND_WIDTH, |s| s.hidden());
    let title = text(event.title.clone())
        .min_w(px(0.0))
        .flex_shrink(1.0)
        .truncate();
    let title = match event.importance {
        Importance::High => title
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::TEXT),
        Importance::Medium => title.text_color(theme::TEXT),
        Importance::Low => title.text_color(theme::TEXT_MUTED),
    };
    let mut titled = view()
        .h_full()
        .flex_1()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(CELL_PADDING))
        .child(title);
    if event.tentative && is_ahead(event, now.get_untracked()) {
        titled = titled.child(
            tag_text(text("Tentative"))
                .flex_none()
                .text_color(theme::TEXT_FAINT)
                .style_when(move || width.get() <= NO_LEFT_WIDTH, |s| s.hidden()),
        );
    }
    let left = cell(
        text(move || match list {
            List::Upcoming => left_text(&left, now.get(), prefs()),
            _ => ago_text(&left, now.get()),
        }),
        LEFT_WIDTH,
    )
    .text_right()
    .tabular_nums()
    .text_color(theme::TEXT_MUTED)
    .style_when(move || width.get() <= NO_LEFT_WIDTH, |s| s.hidden());
    let line = view()
        .size_full()
        .flex_row()
        .items_center()
        .border_color(theme::BORDER)
        .style_when(move || !more, |s| s.border_b_1())
        .child(time)
        .child(kind)
        .child(who(event))
        .child(titled)
        .child(left);
    lit(opening(line, event)).tooltip(ui::hint(move || {
        data_of(events.get()).map_or_else(String::new, |events| {
            event_says(&said, &events, now.get(), prefs())
        })
    }))
}

/// `line` as it lights up under the pointer.
fn lit(line: View) -> View {
    line.hover(|s| s.bg(theme::ACCENT.opacity(0.06)))
}

/// Whose an event is: its exchange's logo, and the coins it names.
fn who(event: &Event) -> View {
    let logo = event
        .exchange
        .as_deref()
        .map(|exchange| exchange_logo(exchange, LOGO));
    let coins = (!event.assets.is_empty()).then(|| {
        text(event.assets.join(", "))
            .min_w(px(0.0))
            .flex_shrink(1.0)
            .truncate()
            .font_weight(FontWeight::MEDIUM)
    });
    view()
        .w(px(WHO_WIDTH))
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .px(px(CELL_PADDING))
        .overflow_hidden()
        .children(logo)
        .children(coins)
}

/// The line under an event that says more of it: a release's figures, a
/// decision's odds.
fn under_line(session: &Rc<EventsSession>, said: String, clock: Option<Clock>) -> View {
    let width = session.width;
    let prefs = move || clock.map(Clock::get).unwrap_or_default();
    let inset = move || {
        let kind = if width.get() <= NO_KIND_WIDTH {
            0.0
        } else {
            KIND_WIDTH
        };
        px(time_width(prefs()) + kind + WHO_WIDTH + CELL_PADDING)
    };
    view()
        .size_full()
        .flex_row()
        // Close under its event's title.
        .items_start()
        .border_b_1()
        .border_color(theme::BORDER)
        .pl(inset)
        .pr(px(CELL_PADDING))
        .child(
            text(said)
                .min_w(px(0.0))
                .flex_shrink(1.0)
                .truncate()
                .tabular_nums()
                .text_color(theme::TEXT_MUTED),
        )
}

/// How many events show, and on hover where they are from.
fn foot(
    session: &Rc<EventsSession>,
    list: Memo<List>,
    prefs: impl Fn() -> ClockPrefs + 'static,
) -> View {
    let (board, events, statuses) = (session.board, session.events, session.statuses);
    let says = move || {
        if list.get() == List::Exchanges {
            return data_of(statuses.get()).map(|statuses| status_summary(&statuses));
        }
        board.with(|board| {
            let (board, events) = (board.as_ref()?, data_of(events.get())?);
            let list = list.get();
            let shown = match list {
                List::Upcoming => board.0.upcoming.len(),
                _ => board.0.latest.len(),
            };
            Some(summary(&events, shown, list))
        })
    };
    foot_strip(
        strip_cell(text(move || says().unwrap_or_default()).tabular_nums())
            .test_id(&format!("{ID}-summary"))
            .tooltip(ui::hint(move || {
                if list.get() == List::Exchanges {
                    return "What each exchange publishes of itself, read once a minute."
                        .to_owned();
                }
                data_of(events.get())
                    .map_or_else(String::new, |events| sources_text(&events, prefs()))
            })),
    )
    .style_when(
        move || match list.get() {
            List::Exchanges => data_of(statuses.get()).is_none(),
            _ => board.with(Option::is_none),
        },
        |s| s.hidden(),
    )
}

/// The lines of the exchanges, with the halted coins of those `opened`.
fn exchange_lines(statuses: &[Rc<ExchangeStatus>], opened: &HashSet<String>) -> Vec<Line> {
    let lines = statuses.iter().flat_map(|status| {
        let open = opened.contains(&status.exchange);
        let transfers = status.transfers.as_ref().filter(|_| open);
        let halted = transfers
            .into_iter()
            .flat_map(|transfers| &transfers.halted);
        std::iter::once(Line::Exchange(status.clone(), open))
            .chain(halted.cloned().map(Line::Halted))
    });
    lines.collect()
}

/// One exchange: a press shows which of its coins cannot be moved.
fn exchange_line(
    session: &Rc<EventsSession>,
    status: &Rc<ExchangeStatus>,
    open: bool,
    clock: Option<Clock>,
) -> View {
    let width = session.width;
    let prefs = move || clock.map(Clock::get).unwrap_or_default();
    let halted = status.transfers.as_ref().map(|transfers| transfers.coins());
    let opens = halted.is_some_and(|coins| coins > 0);
    let name = view()
        .h_full()
        .flex_1()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(CELL_PADDING))
        .child(exchange_logo(&status.exchange, LOGO))
        .child(
            text(exchanges::display_name(&status.exchange).to_owned())
                .flex_none()
                .number_of_lines(1)
                .font_weight(FontWeight::MEDIUM),
        )
        .child(
            text(status.message.clone().unwrap_or_default())
                .min_w(px(0.0))
                .flex_shrink(1.0)
                .truncate()
                .text_color(theme::TEXT_MUTED),
        );
    let state =
        cell(text(state_text(status.trading)), STATE_WIDTH).text_color(state_color(status.trading));
    let since_at = status.since;
    let since = cell(
        text(move || {
            since_at.map_or_else(String::new, |at| {
                format!("since {}", time_text(at, Precision::Minute, prefs()))
            })
        }),
        0.0,
    )
    .w(move || px(SINCE_WIDTH + time_width(prefs())))
    .tabular_nums()
    .text_color(theme::TEXT_MUTED)
    .style_when(move || width.get() <= NO_KIND_WIDTH, |s| s.hidden());
    let mark = match (opens, open) {
        (false, _) => "",
        (true, false) => " ▸",
        (true, true) => " ▾",
    };
    let coins = cell(
        text(format!("{}{mark}", halted_text(status))),
        LEFT_WIDTH + 12.0,
    )
    .text_right()
    .tabular_nums()
    .text_color(if opens {
        theme::TEXT
    } else {
        theme::TEXT_FAINT
    });
    let line = view()
        .size_full()
        .flex_row()
        .items_center()
        .border_b_1()
        .border_color(theme::BORDER)
        .child(name)
        .child(state)
        .child(since)
        .child(coins);
    let (session, pressed, said) = (session.clone(), status.clone(), status.clone());
    let line = pressable(
        line,
        Ground::Rows,
        move || opens.then_some(()),
        move |()| session.toggle(&pressed.exchange),
    );
    let line = if opens {
        line.accessibility_state(move || AccessibilityState {
            expanded: Some(open),
            ..Default::default()
        })
    } else {
        line
    };
    line.test_id(&format!("{ID}-exchange-{}", status.exchange))
        .tooltip(ui::hint(move || status_says(&said, prefs())))
}

/// A coin that cannot be moved, under its exchange.
fn halted_line(halted: &Halted) -> View {
    let network = halted.network.clone();
    view()
        .size_full()
        .flex_row()
        .items_center()
        .pl(px(LOGO.size + 6.0))
        .bg(theme::SURFACE)
        .border_b_1()
        .border_color(theme::BORDER)
        .child(cell(text(halted.asset.clone()), WHO_WIDTH + 12.0).font_weight(FontWeight::MEDIUM))
        .child(
            text(network.unwrap_or_else(|| "Every network".to_owned()))
                .flex_1()
                .min_w(px(0.0))
                .px(px(CELL_PADDING))
                .truncate()
                .text_color(theme::TEXT_MUTED),
        )
        .child(
            text(direction_text(halted))
                .flex_none()
                .px(px(CELL_PADDING))
                .number_of_lines(1)
                .text_color(theme::WARNING),
        )
}
