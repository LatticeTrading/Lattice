//! The page shown last, kept mounted for a while so that going back to it
//! draws what is there instead of making it again: a page of a dozen widgets
//! takes a slow machine a fifth of a second to make.
//!
//! It is one page, the one left last, as it was left: hidden, with its
//! widgets not visible, which so do what they do on any page that does not
//! show ([`crate::data::SessionScope::while_visible`]). It goes once it has
//! been left for [`KEPT_FOR`], when another page is left, and when anything
//! about its panes changes (a widget added, a market linked to one, an
//! import) or the window comes to another breakpoint: it is made again when
//! it next shows, as every other page is.

use std::{cell::RefCell, rc::Rc, time::Duration};

use nsh_core::prelude::*;

use super::grid::Pane;
use crate::storage::StoredWorkspace;

/// How long a page is kept once it is left.
pub(super) const KEPT_FOR: Duration = Duration::from_secs(2 * 60);

/// A page's panes, as it shows them.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Page {
    pub id: usize,
    /// Which of its layouts they are.
    breakpoint: usize,
    pub panes: Vec<Pane>,
}

/// The page shown, and the one shown before it while that is kept.
#[derive(Default)]
struct Pages {
    shown: Option<Page>,
    left: Option<Page>,
}

impl Pages {
    /// Follows `saved` at `breakpoint`; the page kept now, if there is one.
    fn follow(&mut self, saved: &StoredWorkspace, breakpoint: usize) -> Option<Page> {
        let now = |id: usize| {
            let page = saved.pages.iter().find(|page| page.id == id)?;
            let panes = page.grid.layouts.get(breakpoint)?.clone();
            Some(Page {
                id,
                breakpoint,
                panes,
            })
        };
        let active = saved.active_page_id;
        if self.shown.as_ref().is_some_and(|shown| shown.id != active) {
            self.left = self.shown.take();
        }
        self.shown = now(active);
        self.left = self
            .left
            .take()
            .filter(|left| now(left.id).as_ref() == Some(left));
        self.left.clone()
    }
}

/// The page kept of `workspace` at `breakpoint`, followed under the current
/// owner (the grid's).
pub(super) fn kept_page(
    workspace: Signal<StoredWorkspace>,
    breakpoint: Memo<usize>,
) -> Memo<Option<Page>> {
    let pages = Rc::new(RefCell::new(Pages::default()));
    let expired = signal(0_u32);
    let kept = {
        let pages = pages.clone();
        computed(move || {
            expired.get();
            let breakpoint = breakpoint.get();
            workspace.with(|saved| pages.borrow_mut().follow(saved, breakpoint))
        })
    };
    let left = computed(move || kept.with(|kept| kept.as_ref().map(|page| page.id)));
    effect(move || {
        if left.get().is_none() {
            return;
        }
        let pages = pages.clone();
        spawn(async move {
            timer(KEPT_FOR).await;
            pages.borrow_mut().left = None;
            expired.update(|times| *times = times.wrapping_add(1));
        });
    });
    kept
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{layout, widgets::WidgetKind};

    const WIDE: usize = 4;

    /// Three pages of a pane each, the first shown.
    fn three() -> StoredWorkspace {
        let mut saved = StoredWorkspace::default();
        layout::normalize(&mut saved);
        layout::spawn(&mut saved, WidgetKind::Chart);
        for _ in 0..2 {
            layout::add_page(&mut saved);
            layout::spawn(&mut saved, WidgetKind::Chart);
        }
        layout::select_page(&mut saved, 1);
        saved
    }

    fn kept(pages: &mut Pages, saved: &StoredWorkspace) -> Option<usize> {
        pages.follow(saved, WIDE).map(|page| page.id)
    }

    #[test]
    fn the_page_left_last_is_kept_and_no_other() {
        let mut saved = three();
        let mut pages = Pages::default();
        assert_eq!(kept(&mut pages, &saved), None);
        for (to, left) in [(2, 1), (1, 2), (2, 1), (3, 2)] {
            layout::select_page(&mut saved, to);
            assert_eq!(kept(&mut pages, &saved), Some(left), "page {to}");
            // A change of the page shown is not the kept one's.
            layout::spawn(&mut saved, WidgetKind::Chart);
            assert_eq!(kept(&mut pages, &saved), Some(left), "page {to}");
        }
    }

    #[test]
    fn a_page_that_is_not_as_it_was_left_is_not_kept() {
        let left = || {
            let mut saved = three();
            let mut pages = Pages::default();
            kept(&mut pages, &saved);
            layout::select_page(&mut saved, 2);
            assert_eq!(kept(&mut pages, &saved), Some(1));
            (saved, pages)
        };
        // Another widget on it, and the page gone; nor does it come back.
        let (mut saved, mut pages) = left();
        let before = saved.clone();
        layout::select_page(&mut saved, 1);
        layout::spawn(&mut saved, WidgetKind::Chart);
        layout::select_page(&mut saved, 2);
        assert_eq!(kept(&mut pages, &saved), None);
        assert_eq!(kept(&mut pages, &before), None);
        let (mut saved, mut pages) = left();
        assert!(layout::clear_page(&mut saved, 1));
        assert_eq!(kept(&mut pages, &saved), None);
        // The same layout imported is of other widgets.
        let (saved, mut pages) = left();
        let imported = layout::import_code(&layout::export_code(&saved).unwrap()).unwrap();
        assert_eq!(imported.active_page_id, 2);
        assert_eq!(kept(&mut pages, &imported), None);
        // A window of another breakpoint shows another layout.
        let (saved, mut pages) = left();
        assert!(pages.follow(&saved, WIDE - 1).is_none());
    }
}
