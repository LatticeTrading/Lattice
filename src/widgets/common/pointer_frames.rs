//! What makes a view that follows the pointer (a crosshair, a readout) be
//! drawn at the display's rate on Linux ([`PointerFrames`]).
//!
//! GDK delivers the pointer's moves in a cycle of its frame clock. When
//! nothing else is to be drawn, that cycle draws nothing, and yet GTK
//! 4.24 holds the next one back by a whole refresh, as if it had: the
//! app's answer to the move, which comes a moment later, waits for it, and
//! what follows the pointer is drawn at half the display's rate however
//! little it costs. While a frame is asked for, every cycle is one that
//! draws, and the answer is in it. So the views that follow the pointer
//! ask for frames while it moves, and stop soon after it rests.
//!
//! GTK fixed it after 4.24 ("gdk/frameclock: avoid throttling event-only
//! cycles", commit 03ca5821 of November 2026). This module and its callers'
//! lines can go once the Linux releases need a GTK that has it. Elsewhere
//! it does nothing.

use std::{cell::Cell, rc::Rc, time::Duration};

use nsh_core::{prelude::*, time};

/// How long after the pointer's last move frames are still asked for: a
/// slow hand's moves come further apart than a frame.
const REST: Duration = Duration::from_millis(100);

/// The frames one view asks for while the pointer moves over it. Made with
/// the view, told of every move ([`Self::moved`]).
#[derive(Clone, Default)]
pub(crate) struct PointerFrames(Rc<Moves>);

#[derive(Default)]
struct Moves {
    /// Where the pointer was last, and when it came there.
    last: Cell<Option<((f32, f32), time::Instant)>>,
    /// Frames are being asked for.
    asking: Cell<bool>,
}

/// Ends the asking however its task ends, the view's going included.
struct Asking(Rc<Moves>);

impl Drop for Asking {
    fn drop(&mut self) {
        self.0.asking.set(false);
    }
}

impl PointerFrames {
    /// The pointer moved to `at` in the view: call it from the handler of
    /// its moves. One that says where the pointer already was (a view that
    /// changed under it) asks for nothing.
    pub fn moved(&self, at: (f32, f32)) {
        if !cfg!(target_os = "linux") {
            return;
        }
        let moves = &self.0;
        if moves.last.get().is_some_and(|(last, _)| last == at) {
            return;
        }
        moves.last.set(Some((at, time::now())));
        if moves.asking.replace(true) {
            return;
        }
        let asking = Asking(moves.clone());
        spawn(async move {
            let rested = || {
                let last = asking.0.last.get();
                last.is_none_or(|(_, at)| time::now().saturating_duration_since(at) >= REST)
            };
            while !rested() {
                next_frame().await;
            }
        });
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use std::time::SystemTime;

    use nsh_core::{
        platform::{Idiom, Os},
        time::Clock,
    };
    use nsh_engine::EngineConfig;
    use nsh_testing::Headless;

    use super::*;

    /// How long a display frame of the test's clock is at most.
    const FRAME: Duration = Duration::from_millis(17);

    /// Two views side by side that hear the pointer: one that asks for
    /// frames, one that does not.
    #[component]
    fn Harness() -> impl IntoElement {
        let frames = PointerFrames::default();
        view()
            .size_full()
            .flex_row()
            .child(view().size(px(100.0)).test_id("follows").on_mouse_move(
                move |event: &MouseEvent| {
                    frames.moved((event.position.x.0, event.position.y.0));
                },
            ))
            .child(
                view()
                    .size(px(100.0))
                    .test_id("rests")
                    .on_mouse_move(|_: &MouseEvent| {}),
            )
    }

    #[test]
    fn frames_are_asked_for_until_the_pointer_rests() {
        let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
        config.viewport = Size::new(px(400.0), px(200.0));
        config.clock = Clock::manual(SystemTime::now());
        config.environment.os = Os::Windows;
        config.environment.idiom = Idiom::Desktop;
        let mut app = Headless::start(config).unwrap();
        app.wait_for("id:follows").unwrap();
        // How far the pointer coming to `view` moves the clock, which only
        // frames asked for do.
        let mut asked = |view: &str| {
            // A view is told of one move a frame: the last one's passes.
            app.run_for(FRAME).unwrap();
            let before = app.clock().now();
            app.hover(view).unwrap();
            assert!(app.settle());
            app.clock().now().saturating_duration_since(before)
        };

        // Nothing for a view that does not follow it.
        assert_eq!(asked("id:rests"), Duration::ZERO);
        // The pointer comes over it: frames until it has rested.
        let moving = asked("id:follows");
        assert!((REST..REST + FRAME).contains(&moving), "{moving:?}");
        // Told of the same place again: none.
        assert_eq!(asked("id:follows"), Duration::ZERO);
    }
}
