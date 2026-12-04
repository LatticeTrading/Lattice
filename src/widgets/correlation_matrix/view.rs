//! The Correlation Matrix's view, a column of full-width blocks:
//!
//! - its strip, the readout: what the matrix is of (the interval and the
//!   lookback) while nothing is pointed at, and the pair under the pointer
//!   otherwise, or the pair last pressed (a touch screen has no pointer to
//!   hover with): both markets, the figure, and how many bars both had;
//! - what is to be said, as strips hidden while there is nothing to say:
//!   why a market was not added, the markets with no candles, that candles
//!   are loading;
//! - the matrix: the markets down its side and across its top, and a cell
//!   per pair, filled on a scale that runs from the theme's `NEGATIVE` at
//!   -1 through nothing at 0 to its `POSITIVE` at +1, with the figure
//!   written in it. It fills the pane; a pane too small for its columns or
//!   rows scrolls sideways or down under the titles, and no cell is ever
//!   narrower than its figure. A market's cell at the side opens the market
//!   picker to change it (its Clear takes it out), and the corner adds one;
//! - instead of all that while no market is set, the one piece that adds
//!   one.
//!
//! The cells are made once per list of markets and follow the session's
//! matrix, so a new matrix rewrites figures and fills and makes no view.

use std::rc::Rc;

use nsh_core::{LineHeight, element::ImageSrc, prelude::*};

use super::{
    controls::{Controls, Picking},
    correlation::{Correlation, MIN_SAMPLES, figure},
    session::{CorrelationSession, Matrix, Standing},
    settings::CorrelationSettings,
};
use crate::{
    data::ferris::{MarketKey, MarketSelection, Timeframe},
    exchanges,
    theme::{self, Role},
    ui::{self, Tone},
    widgets::{
        TabContext,
        common::{LogoStyle, exchange_logo, market_name, tag_text},
    },
};

/// What its test ids start with.
const ID: &str = "correlation-matrix";

/// The readout strip: 28 and its line.
const STRIP_HEIGHT: f32 = 29.0;
/// The titles across the top: 28 and their line.
pub(super) const TITLE_HEIGHT: f32 = 29.0;
/// A row at its shortest: 30 and its line.
pub(super) const ROW_HEIGHT: f32 = 31.0;
/// The markets' column down the side: a logo, a pair of eight characters
/// and its type's tag, 8 in from each edge.
pub(super) const LABEL_WIDTH: f32 = 120.0;
/// A figure's column at its narrowest: `-0.87` in the figures' size (36)
/// and 8 each side.
pub(super) const CELL_WIDTH: f32 = 52.0;
/// The figures' size, the titles' and a note's.
const FIGURE_SIZE: f32 = 12.0;
const TITLE_SIZE: f32 = 10.0;
const NOTE_SIZE: f32 = 10.0;
/// How the matrix draws exchange logos.
const LOGO: LogoStyle = LogoStyle {
    size: 12.0,
    color: theme::TEXT_MUTED,
    initials_size: 6.0,
    boxed: true,
};
/// How strongly a cell is filled at -1 and +1 (the figure stays readable
/// over it), and how much more while the pointer is over it.
const TINT: f32 = 0.55;
const LIFT: f32 = 0.2;
/// The widest the piece that adds the first market is, and the room
/// around it.
const FORM_WIDTH: f32 = 360.0;
const FORM_MARGIN: f32 = 16.0;
/// What a cell with no figure shows.
pub(super) const NONE: &str = "–";

/// The pair the readout is of: the cell under the pointer, else the one
/// last pressed. A cell is its row and its column.
#[derive(Clone, Copy)]
struct Focus {
    hovered: Signal<Option<(usize, usize)>>,
    pinned: Signal<Option<(usize, usize)>>,
}

impl Focus {
    /// The cell the readout is of, if any (tracked).
    fn at(self) -> Option<(usize, usize)> {
        self.hovered.get().or_else(|| self.pinned.get())
    }
}

/// What the readout says of a pair's cell.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Reading {
    /// The figure, or [`NONE`].
    pub figure: String,
    /// The coefficient the figure is of, when it is one.
    pub value: Option<f64>,
    /// How many bars made it, or why there is none.
    pub note: String,
}

/// What the readout says of `cell` (none while the matrix is not worked
/// out of both its markets yet); `loading` is whether either market's candles
/// are still on their way.
pub(super) fn reading(cell: Option<Correlation>, loading: bool) -> Reading {
    let none = |note: String| Reading {
        figure: NONE.to_owned(),
        value: None,
        note,
    };
    match cell {
        Some(Correlation::Value { r, samples }) => Reading {
            figure: figure(r),
            value: Some(r),
            note: format!("{samples} bars"),
        },
        None => none("Loading candles…".to_owned()),
        Some(_) if loading => none("Loading candles…".to_owned()),
        Some(Correlation::TooFew { samples }) => {
            none(format!("{samples} shared bars, {MIN_SAMPLES} needed"))
        }
        Some(Correlation::Flat { samples }) => {
            none(format!("No price change in {samples} shared bars"))
        }
    }
}

/// The side of the scale a coefficient falls on and how far along it (0 to
/// 1), by what its figure shows: one that is written `0.00` has neither.
pub(super) fn tint(r: f64) -> Option<(Role, f32)> {
    let strength = ((r.abs() * 100.0).round() / 100.0).min(1.0) as f32;
    (strength > 0.0).then_some((
        if r > 0.0 {
            theme::POSITIVE
        } else {
            theme::NEGATIVE
        },
        strength,
    ))
}

/// A cell's fill for `value`: its side of the scale at its strength, more
/// of it while `lifted` (the pointer is over the cell). A cell with no
/// figure, or a zero, has none, and the hover fill of the body's blocks
/// while lifted.
fn fill(value: Option<f64>, lifted: bool) -> AdaptiveColor {
    match value.and_then(tint) {
        Some((role, strength)) => {
            let lift = if lifted { LIFT } else { 0.0 };
            role.opacity(strength * TINT + lift).get()
        }
        None if lifted => theme::SURFACE.get(),
        None => theme::BACKGROUND.opacity(0.0).get(),
    }
}

/// A market as the readout and the strips name it: `Bybit BTC/USDT`.
pub(super) fn short_name(market: &MarketSelection) -> String {
    format!(
        "{} {}",
        exchanges::display_name(&market.exchange),
        market.symbol
    )
}

/// What the warning strip says of the `markets` whose candles stand as
/// unavailable at `timeframe`; nothing while there is none.
pub(super) fn missing(
    markets: &[MarketSelection],
    standing: &[Option<Standing>],
    timeframe: Timeframe,
) -> Option<String> {
    let names: Vec<String> = markets
        .iter()
        .zip(standing)
        .filter(|(_, standing)| **standing == Some(Standing::Unavailable))
        .map(|(market, _)| short_name(market))
        .collect();
    (!names.is_empty()).then(|| {
        format!(
            "No {} candles for {}.",
            timeframe.as_str(),
            names.join(", ")
        )
    })
}

/// How wide and how high a matrix of `count` markets is at its smallest.
pub(super) fn smallest(count: usize) -> (f32, f32) {
    let count = count as f32;
    (
        LABEL_WIDTH + count * CELL_WIDTH,
        TITLE_HEIGHT + count * ROW_HEIGHT,
    )
}

/// The Correlation Matrix of `session`, as its tab's settings say.
pub(super) fn correlation_view(
    session: &Rc<CorrelationSession>,
    tab: &TabContext<CorrelationSettings>,
) -> View {
    let saved = tab.settings;
    let controls = Controls::new(session, tab);
    let picking = controls.picking;
    // A tab that is not shown has no picker open.
    let shown = tab.shown;
    effect(move || {
        if !shown.get() && picking.with_untracked(Option::is_some) {
            picking.set(None);
        }
    });

    let markets = computed(move || saved.with(CorrelationSettings::markets));
    let keys = computed(move || {
        markets.with(|markets| {
            markets
                .iter()
                .map(MarketSelection::identity)
                .collect::<Vec<_>>()
        })
    });
    let empty = computed(move || markets.with(Vec::is_empty));
    let matrix = session.matrix;
    let focus = Focus {
        hovered: signal(None),
        pinned: signal(None),
    };
    // Other markets: a cell's row and column name another pair.
    effect(move || {
        keys.with(|_| ());
        focus.hovered.set(None);
        focus.pinned.set(None);
    });

    let refusal = session.refusal;
    let refused = warning(move || refusal.get().map(|refused| refused.message().to_owned()));
    // How each market's candles stand; none until the matrix is of it.
    let standing = computed(move || {
        keys.with(|keys| {
            matrix.with(|matrix| {
                keys.iter()
                    .map(|key| matrix.standing(key))
                    .collect::<Vec<_>>()
            })
        })
    });
    let timeframe = computed(move || saved.with(CorrelationSettings::timeframe));
    let unavailable = warning(move || {
        standing
            .with(|standing| markets.with(|markets| missing(markets, standing, timeframe.get())))
    });
    let loading = note(move || {
        let waiting = standing.with(|standing| {
            standing
                .iter()
                .any(|standing| standing.is_none_or(|standing| standing == Standing::Loading))
        });
        waiting.then(|| "Loading candles…".to_owned())
    });
    let lone = note(move || {
        (markets.with(Vec::len) == 1).then(|| "Add a second market to compare it with.".to_owned())
    });

    view()
        .test_id(ID)
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .overflow_hidden()
        .bg(theme::BACKGROUND)
        .text_color(theme::TEXT)
        .text_size(px(11.0))
        .child(
            readout(saved, markets, keys, matrix, focus)
                .style_when(move || empty.get(), |s| s.hidden()),
        )
        .child(refused)
        .child(unavailable)
        .child(loading)
        .child(lone)
        // Both stay mounted, one hidden.
        .child(
            area(markets, keys, matrix, focus, &controls)
                .style_when(move || empty.get(), |s| s.hidden()),
        )
        .child(ask(&controls).style_when(move || !empty.get(), |s| s.hidden()))
        .child(controls.picker())
}

/// The strip under the pane's header: what the matrix is of, or the pair
/// the pointer is over (else the one last pressed), with its figure and
/// how many bars made it.
fn readout(
    saved: Memo<CorrelationSettings>,
    markets: Memo<Vec<MarketSelection>>,
    keys: Memo<Vec<MarketKey>>,
    matrix: Signal<Matrix>,
    focus: Focus,
) -> View {
    let pair = computed(move || focus.at());
    let names = move |name: fn(&MarketSelection) -> String| {
        pair.get().and_then(|(row, column)| {
            markets.with(|markets| {
                Some(format!(
                    "{} × {}",
                    name(markets.get(row)?),
                    name(markets.get(column)?)
                ))
            })
        })
    };
    let read = computed(move || {
        let (row, column) = pair.get()?;
        keys.with(|keys| {
            let (row, column) = (keys.get(row)?, keys.get(column)?);
            Some(matrix.with(|matrix| {
                let loading = [row, column].into_iter().any(|market| {
                    matrix
                        .standing(market)
                        .is_none_or(|standing| standing == Standing::Loading)
                });
                reading(matrix.cell(row, column), loading)
            }))
        })
    });
    let said = move || names(short_name).unwrap_or_else(|| "Log-return correlation".to_owned());
    let figure = move || read.with(|read| read.as_ref().map(|read| read.figure.clone()));
    let tone = move || {
        let value = read.with(|read| read.as_ref().and_then(|read| read.value));
        value
            .and_then(tint)
            .map_or(theme::TEXT, |(role, _)| role)
            .get()
    };
    let note = move || {
        read.with(|read| read.as_ref().map(|read| read.note.clone()))
            .unwrap_or_else(|| {
                saved.with(|settings| {
                    format!(
                        "{} · {} bars",
                        settings.timeframe().as_str(),
                        settings.bars()
                    )
                })
            })
    };
    view()
        .h(px(STRIP_HEIGHT))
        .flex_none()
        .w_full()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .bg(theme::SURFACE)
        .border_b_1()
        .border_color(theme::BORDER)
        .role(AccessibilityRole::Text)
        .test_id(&format!("{ID}-readout"))
        // The whole of two names a narrow pane cuts.
        .tooltip(ui::hint(move || {
            names(market_name).unwrap_or_else(|| {
                "Pearson correlation of the markets' log returns, bar by bar".to_owned()
            })
        }))
        .child(
            text(said)
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .text_color(move || {
                    if pair.get().is_some() {
                        theme::TEXT.get()
                    } else {
                        theme::TEXT_MUTED.get()
                    }
                }),
        )
        .child(
            text(move || figure().unwrap_or_default())
                .flex_none()
                .number_of_lines(1)
                .tabular_nums()
                .text_size(px(FIGURE_SIZE))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tone)
                .style_when(move || figure().is_none(), |s| s.hidden()),
        )
        .child(
            text(note)
                .flex_none()
                .number_of_lines(1)
                .tabular_nums()
                .text_size(px(NOTE_SIZE))
                .text_color(theme::TEXT_FAINT),
        )
}

/// A strip over the matrix saying `content` in small muted text, with a
/// line under it; hidden while there is nothing to say.
fn note(content: impl Fn() -> Option<String> + 'static) -> View {
    let content = computed(content);
    view()
        .flex_none()
        .w_full()
        .px(px(10.0))
        .py(px(5.0))
        .border_b_1()
        .border_color(theme::BORDER)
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

/// The matrix in the room the pane leaves it: as wide and as high as that
/// room, or as its columns and rows at their smallest, which it then
/// scrolls to (sideways outside, down inside, so the titles stay at the
/// top of the rows).
fn area(
    markets: Memo<Vec<MarketSelection>>,
    keys: Memo<Vec<MarketKey>>,
    matrix: Signal<Matrix>,
    focus: Focus,
    controls: &Controls,
) -> View {
    let viewport = signal(Size::new(px(0.0), px(0.0)));
    let count = computed(move || markets.with(Vec::len));
    let table = {
        let controls = controls.clone();
        dynamic(move || {
            table(
                &markets.get(),
                &keys.get(),
                viewport,
                matrix,
                focus,
                &controls,
            )
        })
    };
    let body = view()
        .flex_none()
        .w(move || px(viewport.get().width.0.max(smallest(count.get()).0)))
        .h(move || px(viewport.get().height.0))
        .child(scroll().size_full().child(table));
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .on_layout(move |bounds: &Bounds<Points>| viewport.set(bounds.size))
        .child(scroll().horizontal().absolute().inset_0().child(body))
}

/// The matrix of `markets` (`keys` are their identities): the titles, then
/// a row per market.
fn table(
    markets: &[MarketSelection],
    keys: &[MarketKey],
    viewport: Signal<Size<Points>>,
    matrix: Signal<Matrix>,
    focus: Focus,
    controls: &Controls,
) -> View {
    let count = markets.len();
    let height = smallest(count).1;
    let keys: Rc<[MarketKey]> = keys.into();
    let names: Rc<[String]> = markets.iter().map(short_name).collect();
    let titles = view()
        .h(px(TITLE_HEIGHT))
        .flex_none()
        .w_full()
        .flex_row()
        .sticky()
        .top(px(0.0))
        .z_index(1)
        .bg(theme::SURFACE)
        .border_b_1()
        .border_color(theme::BORDER)
        .child(corner(controls))
        .children(
            markets
                .iter()
                .enumerate()
                .map(|(column, market)| title(market, column, column + 1 == count, focus)),
        );
    let rows = markets.iter().enumerate().map(|(row, market)| {
        let line = view()
            .flex_1()
            .min_h(px(ROW_HEIGHT))
            .w_full()
            .flex_row()
            .child(label(market, row, &keys[row], focus, controls))
            .children((0..count).map(|column| {
                let at = At {
                    row,
                    column,
                    last: column + 1 == count,
                };
                cell(at, keys.clone(), names.clone(), matrix, focus)
            }));
        // The pane draws the line under the last row.
        if row + 1 == count {
            line
        } else {
            line.border_b_1().border_color(theme::BORDER)
        }
    });
    view()
        .test_id(&format!("{ID}-table"))
        .w_full()
        .h(move || px(viewport.get().height.0.max(height)))
        .flex_col()
        .child(titles)
        .children(rows)
}

/// A cell of the titles' row or of the markets' column: as high as its
/// row, its content in the middle of its height.
fn header_cell() -> View {
    view().h_full().flex().items_center().overflow_hidden()
}

/// The corner over the markets' column: it adds a market, while the matrix
/// has room for one.
fn corner(controls: &Controls) -> View {
    let (full, open) = (controls.clone(), controls.clone());
    header_cell()
        .w(px(LABEL_WIDTH))
        .flex_none()
        .gap(px(6.0))
        .px(px(8.0))
        .border_r_1()
        .border_color(theme::BORDER)
        .text_color(theme::TEXT_MUTED)
        .role(AccessibilityRole::Button)
        .label("Add market")
        .test_id(&format!("{ID}-add"))
        .accessibility_state(move || AccessibilityState {
            has_popup: true,
            ..Default::default()
        })
        .disabled(move || full.full())
        .disabled_style(|s| s.opacity(0.5))
        .hover(|s| s.bg(theme::PANEL).text_color(theme::TEXT))
        .active(|s| s.bg(theme::BORDER))
        .on_press(move || open.open(Picking::Add))
        .child(
            svg(ImageSrc::svg_markup(include_str!(
                "../../../assets/icons/plus.svg"
            )))
            .size(px(LOGO.size))
            .flex_none(),
        )
        .child(text("Add").number_of_lines(1))
}

/// A market's title over its column: its exchange's logo and what it is a
/// market of. It lights up while the readout is of a cell of its column.
fn title(market: &MarketSelection, column: usize, last: bool, focus: Focus) -> View {
    let name = market_name(market);
    let cell = header_cell()
        .flex_1()
        .min_w(px(CELL_WIDTH))
        .justify_center()
        .gap(px(4.0))
        .px(px(6.0))
        .text_color(move || {
            if focus.at().is_some_and(|(_, at)| at == column) {
                theme::ACCENT.get()
            } else {
                theme::TEXT_MUTED.get()
            }
        })
        .test_id(&format!("{ID}-title-{column}"))
        .tooltip(ui::hint(move || name.clone()))
        .child(exchange_logo(&market.exchange, LOGO))
        .child(
            text(market.base.clone())
                .min_w(px(0.0))
                .truncate()
                .text_size(px(TITLE_SIZE))
                .font_weight(FontWeight::SEMIBOLD)
                .letter_spacing(px(0.4)),
        );
    if last {
        cell
    } else {
        cell.border_r_1().border_color(theme::BORDER)
    }
}

/// A market's cell at the side of its row: its exchange's logo, its pair
/// and its type. Pressing it opens the market picker to change it. It
/// lights up while the readout is of a cell of its row.
fn label(
    market: &MarketSelection,
    row: usize,
    key: &MarketKey,
    focus: Focus,
    controls: &Controls,
) -> View {
    let name = market_name(market);
    let hint = name.clone();
    let picking = controls.picking;
    let (changed, pressed, controls) = (key.clone(), key.clone(), controls.clone());
    header_cell()
        .w(px(LABEL_WIDTH))
        .flex_none()
        .gap(px(6.0))
        .px(px(8.0))
        .bg(theme::SURFACE)
        .border_r_1()
        .border_color(theme::BORDER)
        .text_color(move || {
            if focus.at().is_some_and(|(at, _)| at == row) {
                theme::ACCENT.get()
            } else {
                theme::TEXT.get()
            }
        })
        .role(AccessibilityRole::Button)
        .label(format!("Change market: {name}"))
        .test_id(&format!("{ID}-market-{row}"))
        .accessibility_state(move || AccessibilityState {
            expanded: Some(
                picking.with(
                    |picking| matches!(picking, Some(Picking::Change(key)) if *key == changed),
                ),
            ),
            has_popup: true,
            ..Default::default()
        })
        .tooltip(ui::hint(move || hint.clone()))
        .hover(|s| s.bg(theme::PANEL))
        .active(|s| s.bg(theme::BORDER))
        .on_press(move || controls.open(Picking::Change(pressed.clone())))
        .child(exchange_logo(&market.exchange, LOGO))
        .child(
            text(market.symbol.clone())
                .flex_shrink(1.0)
                .min_w(px(0.0))
                .truncate(),
        )
        .child(
            tag_text(text(market.kind.label()))
                .flex_none()
                .text_color(theme::TEXT_FAINT),
        )
}

/// Where a cell is in the matrix.
#[derive(Clone, Copy)]
struct At {
    row: usize,
    column: usize,
    /// Whether it is the last of its row, which has no line at its right.
    last: bool,
}

/// What names a pair's cell for assistive tech.
pub(super) fn described(first: &str, second: &str, cell: Option<Correlation>) -> String {
    match cell.and_then(Correlation::value) {
        Some(r) => format!("Correlation of {first} and {second}: {}", figure(r)),
        None => format!("Correlation of {first} and {second}: not available"),
    }
}

/// The cell of the pair `at`: the figure on its fill. It tells the readout
/// while the pointer is over it, and a press keeps the readout on it (a
/// second lets go). A market's cell against itself is a plain 1.
fn cell(
    at: At,
    keys: Rc<[MarketKey]>,
    names: Rc<[String]>,
    matrix: Signal<Matrix>,
    focus: Focus,
) -> View {
    let At { row, column, last } = at;
    let pair = (row, column);
    let shown = computed(move || matrix.with(|matrix| matrix.cell(&keys[row], &keys[column])));
    let value = move || shown.get().and_then(Correlation::value);
    let own = row == column;
    let pinned = move || focus.pinned.get() == Some(pair);
    let written = text(move || value().map_or_else(|| NONE.to_owned(), figure))
        .number_of_lines(1)
        .tabular_nums()
        .text_size(px(FIGURE_SIZE))
        .font_weight(FontWeight::MEDIUM)
        .text_color(move || {
            if own || value().is_none() {
                theme::TEXT_FAINT.get()
            } else if pinned() {
                theme::ACCENT.get()
            } else {
                theme::TEXT.get()
            }
        });
    let cell = view()
        .flex_1()
        .min_w(px(CELL_WIDTH))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .test_id(&format!("{ID}-cell-{row}-{column}"))
        .child(written);
    let cell = if last {
        cell
    } else {
        cell.border_r_1().border_color(theme::BORDER)
    };
    if own {
        return cell.bg(theme::SURFACE);
    }
    cell.bg(move || fill(value(), false))
        .role(AccessibilityRole::Button)
        .label(move || described(&names[row], &names[column], shown.get()))
        .accessibility_state(move || AccessibilityState {
            selected: pinned(),
            ..Default::default()
        })
        .hover(move |s| s.bg(move || fill(value(), true)))
        .active(|s| s.bg(theme::BORDER))
        .on_mouse_enter(move |_: &MouseEvent| focus.hovered.set(Some(pair)))
        .on_mouse_leave(move |_: &MouseEvent| {
            if focus.hovered.get_untracked() == Some(pair) {
                focus.hovered.set(None);
            }
        })
        .on_press(move || {
            let next = (focus.pinned.get_untracked() != Some(pair)).then_some(pair);
            focus.pinned.set(next);
        })
}

/// What a matrix with no market shows: the one row that adds one, a
/// bordered piece in the middle of it.
fn ask(controls: &Controls) -> View {
    let controls = controls.clone();
    view()
        .test_id(&format!("{ID}-empty"))
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex()
        .items_center()
        .justify_center()
        .p(px(FORM_MARGIN))
        .child(
            view()
                .w_full()
                .max_w(px(FORM_WIDTH))
                .bg(theme::PANEL)
                .border_1()
                .border_color(theme::BORDER)
                .child(
                    ui::button("Add market", Tone::Normal)
                        .h(ui::ROW_HEIGHT)
                        .w_full()
                        .justify_center()
                        .label("Add market")
                        .test_id(&format!("{ID}-empty-add"))
                        .on_press(move || controls.open(Picking::Add)),
                ),
        )
}
