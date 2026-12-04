//! The PnL Calendar's view: the frame every account widget has (the
//! accounts' strip, what could not be read, the form while no account is
//! set: [`account_frame`]) around its month, a column of blocks:
//!
//! - the month's bar: `‹` and `›` step a month back and on (each dimmed
//!   where there is none to go to: before the oldest trade reported, and
//!   past today's month), then the month's name, the clock's offset the
//!   days start at midnight of, and `Today`, which comes back to today's
//!   month;
//! - what is to be said of the month ([`Note`]): that it has no trades,
//!   with the nearest month that has as a cell to press at its far edge,
//!   or how far back the trades are reported;
//! - what the month comes to, five equal cells: its total, the share of
//!   its days that ended up, its best and its worst day, and how many days
//!   traded;
//! - the days of the week, Monday first, over the weeks: a cell a day, with
//!   its number, what it made written in it (green above zero, red below)
//!   and a tint of that color, deeper the more it made or lost beside the
//!   month's largest day. A day with no trades has its number alone, one
//!   before the oldest trade reported a dash, and today's number is in the
//!   accent. A day's tooltip has what it closed, its fees and its trades.
//!
//! The weeks share the pane's height and scroll under their titles in a
//! pane too short for them. In a narrow pane the figures are written short
//! (`+1.23K`), the summary's titles too, and nothing wraps.
//!
//! With nothing to show and nothing coming (the exchange reports no
//! trades, or the request failed) the month is not drawn at all: the
//! frame's warning stands alone, rather than over an empty month.

use std::rc::Rc;

use nsh_core::{LineHeight, prelude::*};

use super::{
    calendar::{
        DayCell, Note, Page, SLOTS, Slot, Summary, WEEK, WEEKDAYS, What, date, short, short_usd,
    },
    session::PnlCalendarSession,
    settings::PnlCalendarSettings,
};
use crate::{
    format,
    shell::clock::{self, Clock},
    theme,
    ui::{self, Tone as Reads},
    widgets::{
        TabContext,
        common::accounts::{NONE, Standing, Tone, account_frame},
    },
};

/// What its test ids start with.
const ID: &str = "pnl-calendar";
/// The month's bar: a strip under the accounts', 28 and its line.
const BAR_HEIGHT: f32 = 29.0;
/// A step's cell, as wide as the bar is tall without its line.
const STEP_WIDTH: f32 = 28.0;
/// The summary: a title over a figure, 40 and its line.
const SUMMARY_HEIGHT: f32 = 41.0;
/// The days of the week's titles, 28 and their line.
const TITLE_HEIGHT: f32 = 29.0;
/// The least a week's row is tall: a day's number over its figure, and the
/// row's line.
const WEEK_MIN_HEIGHT: f32 = 41.0;
/// A block's side padding.
pub(super) const PADDING: f32 = 10.0;
/// A summary cell's side padding in a narrow pane.
pub(super) const NARROW_PADDING: f32 = 6.0;
/// At or under this width the summary's titles and figures are written
/// short: above it a fifth of the pane holds `TRADING DAYS` and a figure of
/// eleven characters to the cent.
pub(super) const NARROW: f32 = 520.0;
/// Under this width a day's cell holds six characters of 10pt text and no
/// more (a 320pt pane's are 45 points wide); from it, six of 12pt.
pub(super) const TIGHT: f32 = 432.0;
/// From this width a day's cell holds its figure to the cent.
pub(super) const ROOMY: f32 = 728.0;
/// The longest figure to the cent a roomy cell holds: `-$123,456.78`.
pub(super) const LONGEST: usize = 12;
/// How much of its color the cell of a day of the first depth is tinted
/// with, and how much more each further depth adds.
const TINT: f32 = 0.10;
const TINT_STEP: f32 = 0.07;

/// How much room a day's cell has for its figure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Room {
    /// Six characters of small text, its padding thin.
    Tight,
    /// The figure written short.
    Short,
    /// The figure to the cent.
    Full,
}

impl Room {
    /// The room of a day's cell in a pane `width` wide.
    pub(super) fn of(width: f32) -> Self {
        if width < TIGHT {
            Self::Tight
        } else if width < ROOMY {
            Self::Short
        } else {
            Self::Full
        }
    }

    /// A cell's side padding.
    pub(super) fn padding(self) -> f32 {
        match self {
            Self::Tight => 4.0,
            Self::Short | Self::Full => 8.0,
        }
    }
}

/// The PnL Calendar of `session`, for the accounts its tab's settings name.
pub(super) fn calendar_view(
    session: &Rc<PnlCalendarSession>,
    tab: &TabContext<PnlCalendarSettings>,
) -> View {
    let (page, standing) = (session.page, session.reports.standing);
    // The days are the clock's: the session reckons them at its offset.
    let clock = use_context::<Clock>();
    let offset = session.offset;
    effect(move || {
        let wanted = clock.map_or(0, |clock| clock.get().offset);
        if offset.get_untracked() != wanted {
            offset.set(wanted);
        }
    });
    // Unmeasured counts as wide, so the first frame is not the narrow one.
    let width = signal(f32::INFINITY);
    let narrow = computed(move || width.get() <= NARROW);
    let room = computed(move || Room::of(width.get()));
    // Nothing shows and nothing is coming: the frame says why, alone.
    let absent = computed(move || {
        matches!(
            standing.get(),
            Standing::Unavailable(_) | Standing::Failed(_)
        )
    });
    let whole = view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .on_layout(move |bounds: &Bounds<Points>| width.set(bounds.size.width.0))
        .style_when(move || absent.get(), |s| s.hidden())
        .child(month_bar(session, narrow))
        .child(note_strip(session))
        .child(summary_bar(page, narrow))
        .child(weekdays(room))
        .child(weeks(page, room));
    account_frame(tab, &session.portfolio, standing, "trades", whole)
}

/// A cell of the month's bar that is pressed: it fills the bar's height,
/// and its whole block lights up.
fn bar_cell(id: &str, name: &'static str) -> View {
    view()
        .h_full()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .border_color(theme::BORDER)
        .text_color(theme::TEXT_MUTED)
        .role(AccessibilityRole::Button)
        .label(name)
        .test_id(&format!("{ID}-{id}"))
        .hover(|s| s.bg(theme::PANEL))
        .active(|s| s.bg(theme::BORDER))
        .disabled_style(|s| s.opacity(0.5))
}

/// The month's bar: the steps, the month, the offset its days are
/// reckoned at, and the way back to today's.
fn month_bar(session: &Rc<PnlCalendarSession>, narrow: Memo<bool>) -> View {
    let (page, offset) = (session.page, session.offset);
    let step = |glyph: &'static str, name: &'static str, id: &str, forward: bool| {
        let session = session.clone();
        bar_cell(id, name)
            .w(px(STEP_WIDTH))
            .border_r_1()
            .text_size(px(14.0))
            .disabled(move || {
                let able = page.with(|page| if forward { page.later } else { page.earlier });
                !able
            })
            .on_press(move || session.step(forward))
            .child(text(glyph))
    };
    let month = move || {
        let month = page.with(|page| page.month);
        if narrow.get() {
            month.short()
        } else {
            month.title()
        }
    };
    let zone = move || format!("Days: {}", clock::offset_label(offset.get()));
    let today = {
        let session = session.clone();
        bar_cell("today", "Show today's month")
            .px(px(PADDING))
            .border_l_1()
            .disabled(move || page.with(|page| page.current))
            .on_press(move || session.show_today())
            .child(text("Today"))
    };
    view()
        .test_id(&format!("{ID}-bar"))
        .h(px(BAR_HEIGHT))
        .flex_none()
        .flex_row()
        .bg(theme::SURFACE)
        .border_b_1()
        .border_color(theme::BORDER)
        .text_size(px(11.0))
        .child(step("‹", "Previous month", "previous", false))
        .child(step("›", "Next month", "next", true))
        .child(
            view()
                .h_full()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .px(px(PADDING))
                .child(
                    text(month)
                        .test_id(&format!("{ID}-month"))
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD),
                ),
        )
        .child(
            view()
                .test_id(&format!("{ID}-zone"))
                .h_full()
                .flex_none()
                .flex()
                .items_center()
                .px(px(PADDING))
                .role(AccessibilityRole::Text)
                .tooltip(ui::hint(move || {
                    format!(
                        "A day starts at midnight {}, the clock's time (Settings).",
                        clock::offset_label(offset.get())
                    )
                }))
                .child(
                    text(zone)
                        .number_of_lines(1)
                        .tabular_nums()
                        .text_size(px(10.0))
                        .text_color(theme::TEXT_FAINT),
                ),
        )
        .child(today)
}

/// What is to be said of the month, a strip under its bar: nothing while
/// there is nothing to say. With a month to go to, that is a cell at its
/// far edge.
fn note_strip(session: &Rc<PnlCalendarSession>) -> impl IntoElement + use<> {
    let page = session.page;
    let note = computed(move || page.with(|page| page.note.clone()));
    let session = session.clone();
    dynamic(move || {
        let Note { text: said, jump } = note.get()?;
        let jump = jump.map(|month| {
            let session = session.clone();
            ui::button(format!("{} ›", month.short()), Reads::Normal)
                .flex_none()
                .border_l_1()
                .border_color(theme::BORDER)
                .text_color(theme::ACCENT)
                .label(format!("Show {}", month.title()))
                .test_id(&format!("{ID}-nearest"))
                .on_press(move || session.show(month))
        });
        Some(
            view()
                .test_id(&format!("{ID}-note"))
                .flex_none()
                .flex_row()
                .items_stretch()
                .border_b_1()
                .border_color(theme::BORDER)
                .text_size(px(11.0))
                .text_color(theme::TEXT_MUTED)
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .px(px(PADDING))
                        .py(px(5.0))
                        .role(AccessibilityRole::Text)
                        .child(text(said).line_height(LineHeight::Multiple(1.5))),
                )
                .children(jump),
        )
    })
}

/// One figure of the summary: how it is titled (in full, and in a narrow
/// pane), written, toned and told.
struct Stat {
    id: &'static str,
    title: &'static str,
    brief: &'static str,
    /// The figure, written short when the flag says so.
    figure: fn(&Summary, bool) -> String,
    tone: fn(&Summary) -> Option<Tone>,
    /// The whole of it, for its tooltip and for assistive tech.
    told: fn(&Summary) -> String,
}

/// An amount as the summary writes it: to the cent, or short when asked
/// to or when it would not fit; a dash for none.
fn amount(amount: Option<f64>, brief: bool) -> String {
    let Some(amount) = amount else {
        return NONE.to_owned();
    };
    let whole = format::signed_usd(amount);
    if brief || whole.len() > LONGEST - 1 {
        short_usd(amount)
    } else {
        whole
    }
}

/// A day and what it made: `Mar 13 2025: +$250.00`.
fn day_told(day: Option<(i64, f64)>) -> String {
    day.map_or_else(
        || "No day with trades".to_owned(),
        |(day, net)| format!("{}: {}", date(day), format::signed_usd(net)),
    )
}

/// The summary's figures, in its order.
static STATS: [Stat; 5] = [
    Stat {
        id: "total",
        title: "Month total",
        brief: "Total",
        figure: |summary, brief| amount(summary.total, brief),
        tone: |summary| summary.total.map(Tone::of),
        told: |summary| {
            summary.total.map_or_else(
                || "No trades this month".to_owned(),
                |total| {
                    format!(
                        "{}: what the month's trades closed, less their fees",
                        format::signed_usd(total)
                    )
                },
            )
        },
    },
    Stat {
        id: "win-rate",
        title: "Win rate",
        brief: "Wins",
        figure: |summary, _| {
            summary
                .win_rate()
                .map_or_else(|| NONE.to_owned(), |rate| format!("{:.0}%", rate * 100.0))
        },
        tone: |_| None,
        told: |summary| {
            format!(
                "{} of the {} days that ended up or down ended up",
                summary.wins,
                summary.wins + summary.losses
            )
        },
    },
    Stat {
        id: "best",
        title: "Best day",
        brief: "Best",
        figure: |summary, brief| amount(summary.best.map(|(_, net)| net), brief),
        tone: |summary| summary.best.map(|(_, net)| Tone::of(net)),
        told: |summary| day_told(summary.best),
    },
    Stat {
        id: "worst",
        title: "Worst day",
        brief: "Worst",
        figure: |summary, brief| amount(summary.worst.map(|(_, net)| net), brief),
        tone: |summary| summary.worst.map(|(_, net)| Tone::of(net)),
        told: |summary| day_told(summary.worst),
    },
    Stat {
        id: "days",
        title: "Trading days",
        brief: "Days",
        figure: |summary, _| summary.trading_days.to_string(),
        tone: |_| None,
        told: |summary| match summary.trading_days {
            1 => "1 day with trades".to_owned(),
            days => format!("{days} days with trades"),
        },
    },
];

/// What the month comes to: five equal cells, a title over a figure each.
fn summary_bar(page: Signal<Page>, narrow: Memo<bool>) -> View {
    let summary = computed(move || page.with(|page| page.summary.clone()));
    let cells = STATS.iter().enumerate().map(|(at, stat)| {
        let told = move || summary.with(stat.told);
        let cell = view()
            .test_id(&format!("{ID}-{}", stat.id))
            .h_full()
            .flex_1()
            .min_w(px(0.0))
            .flex_col()
            .justify_center()
            .gap(px(2.0))
            .px(move || {
                px(if narrow.get() {
                    NARROW_PADDING
                } else {
                    PADDING
                })
            })
            .border_color(theme::BORDER)
            .role(AccessibilityRole::Text)
            .label(move || format!("{}: {}", stat.title, told()))
            .tooltip(ui::hint(told))
            .child(
                text(move || {
                    if narrow.get() {
                        stat.brief.to_owned()
                    } else {
                        stat.title.to_owned()
                    }
                })
                .number_of_lines(1)
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .letter_spacing(px(0.8))
                .uppercase()
                .text_color(theme::TEXT_FAINT),
            )
            .child(
                text(move || summary.with(|summary| (stat.figure)(summary, narrow.get())))
                    .number_of_lines(1)
                    .tabular_nums()
                    .select_text()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(move || Tone::color(summary.with(stat.tone))),
            );
        if at + 1 < STATS.len() {
            cell.border_r_1()
        } else {
            cell
        }
    });
    view()
        .test_id(&format!("{ID}-summary"))
        .selectable(true)
        .h(px(SUMMARY_HEIGHT))
        .flex_none()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .children(cells.collect::<Vec<_>>())
}

/// A slot's block in its row: one of seven that share the width, each but
/// the last with the line between it and the next.
fn column(at: usize) -> View {
    let cell = view()
        .h_full()
        .flex_1()
        .min_w(px(0.0))
        .border_color(theme::BORDER);
    if at % WEEK + 1 < WEEK {
        cell.border_r_1()
    } else {
        cell
    }
}

/// The days of the week over their columns, which stay while the weeks
/// scroll.
fn weekdays(room: Memo<Room>) -> View {
    let titles = WEEKDAYS.iter().enumerate().map(|(at, name)| {
        column(at)
            .flex()
            .items_center()
            .px(move || px(room.get().padding()))
            .child(
                text(*name)
                    .number_of_lines(1)
                    .text_size(px(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .letter_spacing(px(0.8))
                    .uppercase()
                    .text_color(theme::TEXT_FAINT),
            )
    });
    view()
        .test_id(&format!("{ID}-weekdays"))
        .h(px(TITLE_HEIGHT))
        .flex_none()
        .flex_row()
        .bg(theme::SURFACE)
        .border_b_1()
        .border_color(theme::BORDER)
        .children(titles.collect::<Vec<_>>())
}

/// The month's weeks, a row each: they share the room under the titles,
/// and scroll in a pane too short for them.
fn weeks(page: Signal<Page>, room: Memo<Room>) -> View {
    let height = signal(0.0_f32);
    let used = computed(move || page.with(|page| page.weeks));
    let rows = (0..SLOTS / WEEK).map(|week| {
        view()
            .w_full()
            .flex_1()
            .min_h(px(WEEK_MIN_HEIGHT))
            .flex_row()
            .border_b_1()
            .border_color(theme::BORDER)
            .style_when(move || week >= used.get(), |s| s.hidden())
            .children(
                (0..WEEK)
                    .map(|at| slot(page, week * WEEK + at, room))
                    .collect::<Vec<_>>(),
            )
    });
    let grid = view()
        .test_id(&format!("{ID}-grid"))
        .w_full()
        .flex_col()
        .h(move || px(height.get().max(used.get() as f32 * WEEK_MIN_HEIGHT)))
        .children(rows.collect::<Vec<_>>());
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .on_layout(move |bounds: &Bounds<Points>| height.set(bounds.size.height.0))
        .child(scroll().absolute().inset_0().child(grid))
}

/// The color a slot's block is filled with: the bars' surface where the
/// month has no day, a tint of what a day made, deeper the more it was,
/// and nothing else.
fn fill(slot: Slot) -> AdaptiveColor {
    match slot {
        Slot::Blank => theme::SURFACE.get(),
        Slot::Day(DayCell {
            what: What::Traded { tone, shade, .. },
            ..
        }) if shade > 0 => {
            let role = match tone {
                Tone::Gain => theme::POSITIVE,
                Tone::Loss => theme::NEGATIVE,
                Tone::Flat => return AdaptiveColor::TRANSPARENT,
            };
            role.opacity(TINT + TINT_STEP * f32::from(shade - 1)).get()
        }
        Slot::Day(_) => AdaptiveColor::TRANSPARENT,
    }
}

/// The slot `at` of the page: its block, and its day when it has one. The
/// day is made again only when what it shows changes.
fn slot(page: Signal<Page>, at: usize, room: Memo<Room>) -> View {
    let held =
        computed(move || page.with(|page| page.slots.get(at).copied().unwrap_or(Slot::Blank)));
    column(at)
        .test_id(&format!("{ID}-slot-{at}"))
        .bg(move || fill(held.get()))
        .child(dynamic(move || match held.get() {
            Slot::Blank => None,
            Slot::Day(day) => Some(day_view(day, room.get())),
        }))
}

/// What a day says in whole: its date, what it made and of how many
/// trades, what they closed and what they paid.
pub(super) fn told(day: &DayCell) -> String {
    let date = date(day.day);
    match day.what {
        What::Ahead => date,
        What::Unreported => format!("{date}: not reported"),
        What::Quiet => format!("{date}: no trades"),
        What::Traded { pnl, .. } => {
            let trades = match pnl.trades {
                1 => "1 trade".to_owned(),
                trades => format!("{trades} trades"),
            };
            let left_out = match pnl.other_fees {
                0 => String::new(),
                1 => "; 1 fee paid in another asset is not counted".to_owned(),
                fees => format!("; {fees} fees paid in other assets are not counted"),
            };
            format!(
                "{date}: {} from {trades} (closed {}, fees {}{left_out})",
                format::signed_usd(pnl.net()),
                format::signed_usd(pnl.closed),
                format::usd(pnl.fees),
            )
        }
    }
}

/// A day in its slot: its number at the top, and what it made at the
/// bottom, as long as the cell has `room` for.
fn day_view(day: DayCell, room: Room) -> View {
    let number = text(day.number.to_string())
        .number_of_lines(1)
        .tabular_nums()
        .text_size(px(10.0));
    let number = match (day.today, day.what) {
        (true, _) => number
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::ACCENT),
        (false, What::Ahead | What::Unreported) => number.text_color(theme::TEXT_FAINT),
        (false, _) => number.text_color(theme::TEXT_MUTED),
    };
    let whole = told(&day);
    let cell = view()
        .test_id(&format!("{ID}-day-{}", day.number))
        .size_full()
        .flex_col()
        .justify_between()
        .overflow_hidden()
        .px(px(room.padding()))
        .py(px(4.0))
        .role(AccessibilityRole::Text)
        .label(whole.clone())
        .child(number);
    // What it made, at the cell's far edge as a table's figures are.
    let figure = |written: String| {
        view().flex_row().justify_end().child(
            text(written)
                .number_of_lines(1)
                .tabular_nums()
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(match room {
                    Room::Tight => 10.0,
                    Room::Short | Room::Full => 12.0,
                })),
        )
    };
    match day.what {
        What::Traded { pnl, tone, .. } => {
            let net = pnl.net();
            let to_the_cent = format::signed_usd(net);
            let written = if room == Room::Full && to_the_cent.len() <= LONGEST {
                to_the_cent
            } else {
                short(net)
            };
            cell.tooltip(ui::hint(move || whole.clone()))
                .child(figure(written).text_color(move || Tone::color(Some(tone))))
        }
        What::Unreported => cell
            .tooltip(ui::hint(move || whole.clone()))
            .child(figure(NONE.to_owned()).text_color(theme::TEXT_FAINT)),
        What::Ahead | What::Quiet => cell,
    }
}
