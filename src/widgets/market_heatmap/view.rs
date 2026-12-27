//! The Market Heatmap's view: a strip that reads out the tile under the
//! pointer (or what the map is of, and its color scale, while there is
//! none), what is loading or wrong in strips under it, then the map.
//!
//! The map is blocks like the rest of the app: a view per tile, placed by
//! the treemap ([`place`]), each owning the line at its right and its
//! bottom, so every seam is one line. The map is laid out a point wider and
//! higher than its room and cut off there, which leaves the tiles along
//! the pane's far edges without a line beside the pane's own.
//!
//! A tile is filled with the color of its market's day (the `positive` or
//! `negative` role, more of it the larger the change; `surface` while it is
//! flat or not known yet) and writes its name and change when they fit
//! whole ([`Label`]). The tile under the pointer, or pressed last, is
//! framed in the accent and read out in the strip.
//!
//! The views are made once per place in the map, not per market: new
//! statistics, another size or another exchange rewrite their bindings.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    board::{Board, Cell, FULL_CHANGE, Label, Tone, strength},
    session::{Heatmap, Status},
    settings::{HeatmapSettings, Measure, product_label},
    treemap::{Rect, squarify},
};
use crate::{
    exchanges, format, theme,
    widgets::{
        TabContext,
        common::{
            Shared,
            access::{Voice, strip},
            aimed, tag_text,
        },
    },
};

/// The readout strip: 28 and its line.
const STRIP_HEIGHT: f32 = 29.0;
/// The strip's cells' side padding.
const CELL_PADDING: f32 = 10.0;
/// The widths of the readout's figures: a price, a change, and a measure
/// with its name (`Vol $1.204B`).
const PRICE_WIDTH: f32 = 92.0;
const CHANGE_WIDTH: f32 = 72.0;
const FIGURE_WIDTH: f32 = 104.0;
/// The pane width at and under which the strip keeps only what a tile is
/// colored and sized by: the price, the other measure and the color scale
/// hide.
const NARROW: f32 = 500.0;
/// A swatch of the color scale.
const SWATCH_WIDTH: f32 = 12.0;
const SWATCH_HEIGHT: f32 = 10.0;
/// The changes the color scale shows, as parts of a full one.
const SCALE: [f64; 6] = [-1.0, -0.4, -0.1, 0.1, 0.4, 1.0];
/// How much of its color a tile is filled with: from the least a change
/// that shows gets, to a full one's. Text stays readable on the most, on a
/// dark background and a light one.
const MIN_TINT: f32 = 0.14;
const MAX_TINT: f32 = 0.62;

/// One market placed in the map: its tile, in whole points from the map's
/// top left corner, and what the tile writes.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Placed {
    pub cell: Cell,
    pub left: f32,
    pub top: f32,
    /// Its size, the line at its right and its bottom included.
    pub width: f32,
    pub height: f32,
    pub label: Label,
}

/// `cells` laid out in a map `width` by `height`, in their order. The
/// tiles cover a point more each way: the lines of the ones along the far
/// edges fall outside the map, where it is cut off.
pub(super) fn place(cells: &[Cell], width: f32, height: f32) -> Vec<Placed> {
    if !(width >= 1.0 && height >= 1.0) {
        return Vec::new();
    }
    let within = Rect::sized(f64::from(width) + 1.0, f64::from(height) + 1.0);
    let weights: Vec<f64> = cells.iter().map(|cell| cell.weight).collect();
    squarify(&weights, within)
        .iter()
        .zip(cells)
        .map(|(tile, cell)| {
            let tile = tile.snapped();
            let label = Label::fit(
                tile.width() - 1.0,
                tile.height() - 1.0,
                cell.name.chars().count(),
                cell.change_text().chars().count(),
            );
            Placed {
                cell: cell.clone(),
                left: tile.left as f32,
                top: tile.top as f32,
                width: tile.width() as f32,
                height: tile.height() as f32,
                label,
            }
        })
        .collect()
}

/// What a tile of `tone` is filled with, `strength` (0 to 1) of the way
/// from the faintest tint to the fullest.
fn fill(tone: Tone, strength: f64) -> AdaptiveColor {
    let tint = MIN_TINT + (MAX_TINT - MIN_TINT) * strength as f32;
    match tone {
        Tone::Up => theme::POSITIVE.opacity(tint).get(),
        Tone::Down => theme::NEGATIVE.opacity(tint).get(),
        Tone::Flat | Tone::Unknown => theme::SURFACE.get(),
    }
}

/// The heatmap of `session`, as its tab's settings say.
pub(super) fn heatmap_view(session: &Rc<Heatmap>, tab: &TabContext<HeatmapSettings>) -> View {
    let saved = tab.settings;
    let board = session.board;
    // Unmeasured counts as wide, so the first frame has the whole strip.
    let width = signal(f32::INFINITY);
    let narrow = computed(move || width.get() <= NARROW);
    // The map's room, in whole points.
    let room = signal((0.0_f32, 0.0_f32));
    let map = computed(move || {
        let (width, height) = room.get();
        board.with(|board| Shared::new(place(&board.0.cells, width, height)))
    });
    // The place in the map of the tile read out: the one under the
    // pointer, or pressed last.
    let focus = signal(None::<usize>);
    let read = computed(move || {
        let at = focus.get()?;
        map.with(|map| map.0.get(at).map(|placed| placed.cell.clone()))
    });

    view()
        .test_id("market-heatmap")
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .overflow_hidden()
        .bg(theme::BACKGROUND)
        .text_color(theme::TEXT)
        .on_layout(move |bounds: &Bounds<Points>| width.set(bounds.size.width.0))
        .child(readout(saved, board, read, narrow))
        .child(notices(session, saved))
        .child(tiles(map, room, focus, tab))
}

/// The strip over the map: what the map is of and its color scale, or
/// while a tile is read out, that market's figures.
fn readout(
    saved: Memo<HeatmapSettings>,
    board: Signal<Shared<Board>>,
    read: Memo<Option<Cell>>,
    narrow: Memo<bool>,
) -> View {
    let reading = computed(move || read.with(Option::is_some));
    let sized_by = computed(move || board.with(|board| board.0.sized_by));
    // A figure's cell hides while nothing is read out, and in a narrow
    // pane unless a tile is sized by it.
    let figure_hidden = move |measure: Measure| {
        move || !reading.get() || (narrow.get() && sized_by.get() != measure)
    };
    let figure_of = move |measure: Measure| {
        move || {
            read.with(|cell| {
                cell.as_ref()
                    .map_or_else(String::new, |cell| cell.figure(measure))
            })
        }
    };
    view()
        .h(px(STRIP_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .bg(theme::SURFACE)
        .border_b_1()
        .border_color(theme::BORDER)
        .text_size(px(11.0))
        .test_id("market-heatmap-strip")
        .child(summary(saved, board).style_when(move || reading.get(), |s| s.hidden()))
        .child(scale().style_when(move || reading.get() || narrow.get(), |s| s.hidden()))
        .child(name(read).style_when(move || !reading.get(), |s| s.hidden()))
        .child(
            figure(PRICE_WIDTH, "market-heatmap-price")
                .text_color(theme::TEXT)
                .style_when(move || !reading.get() || narrow.get(), |s| s.hidden())
                .child(number(move || {
                    read.with(|cell| cell.as_ref().map_or_else(String::new, Cell::price_text))
                })),
        )
        .child(
            figure(CHANGE_WIDTH, "market-heatmap-change")
                .font_weight(FontWeight::MEDIUM)
                .text_color(
                    move || match read.with(|cell| cell.as_ref().map(Cell::tone)) {
                        Some(Tone::Up) => theme::POSITIVE.get(),
                        Some(Tone::Down) => theme::NEGATIVE.get(),
                        _ => theme::TEXT_MUTED.get(),
                    },
                )
                .style_when(move || !reading.get(), |s| s.hidden())
                .child(number(move || {
                    read.with(|cell| cell.as_ref().map_or_else(String::new, Cell::change_text))
                })),
        )
        .children(Measure::ALL.map(|measure| {
            figure(
                FIGURE_WIDTH,
                &format!("market-heatmap-{}", measure.short().to_lowercase()),
            )
            .text_color(theme::TEXT)
            .style_when(figure_hidden(measure), |s| s.hidden())
            .child(
                text(measure.short())
                    .flex_none()
                    .text_color(theme::TEXT_MUTED),
            )
            .child(number(figure_of(measure)))
        }))
}

/// What the map is of: its exchange and product, and how many of their
/// markets it shows by what.
fn summary(saved: Memo<HeatmapSettings>, board: Signal<Shared<Board>>) -> View {
    let said = computed(move || {
        let of = saved.with(|settings| {
            format!(
                "{} · {}",
                exchanges::display_name(settings.exchange()),
                product_label(settings.product())
            )
        });
        board.with(|board| {
            let board = &board.0;
            if board.cells.is_empty() {
                return of;
            }
            let shown = format!(
                "{of} · {} of {} by {}",
                board.cells.len(),
                board.listed,
                board.sized_by.label().to_lowercase()
            );
            match board.left_out {
                0 => shown,
                none => format!("{shown} ({none} without)"),
            }
        })
    });
    view()
        .h_full()
        .flex_1()
        .min_w(px(0.0))
        .flex()
        .items_center()
        .px(px(CELL_PADDING))
        .text_color(theme::TEXT_MUTED)
        .role(AccessibilityRole::Text)
        .test_id("market-heatmap-summary")
        .child(text(move || said.get()).flex_1().min_w(px(0.0)).truncate())
}

/// The color scale: from a full fall to a full rise.
fn scale() -> View {
    let full = format::signed_percent(FULL_CHANGE);
    let end = |text: Text| text.flex_none().text_size(px(10.0)).tabular_nums();
    let swatches = SCALE.map(|part| {
        let tint = MIN_TINT + (MAX_TINT - MIN_TINT) * strength(part * FULL_CHANGE) as f32;
        let role = if part > 0.0 {
            theme::POSITIVE
        } else {
            theme::NEGATIVE
        };
        view()
            .w(px(SWATCH_WIDTH))
            .h(px(SWATCH_HEIGHT))
            .flex_none()
            .bg(role.opacity(tint))
    });
    view()
        .h_full()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(CELL_PADDING))
        .border_l_1()
        .border_color(theme::BORDER)
        .text_color(theme::TEXT_FAINT)
        .role(AccessibilityRole::Image)
        .label(format!(
            "Tile color: from {} in 24 hours to {full}",
            format::signed_percent(-FULL_CHANGE)
        ))
        .test_id("market-heatmap-scale")
        .child(end(text(format::signed_percent(-FULL_CHANGE))))
        // On what the tiles are on, so a swatch is a tile's color.
        .child(
            view()
                .flex_none()
                .flex_row()
                .bg(theme::BACKGROUND)
                .children(swatches),
        )
        .child(end(text(full.clone())))
}

/// The market read out: its pair, then its tags.
fn name(read: Memo<Option<Cell>>) -> View {
    let of = move |part: fn(&Cell) -> &Rc<str>| {
        move || {
            read.with(|cell| {
                cell.as_ref()
                    .map_or_else(String::new, |cell| part(cell).to_string())
            })
        }
    };
    view()
        .h_full()
        .flex_1()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(CELL_PADDING))
        .overflow_hidden()
        .test_id("market-heatmap-name")
        .child(
            text(of(|cell| &cell.symbol))
                .flex_none()
                .number_of_lines(1)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::TEXT),
        )
        .child(
            tag_text(text(of(|cell| &cell.tags)))
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .text_color(theme::TEXT_FAINT),
        )
}

/// A figure's cell of the strip: `width` wide, its content at its far
/// edge, a line before it.
fn figure(width: f32, test_id: &str) -> View {
    view()
        .h_full()
        .w(px(width))
        .flex_none()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .px(px(CELL_PADDING))
        .border_l_1()
        .border_color(theme::BORDER)
        .test_id(test_id)
}

/// A figure, at its cell's far edge.
fn number(content: impl Fn() -> String + 'static) -> Text {
    text(content)
        .flex_1()
        .min_w(px(0.0))
        .text_right()
        .number_of_lines(1)
        .tabular_nums()
}

/// What is loading, missing or wrong, each in a strip under the readout.
fn notices(session: &Rc<Heatmap>, saved: Memo<HeatmapSettings>) -> AnyElement {
    let (status, dated, board) = (session.status, session.dated, session.board);
    let said = computed(move || {
        let (exchange, product, measure) = saved.with(|settings| {
            (
                exchanges::display_name(settings.exchange()).to_owned(),
                product_label(settings.product()).to_lowercase(),
                settings.measure(),
            )
        });
        let mut said: Vec<(String, Voice)> = Vec::new();
        match status.get() {
            Status::Loading => said.push(("Loading exchanges…".to_owned(), Voice::Plain)),
            Status::Failed(why) => {
                said.push((format!("Could not load exchanges: {why}"), Voice::Failed));
            }
            Status::Unserved => said.push((
                format!(
                    "{exchange} has no statistics of {product}. Choose another exchange or \
                     product in the settings."
                ),
                Voice::Waiting,
            )),
            Status::Ready => board.with(|board| {
                let board = &board.0;
                said.extend(
                    board
                        .messages
                        .iter()
                        .map(|message| (message.clone(), Voice::Waiting)),
                );
                if board.unserved {
                    said.push((
                        format!(
                            "{exchange} does not publish open interest for its {product}: the \
                             tiles are sized by 24h volume."
                        ),
                        Voice::Waiting,
                    ));
                }
                if board.awaited > 0 {
                    said.push((
                        format!(
                            "The open interest of {} of {} markets is not read yet: it comes in \
                             the first minutes, the largest markets first.",
                            board.awaited, board.listed
                        ),
                        Voice::Plain,
                    ));
                }
                let hours = board.cells.iter().filter(|cell| cell.hours).count();
                if hours > 0 && !dated.get() {
                    said.push((
                        format!(
                            "{exchange} publishes neither a 24h change nor hourly candles of \
                             {product}: the tiles are not colored."
                        ),
                        Voice::Plain,
                    ));
                }
                if let Some((count, why)) = &board.uncolored {
                    said.push((
                        format!(
                            "{count} of {} tiles are not colored: {why}",
                            board.cells.len()
                        ),
                        Voice::Waiting,
                    ));
                }
                if board.cells.is_empty() {
                    let nothing = if board.waiting || !board.answered {
                        format!("Loading {exchange} statistics…")
                    } else if board.listed == 0 {
                        format!("{exchange} lists no {product}.")
                    } else {
                        format!(
                            "No market of {exchange} reports {} to size it by.",
                            if board.unserved {
                                Measure::Volume
                            } else {
                                measure
                            }
                            .label()
                            .to_lowercase()
                        )
                    };
                    // An error, or what is not read yet, already says why
                    // there is nothing.
                    if board.waiting || (board.messages.is_empty() && board.awaited == 0) {
                        said.push((nothing, Voice::Plain));
                    }
                }
            }),
        }
        said
    });
    dynamic(move || {
        said.get()
            .into_iter()
            .map(|(said, voice)| {
                strip(said, voice)
                    .flex_none()
                    .border_b_1()
                    .border_b_color(theme::BORDER)
            })
            .collect::<Vec<_>>()
    })
}

/// The map: its tiles, in the room left under the strips.
fn tiles(
    map: Memo<Shared<Vec<Placed>>>,
    room: Signal<(f32, f32)>,
    focus: Signal<Option<usize>>,
    tab: &TabContext<HeatmapSettings>,
) -> View {
    let tab = tab.clone();
    let count = computed(move || map.with(|map| map.0.len()));
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .relative()
        .overflow_hidden()
        .test_id("market-heatmap-map")
        .on_layout(move |bounds: &Bounds<Points>| {
            // Whole points: a seam is one of them.
            room.set((
                bounds.size.width.0.floor().max(0.0),
                bounds.size.height.0.floor().max(0.0),
            ));
        })
        .on_mouse_leave(move |_: &MouseEvent| focus.set(None))
        .child(each(
            move || (0..count.get()).collect::<Vec<_>>(),
            |at: &usize| *at,
            move |at, _| tile(at.get_untracked(), map, focus, &tab),
        ))
}

/// The tile at place `at` of the map: whichever market is there now. A press
/// reads it out, and sends the market it went down on to the link color, once
/// the directory lists it.
fn tile(
    at: usize,
    map: Memo<Shared<Vec<Placed>>>,
    focus: Signal<Option<usize>>,
    tab: &TabContext<HeatmapSettings>,
) -> View {
    let tab = tab.clone();
    let placed = computed(move || map.with(|map| map.0.get(at).cloned()));
    let edge = move |read: fn(&Placed) -> f32| {
        move || px(placed.with(|placed| placed.as_ref().map_or(0.0, read)))
    };
    let label = computed(move || {
        placed.with(|placed| placed.as_ref().map_or(Label::None, |placed| placed.label))
    });
    let written = move |write: fn(&Cell) -> String| {
        move || placed.with(|placed| placed.as_ref().map_or_else(String::new, |p| write(&p.cell)))
    };
    // A tile too small to see has no line either.
    let unseen = move || {
        placed.with(|placed| {
            placed
                .as_ref()
                .is_none_or(|placed| placed.width < 1.0 || placed.height < 1.0)
        })
    };
    let tile = view()
        .absolute()
        .left(edge(|placed| placed.left))
        .top(edge(|placed| placed.top))
        .w(edge(|placed| placed.width))
        .h(edge(|placed| placed.height))
        .flex_col()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .border_r_1()
        .border_b_1()
        .border_color(theme::BORDER)
        .bg(move || {
            placed.with(|placed| {
                placed.as_ref().map_or_else(
                    || theme::SURFACE.get(),
                    |placed| fill(placed.cell.tone(), placed.cell.strength()),
                )
            })
        })
        .text_color(theme::TEXT)
        .style_when(unseen, |s| s.hidden())
        .role(AccessibilityRole::Button)
        .label(written(|cell| {
            format!(
                "{} {}, {} in 24 hours, volume {}, open interest {}",
                cell.symbol,
                cell.tags,
                cell.change_text(),
                cell.figure(Measure::Volume),
                cell.figure(Measure::OpenInterest),
            )
        }))
        .accessibility_state(move || AccessibilityState {
            selected: focus.get() == Some(at),
            ..Default::default()
        })
        .test_id(&format!("market-heatmap-tile-{at}"))
        .active(|s| s.bg(theme::BORDER))
        .on_mouse_enter(move |_: &MouseEvent| focus.set(Some(at)))
        .child(
            text(written(|cell| cell.name.to_string()))
                .number_of_lines(1)
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(move || px(label.get().sizes().0))
                .style_when(move || label.get() == Label::None, |s| s.hidden()),
        )
        .child(
            text(written(Cell::change_text))
                .number_of_lines(1)
                .font_weight(FontWeight::MEDIUM)
                .tabular_nums()
                .text_size(move || px(label.get().sizes().1))
                .style_when(move || !label.get().both(), |s| s.hidden()),
        )
        .child(
            // The tile read out: framed inside its own edges.
            view()
                .absolute()
                .inset_0()
                .border_1()
                .border_color(theme::ACCENT)
                .pointer_events(PointerEvents::None)
                .style_when(move || focus.get() != Some(at), |s| s.hidden()),
        );
    aimed(
        tile,
        move || {
            placed.with(|placed| {
                placed
                    .as_ref()
                    .and_then(|placed| placed.cell.market.clone())
            })
        },
        move |market| {
            focus.set(Some(at));
            if let Some(market) = market {
                tab.link_market(&market);
            }
        },
    )
}
