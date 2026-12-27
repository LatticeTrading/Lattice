//! A plot whose x axis is not time ([`XyPlot`]): one canvas over
//! [`Pen`](super::Pen), for what the shared plot ([`super::plot`]), whose
//! slots are times, cannot draw. Across may be a strike, the days to an
//! expiry, a maturity or a change in percent.
//!
//! - [`axis`]: its two axes ([`Axis`]): linear, logarithmic, square root or
//!   named places ([`Scale`]), fitted to what is drawn, balanced about zero
//!   or fixed ([`Ends`]);
//! - [`figure`]: what a widget has it draw ([`Figure`]): lines with gaps,
//!   dots of any size with a tail behind them, bars up and down from zero,
//!   alone or on each other, filled bands, upright markers with a label, and the corners' names;
//! - [`frame`]: where that goes on a plot of some size, and which item is
//!   nearest the pointer ([`Hit`], as [`Aim`] says);
//! - [`paint`]: the drawing;
//! - here: the plot's state and its view.
//!
//! A widget computes a [`Figure`] from its data and settings, makes an
//! [`XyPlot`] of it with its view (or in its session, to keep where it was
//! zoomed while its page is hidden), and shows [`XyPlot::view`] as an
//! [`XyLook`] says. The axes are where the shared plot has them: the values
//! up right of the plot, the ones across under it.
//!
//! Pointer:
//! - moving over it reads the item nearest: a ring about a dot, or a line
//!   up the place across, and a box with what the widget words of it
//!   ([`Readout`]);
//! - a press on an item does what the widget says ([`HitPress`]);
//! - where the widget asks for it, the wheel zooms the values across about
//!   the pointer (those up fit what shows), a drag then moves them, and a
//!   double click shows them all again. What a zoom shows is not saved. A
//!   widget whose figure turns to something else lets go of it
//!   ([`XyPlot::fit`]).

mod axis;
mod figure;
mod frame;
mod paint;
#[cfg(test)]
mod tests;

use std::{cell::Cell, rc::Rc};

use nsh_core::{element::color, prelude::*};

use self::frame::Frame;
pub(crate) use self::{
    axis::{Axis, Ends, Scale},
    figure::{Band, Bars, Dot, Figure, Gaps, Layer, Line, Marker},
    frame::{Aim, Hit},
};
use super::{
    CLICK_SLOP, Clicks, PointerFrames, Shared,
    plot::{AREA_ORIGIN, BOTTOM, RIGHT},
    wheel_factor, wheel_steps,
};
use crate::{
    theme::{self, Role},
    ui,
};

/// What a notch of the wheel toward the user widens the values across by
/// (the shared plot's).
const ZOOM: f64 = 1.1;
/// The readout's text size, its lines' height, the padding round them, how
/// far it is from what it reads, and how far apart a name and its value are.
const SIZE: f32 = 11.0;
const LINE: f32 = 14.0;
const PADDING: (f32, f32) = (8.0, 4.0);
const AWAY: f32 = 12.0;
const APART: usize = 2;
/// How far the ring about a dot is from it.
const RING: f32 = 3.0;

/// What the box beside the pointer says of an item.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Readout {
    /// Its first line.
    pub title: String,
    /// A line each under it: a name, in its color, and what it reads.
    pub rows: Vec<(String, String, Role)>,
}

/// What a press on an item does, as its widget says.
pub(crate) struct HitPress {
    /// Whether a press on it does anything now (tracked).
    pub offered: Box<dyn Fn(&Hit) -> bool>,
    pub press: Box<dyn Fn(&Hit)>,
}

/// What is written at the plot's left and right edge of what lies past
/// them, given the values across that show; nothing where it is empty.
pub(crate) type Edges = Box<dyn Fn((f64, f64)) -> [String; 2]>;

/// What a widget's plot shows besides its figure, and what the pointer does.
pub(crate) struct XyLook {
    /// What its test ids start with (`<id>-xy`, `<id>-hover`,
    /// `<id>-status`).
    pub id: &'static str,
    /// The room left over the plot for the widget's header, in points.
    pub head: f32,
    /// What the plot is to assistive tech, in words (tracked).
    pub label: Box<dyn Fn() -> String>,
    /// What it says in its middle while there is nothing to draw.
    pub status: Memo<SharedString>,
    pub aim: Aim,
    /// What the box says of an item (tracked).
    pub read: Box<dyn Fn(&Hit) -> Readout>,
    pub press: Option<HitPress>,
    /// Whether the wheel zooms.
    pub zoom: bool,
    pub edges: Option<Edges>,
}

/// A plot of a figure: how large it is, what it is zoomed to, and where the
/// pointer is over it.
#[derive(Clone, Copy)]
pub(crate) struct XyPlot {
    figure: Memo<Shared<Figure>>,
    frame: Memo<Shared<Frame>>,
    /// Its area's, in points.
    size: Signal<(f64, f64)>,
    /// The values across the user zoomed to; none shows them all.
    zoom: Signal<Option<(f64, f64)>>,
    pointer: Signal<Option<(f64, f64)>>,
}

impl XyPlot {
    /// A plot of `figure`.
    pub fn new(figure: Memo<Shared<Figure>>) -> Self {
        let size = signal((1.0_f64, 1.0_f64));
        let zoom = signal(None);
        let frame = computed(move || {
            let (size, zoom) = (size.get(), zoom.get());
            figure.with(|figure| Shared::new(Frame::of(&figure.0, size, zoom)))
        });
        Self {
            figure,
            frame,
            size,
            zoom,
            pointer: signal(None),
        }
    }

    /// The values across that show (tracked).
    pub fn shown(self) -> (f64, f64) {
        self.figure.with(|figure| {
            let axis = &figure.0.across;
            self.frame.with(|frame| frame.0.shown(axis))
        })
    }

    /// Shows all the values across again, as its axis ends.
    pub fn fit(self) {
        self.rezoom(None);
    }

    fn rezoom(self, next: Option<(f64, f64)>) {
        if self.zoom.get_untracked() != next {
            self.zoom.set(next);
        }
    }

    /// Reads `now` of the figure and its places, untracked.
    fn now<R>(self, now: impl FnOnce(&Figure, &Frame) -> R) -> R {
        self.figure
            .with_untracked(|figure| self.frame.with_untracked(|frame| now(&figure.0, &frame.0)))
    }

    /// The plot, as `look` says. It fills the room it is given.
    pub fn view(self, look: XyLook) -> View {
        let XyLook {
            id,
            head,
            label,
            status,
            aim,
            read,
            press,
            zoom,
            edges,
        } = look;
        let (left, top) = (AREA_ORIGIN.0, AREA_ORIGIN.1 + head);
        let (figure, frame, size, pointer) = (self.figure, self.frame, self.size, self.pointer);
        // Over no view of it yet.
        pointer.set(None);
        let hit = computed(move || {
            let at = pointer.get()?;
            frame.with(|frame| frame.0.hit(at, aim))
        });
        // A dot under the pointer brings its tail forward: the one thing on
        // the canvas that follows the pointer, from dot to dot.
        let lit = computed(move || {
            let hit = hit.get()?;
            figure.with(|figure| match figure.0.layers.get(hit.layer)? {
                Layer::Dots(dots) if !dots.get(hit.item)?.tail.is_empty() => {
                    Some((hit.layer, hit.item))
                }
                _ => None,
            })
        });
        let drawn = computed(move || {
            let lit = lit.get();
            let ink = |role: Role| color(role.get());
            let origin = (f64::from(left), f64::from(top));
            figure.with(|figure| {
                frame
                    .with(|frame| Shared::new(paint::paint(&figure.0, &frame.0, lit, origin, &ink)))
            })
        });
        let area = || {
            view()
                .absolute()
                .left(px(left))
                .top(px(top))
                .right(px(RIGHT))
                .bottom(px(BOTTOM))
        };
        view()
            .flex_1()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .relative()
            .overflow_hidden()
            .bg(theme::BACKGROUND)
            .text_color(theme::TEXT_MUTED)
            .on_layout(move |bounds: &Bounds<Points>| {
                let room = (
                    f64::from((bounds.size.width.0 - left - RIGHT).max(1.0)),
                    f64::from((bounds.size.height.0 - top - BOTTOM).max(1.0)),
                );
                if size.get_untracked() != room {
                    size.set(room);
                }
            })
            .child(
                canvas(move || drawn.with(|drawn| drawn.0.as_ref().clone()))
                    .absolute()
                    .size_full()
                    .test_id(&format!("{id}-xy-canvas")),
            )
            .children(edges.map(|edges| area().children(self.edge_words(edges))))
            .child(message(id, status, frame))
            .child(area().child(mark(hit, aim)))
            .child(area().child(self.readout(id, hit, read)))
            .child(self.surface(area(), id, label, aim, hit, press, zoom))
    }

    /// What lies past the edges, at the plot's bottom corners.
    fn edge_words(self, edges: Edges) -> [View; 2] {
        let words = computed(move || {
            if self.frame.with(|frame| frame.0.empty) {
                Default::default()
            } else {
                edges(self.shown())
            }
        });
        [0, 1].map(|at| {
            let edge = view().absolute().bottom(px(4.0));
            let edge = if at == 0 {
                edge.left(px(4.0))
            } else {
                edge.right(px(4.0))
            };
            edge.px(px(4.0))
                .bg(theme::BACKGROUND.opacity(0.85))
                .style_when(
                    move || words.with(|words: &[String; 2]| words[at].is_empty()),
                    |s| s.hidden(),
                )
                .child(
                    text(move || words.with(|words| words[at].clone()))
                        .number_of_lines(1)
                        .tabular_nums()
                        .text_size(px(10.0)),
                )
        })
    }

    /// The box beside the item under the pointer.
    fn readout(self, id: &str, hit: Memo<Option<Hit>>, read: Box<dyn Fn(&Hit) -> Readout>) -> View {
        let size = self.size;
        // Read again as the figure changes under a pointer that rests.
        let said = computed(move || hit.with(|hit| hit.as_ref().map(&read)));
        let of =
            move |read: &dyn Fn(&Readout) -> usize| said.with(|said| said.as_ref().map_or(0, read));
        let width = move || {
            let longest = of(&|said| {
                let row = |(name, value, _): &(String, String, Role)| {
                    name.chars().count() + APART + value.chars().count()
                };
                let rows = said.rows.iter().map(row);
                rows.chain([said.title.chars().count()]).max().unwrap_or(0)
            });
            super::width_of("0", f64::from(SIZE)) as f32 * longest as f32 + PADDING.0 * 2.0 + 2.0
        };
        let height = move || {
            let lines = of(&|said| said.rows.len() + 1);
            lines as f32 * LINE + PADDING.1 * 2.0 + 2.0
        };
        let place = move |read: fn(&Hit) -> f64| {
            hit.with(|hit| hit.as_ref().map_or(0.0, |hit| read(hit) as f32))
        };
        let from = move || {
            let away = place(|hit| hit.radius) + AWAY;
            let (at, width) = (place(|hit| hit.left), width());
            let room = size.get().0 as f32;
            let right = at + away;
            if right + width <= room {
                right
            } else {
                (at - away - width).max(0.0)
            }
        };
        let down = move || {
            let lowest = (size.get().1 as f32 - height()).max(0.0);
            (place(|hit| hit.top) - height() / 2.0).clamp(0.0, lowest)
        };
        let count = computed(move || of(&|said| said.rows.len()));
        let row = move |at: usize| {
            let part = move |part: fn(&(String, String, Role)) -> String| {
                said.with(|said| {
                    let row = said.as_ref().and_then(|said| said.rows.get(at));
                    row.map_or_else(String::new, part)
                })
            };
            let ink = move || {
                said.with(|said| {
                    let row = said.as_ref().and_then(|said| said.rows.get(at));
                    row.map_or(theme::TEXT_MUTED, |(_, _, ink)| *ink).get()
                })
            };
            view()
                .h(px(LINE))
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    text(move || part(|row| row.0.clone()))
                        .number_of_lines(1)
                        .text_color(ink),
                )
                .child(
                    text(move || part(|row| row.1.clone()))
                        .number_of_lines(1)
                        .tabular_nums(),
                )
        };
        view()
            .absolute()
            .left(move || px(from()))
            .top(move || px(down()))
            .w(move || px(width()))
            .flex_col()
            .px(px(PADDING.0))
            .py(px(PADDING.1))
            .bg(theme::PANEL.opacity(0.92))
            .border_1()
            .border_color(theme::BORDER)
            .text_color(theme::TEXT)
            .text_size(px(SIZE))
            .test_id(&format!("{id}-hover"))
            .style_when(move || said.with(Option::is_none), |s| s.hidden())
            .child(
                text(move || {
                    said.with(|said| {
                        said.as_ref()
                            .map_or_else(String::new, |said| said.title.clone())
                    })
                })
                .h(px(LINE))
                .inline_style(ui::middle())
                .number_of_lines(1)
                .font_weight(FontWeight::MEDIUM),
            )
            .child(each(
                move || (0..count.get()).collect::<Vec<_>>(),
                |at: &usize| *at,
                move |at, _| row(at.get_untracked()),
            ))
    }

    /// The surface over the plot's `area` that takes the pointer.
    #[expect(clippy::too_many_arguments, reason = "the parts of one look")]
    fn surface(
        self,
        area: View,
        id: &str,
        label: Box<dyn Fn() -> String>,
        aim: Aim,
        hit: Memo<Option<Hit>>,
        press: Option<HitPress>,
        zoom: bool,
    ) -> View {
        let pointer = self.pointer;
        let press = press.map(Rc::new);
        let frames = PointerFrames::default();
        let follow = move |at: Point<Points>| {
            frames.moved((at.x.0, at.y.0));
            pointer.set(Some((at.x.0.into(), at.y.0.into())));
        };
        let dragged = follow.clone();
        let grabs = {
            let press = press.clone();
            computed(move || {
                let offered = &press.as_ref()?.offered;
                hit.with(|hit| hit.as_ref().map(offered))
            })
        };
        // What a press went down on, and what showed then.
        let aimed = Rc::new(Cell::new(None::<Hit>));
        let origin = Rc::new(Cell::new(None::<(f64, f64)>));
        let clicks = Clicks::default();
        let (down, let_go) = (aimed.clone(), aimed.clone());
        let (began, ended, cancelled) = (origin.clone(), origin.clone(), origin.clone());
        let surface = area
            .cursor(Cursor::Crosshair)
            .style_when(
                move || grabs.get() == Some(true),
                |s| s.cursor(Cursor::Pointer),
            )
            .role(AccessibilityRole::Image)
            .label(label)
            .test_id(&format!("{id}-xy"))
            .on_mouse_move(move |event: &MouseEvent| follow(event.position))
            .on_mouse_leave(move |_: &MouseEvent| pointer.set(None))
            .claim_touches(TouchClaim::on_start())
            .keep_touches(true)
            .on_responder_grant(move |event: &ResponderEvent| {
                let at = (event.location.x.0.into(), event.location.y.0.into());
                self.now(|_, frame| {
                    down.set(frame.hit(at, aim));
                    began.set(frame.zoomed.then_some(frame.across));
                });
            })
            .on_responder_move(move |event: &ResponderEvent| {
                dragged(event.location);
                let by = event.gesture.delta.x.0;
                if let Some(origin) = origin.get()
                    && by.abs() > CLICK_SLOP
                {
                    let next = self
                        .now(|figure, frame| frame.dragged(&figure.across, origin, f64::from(by)));
                    self.rezoom(next);
                }
            })
            .on_responder_release(move |event: &ResponderEvent| {
                ended.set(None);
                let moved = event.gesture.delta;
                let still = moved.x.0.abs().max(moved.y.0.abs()) <= CLICK_SLOP;
                if let Some(hit) = aimed.take().filter(|_| still)
                    && let Some(press) = &press
                    && untracked(|| (press.offered)(&hit))
                {
                    (press.press)(&hit);
                }
                if zoom && clicks.doubled(event) {
                    self.fit();
                }
            })
            .on_responder_terminate(move |_: &ResponderEvent| {
                cancelled.set(None);
                let_go.set(None);
            });
        if !zoom {
            // The wheel is left to what scrolls around the plot.
            return surface;
        }
        surface.on_wheel(move |event: &WheelEvent| {
            let steps = wheel_steps(event);
            if steps == 0.0 || self.frame.with_untracked(|frame| frame.0.empty) {
                return;
            }
            let (factor, at) = (wheel_factor(steps, ZOOM), event.position.x.0);
            let next =
                self.now(|figure, frame| frame.zoomed_by(&figure.across, factor, f64::from(at)));
            self.rezoom(next);
        })
    }
}

/// What marks the item under the pointer: a ring about a dot, a line up the
/// plot at a place across.
fn mark(hit: Memo<Option<Hit>>, aim: Aim) -> View {
    let of = move |read: fn(&Hit) -> f64| {
        hit.with(|hit| hit.as_ref().map_or(0.0, |hit| read(hit) as f32))
    };
    let mark = view()
        .absolute()
        .style_when(move || hit.with(Option::is_none), |s| s.hidden());
    match aim {
        Aim::Across => mark
            .left(move || px(of(|hit| hit.left) - 0.5))
            .top(px(0.0))
            .bottom(px(0.0))
            .w(px(1.0))
            .bg(theme::ACCENT.opacity(0.75)),
        Aim::Nearest => {
            let reach = move || of(|hit| hit.radius) + RING;
            mark.left(move || px(of(|hit| hit.left) - reach()))
                .top(move || px(of(|hit| hit.top) - reach()))
                .size(move || px(reach() * 2.0))
                .rounded_full()
                .border_1()
                .border_color(theme::TEXT)
        }
    }
}

/// What the plot says in its middle while there is nothing to draw.
fn message(id: &str, status: Memo<SharedString>, frame: Memo<Shared<Frame>>) -> View {
    view()
        .absolute()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .px(px(16.0))
        .text_size(px(13.0))
        .style_when(move || !frame.with(|frame| frame.0.empty), |s| s.hidden())
        .child(
            text(move || status.get().to_string())
                .text_center()
                .test_id(&format!("{id}-xy-status")),
        )
}
