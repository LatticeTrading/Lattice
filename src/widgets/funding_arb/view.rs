//! The Funding Arb Finder's view: what could not be read in strips at the
//! top, then the table (a row per base asset, the best net first, titles
//! that stay at the top while the rows scroll), and under it the picked
//! pair's two markets and what the net is net of.
//!
//! - The table is one grid, so a column is as wide as its widest cell and
//!   the titles line up with the rows; a pane narrower than the columns
//!   scrolls sideways, and one shorter than the rows scrolls down under
//!   the titles (the Funding Rates' table, whose rates these are).
//! - A leg's rate is written and colored as the Funding Rates writes its
//!   1Y column ([`Rate::of`]); a stale one is dimmed.
//! - Pressing a row picks its asset (pressing it again lets it go): the
//!   row is tinted, and the strip under the table names its two markets as
//!   the market directory lists them. A market sent to the widget's link
//!   color picks its asset's row the same way.
//!
//! The press ([`cell`]'s `pick`) is where a picked pair's markets would go
//! on to the widgets linked to the widget's color, once the host offers a
//! way: the strip already finds both ([`Arb::market`]).

use std::rc::Rc;

use nsh_core::{LineHeight, prelude::*};

use super::{
    calc::{Leg, Opportunity},
    session::{Arb, Board, MAX_ROWS, Status},
    settings::FundingArbSettings,
};
use crate::{
    data::ferris::MarketSelection,
    exchanges, format,
    theme::{self, Role},
    ui,
    widgets::{
        TabContext,
        common::{LogoStyle, Shared, exchange_logo, tag_text},
        funding_rates::session::{Rate, Sign},
    },
};

/// A title's height: 18pt of text, 7pt above and below, and its border.
const TITLE_HEIGHT: f32 = 33.0;
/// A row's height.
const ROW_HEIGHT: f32 = 33.0;
/// A cell's side padding.
const CELL_PADDING: f32 = 8.0;
/// The gap between the parts of a cell.
const CELL_GAP: f32 = 6.0;
/// The table's text size, a tag's, and a payment interval's.
const TEXT_SIZE: f32 = 12.0;
const TAG_SIZE: f32 = 9.0;
const INTERVAL_SIZE: f32 = 10.0;
/// How wide a character of the app's face (IBM Plex Mono) is, per point of
/// text size.
const ADVANCE: f32 = 0.6;
/// What a cell with nothing to show reads.
pub(super) const NONE: &str = "—";
/// How the table draws exchange logos.
const LOGO: LogoStyle = LogoStyle {
    size: 14.0,
    color: theme::TEXT,
    initials_size: 7.0,
    boxed: true,
};

/// A side of a pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    Long,
    Short,
}

impl Side {
    fn of(self, row: &Opportunity) -> &Leg {
        match self {
            Self::Long => &row.long,
            Self::Short => &row.short,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Long => "Long",
            Self::Short => "Short",
        }
    }
}

/// A column of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Column {
    Asset,
    Venue(Side),
    Rate(Side),
    Spread,
    Net,
    Gap,
}

impl Column {
    /// Every column, in the table's order.
    const ALL: [Self; 8] = [
        Self::Asset,
        Self::Venue(Side::Long),
        Self::Rate(Side::Long),
        Self::Venue(Side::Short),
        Self::Rate(Side::Short),
        Self::Spread,
        Self::Net,
        Self::Gap,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Asset => "Asset",
            Self::Venue(Side::Long) => "Long on",
            Self::Rate(Side::Long) => "Long APR",
            Self::Venue(Side::Short) => "Short on",
            Self::Rate(Side::Short) => "Short APR",
            Self::Spread => "Spread APR",
            Self::Net => "Net APR",
            Self::Gap => "Mark gap (bps)",
        }
    }

    /// What its title says on hover.
    fn hint(self) -> &'static str {
        match self {
            Self::Asset => "The base asset, and how many exchanges list its perpetual",
            Self::Venue(Side::Long) => {
                "The exchange with the lowest funding: where a long pays least"
            }
            Self::Venue(Side::Short) => {
                "The exchange with the highest funding: where a short earns most"
            }
            Self::Rate(_) => {
                "API-supplied annualized funding rate (simple APR, not compounded APY), and how \
                 often it is paid"
            }
            Self::Spread => "The short leg's APR less the long leg's",
            Self::Net => "The spread less the fee, spread over the holding period",
            Self::Gap => {
                "The short exchange's mark price over the long exchange's, in basis points"
            }
        }
    }

    /// How wide `row`'s cell of it is, padding included: worked out from
    /// its text, which is exact enough in the app's monospace face.
    fn cell_width(self, row: &Opportunity) -> f32 {
        let text = |text: &str, size: f32| text.chars().count() as f32 * size * ADVANCE;
        // A tag's letters are spaced 0.4pt apart.
        let tag = |tag: &str| tag.chars().count() as f32 * (TAG_SIZE * ADVANCE + 0.4);
        let content = match self {
            Self::Asset => text(&row.asset, TEXT_SIZE) + CELL_GAP + tag(&venues_text(row.venues)),
            Self::Venue(side) => {
                let leg = side.of(row);
                LOGO.size
                    + 2.0 * CELL_GAP
                    + text(exchanges::display_name(&leg.exchange), TEXT_SIZE)
                    + tag(&leg.symbol)
            }
            Self::Rate(side) => {
                let leg = side.of(row);
                text(&Rate::of(&leg.annualized).text, TEXT_SIZE)
                    + CELL_GAP
                    + text(&leg.interval, INTERVAL_SIZE)
            }
            Self::Spread => text(&spread_text(row.spread), TEXT_SIZE),
            Self::Net => text(&net_text(row.net), TEXT_SIZE),
            Self::Gap => text(&gap_text(row.gap_bps), TEXT_SIZE),
        };
        2.0 * CELL_PADDING + content
    }

    /// Its content's width: its widest cell's, or its title's.
    fn width(self, rows: &[Opportunity]) -> f32 {
        let title = 2.0 * CELL_PADDING + self.title().chars().count() as f32 * TEXT_SIZE * ADVANCE;
        rows.iter()
            .map(|row| self.cell_width(row))
            .fold(title, f32::max)
    }
}

/// The grid's columns: each at least as wide as its content, sharing the
/// room left over in proportion to it (as a browser lays an auto table out,
/// and as the Funding Rates' table does), so the table is no wider than
/// its pane while its content fits.
fn tracks(rows: &[Opportunity]) -> String {
    Column::ALL
        .iter()
        .map(|column| format!("minmax(max-content,{:.1}fr)", column.width(rows)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// `3x`: how many exchanges list an asset.
fn venues_text(venues: usize) -> String {
    format!("{venues}x")
}

/// `32.85%`: a spread, to two decimals.
pub(super) fn spread_text(spread: f64) -> String {
    format!("{}%", format::grouped(spread, 2))
}

/// `+30.42%`: a net spread, signed, to two decimals.
pub(super) fn net_text(net: f64) -> String {
    format::signed_percent(net / 100.0)
}

/// `+50.0`: a mark gap in basis points, signed, to one decimal.
pub(super) fn gap_text(gap: Option<f64>) -> String {
    gap.map_or_else(|| NONE.to_owned(), |gap| format!("{gap:+.1}"))
}

/// What the strip under the table says the net is net of.
pub(super) fn cost_text(settings: &FundingArbSettings) -> String {
    let cost = settings.cost();
    format!(
        "Net of {} bps over {} {} ({}% a year)",
        cost.fee_bps,
        cost.hold_days,
        if cost.hold_days == 1 { "day" } else { "days" },
        format::grouped(cost.annualized(), 2)
    )
}

pub(super) fn arb_view(arb: &Rc<Arb>, tab: &TabContext<FundingArbSettings>) -> View {
    let saved = tab.settings;
    let (status, board) = (arb.status, arb.board);

    let loading = note(move || {
        (status.get() == Status::Loading).then(|| "Loading funding rates…".to_owned())
    });
    let failed = warning(move || match status.get() {
        Status::Failed(message) => Some(message),
        _ => None,
    });
    let unsupported = note(move || {
        (status.get() == Status::Unsupported)
            .then(|| "No exchange reports funding statistics for its perpetuals.".to_owned())
    })
    .test_id("funding-arb-unsupported");
    let too_few = note(move || {
        (status.get() == Status::TooFew).then(|| {
            "A funding spread needs two exchanges: take more in from the settings.".to_owned()
        })
    })
    .test_id("funding-arb-too-few");
    let errors = warning(move || {
        if status.get() != Status::Ready {
            return None;
        }
        board.with(|board| (!board.0.messages.is_empty()).then(|| board.0.messages.join("\n")))
    });
    // Why the table has no row, while it could have one.
    let filtered = computed(move || saved.with(|settings| !settings.assets().is_empty()));
    let empty = note(move || {
        if status.get() != Status::Ready {
            return None;
        }
        board.with(|board| {
            let board = &board.0;
            if !board.rows.is_empty() {
                None
            } else if board.waiting {
                Some("Waiting for funding statistics…".to_owned())
            } else if board.legs == 0 {
                Some("No perpetual has a usable annualized funding rate.".to_owned())
            } else if filtered.get() {
                Some("None of the assets shown is listed on two exchanges.".to_owned())
            } else {
                Some("No asset is listed on two exchanges.".to_owned())
            }
        })
    })
    .test_id("funding-arb-empty");

    let titled = computed(move || {
        status.get() == Status::Ready && board.with(|board| !board.0.rows.is_empty())
    });
    let table = {
        let (arb, tab) = (arb.clone(), tab.clone());
        dynamic(move || titled.get().then(|| table(&arb, &tab)))
    };

    // The pane's room, which the table fills (and scrolls past sideways).
    let viewport = signal(Size::new(px(0.0), px(0.0)));
    let content = view()
        .flex_col()
        .child(loading)
        .child(failed)
        .child(unsupported)
        .child(too_few)
        .child(errors)
        .child(empty)
        .child(table);
    let body = view()
        .flex_none()
        .min_w(move || px(viewport.get().width.0))
        .h(move || px(viewport.get().height.0))
        .child(scroll().size_full().child(content));
    let area = view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .on_layout(move |bounds: &Bounds<Points>| viewport.set(bounds.size))
        .child(scroll().horizontal().absolute().inset_0().child(body));

    view()
        .test_id("funding-arb")
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .overflow_hidden()
        .bg(theme::BACKGROUND)
        .text_color(theme::TEXT)
        .text_size(px(TEXT_SIZE))
        .child(area)
        .child(picked(arb, tab))
        .child(footer(board, saved))
}

/// A strip saying `content` in small muted text, with a line under it;
/// hidden while there is nothing to say.
fn note(content: impl Fn() -> Option<String> + 'static) -> View {
    let content = computed(content);
    view()
        .flex_none()
        .px(px(CELL_PADDING))
        .py(px(5.0))
        .border_b_1()
        .border_color(theme::BORDER)
        .text_size(px(11.0))
        .text_color(theme::TEXT_MUTED)
        .role(AccessibilityRole::Text)
        .style_when(move || content.with(Option::is_none), |s| s.hidden())
        .child(
            text(move || content.get().unwrap_or_default()).line_height(LineHeight::Multiple(1.5)),
        )
}

/// A [`note`] that warns: the warning color, on a tint of it, behind a
/// thick left edge.
fn warning(content: impl Fn() -> Option<String> + 'static) -> View {
    note(content)
        .border_l(px(3.0))
        .border_l_color(theme::WARNING)
        .bg(theme::WARNING.opacity(0.1))
        .text_color(theme::WARNING)
}

/// The table: the titles, then a row per pair.
fn table(arb: &Rc<Arb>, tab: &TabContext<FundingArbSettings>) -> View {
    let board = arb.board;
    let last = Column::ALL.len() - 1;
    let titles = Column::ALL
        .iter()
        .enumerate()
        .map(|(at, column)| title(*column, at == last));
    let lines = {
        let tab = tab.clone();
        each(
            move || board.with(|board| board.0.rows.clone()),
            Opportunity::key,
            move |row, _| {
                Column::ALL
                    .iter()
                    .enumerate()
                    .map(|(at, column)| cell(*column, at == last, row, &tab))
                    .collect::<Vec<_>>()
            },
        )
    };
    let template = computed(move || board.with(|board| tracks(&board.0.rows)));
    view()
        .test_id("funding-arb-table")
        .w_full()
        .grid()
        .grid_template_columns(move || template.get())
        .children(titles)
        .child(lines)
}

/// What every cell of the table is: as high as its row, its content in the
/// middle of its height, a line under it and, unless it is the last of its
/// row, one at its right.
fn boxed(height: f32, last: bool) -> View {
    let cell = view()
        .h(px(height))
        .flex()
        .items_center()
        .px(px(CELL_PADDING))
        .border_b_1()
        .border_color(theme::BORDER);
    if last { cell } else { cell.border_r_1() }
}

/// A column's title, which stays at the top while the rows scroll.
fn title(column: Column, last: bool) -> View {
    let name = text(column.title())
        .number_of_lines(1)
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::TEXT_FAINT);
    boxed(TITLE_HEIGHT, last)
        .sticky()
        .top(px(0.0))
        .z_index(1)
        .bg(theme::SURFACE)
        .test_id(&format!("funding-arb-title-{}", column.title()))
        .tooltip(ui::hint(move || column.hint().to_owned()))
        .child(name)
}

/// The role a rate of `sign` is written in (the Funding Rates' colors).
fn rate_role(sign: Sign) -> Role {
    match sign {
        Sign::Positive => theme::POSITIVE,
        Sign::Negative => theme::NEGATIVE,
        Sign::Zero => theme::TEXT,
    }
}

/// `row`'s cell of `column`. A row keeps its asset and its two markets for
/// as long as it is that row ([`Opportunity::key`]); its figures follow it.
fn cell(
    column: Column,
    last: bool,
    row: ReadSignal<Opportunity>,
    tab: &TabContext<FundingArbSettings>,
) -> View {
    let saved = tab.settings;
    let asset = row.with_untracked(|row| row.asset.clone());
    let is_picked = {
        let asset = asset.clone();
        computed(move || saved.with(|settings| settings.selected() == Some(asset.as_str())))
    };
    let pick = {
        let (tab, asset) = (tab.clone(), asset.clone());
        move || {
            let settings = saved.get_untracked();
            let next = (settings.selected() != Some(asset.as_str())).then_some(asset.as_str());
            tab.save(&settings.with_selected(next));
        }
    };
    let cell = boxed(ROW_HEIGHT, last)
        .hover(|s| s.bg(theme::ACCENT.opacity(0.06)))
        .style_when(
            move || is_picked.get(),
            |s| s.bg(theme::ACCENT.opacity(0.14)),
        )
        .on_press(pick);
    let figure = |content: Text| content.number_of_lines(1).tabular_nums();
    match column {
        Column::Asset => {
            let (long, short) = row.with_untracked(|row| {
                (
                    exchanges::display_name(&row.long.exchange).to_owned(),
                    exchanges::display_name(&row.short.exchange).to_owned(),
                )
            });
            cell.gap(px(CELL_GAP))
                .role(AccessibilityRole::Button)
                .label(format!("Pick {asset}: long on {long}, short on {short}"))
                .test_id(&format!("funding-arb-row-{asset}"))
                .child(
                    text(asset)
                        .number_of_lines(1)
                        .font_weight(FontWeight::MEDIUM),
                )
                .child(
                    tag_text(text(move || row.with(|row| venues_text(row.venues))))
                        .text_color(theme::TEXT_FAINT),
                )
        }
        Column::Venue(side) => {
            let (exchange, symbol) = row
                .with_untracked(|row| (side.of(row).exchange.clone(), side.of(row).symbol.clone()));
            cell.gap(px(CELL_GAP))
                .child(exchange_logo(&exchange, LOGO))
                .child(text(exchanges::display_name(&exchange).to_owned()).number_of_lines(1))
                .child(tag_text(text(symbol)).text_color(theme::TEXT_FAINT))
        }
        Column::Rate(side) => {
            let rate = computed(move || row.with(|row| Rate::of(&side.of(row).annualized)));
            cell.gap(px(CELL_GAP))
                .style_when(
                    move || row.with(|row| side.of(row).stale),
                    |s| s.opacity(0.55),
                )
                .child(
                    figure(text(move || rate.with(|rate| rate.text.clone())))
                        .select_text()
                        .text_color(move || rate_role(rate.with(|rate| rate.sign)).get()),
                )
                .child(
                    figure(text(move || row.with(|row| side.of(row).interval.clone())))
                        .text_size(px(INTERVAL_SIZE))
                        .text_color(theme::TEXT_FAINT),
                )
        }
        Column::Spread => {
            cell.child(figure(text(move || row.with(|row| spread_text(row.spread)))).select_text())
        }
        Column::Net => cell.child(
            figure(text(move || row.with(|row| net_text(row.net))))
                .select_text()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || {
                    if row.with(|row| row.net > 0.0) {
                        theme::POSITIVE.get()
                    } else {
                        theme::NEGATIVE.get()
                    }
                }),
        ),
        Column::Gap => cell.child(
            figure(text(move || row.with(|row| gap_text(row.gap_bps))))
                .select_text()
                .text_color(theme::TEXT_MUTED),
        ),
    }
}

/// The strip under the table for the picked asset: its two markets, a line
/// each, or that it has no pair; hidden while no asset is picked.
fn picked(arb: &Rc<Arb>, tab: &TabContext<FundingArbSettings>) -> impl IntoElement {
    let (saved, board) = (tab.settings, arb.board);
    let asset = computed(move || saved.with(|settings| settings.selected().map(str::to_owned)));
    let pair = computed(move || board.with(|board| board.0.selected.clone()));
    let (arb, tab) = (arb.clone(), tab.clone());
    dynamic(move || {
        let asset = asset.get()?;
        let clear = {
            let tab = tab.clone();
            ui::button("×", ui::Tone::Quiet)
                .flex_none()
                .label("Clear the picked asset")
                .test_id("funding-arb-clear")
                .on_press(move || tab.save(&saved.get_untracked().with_selected(None)))
        };
        let lines = match pair.get() {
            Some(pair) => {
                let long = arb.market(&pair.long);
                let short = arb.market(&pair.short);
                view()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex_col()
                    .child(leg_line(Side::Long, &pair.long, long.as_deref()))
                    .child(leg_line(Side::Short, &pair.short, short.as_deref()))
            }
            None => view()
                .flex_1()
                .min_w(px(0.0))
                .px(px(CELL_PADDING))
                .py(px(5.0))
                .child(
                    text(format!(
                        "{asset}: no funding spread between the exchanges taken in."
                    ))
                    .text_size(px(11.0))
                    .text_color(theme::TEXT_MUTED),
                ),
        };
        Some(
            view()
                .test_id("funding-arb-picked")
                .flex_none()
                .flex_row()
                .items_center()
                .border_t_1()
                .border_color(theme::BORDER)
                .bg(theme::SURFACE)
                .child(lines)
                .child(clear),
        )
    })
}

/// One leg of the picked pair: its side, its exchange, its market and its
/// tags as the directory lists it, its rate and its mark price.
fn leg_line(side: Side, leg: &Leg, market: Option<&MarketSelection>) -> View {
    let exchange = exchanges::display_name(&leg.exchange).to_owned();
    let rate = Rate::of(&leg.annualized);
    let sign = rate.sign;
    let mark = leg.mark.map_or_else(
        || "no mark price".to_owned(),
        |mark| format!("mark {}", format::price_text(mark)),
    );
    let tags = market.map(MarketSelection::tags).unwrap_or_default();
    view()
        .h(px(24.0))
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(CELL_PADDING))
        .text_size(px(11.0))
        .label(format!("{} {exchange} {}", side.label(), leg.symbol))
        .child(
            tag_text(text(side.label()))
                .w(px(34.0))
                .flex_none()
                .text_color(match side {
                    Side::Long => theme::POSITIVE,
                    Side::Short => theme::NEGATIVE,
                }),
        )
        .child(exchange_logo(&leg.exchange, LOGO))
        .child(text(exchange).number_of_lines(1))
        .child(text(leg.symbol.clone()).number_of_lines(1))
        .child(tag_text(text(tags)).text_color(theme::TEXT_FAINT))
        .child(
            text(rate.text)
                .number_of_lines(1)
                .tabular_nums()
                .text_color(rate_role(sign)),
        )
        .child(
            text(format!("{} · {mark}", leg.interval))
                .number_of_lines(1)
                .truncate()
                .text_color(theme::TEXT_MUTED),
        )
}

/// The last strip: what the net is net of, and how many pairs the table
/// leaves out.
fn footer(board: Signal<Shared<Board>>, saved: Memo<FundingArbSettings>) -> View {
    let more = computed(move || board.with(|board| board.0.more));
    view()
        .flex_none()
        .px(px(CELL_PADDING))
        .py(px(4.0))
        .border_t_1()
        .border_color(theme::BORDER)
        .text_size(px(10.0))
        .text_color(theme::TEXT_FAINT)
        .role(AccessibilityRole::Text)
        .test_id("funding-arb-cost")
        .child(
            text(move || {
                let cost = saved.with(cost_text);
                match more.get() {
                    0 => cost,
                    more => format!("{cost} · the best {MAX_ROWS} shown, {more} more left out"),
                }
            })
            .number_of_lines(1),
        )
}
