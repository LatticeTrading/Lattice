//! Picking the bar an anchored indicator starts at
//! ([`super::Kind::anchored`]) on the plot.
//!
//! A pick is armed for one indicator ([`Pick::arm`]): adding an anchored
//! kind from the menu arms it for the new one, and so does "Pick on
//! chart" in its settings, which moves an anchor it has. While one is
//! armed the next click on the plot is the pick's and not the drawing
//! tools' or the plot's ([`Picker`], the plot's [`Pointer`] before the
//! chart's editor): it saves the time of the bar under it (the oldest of
//! a bucket of bars, zoomed out) as the indicator's anchor, and the pick
//! is over. A press that is dragged picks nothing and leaves it armed.
//! Escape puts it away, as does an indicator being added or removed.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use nsh_core::prelude::*;

use super::{Indicator, Kind, change};
use crate::widgets::{
    TabContext,
    chart::{ChartSettings, session::ChartSession},
    common::{CLICK_SLOP, plot::Pointer},
};

/// The pick of one chart's view: the number of the indicator whose anchor
/// the next click on the plot sets, if any.
#[derive(Clone, Copy)]
pub(crate) struct Pick(Signal<Option<usize>>);

impl Pick {
    /// The next click on the plot sets the anchor of the settings'
    /// indicator `at`.
    pub fn arm(self, at: usize) {
        self.0.set(Some(at));
    }

    /// Puts it away.
    pub fn put_away(self) {
        if self.0.get_untracked().is_some() {
            self.0.set(None);
        }
    }

    /// The indicator it is armed for (tracked).
    pub fn armed(self) -> Option<usize> {
        self.0.get()
    }
}

/// What hears the plot's pointer for a chart: the pick while it is armed,
/// and otherwise `rest` (the chart's drawing tools).
pub(crate) struct Picker {
    session: Rc<ChartSession>,
    tab: TabContext<ChartSettings>,
    pick: Pick,
    rest: Rc<dyn Pointer>,
    /// Where the press the pick took began.
    press: Cell<Option<(f32, f32)>>,
}

impl Picker {
    /// The picker of the view of `session` in `tab`, under the view's
    /// owner.
    pub fn new(
        session: &Rc<ChartSession>,
        tab: &TabContext<ChartSettings>,
        rest: Rc<dyn Pointer>,
    ) -> Rc<Self> {
        let pick = Pick(signal(None));
        let (saved, shown) = (tab.settings, tab.shown);
        // Armed for an indicator that is no longer there to anchor, it is
        // put away, as it is when the chart's indicators are others than
        // when it was armed (one was added or removed: their numbers
        // moved).
        let kinds = computed(move || {
            saved.with(|settings| {
                let listed = settings.indicators().iter();
                listed.map(Indicator::kind).collect::<Vec<_>>()
            })
        });
        let armed_with: RefCell<Option<(usize, Vec<Kind>)>> = RefCell::default();
        effect(move || {
            let (armed, kinds) = (pick.armed(), kinds.get());
            let Some(at) = armed else {
                *armed_with.borrow_mut() = None;
                return;
            };
            let anchored = kinds.get(at).is_some_and(|kind| kind.anchored());
            let moved = armed_with
                .borrow()
                .as_ref()
                .is_some_and(|(with, listed)| *with == at && *listed != kinds);
            if anchored && !moved {
                *armed_with.borrow_mut() = Some((at, kinds));
            } else {
                *armed_with.borrow_mut() = None;
                untracked(|| pick.put_away());
            }
        });
        // Escape, while the chart shows and it is armed; it goes on to
        // whatever else it closes.
        effect(move || {
            if !shown.get() || pick.armed().is_none() {
                return;
            }
            let passed = KeyOptions {
                pass_through: true,
                ..KeyOptions::default()
            };
            on_key_with("escape", passed, move |_| pick.put_away());
        });
        Rc::new(Self {
            session: session.clone(),
            tab: tab.clone(),
            pick,
            rest,
            press: Cell::new(None),
        })
    }

    pub fn pick(&self) -> Pick {
        self.pick
    }

    /// Saves the time of the bar under `x` points from the plot's left
    /// edge as the anchor of the indicator the pick is armed for, and
    /// puts the pick away; it stays armed while the plot has no bar.
    fn set(&self, x: f32) {
        let Some(at) = self.pick.0.get_untracked() else {
            return;
        };
        let scene = self.session.plot.scene.get_untracked();
        let Some((_, bar)) = scene.0.bucket_near(x) else {
            return;
        };
        batch(|| {
            self.pick.put_away();
            change(&self.tab, at, |indicator: Indicator| {
                Some(indicator.with_anchor(bar.time))
            });
        });
    }
}

impl Pointer for Picker {
    fn hover(&self, at: Option<(f32, f32)>) {
        // Armed, nothing of the drawings is under the pointer.
        let armed = self.pick.0.get_untracked().is_some();
        self.rest.hover(at.filter(|_| !armed));
    }

    fn press(&self, at: (f32, f32)) -> bool {
        if self.pick.0.get_untracked().is_none() {
            return self.rest.press(at);
        }
        self.press.set(Some(at));
        true
    }

    fn drag(&self, at: (f32, f32)) {
        if self.press.get().is_none() {
            self.rest.drag(at);
        }
    }

    fn release(&self, at: Option<(f32, f32)>) {
        let Some(from) = self.press.take() else {
            self.rest.release(at);
            return;
        };
        // A click picks; a drag, and a press taken away, nothing.
        let clicked =
            at.filter(|to| (to.0 - from.0).abs().max((to.1 - from.1).abs()) <= CLICK_SLOP);
        if let Some((x, _)) = clicked {
            self.set(x);
        }
    }

    fn grabs(&self) -> bool {
        self.pick.armed().is_some() || self.rest.grabs()
    }
}
