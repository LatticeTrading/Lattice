//! The prompt that offers a new version of the app in the middle of the
//! window: which one, what changed, and the cells that say what happens to
//! it ([`cells`]): Ignore, Restart later, Install now. Its head fills as
//! the version downloads. Escape and a press outside close it and answer
//! nothing; the Everything Bar's button and Settings open it again.
//!
//! On the web nothing opens it: a page is refreshed, not installed.

#[cfg(test)]
mod tests;

use nsh_core::{LineHeight, prelude::*};

use crate::{
    theme,
    ui::{self, Tone},
    updates::{State, Step, Then, Updates},
};

const PANEL_WIDTH: Points = px(480.0);
const PADDING: Points = px(12.0);
/// The column of the download's percentage: room for `100%`.
const SHARE_WIDTH: Points = px(30.0);
const NOTES_MAX_HEIGHT: Points = px(280.0);
const NOTES_GAP: Points = px(6.0);

/// The prompt, while there is a version to offer.
pub(super) fn prompt(updates: Updates) -> impl IntoElement {
    let open = computed(move || {
        updates
            .state
            .with(|state| state.prompt && state.release.is_some())
    });
    dynamic(move || open.get().then(|| untracked(|| panel(updates))))
}

fn panel(updates: Updates) -> impl IntoElement {
    let state = updates.state;
    // What it offers stays while it is open.
    let release = state
        .with_untracked(|state| state.release.clone())
        .unwrap_or_default();

    let figures_said = move || state.with(|state| figures(&state.step));
    let share_said = move || state.with(|state| share(&state.step));
    let head = view()
        .relative()
        .w_full()
        .flex_none()
        .role(AccessibilityRole::Progressbar)
        .child(ui::progress_fill(move || {
            state.with(|state| fraction(&state.step))
        }))
        .child(
            view()
                .w_full()
                .flex_row()
                .items_center()
                .gap(PADDING)
                .p(PADDING)
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex_col()
                        .child(
                            text(format!("Lattice {} is available", release.version))
                                .text_size(px(13.0))
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(
                            text(format!("You have {}", release.current))
                                .line_height(LineHeight::Multiple(1.5))
                                .text_color(theme::TEXT_MUTED),
                        ),
                )
                .child(
                    text(figures_said)
                        .flex_none()
                        .number_of_lines(1)
                        .tabular_nums()
                        .text_color(theme::TEXT_MUTED)
                        .style_when(move || figures_said().is_empty(), |style| style.hidden()),
                )
                .child(
                    text(share_said)
                        .w(SHARE_WIDTH)
                        .flex_none()
                        .text_right()
                        .number_of_lines(1)
                        .tabular_nums()
                        .style_when(move || share_said().is_empty(), |style| style.hidden()),
                ),
        );

    let notes = scroll()
        .w_full()
        .max_h(NOTES_MAX_HEIGHT)
        .border_t_1()
        .border_color(theme::BORDER)
        .bg(theme::BACKGROUND)
        .child(notes_view(release.notes.as_deref()));

    ui::modal(
        "Software update",
        PANEL_WIDTH,
        move || updates.close(),
        view()
            .test_id("update-prompt")
            .w_full()
            .flex_col()
            .child(head)
            .child(notes)
            .child(cells(updates, Place::Prompt)),
    )
}

/// Where the [`cells`] are.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    /// Under what changed: closing it is an answer too.
    Prompt,
    /// Under the version, in Settings.
    Settings,
}

/// What can be done with the update: the cells are only made again when
/// this changes, not with every figure of a download.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// It can be put off, installed or ignored.
    Offered {
        /// It installs as the app quits already.
        put_off: bool,
    },
    /// The app does not install it itself.
    Elsewhere,
    Installing,
    Failed,
}

impl Phase {
    fn of(state: &State) -> Self {
        let installable = state
            .release
            .as_ref()
            .is_some_and(|release| release.installable);
        match state.step {
            Step::Installing => Self::Installing,
            Step::Failed(_) => Self::Failed,
            _ if !installable => Self::Elsewhere,
            Step::Downloading { .. } | Step::Ready => Self::Offered {
                put_off: state.then == Then::OnQuit,
            },
            _ => Self::Offered { put_off: false },
        }
    }
}

/// The row that answers the version offered: Ignore at the left, what
/// becomes of the update, then Restart later and Install now.
pub(super) fn cells(updates: Updates, place: Place) -> View {
    let state = updates.state;
    let phase = computed(move || state.with(Phase::of));
    // A failure is whole in its tooltip.
    let said = move || state.with(outcome);
    let status = view()
        .h_full()
        .flex_1()
        .min_w(px(0.0))
        .flex()
        .items_center()
        .px(px(10.0))
        .text_size(px(11.0))
        .text_color(move || {
            if phase.get() == Phase::Failed {
                theme::DANGER.get()
            } else {
                theme::TEXT_MUTED.get()
            }
        })
        .tooltip(
            ui::hint(said).style_when(move || phase.get() != Phase::Failed, |style| style.hidden()),
        )
        .child(text(said).flex_1().min_w(px(0.0)).truncate());

    let ignore = dynamic(move || {
        (phase.get() != Phase::Installing).then(|| {
            ui::button("Ignore", Tone::Quiet)
                .flex_none()
                .border_r_1()
                .border_color(theme::BORDER)
                .label("Ignore this version")
                .test_id("update-ignore")
                .on_press(move || updates.ignore())
        })
    });
    let cell = |says: &'static str, tone: Tone, id: &'static str| {
        ui::button(says, tone)
            .flex_none()
            .border_l_1()
            .border_color(theme::BORDER)
            .test_id(id)
    };
    let in_prompt = place == Place::Prompt;
    let close = move |says: &'static str| {
        in_prompt
            .then(|| cell(says, Tone::Normal, "update-later").on_press(move || updates.close()))
    };
    let actions = dynamic(move || -> Vec<View> {
        let (first, last) = match phase.get() {
            Phase::Elsewhere => (
                close("Later"),
                cell("Open download page", Tone::Accent, "update-open").on_press(move || {
                    updates.download();
                    updates.close();
                }),
            ),
            Phase::Offered { put_off } => (
                (in_prompt || !put_off).then(|| {
                    cell("Restart later", Tone::Normal, "update-later")
                        .label("Install the update when you quit Lattice")
                        .on_press(move || updates.later())
                }),
                cell("Install now", Tone::Accent, "update-install")
                    .label("Install the update and restart Lattice")
                    .on_press(move || updates.install_now()),
            ),
            Phase::Installing => return Vec::new(),
            Phase::Failed => (
                close("Close"),
                cell("Try again", Tone::Accent, "update-retry")
                    .on_press(move || updates.download()),
            ),
        };
        first.into_iter().chain([last]).collect()
    });
    view()
        .h(ui::ROW_HEIGHT + px(1.0))
        .w_full()
        .flex_none()
        .flex_row()
        .border_t_1()
        .border_color(theme::BORDER)
        .child(ignore)
        .child(status)
        .child(actions)
}

/// What becomes of the update, where the cells do not say it.
fn outcome(state: &State) -> String {
    match (&state.step, state.then) {
        (Step::Downloading { .. }, Then::Relaunch) => "Restarts once downloaded".to_owned(),
        (Step::Installing, _) => "Installing…".to_owned(),
        (Step::Failed(error), _) => format!("The update failed: {error}"),
        _ => String::new(),
    }
}

/// A download's figures: `3.2 MB of 18.4 MB  ·  2.1 MB/s`, what is not
/// known yet left out.
pub(super) fn figures(step: &Step) -> String {
    let Step::Downloading {
        received,
        total,
        rate,
    } = *step
    else {
        return String::new();
    };
    let megabytes = |bytes: u64| format!("{:.1} MB", bytes as f64 / 1_000_000.0);
    let mut said = megabytes(received);
    if let Some(total) = total {
        said = format!("{said} of {}", megabytes(total));
    }
    if rate > 0 {
        said = format!("{said}  ·  {}/s", megabytes(rate));
    }
    said
}

/// A download's share: `42%`, while its total is known.
pub(super) fn share(step: &Step) -> String {
    match (step, fraction(step)) {
        (Step::Downloading { .. }, Some(fraction)) => format!("{:.0}%", fraction * 100.0),
        _ => String::new(),
    }
}

/// How much of the download is here, 0 to 1: none while its total is not
/// known or nothing downloads, all once it is downloaded.
pub(super) fn fraction(step: &Step) -> Option<f32> {
    match *step {
        Step::Downloading {
            received,
            total: Some(total),
            ..
        } if total > 0 => Some((received.min(total) as f64 / total as f64) as f32),
        Step::Ready | Step::Installing => Some(1.0),
        _ => None,
    }
}

/// What changed: the notes' headings, their items behind a bullet, and
/// their paragraphs.
fn notes_view(notes: Option<&str>) -> View {
    let blocks = notes.map(blocks).unwrap_or_default();
    let line = |says: String| {
        text(says)
            .flex_1()
            .min_w(px(0.0))
            .line_height(LineHeight::Multiple(1.5))
            .selectable(true)
    };
    let column = view().w_full().flex_col().p(PADDING).gap(NOTES_GAP);
    if blocks.is_empty() {
        return column.child(
            text("No notes were published with this version.").text_color(theme::TEXT_MUTED),
        );
    }
    column.children(blocks.into_iter().map(|block| {
        let row = view().w_full().flex_none().flex_row().gap(NOTES_GAP);
        match block {
            Block::Heading(says) => row.child(line(says).font_weight(FontWeight::SEMIBOLD)),
            Block::Item(says) => row
                .child(
                    text("•")
                        .flex_none()
                        .line_height(LineHeight::Multiple(1.5))
                        .text_color(theme::ACCENT),
                )
                .child(line(says)),
            Block::Text(says) => row.child(line(says).text_color(theme::TEXT_MUTED)),
        }
    }))
}

/// A block of the notes.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Block {
    Heading(String),
    Item(String),
    Text(String),
}

/// The notes' blocks: a line each, blank lines and rules dropped,
/// Markdown's marks taken off what they mark.
fn blocks(notes: &str) -> Vec<Block> {
    notes
        .lines()
        .map(str::trim)
        .filter(|line| !line.chars().all(|mark| matches!(mark, '-' | '*' | '_')))
        .map(|line| {
            if line.starts_with('#') {
                Block::Heading(plain(line.trim_start_matches('#').trim()))
            } else if let Some(item) = ["- ", "* ", "+ "]
                .iter()
                .find_map(|bullet| line.strip_prefix(bullet))
            {
                Block::Item(plain(item.trim()))
            } else {
                Block::Text(plain(line))
            }
        })
        .collect()
}

/// `text` without its emphasis and code marks, its links their text.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let link = after
            .split_once("](")
            .and_then(|(label, tail)| Some((label, tail.split_once(')')?.1)));
        if let Some((label, tail)) = link {
            out.push_str(label);
            rest = tail;
        } else {
            out.push('[');
            rest = after;
        }
    }
    out.push_str(rest);
    out.replace("**", "").replace("__", "").replace('`', "")
}
