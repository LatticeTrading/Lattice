//! The Funding Arb Finder's view: what could not be read in strips at the
//! top, then the table (a row per base asset, the best net first, titles
//! that stay at the top while the rows scroll), and under it the picked
//! pair's two markets, what the net is net of and how many pairs the
//! settings leave out.
//!
//! - The table ([`fitted`](crate::widgets::common::table::fitted)) makes only
//!   the rows near the ones in view; a column is as wide as its widest cell
//!   in any row, and the titles line up with the rows. A pane narrower than
//!   the columns scrolls sideways, and one shorter than the rows scrolls
//!   down under the titles and what could not be read.
//! - A leg's rate is written and colored as the Funding Rates writes its
//!   1Y column ([`Rate::of`]); a stale one is dimmed.
//! - A cost says what it leaves out: `20.0+` is the fees alone, `20.0 …` the
//!   same while the books are being read, and its tooltip adds the parts up to
//!   it ([`cost_hint`]).
//! - A title dragged onto another moves its column, and so does Shift with an
//!   arrow on it ([`columns`](crate::widgets::common::table::columns)).
//! - Pressing a row picks its asset (pressing it again lets it go): the
//!   row is tinted, and the strip under the table names its two markets as
//!   the market directory lists them. The press sends the pair's market to
//!   the link color: the leg's whose cell or line was pressed, else the long
//!   one's, and a leg's cell keeps the row picked. A market sent to the widget's link
//!   color picks its asset's row the same way.

use std::rc::Rc;

use nsh_core::{LineHeight, prelude::*};

use super::{
    calc::{Cost, Fee, Fees, Leg, Net, Opportunity, Slip, Total, Window},
    record::{DAYS, Record},
    session::{Arb, Board, MAX_ROWS, Status},
    settings::{ARRANGING, Column, FundingArbSettings, Side},
};
use crate::{
    data::ferris::{
        MarketSelection,
        coin::{Key, is_name_of},
    },
    exchanges, format,
    theme::{self, Role},
    ui,
    widgets::{
        TabContext,
        common::{
            Ground, LogoStyle, Shared, aimed,
            choice::Choice,
            exchange_logo,
            figures::Sign as FigureSign,
            sends,
            table::{
                columns::HOW_TO_MOVE,
                fitted::{Columns, Fitted, Moved},
            },
            tag_text,
        },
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
/// What stands for what is on its way.
const WAITING: &str = "…";
/// The tag of a leg that is the coin itself.
const SPOT: &str = "SPOT";
/// How the table draws exchange logos.
const LOGO: LogoStyle = LogoStyle {
    size: 14.0,
    color: theme::TEXT,
    initials_size: 7.0,
    boxed: true,
};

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

impl Column {
    /// The leg it is a figure of; none for one of the whole pair.
    const fn leg(self) -> Option<Side> {
        match self {
            Self::Venue(side) | Self::Rate(side) => Some(side),
            _ => None,
        }
    }

    /// What its title says on hover.
    fn hint(self) -> &'static str {
        match self {
            Self::Asset => "The base asset, and how many exchanges list it",
            Self::Venue(Side::Long) => {
                "Where to be long: of the exchanges, the two that leave the most once fees are \
                 paid. SPOT is the coin itself, where it is cheapest with its fee, or on the short \
                 leg's exchange when that is within 5 bps"
            }
            Self::Venue(Side::Short) => {
                "Where to be short: of the exchanges, the two that leave the most once fees are paid"
            }
            Self::Rate(_) => {
                "API-supplied annualized funding rate (simple APR, not compounded APY), and how \
                 often it is paid"
            }
            Self::Spread => "The short leg's APR less the long leg's",
            Self::Cost => {
                "Opening and closing both legs, in basis points of one: taker fees, and slippage \
                 at the size in the settings. + is the fees alone: only the books of the \
                 best pairs are read. Too thin is a leg whose book the size does not fit in, or that \
                 loses over 200 bps to it"
            }
            Self::Net => {
                "The spread less the cost, spread over the holding period. ≤ is before slippage: \
                 the pair pays no more than this. It takes today's rates for the whole period, and \
                 the gap between the two marks isn't in it"
            }
            Self::Paid(_) => {
                "What the pair really paid over these days, before costs, in percent of one leg: \
                 the short leg's settled rates added up, less the long leg's"
            }
            Self::Gap => {
                "The short exchange's mark price over the long exchange's (a spot market's own \
                 price), in basis points"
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
            Self::Asset => {
                let key = Key::read(&row.asset);
                let apart = key.apart.map_or(0.0, |apart| CELL_GAP + tag(apart));
                text(key.ticker, TEXT_SIZE) + apart + CELL_GAP + tag(&venues_text(row.venues))
            }
            Self::Venue(side) => {
                let leg = side.of(row);
                LOGO.size
                    + 2.0 * CELL_GAP
                    + text(exchanges::display_name(&leg.exchange), TEXT_SIZE)
                    + tag(&leg.symbol)
                    + if leg.is_spot() {
                        CELL_GAP + tag(SPOT)
                    } else {
                        0.0
                    }
            }
            Self::Rate(side) => {
                let leg = side.of(row);
                text(&rate_of(leg).text, TEXT_SIZE) + CELL_GAP + text(&leg.interval, INTERVAL_SIZE)
            }
            Self::Spread => text(&spread_text(row.spread), TEXT_SIZE),
            Self::Cost => text(&cost_text(&row.cost), TEXT_SIZE),
            Self::Net => text(&net_text(row.net), TEXT_SIZE),
            Self::Paid(window) => text(&paid_text(row.paid[window as usize]), TEXT_SIZE),
            Self::Gap => text(&gap_text(row.gap_bps), TEXT_SIZE),
        };
        2.0 * CELL_PADDING + content
    }

    /// Its content's width: its widest cell's, or its title's.
    fn width(self, rows: &[Opportunity]) -> f32 {
        let title = 2.0 * CELL_PADDING + self.label().chars().count() as f32 * TEXT_SIZE * ADVANCE;
        rows.iter()
            .map(|row| self.cell_width(row))
            .fold(title, f32::max)
    }
}

/// The grid's columns: each at least as wide as its content, sharing the
/// room left over in proportion to it (as a browser lays an auto table out,
/// and as the Funding Rates' table does), so the table is no wider than
/// its pane while its content fits.
fn tracks(columns: &[Column], rows: &[Opportunity]) -> String {
    columns
        .iter()
        .map(|column| format!("minmax(max-content,{:.1}fr)", column.width(rows)))
        .collect::<Vec<_>>()
        .join(" ")
}

/// `leg`'s funding a year, a dash for spot, which pays none.
fn rate_of(leg: &Leg) -> Rate {
    leg.annualized.as_ref().map_or_else(
        || Rate {
            text: NONE.to_owned(),
            sign: Sign::Zero,
        },
        Rate::of,
    )
}

/// What a leg is on, for people: its exchange, and that it is spot.
fn place_of(leg: &Leg) -> String {
    let exchange = exchanges::display_name(&leg.exchange);
    if leg.is_spot() {
        format!("{exchange} spot")
    } else {
        exchange.to_owned()
    }
}

/// `3x`: how many exchanges list an asset.
fn venues_text(venues: usize) -> String {
    format!("{venues}x")
}

/// `32.85%`: a spread, to two decimals.
pub(super) fn spread_text(spread: f64) -> String {
    format!("{}%", format::grouped(spread, 2))
}

/// `+30.42%`: a net spread, signed, to two decimals; `≤ +30.42%` while it
/// leaves something out.
pub(super) fn net_text(net: Net) -> String {
    match net {
        Net::Of(net) => format::signed_percent(net / 100.0),
        Net::AtMost(net) => format!("≤ {}", format::signed_percent(net / 100.0)),
        Net::Loading => WAITING.to_owned(),
        Net::Unknown => NONE.to_owned(),
    }
}

/// `+1.07%`: what a pair paid, in percent of one leg, to two decimals.
pub(super) fn paid_text(paid: Option<f64>) -> String {
    paid.map_or_else(
        || NONE.to_owned(),
        |paid| format::signed_percent(paid / 100.0),
    )
}

/// What the strip says of the days of the pair `row` picked: how many paid,
/// the worst, and how long it takes to pay its cost at what it paid over the
/// last seven.
pub(super) fn record_text(record: &Record, row: &Opportunity) -> String {
    let days = match record {
        Record::Loading => "Reading what it paid by day…".to_owned(),
        Record::Missing(why) => format!("Paid by day: {}", why.trim_end_matches('.')),
        Record::Days {
            known,
            positive,
            worst: (day, paid),
        } => {
            let known = match *known {
                DAYS => format!("{DAYS} days"),
                known => format!("the {known} known of {DAYS} days"),
            };
            let day = format::iso_time(Some(day * 1_000.0));
            format!(
                "Paid on {positive} of {known} · worst day {} on {}",
                paid_text(Some(*paid)),
                day.get(..10).unwrap_or(&day)
            )
        }
    };
    format!("{days} · {}", break_even_text(row))
}

/// When what `row` pays has paid what it costs, going on as in the last seven
/// days.
fn break_even_text(row: &Opportunity) -> String {
    const AT: &str = "at its 7-day average";
    let (bps, over) = match row.cost.total() {
        Total::Whole(bps) => (bps, ""),
        Total::Slipping(bps) | Total::Fees(bps) => (bps, "over "),
        Total::Loading => return "break-even: loading its fees".to_owned(),
        Total::TooThin => return "no break-even: too thin at this size".to_owned(),
        Total::Unknown => {
            return "no break-even without its whole cost".to_owned();
        }
    };
    let Some(paid) = row.paid[Window::Week as usize] else {
        return "break-even: what it paid over 7 days is not known".to_owned();
    };
    let a_day = paid / f64::from(Window::Week.days());
    if a_day <= 0.0 {
        return format!("never breaks even {AT}");
    }
    let days = format::grouped(bps / 100.0 / a_day, 1);
    let slippage = if over.is_empty() {
        ""
    } else {
        ", before slippage"
    };
    format!("breaks even in {over}{days} days {AT}{slippage}")
}

/// `bps` to the tenth that is shown, so what is shown of a cost adds up.
fn tenth(bps: f64) -> f64 {
    (bps * 10.0).round() / 10.0
}

/// The fees of a pair as they are shown: each leg's to the tenth.
fn fees_shown(fees: Fees) -> Option<f64> {
    match fees {
        Fees::Own(bps) => Some(bps),
        Fees::Taker { long, short } => Some(tenth(long) + tenth(short)),
        Fees::Loading | Fees::Unknown => None,
    }
}

/// Both legs' slippage as it is shown, once both are known.
fn slippage_shown(cost: &Cost) -> Option<f64> {
    match (&cost.long, &cost.short) {
        (Slip::Bps { bps: long, .. }, Slip::Bps { bps: short, .. }) => {
            Some(tenth(*long) + tenth(*short))
        }
        _ => None,
    }
}

/// `26.4`: what a pair costs in basis points; `20.0+` its fees alone,
/// `20.0 …` those while the slippage is on its way.
pub(super) fn cost_text(cost: &Cost) -> String {
    let fees = fees_shown(cost.fees).unwrap_or_default();
    match cost.total() {
        Total::Whole(_) => format!("{:.1}", fees + slippage_shown(cost).unwrap_or_default()),
        Total::Slipping(_) => format!("{fees:.1} {WAITING}"),
        Total::Fees(_) => format!("{fees:.1}+"),
        Total::Loading => WAITING.to_owned(),
        Total::TooThin => "too thin".to_owned(),
        Total::Unknown => NONE.to_owned(),
    }
}

/// What a pair's cost is made of, a line each: the fees by leg, the slippage
/// by leg at `size` a leg, and what they come to, or why they come to
/// nothing.
pub(super) fn cost_hint(row: &Opportunity, size: &str) -> String {
    let cost = &row.cost;
    let legs = [(&row.long, &cost.long), (&row.short, &cost.short)];
    let name = place_of;
    let fees = match cost.fees {
        Fees::Own(bps) => format!("Fees {bps:.1}: your own total"),
        Fees::Taker { long, short } => {
            let part = |leg: &Leg, bps: f64| {
                let whose = match leg.fee {
                    Fee::Taker { own: true, .. } => " at your rate",
                    _ => "",
                };
                format!("{} {:.1}{whose}", name(leg), tenth(bps))
            };
            format!(
                "Fees {:.1}: {} + {}",
                tenth(long) + tenth(short),
                part(&row.long, long),
                part(&row.short, short)
            )
        }
        Fees::Loading => "Fees: loading the exchanges' markets".to_owned(),
        Fees::Unknown => {
            let unknown: Vec<String> = legs
                .iter()
                .filter(|(leg, _)| matches!(leg.fee, Fee::Unknown | Fee::Unlisted))
                .map(|(leg, _)| name(leg))
                .collect();
            format!("Fees: not known on {}", unknown.join(" and "))
        }
    };
    let slippage = match slippage_shown(cost) {
        Some(total) => {
            let parts = legs.map(|(leg, slip)| match slip {
                Slip::Bps { bps, .. } => format!("{} {:.1}", name(leg), tenth(*bps)),
                _ => name(leg),
            });
            format!("Slippage {total:.1} at {size} a leg: {}", parts.join(" + "))
        }
        None => {
            let said: Vec<String> = legs
                .iter()
                .filter_map(|(leg, slip)| match slip {
                    Slip::TooThin => Some(format!("{size} does not fit {}'s book", name(leg))),
                    Slip::TooDear(bps) => Some(format!(
                        "too thin on {}: {size} costs {} bps to open and close",
                        name(leg),
                        format::grouped(*bps, 0)
                    )),
                    Slip::NoBook(why) => Some(format!("{}: {why}", name(leg))),
                    _ => None,
                })
                .collect();
            if !said.is_empty() {
                format!("Slippage: {}", said.join("; "))
            } else if matches!(cost.total(), Total::Slipping(_)) {
                format!("Slippage: reading the order books for {size} a leg")
            } else {
                "Slippage: not read (only the best pairs' books are)".to_owned()
            }
        }
    };
    let total = match cost.total() {
        Total::Whole(_) => format!("{} bps to open and close both legs", cost_text(cost)),
        Total::Slipping(_) | Total::Fees(_) => {
            "Slippage comes on top: the net is the most the pair can pay".to_owned()
        }
        Total::Loading => "What it costs is on its way".to_owned(),
        Total::TooThin => "There is no net at this size".to_owned(),
        Total::Unknown => "Without all of its cost there is no net".to_owned(),
    };
    let mut lines = vec![fees, slippage, total];
    if let Some(passed) = passed_text(row, size) {
        lines.push(passed);
    }
    if cost.stale() {
        lines.push("An exchange is not answering: its book is an older one".to_owned());
    }
    lines.join("\n")
}

/// Which legs of the asset's better pairs were too thin for `size`, where it is
/// not the best pair that is shown.
fn passed_text(row: &Opportunity, size: &str) -> Option<String> {
    let mut names: Vec<String> = Vec::new();
    for leg in &row.passed {
        // An exchange that is in this pair too is so with another market.
        let again = [&row.long, &row.short].map(|held| held.exchange == leg.exchange);
        let name = if again.contains(&true) {
            format!("{} {}", place_of(leg), leg.symbol)
        } else {
            place_of(leg)
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let are = if names.len() == 1 { "is" } else { "are" };
    let last = names.pop()?;
    let names = if names.is_empty() {
        last
    } else {
        format!("{} and {last}", names.join(", "))
    };
    Some(if row.cost.total() == Total::TooThin {
        format!("Nor do the better pairs work: {names} {are} too thin at {size}")
    } else {
        format!("{names} {are} too thin at {size}, so this is the next best pair")
    })
}

/// `+50.0`: a mark gap in basis points, signed, to one decimal.
pub(super) fn gap_text(gap: Option<f64>) -> String {
    gap.map_or_else(|| NONE.to_owned(), |gap| format!("{gap:+.1}"))
}

/// What the strip under the table says the net is net of.
pub(super) fn terms_text(settings: &FundingArbSettings) -> String {
    let fees = match settings.own_fee_bps() {
        Some(own) => format!("{own} bps of fees"),
        None => "the exchanges' taker fees".to_owned(),
    };
    let days = settings.hold_days();
    format!(
        "Net of {fees} and slippage at {} a leg, over {days} {}",
        settings.size().label(),
        if days == 1 { "day" } else { "days" },
    )
}

/// How many assets the settings leave without a pair.
fn left_out_text(left_out: usize) -> String {
    format!(
        "{left_out} {} left out",
        if left_out == 1 { "pair" } else { "pairs" }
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
    let pairs = computed(move || saved.with(|settings| settings.pairs()));
    let too_few = note(move || {
        (status.get() == Status::TooFew).then(|| {
            if pairs.get().spots() {
                "A pair needs an exchange: take one in from the settings.".to_owned()
            } else {
                "A funding spread needs two exchanges: take more in from the settings.".to_owned()
            }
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
            } else if board.left_out > 0 {
                Some(format!(
                    "{}: too little traded, too far apart in price, or not quoted in dollars. \
                     The limits are in the settings.",
                    left_out_text(board.left_out)
                ))
            } else if pairs.get().spots() {
                Some(
                    "No asset has both a spot market and a perpetual that pays its shorts."
                        .to_owned(),
                )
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

    // What there is to say, over the table; past half the pane it scrolls.
    let said = scroll().flex_none().max_h(relative(0.5)).child(
        view()
            .flex_col()
            .child(loading)
            .child(failed)
            .child(unsupported)
            .child(too_few)
            .child(errors)
            .child(empty),
    );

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
        .child(said)
        .child(
            view()
                .flex_1()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .flex_col()
                .child(table),
        )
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
    let shown = ARRANGING.columns(tab);
    let moved = Moved {
        movable: |_| true,
        save: ARRANGING.mover(tab),
    };
    let last = computed(move || shown.with(|shown| shown.last().copied()));
    let (tab, arb) = (tab.clone(), arb.clone());
    let columns = Columns {
        columns: shown,
        moved: Some(moved),
        rows: computed(move || board.with(|board| Shared::new(board.0.rows.clone()))),
        key: |row: &Opportunity| row.key().into(),
        template: Rc::new(move || {
            shown.with(|shown| board.with(|board| tracks(shown, &board.0.rows)))
        }),
        title: Rc::new(move |column| title(column, last)),
        cell: Rc::new(move |column, row| cell(column, row, last, &arb, &tab)),
        breadth: |column, row| Some(column.cell_width(row)),
    };
    Fitted {
        id: "funding-arb-table".to_owned(),
        label: "Funding pairs",
        scrollbar: "Scroll funding pairs",
        columns,
        row_id: Some(|row| format!("funding-arb-row-{}", row.asset)),
        row_height: ROW_HEIGHT,
        title_height: TITLE_HEIGHT,
        // The view says why there is no row, and shows no table then.
        empty: view(),
        above: None,
        below: None,
        untitled: false,
    }
    .view()
}

/// What every cell of the table is: as high as its row, its content in the
/// middle of its height, a line under it and, unless `column` is the
/// `last` of its row now, one at its right.
fn boxed(height: f32, column: Column, last: Memo<Option<Column>>) -> View {
    view()
        .h(px(height))
        .flex()
        .items_center()
        .px(px(CELL_PADDING))
        .border_b_1()
        .border_color(theme::BORDER)
        .style_when(move || last.get() != Some(column), |s| s.border_r_1())
}

/// A column's title.
fn title(column: Column, last: Memo<Option<Column>>) -> View {
    let name = text(column.label())
        .number_of_lines(1)
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::TEXT_FAINT);
    boxed(TITLE_HEIGHT, column, last)
        .bg(theme::SURFACE)
        .test_id(&format!("funding-arb-title-{}", column.label()))
        .tooltip(ui::hint(move || {
            format!("{}. {HOW_TO_MOVE}", column.hint())
        }))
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
/// A press picks the row, a second lets go of it; it sends a market to the
/// link color as it picks (its own leg's, the long one's for a figure of the
/// pair), and a leg's cell of the row
/// picked goes on to send its own.
fn cell(
    column: Column,
    row: ReadSignal<Opportunity>,
    last: Memo<Option<Column>>,
    arb: &Rc<Arb>,
    tab: &TabContext<FundingArbSettings>,
) -> View {
    let saved = tab.settings;
    let asset = row.with_untracked(|row| row.asset.clone());
    let is_picked = {
        let asset = asset.clone();
        computed(move || {
            saved.with(|settings| {
                settings
                    .selected()
                    .is_some_and(|picked| is_name_of(picked, &asset))
            })
        })
    };
    let pick = {
        let (tab, asset) = (tab.clone(), asset.clone());
        move |market: Option<Rc<MarketSelection>>| {
            let settings = saved.get_untracked();
            let picked = settings
                .selected()
                .is_some_and(|picked| is_name_of(picked, &asset));
            let market = market.filter(|_| tab.link_color().is_some());
            let sends = market.is_some() && (!picked || column.leg().is_some());
            if !(picked && sends) {
                tab.save(&settings.with_selected((!picked).then_some(asset.as_str())));
            }
            if let Some(market) = market.filter(|_| sends) {
                tab.link_market(&market);
            }
        }
    };
    let sent = {
        let arb = arb.clone();
        move || row.with(|row| arb.market(column.leg().unwrap_or(Side::Long).of(row)))
    };
    let cell = boxed(ROW_HEIGHT, column, last)
        .hover(|s| s.bg(theme::ACCENT.opacity(0.06)))
        .style_when(
            move || is_picked.get(),
            |s| s.bg(theme::ACCENT.opacity(0.14)),
        );
    let cell = aimed(cell, sent, pick);
    let figure = |content: Text| content.number_of_lines(1).tabular_nums();
    match column {
        Column::Asset => {
            let (long, short) =
                row.with_untracked(|row| (place_of(&row.long), place_of(&row.short)));
            let key = Key::read(&asset);
            cell.gap(px(CELL_GAP))
                .role(AccessibilityRole::Button)
                .label(format!(
                    "Pick {}: long on {long}, short on {short}",
                    key.spoken()
                ))
                .child(
                    text(key.ticker.to_owned())
                        .number_of_lines(1)
                        .font_weight(FontWeight::MEDIUM),
                )
                .children(
                    key.apart.map(|apart| {
                        tag_text(text(apart.to_owned())).text_color(theme::TEXT_MUTED)
                    }),
                )
                .child(
                    tag_text(text(move || row.with(|row| venues_text(row.venues))))
                        .text_color(theme::TEXT_FAINT),
                )
        }
        Column::Venue(side) => {
            let (exchange, symbol, spot) = row.with_untracked(|row| {
                let leg = side.of(row);
                (leg.exchange.clone(), leg.symbol.clone(), leg.is_spot())
            });
            cell.gap(px(CELL_GAP))
                .child(exchange_logo(&exchange, LOGO))
                .child(text(exchanges::display_name(&exchange).to_owned()).number_of_lines(1))
                .child(tag_text(text(symbol)).text_color(theme::TEXT_FAINT))
                .children(spot.then(|| tag_text(text(SPOT)).text_color(theme::TEXT_MUTED)))
        }
        Column::Rate(side) => {
            let rate = computed(move || row.with(|row| rate_of(side.of(row))));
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
        Column::Cost => cell
            .tooltip(ui::hint(move || {
                let size = saved.with(|settings| settings.size().label());
                row.with(|row| cost_hint(row, size))
            }))
            .style_when(
                move || row.with(|row| row.cost.stale()),
                |s| s.opacity(0.55),
            )
            .child(
                figure(text(move || row.with(|row| cost_text(&row.cost))))
                    .select_text()
                    .text_color(move || match row.with(|row| row.cost.total()) {
                        Total::Whole(_) => theme::TEXT.get(),
                        Total::TooThin => theme::WARNING.get(),
                        _ => theme::TEXT_MUTED.get(),
                    }),
            ),
        Column::Net => cell.child(
            figure(text(move || row.with(|row| net_text(row.net))))
                .select_text()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(move || match row.with(|row| row.net) {
                    Net::Of(net) if net > 0.0 => theme::POSITIVE.get(),
                    // One that pays nothing before slippage pays nothing after.
                    Net::Of(net) | Net::AtMost(net) if net <= 0.0 => theme::NEGATIVE.get(),
                    _ => theme::TEXT_MUTED.get(),
                }),
        ),
        Column::Paid(window) => {
            let arb = arb.clone();
            let paid = move || row.with(|row| row.paid[window as usize]);
            cell.tooltip(ui::hint(move || row.with(|row| arb.paid_hint(row, window))))
                .child(
                    figure(text(move || paid_text(paid())))
                        .select_text()
                        .text_color(move || match paid() {
                            Some(paid) => FigureSign::of_percent(paid / 100.0).color(),
                            None => theme::TEXT_MUTED.get(),
                        }),
                )
        }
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
    let pair =
        computed(move || board.with(|board| (board.0.selected.clone(), board.0.selected_left_out)));
    let (arb, tab) = (arb.clone(), tab.clone());
    dynamic(move || {
        let asset = Key::read(&asset.get()?).spoken();
        let clear = {
            let tab = tab.clone();
            ui::button("×", ui::Tone::Quiet)
                .flex_none()
                .label("Clear the picked asset")
                .test_id("funding-arb-clear")
                .on_press(move || tab.save(&saved.get_untracked().with_selected(None)))
        };
        let (pair, left_out) = pair.get();
        let lines = match pair {
            Some(pair) => view()
                .flex_1()
                .min_w(px(0.0))
                .flex_col()
                .child(leg_line(Side::Long, &pair.long, &arb, &tab))
                .child(leg_line(Side::Short, &pair.short, &arb, &tab))
                .child(record_line(pair, arb.record)),
            None => view()
                .flex_1()
                .min_w(px(0.0))
                .px(px(CELL_PADDING))
                .py(px(5.0))
                .child(
                    text(if left_out {
                        format!(
                            "{asset}: no pair quoted in dollars trades enough and is marked \
                             close enough for the settings."
                        )
                    } else if saved.with(|settings| settings.pairs().spots()) {
                        format!("{asset}: no pair on the exchanges taken in pays.")
                    } else {
                        format!("{asset}: no funding spread between the exchanges taken in.")
                    })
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

/// What the picked `pair` paid by day, under its legs.
fn record_line(pair: Opportunity, record: Signal<Record>) -> View {
    let said = computed(move || record.with(|record| record_text(record, &pair)));
    view()
        .h(px(24.0))
        .flex_row()
        .items_center()
        .px(px(CELL_PADDING))
        .text_size(px(11.0))
        .text_color(theme::TEXT_MUTED)
        .role(AccessibilityRole::Text)
        .test_id("funding-arb-record")
        .tooltip(ui::hint(move || {
            format!(
                "{}\nThe settled rates of both legs added up by UTC day, over the last {DAYS} \
                 days that are over, before costs. A day with a rate missing is not known.",
                said.get()
            )
        }))
        .child(
            text(move || said.get())
                .min_w(px(0.0))
                .truncate()
                .tabular_nums(),
        )
}

/// One leg of the picked pair: its side, its exchange, its market and its
/// tags as the directory lists it, its rate and its mark price. A press sends
/// its market to the link color.
fn leg_line(side: Side, leg: &Leg, arb: &Arb, tab: &TabContext<FundingArbSettings>) -> View {
    let market = arb.market(leg);
    let exchange = exchanges::display_name(&leg.exchange).to_owned();
    let rate = rate_of(leg);
    let sign = rate.sign;
    let (pays, priced) = if leg.is_spot() {
        ("no funding", "price")
    } else {
        (leg.interval.as_str(), "mark")
    };
    let mark = leg.mark.map_or_else(
        || format!("no {priced} price"),
        |mark| format!("{priced} {}", format::price_text(mark)),
    );
    let tags = market
        .as_deref()
        .map(MarketSelection::tags)
        .unwrap_or_default();
    let line = view()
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
            text(format!("{pays} · {mark}"))
                .number_of_lines(1)
                .truncate()
                .text_color(theme::TEXT_MUTED),
        );
    sends(line, Ground::Bar, tab, move || market.clone())
}

/// The last strip: what the net is net of, how many pairs the settings leave
/// out, and how many the table does not show.
fn footer(board: Signal<Shared<Board>>, saved: Memo<FundingArbSettings>) -> View {
    let counts = computed(move || board.with(|board| (board.0.left_out, board.0.more)));
    let said = computed(move || {
        let (left_out, more) = counts.get();
        let mut parts = vec![saved.with(terms_text)];
        if left_out > 0 {
            parts.push(left_out_text(left_out));
        }
        if more > 0 {
            parts.push(format!("the best {MAX_ROWS} shown, {more} more"));
        }
        parts.join(" · ")
    });
    let explained = move || {
        saved.with(|settings| {
            let traded = match settings.min_volume().usd() {
                None => String::new(),
                Some(_) => format!(
                    "whose legs trade under {} a day or do not say, ",
                    settings.min_volume().label()
                ),
            };
            format!(
                "{}\nLeft out are the assets with no pair but those {traded}whose mark prices \
                 are over {} bps apart or not known, or which are not quoted in dollars.",
                said.get(),
                settings.max_gap_bps()
            )
        })
    };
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
        .tooltip(ui::hint(explained))
        .child(text(move || said.get()).number_of_lines(1))
}
