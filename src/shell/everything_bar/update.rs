//! The bar's button for a newer version of the app: there while there is
//! one, at the left of the clock. One press restarts the app in it (on the
//! web: refreshes the page) once it is ready; before that, where the user
//! has updates wait for their word, it opens the prompt.

use nsh_core::prelude::*;

use super::fitted_segment;
use crate::{
    theme, ui,
    updates::{IN_PAGE, State, Step, Updates},
};

/// What a press does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Offer {
    /// Opens the prompt.
    Look,
    /// Restarts the app in the update, or refreshes the page.
    Apply,
}

impl Offer {
    /// None while there is no newer version, or it is on its way.
    fn of(state: &State) -> Option<Self> {
        state.release.as_ref()?;
        match state.step {
            Step::Ready => Some(Self::Apply),
            Step::Downloading { .. } | Step::Installing => None,
            _ => Some(Self::Look),
        }
    }
}

pub(super) fn button(updates: Updates, compact: Memo<bool>) -> impl IntoElement {
    let offer = computed(move || updates.state.with(Offer::of));
    dynamic(move || {
        let offer = offer.get()?;
        let says = match offer {
            _ if compact.get() => "Update",
            Offer::Look => "Update available",
            Offer::Apply if IN_PAGE => "Refresh to update",
            Offer::Apply => "Restart to update",
        };
        let hint = move || {
            let version = updates.state.with(|state| state.version().to_owned());
            match offer {
                Offer::Look => format!("Lattice {version} is available: see what changed"),
                Offer::Apply if IN_PAGE => {
                    "A new version of Lattice is ready: refresh the page to use it".to_owned()
                }
                Offer::Apply => format!("Lattice {version} is ready: restart to use it"),
            }
        };
        Some(
            fitted_segment(says)
                .test_id("update-button")
                .role(AccessibilityRole::Button)
                .label(hint)
                .tooltip(ui::hint(hint))
                .text_color(theme::ACCENT)
                .bg(theme::ACCENT.opacity(0.10))
                .hover(|style| style.bg(theme::PANEL))
                .active(|style| style.bg(theme::BORDER))
                .on_press(move || match offer {
                    Offer::Look => updates.show(),
                    Offer::Apply => updates.install_now(),
                }),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updates::Release;

    #[test]
    fn the_button_restarts_only_once_the_update_is_ready() {
        let at = |step| {
            let mut state = State::default();
            state.step = step;
            state.release = Some(Release::default());
            Offer::of(&state)
        };
        assert_eq!(at(Step::Found), Some(Offer::Look));
        assert_eq!(at(Step::Failed("offline".to_owned())), Some(Offer::Look));
        assert_eq!(at(Step::Checking), Some(Offer::Look), "checked again");
        assert_eq!(at(Step::Ready), Some(Offer::Apply));
        assert_eq!(at(Step::Installing), None);
        assert_eq!(Offer::of(&State::default()), None);
    }
}
