//! What the widgets that plot a series over time share (the Chart and the
//! Premium/Arb Chart), so that it exists once: the Chart's GPU plot, the
//! old app's `chart-gl` engine, which both of its charts drew with too.
//!
//! - [`viewport`]: where the plot looks ([`Viewport`]: its slots, its pan
//!   and the price range once the user set one);
//! - [`scene`]: what a series, a viewport and a plot size draw ([`Scene`]),
//!   as candles or as a line ([`Mode`]), or as other bars than the
//!   series' where a widget draws those (the Chart's Heikin-Ashi);
//! - [`roll`]: how the bars are cut into the tiles that draw them, and how
//!   a pan moves those instead of drawing them again, with the layers a
//!   widget lays on the bars ([`on_bars`], [`Stretch`]);
//! - [`shader`]: the WGSL program that draws a tile of a scene (which says
//!   how NSH runs it);
//! - [`view`]: the plot's view ([`plot_view`]): its tiles, axes, newest
//!   price, status and crosshair, and the pointer's handling, which a
//!   widget may take presses from ([`Pointer`]: its drawing tools), with
//!   where a widget places what it lays beside and under the plot's
//!   header ([`header_end`], [`UNDER_HEADER`]);
//! - [`timeline`]: when a series' slots are ([`Timeline`]), for what a
//!   widget fixes to a time;
//! - [`panes`]: the panes under the plot's area, each with a scale of its
//!   own on the plot's slots ([`Pane`]), for what a widget draws beside
//!   its series on another scale (the Chart's indicators);
//! - [`series`]: the series of one value over time a widget plots
//!   ([`bars_of`]), the stretch of a history it plots ([`Range`]) and how
//!   its line is drawn about a baseline ([`Style`]);
//! - [`line`]: a line a widget draws over a plot beside the plot's own
//!   ([`polyline`], [`stroke`]), in the plot's values or on a scale of its
//!   own, the room it needs ([`extent`]) and the colors several have
//!   ([`PALETTE`]);
//! - [`session`]: a widget's plot of a series as its session keeps it
//!   ([`SeriesPlot`]), which draws what the widget states of the series
//!   ([`Series`]) each time that changes, for the widgets that plot one
//!   series a reply at a time;
//! - [`block`]: a widget's plot as a block of its view, with its badges,
//!   its figures and what it draws across the plot ([`plot_block`],
//!   [`figure`]);
//! - [`Plot`]: a plot's state, which its widget's session keeps, and when
//!   it is drawn.
//!
//! A series is bars, oldest first: candles, or one price a bar for a line.
//! Its feed tells the session of each change from the socket's callback,
//! where the session only marks the plot ([`Plot::marker`]). While the
//! widget shows ([`Plot::drive`]), the session makes the scene the view
//! draws ([`Plot::frame`], [`Plot::show`]) at most once a frame, and at
//! once when the viewport moves or the plot is resized. A hidden plot does
//! none of it. While it is panned, fitted prices that would move nothing by
//! half a pixel stay as they show, and fit exactly once the pan rests. The viewport lives in the session, so a plot is where it
//! was left when its page shows again.
//!
//! A widget that wants panes says how much of the plot's height each takes
//! ([`Plot::set_panes`]), gives each frame's scene what each shows
//! ([`Plot::paned`]) and shows its plot with [`paned_view`]. [`Plot::size`]
//! stays the area's, over the panes, so what is placed by it stays on the
//! bars. A widget that asks for none (every one but the Chart) has a plot
//! as it was before there were panes.

mod block;
mod line;
mod panes;
mod roll;
mod scene;
mod series;
mod session;
mod shader;
#[cfg(test)]
mod tests;
mod timeline;
mod view;
mod viewport;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use nsh_core::prelude::*;

/// Where a line goes, which the tests of a widget that draws one read.
#[cfg(test)]
pub(crate) use self::line::polyline;
pub(crate) use self::{
    block::{LINE, figure, plot_block},
    line::{PALETTE, extent, stroke, value_in},
    panes::{DEFAULT_SHARE, Pane, Scale, Strip, share},
    roll::Stretch,
    scene::{Figures, Laid, Mode, Scene},
    series::{Range, Style, bars_of, moved},
    session::{Refit, Room, Series, SeriesPlot},
    timeline::Timeline,
    view::{
        AREA_ORIGIN, BOTTOM, GRID, GRID_ROWS, HEADER_ORIGIN, PlotLook, Pointer, RIGHT, Times,
        UNDER_HEADER, area, header, header_end, header_room, on_bars, paned_view, plot_view,
    },
    viewport::{DEFAULT_CANDLES, DEFAULT_TICKS, FIT_ROOM, Prices, Viewport},
};
use self::{roll::Roll, scene::Onto};
use super::Shared;
use crate::data::ferris::Candle;

/// How long after the last step of a pan its prices are fitted exactly.
const REST: Duration = Duration::from_millis(100);

/// A plot's state: where it looks, and the scene its view shows.
pub(crate) struct Plot {
    /// What the view shows, updated while the widget is visible.
    pub scene: Signal<Shared<Scene>>,
    /// Where the plot looks.
    pub viewport: Signal<Viewport>,
    /// The size of the plot's area in points, which the view measures:
    /// what is left of its room over its panes.
    pub size: Signal<(f32, f32)>,
    /// Where its panes are under its area, top to bottom: none for a plot
    /// without.
    pub panes: Signal<Vec<Strip>>,
    /// The share of the room each pane takes, as the widget asked.
    shares: RefCell<Vec<f32>>,
    /// The room the view measured for the area and the panes together.
    room: Cell<(f32, f32)>,
    /// Where the pointer is over the plot, in points from its top left,
    /// which the view says: what the crosshair follows, and what a widget
    /// shows of its own for the bar under it.
    pub pointer: Signal<Option<(f32, f32)>>,
    /// The device pixels a point has on the screen it shows on.
    pixels: Rc<Cell<f32>>,
    /// The bars as they were last cut into what draws them.
    roll: Cell<Option<Roll>>,
    /// How many times the user moved the viewport, and had when the scene
    /// was last made.
    moves: Cell<u64>,
    drawn_at: Cell<u64>,
    /// The scene last made shows a range near the one that fits
    /// ([`Scene::is_held`]).
    held: Rc<Cell<bool>>,
    /// It fitted the prices, rather than showing the user's.
    fitted: Cell<bool>,
    /// The series changed (or the widget asked) since the scene was made.
    dirty: Rc<Cell<bool>>,
    /// Bumped when `dirty` is set, so a visible plot schedules a frame.
    wake: Signal<u64>,
    mark: Rc<dyn Fn()>,
}

impl Plot {
    /// A plot with nothing to draw yet, which looks at the newest
    /// `visible` slots. Made under the session's owner, which its signals
    /// live as long as.
    pub fn new(mode: Mode, visible: f64) -> Rc<Self> {
        let dirty = Rc::new(Cell::new(true));
        let wake = signal(0_u64);
        let mark: Rc<dyn Fn()> = {
            let (dirty, wakes) = (dirty.clone(), Cell::new(0_u64));
            Rc::new(move || {
                if !dirty.replace(true) {
                    wakes.set(wakes.get().wrapping_add(1));
                    wake.try_set(wakes.get());
                }
            })
        };
        Rc::new(Self {
            scene: signal(Shared::new(Scene::empty(mode))),
            viewport: signal(Viewport::showing(visible)),
            size: signal((1.0_f32, 1.0_f32)),
            panes: signal(Vec::new()),
            shares: RefCell::default(),
            room: Cell::new((1.0, 1.0)),
            pointer: signal(None),
            pixels: Rc::new(Cell::new(1.0)),
            roll: Cell::new(None),
            moves: Cell::new(0),
            drawn_at: Cell::new(0),
            held: Rc::default(),
            fitted: Cell::new(true),
            dirty,
            wake,
            mark,
        })
    }

    /// Says the series changed since the plot drew it. What a feed's
    /// `on_change` calls: it only sets a flag.
    pub fn marker(&self) -> Rc<dyn Fn()> {
        self.mark.clone()
    }

    /// [`Self::marker`], called.
    pub fn mark(&self) {
        (self.mark)();
    }

    /// How many times the user moved the viewport ([`Self::move_view`]).
    pub fn moves(&self) -> u64 {
        self.moves.get()
    }

    /// Moves the viewport as the user asked: `change` gets it and the
    /// series' length, and gives the next one.
    pub fn move_view(&self, change: impl FnOnce(Viewport, usize) -> Viewport) {
        let bars = self.scene.with_untracked(|scene| scene.0.bars);
        self.moves.set(self.moves.get() + 1);
        self.viewport
            .set(change(self.viewport.get_untracked(), bars));
    }

    /// What the plot shows of `bars`, of which `added` came in after the
    /// newest since it last drew: the viewport kept on the bars it looked
    /// at, and their scene in `mode`. [`Self::show`] shows them.
    pub fn frame(&self, bars: &[Candle], added: u64, mode: Mode) -> (Viewport, Scene) {
        self.frame_with(bars, None, added, mode, |_, _, _| None)
    }

    /// The bars [`Self::frame_with`] merges into each bucket in `mode` as the
    /// plot looks now.
    pub fn bucket(&self, mode: Mode) -> usize {
        let (width, _) = self.size.get_untracked();
        Scene::bucket_of(&self.viewport.get_untracked(), mode, width)
    }

    /// [`Self::frame`] for a widget that draws more than the bars over
    /// them, or draws its bars another way than they are: `drawn`, when
    /// given, is a bar for each of `bars` as it is drawn, and `also` says
    /// how low and high what else is drawn goes on the slots under the
    /// plot, as [`Scene::build_on`] takes them.
    pub fn frame_with(
        &self,
        bars: &[Candle],
        drawn: Option<&[Candle]>,
        added: u64,
        mode: Mode,
        also: impl FnOnce(usize, usize, (f64, f64)) -> Option<(f64, f64)>,
    ) -> (Viewport, Scene) {
        let held = self.viewport.get_untracked().held(added, bars.len());
        let size = self.size.get_untracked();
        let look = Scene::look(bars.len(), added, &held, size.0, self.pixels.get());
        let before = self.roll.get();
        let roll = before.map_or_else(|| Roll::new(&look), |roll| roll.followed(&look));
        self.roll.set(Some(roll));
        // The bars at the edges change the fitted range at most steps of a
        // pan, most often by less than can be seen, and another range draws
        // everything again.
        let panned = self.drawn_at.replace(self.moves.get()) != self.moves.get()
            && before.is_some_and(|before| before.is_zoomed_as(&roll));
        let shown = self.scene.with_untracked(|shown| {
            let fitted = shown.0.bars > 0 && shown.0.height == size.1 && self.fitted.get();
            (panned && fitted).then_some(shown.0.prices)
        });
        let onto = Onto {
            size,
            pixels: f64::from(size.1 * self.pixels.get()),
            roll,
            shown,
        };
        let scene = Scene::build_on(bars, drawn, &held, mode, onto, also);
        self.held.set(scene.is_held(&held));
        self.fitted.set(held.prices.is_none());
        (held, scene)
    }

    /// Has the plot's area and its panes share `width` by `height` points:
    /// what the view measured for them.
    pub(super) fn measured(&self, width: f32, height: f32) {
        self.room.set((width.max(1.0), height.max(1.0)));
        self.arrange();
    }

    /// Gives the plot a pane a share of `shares`, each that much of its
    /// height ([`share`]), top to bottom; none takes them away. The area
    /// keeps the rest.
    pub fn set_panes(&self, shares: &[f32]) {
        if *self.shares.borrow() != shares {
            *self.shares.borrow_mut() = shares.to_vec();
            self.arrange();
        }
    }

    /// Makes pane `at` `height` points tall, as far as a pane goes, the
    /// others keeping their shares: what dragging its divider does.
    /// [`Self::pane_share`] is what it takes then.
    pub(super) fn resize_pane(&self, at: usize, height: f32) {
        let (_, room) = self.room.get();
        let wanted = panes::share_drawing(room, &self.shares.borrow(), at, height);
        self.set_pane_share(at, wanted);
    }

    /// Gives pane `at` `wanted` of the plot's height ([`share`]): what a
    /// cancelled drag of its divider puts back.
    pub(super) fn set_pane_share(&self, at: usize, wanted: f32) {
        match self.shares.borrow_mut().get_mut(at) {
            Some(held) => *held = wanted,
            None => return,
        }
        self.arrange();
    }

    /// The share of the plot's height pane `at` takes.
    pub(super) fn pane_share(&self, at: usize) -> Option<f32> {
        self.shares.borrow().get(at).map(|held| share(*held))
    }

    /// Divides the room between the area and the panes.
    fn arrange(&self) {
        let (width, room) = self.room.get();
        let (area, strips) = panes::layout(room, &self.shares.borrow());
        batch(|| {
            self.panes.try_set(strips);
            self.size.try_set((width, area));
        });
    }

    /// `scene` with the plot's panes, each showing what `scales` gives it
    /// (top to bottom; a pane with nothing in it none): what a widget with
    /// panes shows of [`Self::frame`]'s scene.
    pub fn paned(&self, scene: Scene, scales: Vec<Option<Scale>>) -> Scene {
        let mut scales = scales.into_iter();
        let panes = self.panes.with_untracked(|strips| {
            let panes = strips.iter().map(|strip| Pane {
                top: strip.top,
                height: strip.height,
                scale: scales.next().flatten(),
            });
            panes.collect::<Vec<_>>()
        });
        scene.with_panes(panes)
    }

    /// Shows what [`Self::frame`] made. Call it in the `batch` that sets
    /// what else the view shows.
    pub fn show(&self, held: Viewport, scene: Scene) {
        if self.viewport.with_untracked(|view| *view != held) {
            self.viewport.try_set(held);
        }
        self.scene.try_set(Shared::new(scene));
    }

    /// Runs `draw` a frame after the plot was marked, at most once a frame,
    /// and at once when the viewport moves or the plot is resized, under
    /// the current owner: call it where the widget's rendering work starts
    /// (`SessionScope::while_visible`). `draw` makes the scene and shows it.
    pub fn drive(&self, draw: impl Fn() + 'static) {
        let draw: Rc<dyn Fn()> = {
            let dirty = self.dirty.clone();
            Rc::new(move || {
                dirty.set(false);
                draw();
            })
        };
        // New bars: at most once a frame.
        {
            let (wake, dirty, draw) = (self.wake, self.dirty.clone(), draw.clone());
            effect(move || {
                wake.get();
                if dirty.get() {
                    let (draw, dirty) = (draw.clone(), dirty.clone());
                    spawn(async move {
                        next_frame().await;
                        if dirty.get() {
                            draw();
                        }
                    });
                }
            });
        }
        // A drag, a zoom or a resize (the plot's, or a pane's), or a screen
        // of another scale: at once.
        let (viewport, size, panes) = (self.viewport, self.size, self.panes);
        let (pixels, held, mark) = (self.pixels.clone(), self.held.clone(), self.mark.clone());
        effect(move || {
            viewport.get();
            size.get();
            panes.with(|_| ());
            pixels.set(pixel_ratio());
            untracked(|| draw());
            // Once the pan rests, exactly the prices that fit: this waits
            // under the effect, so the next step of the pan ends it.
            if held.get() {
                let (held, mark) = (held.clone(), mark.clone());
                spawn(async move {
                    timer(REST).await;
                    if held.get() {
                        mark();
                    }
                });
            }
        });
    }
}
