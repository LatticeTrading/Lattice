//! A long list's vertical scrolling, which the app drives itself instead
//! of the platform, so the rows the list shows are always bound (the
//! Market Screener's rows, the market picker's results).
//!
//! A scroll the platform makes natively (its scrollbar, the wheel) moves
//! the list's offset on the main thread at once, and the engine binds the
//! rows coming into view later: scrolled further ahead of it than the rows
//! kept bound around the viewport, the list shows rows not bound yet. A
//! non-animated `scroll_to_offset` from the app moves the core's window of
//! rows and binds the new ones in the commit that sends the scroll, so the
//! offset never gets ahead of its rows. So the list does not scroll by
//! itself: the wheel over it, the scroll keys while the pointer is over it,
//! its own scrollbar and its owner's jumps all set one offset
//! ([`RowScroll`]), which goes to the list at most once an engine turn. A
//! fast drag sends its latest position, never a queue of old ones: the rows
//! and the thumb may trail the pointer, but never show blank. Sideways
//! scrolling stays native (the screener's horizontal scroll view and its
//! pinned symbol column).
//!
//! The list must be a `list` of rows all one height (no padding or
//! separators; a header or a footer says its height to
//! [`RowScroll::header`] or [`RowScroll::footer`]), with
//! `.scrollable(false)`, `.scrollbar(false)`,
//! `.on_wheel(.. scroll.wheel(event))` and
//! `.on_layout(.. scroll.measure(height))`.
//!
//! A list whose rows have keys keeps the rows in view where they are when
//! others come or go above them, which moves its offset: its owner tells
//! [`RowScroll::keep_up`] when its rows change.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use nsh_core::{
    AccessibilityActionDef, AccessibilityValue, element::Spawned, keymap::When, prelude::*,
    scroll::KEY_LINE,
};

use crate::theme;

/// A wheel line in points, as the platform scrolls one (a notch is the
/// system's lines per notch, three by default).
const WHEEL_LINE: f32 = 16.0;
/// The share of the viewport a page scrolls (the rest stays in view), as
/// the platform's page keys do.
const PAGE: f32 = 0.875;
/// The scrollbar's width.
const BAR: f32 = 10.0;
/// The thumb's inset from the track's sides.
const THUMB_INSET: f32 = 2.0;
/// The shortest thumb, however many rows there are.
const MIN_THUMB: f32 = 24.0;
/// How long the track is held before it pages again, and how often then.
const REPEAT_DELAY: Duration = Duration::from_millis(300);
const REPEAT_EVERY: Duration = Duration::from_millis(50);

/// Where a scroll key moves the rows.
#[derive(Clone, Copy)]
enum Step {
    By(f32),
    Pages(f32),
    Start,
    End,
}

/// The scroll keys: those the platform's keyboard scrolling takes along a
/// list (Left and Right stay its own, for a sideways scroll).
const KEYS: [(&str, Step); 10] = [
    ("up", Step::By(-KEY_LINE.0)),
    ("down", Step::By(KEY_LINE.0)),
    ("pageup", Step::Pages(-1.0)),
    ("pagedown", Step::Pages(1.0)),
    ("space", Step::Pages(1.0)),
    ("shift+space", Step::Pages(-1.0)),
    ("home", Step::Start),
    ("end", Step::End),
    ("ctrl+home", Step::Start),
    ("ctrl+end", Step::End),
];

/// The rows' vertical offset: the one place it is kept, the latest asked
/// for, within the rows. Every scroll goes through [`RowScroll::to`].
#[derive(Clone, Copy)]
pub struct RowScroll {
    /// Every row's height.
    row: f32,
    /// Where the rows are scrolled to, `[0, max]`.
    target: Signal<f32>,
    /// The rows' viewport height, as laid out.
    viewport: Signal<f32>,
    /// How many rows there are.
    count: Memo<usize>,
    /// How tall what scrolls over the rows and under them is.
    header: Signal<f32>,
    footer: Signal<f32>,
    /// The furthest offset: the rows' height past the viewport.
    max: Memo<f32>,
}

impl RowScroll {
    /// The offset of `list`, a list of `count` rows `row_height` tall (no
    /// padding or separators), which sends it to the list once a turn while
    /// it changes.
    pub fn new(list: ElementRef, row_height: f32, count: impl Fn() -> usize + 'static) -> Self {
        let row = row_height;
        let target = signal(0.0_f32);
        let viewport = signal(0.0_f32);
        let count = computed(count);
        let (header, footer) = (signal(0.0_f32), signal(0.0_f32));
        let max = computed(move || {
            let content = header.get() + count.get() as f32 * row + footer.get();
            (content - viewport.get()).max(0.0)
        });
        // Fewer rows (a narrower search) or a taller viewport: still within
        // the rows.
        effect(move || {
            let max = max.get();
            if target.get_untracked() > max {
                target.set(max);
            }
        });
        // The writes of a turn send one scroll, of where the last left the
        // offset: a task runs once the turn's events are handled, before
        // its commit. Spawned under the table, not this effect, which runs
        // again (and would end it) on the next write.
        let owner = Owner::current();
        let pending = Rc::new(Cell::new(false));
        let first = Cell::new(true);
        effect(move || {
            target.with(|_| ());
            if first.replace(false) || pending.replace(true) {
                return;
            }
            let pending = pending.clone();
            owner.run(|| {
                spawn(async move {
                    pending.set(false);
                    list.scroll_to_offset(px(target.get_untracked()), false);
                })
            });
        });
        Self {
            row,
            target,
            viewport,
            count,
            header,
            footer,
            max,
        }
    }

    /// What the list has over its rows is `height` tall.
    pub fn header(self, height: f32) {
        self.header.set(height);
    }

    /// What the list has under its rows is `height` tall.
    pub fn footer(self, height: f32) {
        self.footer.set(height);
    }

    /// The rows of `list`, which have keys, changed: the list may have moved
    /// its offset to keep those in view where they are, and this offset
    /// becomes that one, unless something scrolled the rows meanwhile.
    pub fn keep_up(self, list: ElementRef) {
        let before = self.target.get_untracked();
        if before <= 0.0 {
            // At the start the rows that arrive show.
            return;
        }
        let place = list.measure_scroll_position();
        spawn(async move {
            let Some(place) = place.await else {
                return;
            };
            if self.target.try_get() == Some(before) {
                let row = place.index as f32 * self.row;
                self.to(self.header.get_untracked() + row + place.offset.0);
            }
        });
    }

    /// Scrolls the rows to `offset` (within them).
    pub fn to(self, offset: f32) {
        let max = self.max.get_untracked();
        self.target.set(offset.clamp(0.0, max));
    }

    /// Scrolls the rows by `delta` (positive: towards the end).
    pub fn by(self, delta: f32) {
        self.to(self.target.get_untracked() + delta);
    }

    /// Scrolls the rows by `pages` viewports, less a little, so the rows at
    /// the edge stay in view.
    pub fn page(self, pages: f32) {
        let page = (self.viewport.get_untracked() * PAGE).max(KEY_LINE.0);
        self.by(pages * page);
    }

    /// Scrolls just enough to show the row at `index` whole (the keyboard's
    /// current row).
    pub fn reveal(self, index: usize) {
        let top = self.header.get_untracked() + index as f32 * self.row;
        let bottom = top + self.row;
        let (offset, viewport) = (self.target.get_untracked(), self.viewport.get_untracked());
        if top < offset {
            self.to(top);
        } else if bottom > offset + viewport {
            self.to(bottom - viewport);
        }
    }

    /// Scrolls so that the top of the row at `index` is in the middle of the
    /// viewport; whether it could: not before the viewport is laid out
    /// (tracked).
    pub fn center(self, index: usize) -> bool {
        let viewport = self.viewport.get();
        if viewport <= 0.0 {
            return false;
        }
        let top = self.header.get_untracked() + index as f32 * self.row;
        self.to(top - viewport / 2.0);
        true
    }

    /// Where the rows are scrolled to (tracked).
    pub fn offset(self) -> f32 {
        self.target.get()
    }

    /// Whether the rows have a viewport to be scrolled in yet (tracked).
    pub fn is_laid_out(self) -> bool {
        self.viewport.get() > 0.0
    }

    /// Whether the rows are scrolled away from the first (tracked).
    pub fn scrolled(self) -> bool {
        self.target.get() > 0.0
    }

    /// Whether the last row shows, or would with a row more of scrolling
    /// (tracked): when what comes after it is asked for.
    pub fn at_end(self) -> bool {
        self.viewport.get() > 0.0 && self.target.get() >= self.max.get() - self.row
    }

    /// The rows' viewport is `height` tall.
    pub fn measure(self, height: f32) {
        self.viewport.set(height);
    }

    /// `list` scrolled by this offset: the four calls the list needs, made
    /// together so none is missed. The platform neither scrolls it nor
    /// draws its scrollbar, the wheel over it goes here, and its laid-out
    /// height is the viewport. Its rows must all be one height (no padding
    /// or separators).
    pub fn drive(self, list: List) -> List {
        list.scrollable(false)
            .scrollbar(false)
            .on_layout(move |bounds: &Bounds<Points>| self.measure(bounds.size.height.0))
            .on_wheel(move |event: &WheelEvent| self.wheel(event))
    }

    fn step(self, step: Step) {
        match step {
            Step::By(delta) => self.by(delta),
            Step::Pages(pages) => self.page(pages),
            Step::Start => self.to(0.0),
            Step::End => self.to(f32::MAX),
        }
    }

    /// A wheel or touchpad over the rows. A sideways one (Shift + wheel,
    /// a tilted wheel, a touchpad swiped sideways) and Control + wheel are
    /// left to the platform: the table scrolls sideways natively, and
    /// zooms.
    pub fn wheel(self, event: &WheelEvent) {
        if event.modifiers.ctrl || (event.modifiers.shift && !event.delta.precise()) {
            return;
        }
        let delta = event.delta.points(px(WHEEL_LINE));
        if delta.x.0.abs() > delta.y.0.abs() {
            return;
        }
        self.by(delta.y.0);
    }

    /// Binds the scroll keys while `active` (the pointer is over the table,
    /// as the platform's keyboard scrolling follows it) and no text input
    /// has the focus. A bound key is the table's even at an edge: the
    /// platform would give it to the sideways scroll instead.
    pub fn bind_keys(self, active: impl Fn() -> bool + 'static) {
        effect(move || {
            if !active() {
                return;
            }
            let options = KeyOptions {
                when: When::NotEditing,
                repeat: true,
                ..KeyOptions::default()
            };
            for (keys, step) in KEYS {
                on_key_with(keys, options, move |_| self.step(step));
            }
        });
    }

    /// The scrollbar, named `label`, the rows' height: dragging its thumb
    /// scrolls the rows, and pressing the track pages towards the pointer
    /// (again while held). Hidden while every row shows; the caller places
    /// it.
    pub fn scrollbar(self, label: &'static str) -> View {
        let Self {
            row,
            target,
            viewport,
            count,
            header,
            footer,
            max,
        } = self;
        let thumb = computed(move || {
            let view = viewport.get();
            let content = header.get() + count.get() as f32 * row + footer.get();
            if content <= view {
                return view;
            }
            (view * view / content).max(MIN_THUMB).min(view)
        });
        let top = computed(move || {
            let (max, travel) = (max.get(), (viewport.get() - thumb.get()).max(0.0));
            if max <= 0.0 {
                0.0
            } else {
                target.get() / max * travel
            }
        });
        let dragging = signal(false);
        let start = Rc::new(Cell::new(0.0_f32));
        let (grant_start, move_start) = (start.clone(), start);
        let handle = view()
            .absolute()
            .left(px(THUMB_INSET))
            .right(px(THUMB_INSET))
            .top(move || px(top.get()))
            .h(move || px(thumb.get()))
            .rounded_full()
            .bg(theme::TEXT_FAINT.opacity(0.6))
            .hover(|s| s.bg(theme::TEXT_FAINT))
            .style_when(move || dragging.get(), |s| s.bg(theme::TEXT_MUTED))
            .claim_touches(TouchClaim::on_start())
            .keep_touches(true)
            .on_responder_grant(move |_: &ResponderEvent| {
                grant_start.set(target.get_untracked());
                dragging.set(true);
            })
            .on_responder_move(move |event: &ResponderEvent| {
                let travel = (viewport.get_untracked() - thumb.get_untracked()).max(0.0);
                if travel > 0.0 {
                    let per_point = max.get_untracked() / travel;
                    self.to(move_start.get() + event.gesture.delta.y.0 * per_point);
                }
            })
            .on_responder_release(move |_: &ResponderEvent| dragging.set(false))
            .on_responder_terminate(move |_: &ResponderEvent| dragging.set(false));

        // A track press pages once, then again while held until the thumb
        // reaches the pointer.
        let owner = Owner::current();
        let pointer = Rc::new(Cell::new(0.0_f32));
        let repeat = Rc::new(RefCell::new(None::<Spawned<()>>));
        let towards = move |y: f32| {
            let top = top.get_untracked();
            if y < top {
                -1.0
            } else if y > top + thumb.get_untracked() {
                1.0
            } else {
                0.0
            }
        };
        let stop = {
            let repeat = repeat.clone();
            move || {
                let held = repeat.borrow_mut().take();
                if let Some(held) = held {
                    held.cancel();
                }
            }
        };
        let (grant_pointer, move_pointer) = (pointer.clone(), pointer);
        let grant_repeat = repeat;
        let (release_stop, terminate_stop) = (stop.clone(), stop.clone());
        let rows_label = move || {
            let rows = count.get();
            let offset = target.get() - header.get();
            let first = (offset / row).floor() as usize;
            let last = ((offset + viewport.get()) / row).ceil() as usize;
            format!(
                "Rows {} to {} of {rows}",
                (first + 1).min(rows),
                last.min(rows)
            )
        };
        view()
            .w(px(BAR))
            .hover(|s| s.bg(theme::SURFACE))
            .style_when(move || max.get() <= 0.0, |s| s.hidden())
            .role(AccessibilityRole::Adjustable)
            .label(label)
            .accessibility_value(move || {
                Some(AccessibilityValue {
                    min: Some(0.0),
                    max: Some(max.get().round()),
                    now: Some(target.get().round()),
                    text: Some(rows_label().into()),
                    ..Default::default()
                })
            })
            .accessibility_actions(vec![
                AccessibilityActionDef {
                    name: "increment".into(),
                    label: None,
                },
                AccessibilityActionDef {
                    name: "decrement".into(),
                    label: None,
                },
            ])
            .on_accessibility_action(move |name: &str| match name {
                "increment" => self.page(1.0),
                "decrement" => self.page(-1.0),
                _ => {}
            })
            .on_wheel(move |event: &WheelEvent| self.wheel(event))
            .claim_touches(TouchClaim::on_start())
            .keep_touches(true)
            .on_responder_grant(move |event: &ResponderEvent| {
                stop();
                let y = event.location.y.0;
                grant_pointer.set(y);
                let direction = towards(y);
                if direction == 0.0 {
                    return;
                }
                self.page(direction);
                let pointer = grant_pointer.clone();
                let held = owner.run(|| {
                    spawn(async move {
                        timer(REPEAT_DELAY).await;
                        while towards(pointer.get()) == direction {
                            self.page(direction);
                            timer(REPEAT_EVERY).await;
                        }
                    })
                });
                *grant_repeat.borrow_mut() = Some(held);
            })
            .on_responder_move(move |event: &ResponderEvent| move_pointer.set(event.location.y.0))
            .on_responder_release(move |_: &ResponderEvent| release_stop())
            .on_responder_terminate(move |_: &ResponderEvent| terminate_stop())
            .child(handle)
    }
}
