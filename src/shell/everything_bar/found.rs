//! A shared layout somebody was given the code or the link of: the Layout
//! Manager's panel shows what it is, and waits.
//!
//! [`Manager::look_up`] opens the panel at it, from the manager's field as from
//! a link. It says how the asking stands ([`Answer`]) and then what the layout
//! is: where its widgets are, who signed it, how often it was opened. `Open
//! layout` adds its pages to the workspace ([`shared::open`]), closes the panel
//! and tells Ferris that it was opened; nothing opens without that press.
//!
//! One layout is looked up at a time: asking for another, leaving the panel's
//! face or closing it ends the request under way, so its answer never shows.

use std::rc::Rc;

use alloy::primitives::Address;
use nsh_core::{LineHeight, prelude::*};

use super::{BAR_HEIGHT, Face, Manager, PANEL_WIDTH, back_row, layouts, persist};
use crate::{
    data::{
        DataServices,
        ferris::{Ferris, LayoutSummary, SharedLayout, layouts::NOT_FOUND, rankings},
        net::{ApiError, TaskHandle},
        portfolio::Account,
    },
    layout::shared,
    storage::StoredWorkspace,
    theme,
    ui::{self, Side, Tone},
    widgets::common::{
        access::{Voice, stacked, strip},
        accounts::{WalletNames, opens_card},
        bitcoin::counted,
    },
};

/// What is above and below what the panel scrolls: the shell's padding, the
/// bar, the panel's title, "Back", "Open layout" and as much again as the
/// padding under the panel.
const AROUND: f32 = 8.0 + BAR_HEIGHT.0 + 40.0 + 2.0 * ui::ROW_HEIGHT.0 + 12.0;

/// How a lookup stands.
#[derive(Clone, PartialEq)]
enum Answer {
    Looking,
    /// No layout has the id.
    Missing,
    /// The server is older than shared layouts.
    Unserved,
    /// No answer came at all.
    Unreachable,
    /// The server answered with this instead.
    Failed(String),
    /// The layout, and how many of its widgets this build does not know.
    Found(Rc<SharedLayout>, usize),
}

impl Answer {
    fn of(answer: Result<SharedLayout, ApiError>) -> Self {
        match answer {
            Ok(layout) => {
                let unknown = shared::unknown_widgets(&layout.layout);
                Self::Found(Rc::new(layout), unknown)
            }
            Err(error) if error.code == NOT_FOUND => Self::Missing,
            Err(error) if error.is_unserved() => Self::Unserved,
            Err(error) if error.is_outage() => Self::Unreachable,
            Err(error) => Self::Failed(error.message),
        }
    }
}

/// The layout looked up last, and the request for it while it is under way.
#[derive(Clone, Copy)]
pub(super) struct Lookup {
    /// None for a bar rendered on its own, which can ask nobody.
    ferris: Stored<Option<Ferris>>,
    id: Signal<String>,
    answer: Signal<Answer>,
    asking: Stored<Option<TaskHandle>>,
    /// The face it was asked for at, which "Back" leads to.
    from: Signal<Face>,
}

impl Lookup {
    pub(super) fn new() -> Self {
        Self {
            ferris: stored(DataServices::try_get().map(|services| services.ferris)),
            id: signal(String::new()),
            answer: signal(Answer::Looking),
            asking: stored(None),
            from: signal(Face::default()),
        }
    }

    /// Asks for the layout `id` names, in place of any asked for before.
    fn ask(self, id: String) {
        self.forget();
        self.id.set(id.clone());
        let Some(ferris) = self.ferris.get() else {
            self.answer.set(Answer::Unreachable);
            return;
        };
        self.answer.set(Answer::Looking);
        let asking = TaskHandle::spawn(async move {
            self.answer.set(Answer::of(looked_up(&ferris, &id).await));
        });
        self.asking.replace(Some(asking));
    }

    /// Ends the request under way: what it asked for is wanted no more.
    pub(super) fn forget(self) {
        drop(self.asking.replace(None));
    }
}

/// The layout `id` names. What reads as a name in links and as a code written
/// with a hyphen (`k7q-x2m`) is asked for as the name first.
async fn looked_up(ferris: &Ferris, id: &str) -> Result<SharedLayout, ApiError> {
    let answer = ferris.shared_layout(id).await;
    let missing = matches!(&answer, Err(error) if error.code == NOT_FOUND);
    match shared::code_in(id).filter(|code| missing && code != id) {
        Some(code) => ferris.shared_layout(&code).await,
        None => answer,
    }
}

impl Manager {
    /// Opens the panel at the shared layout `id` names, a code or a name in
    /// links as [`shared::Asked::Layout`] holds it, and looks it up.
    pub(super) fn look_up(self, id: String) {
        batch(|| {
            let from = self.face.get_untracked();
            if from != Face::Found {
                self.found.from.set(from);
            }
            self.show(Face::Found);
            self.found.ask(id);
            self.open.set(true);
        });
    }

    /// Where "Back" leads from the face shown, and what that is called.
    pub(super) fn back(self) -> (Face, &'static str) {
        let found = self.face.get_untracked() == Face::Found;
        match self.found.from.get_untracked() {
            Face::Layouts if found => (Face::Layouts, "Browse Layouts"),
            _ => (Face::Manager, "Layout Manager"),
        }
    }

    /// Adds the pages of `layout` to the workspace and closes the panel; says
    /// why when it cannot.
    fn open_shared(self, workspace: Signal<StoredWorkspace>, layout: &SharedLayout) {
        let mut state = workspace.get_untracked();
        let opened = shared::open(&mut state, &layout.layout).and_then(|()| persist(&state));
        if let Err(error) = opened {
            self.report(true, error);
            return;
        }
        batch(|| {
            workspace.set(state);
            self.close();
        });
        if let Some(ferris) = self.found.ferris.get() {
            tell_opened(ferris, layout.summary.code.clone());
        }
    }
}

/// Tells Ferris that the layout `code` was opened. Nobody waits for it, and
/// it outlives the panel; a count that does not arrive is not worth a word.
fn tell_opened(ferris: Ferris, code: String) {
    drop(Owner::detached().run(|| {
        spawn(async move {
            if let Err(error) = ferris.layout_opened(&code).await {
                log::debug!("Lattice: layout {code} was not counted as opened: {error}");
            }
        })
    }));
}

/// The panel at the layout looked up, below `anchor`.
pub(super) fn panel(
    workspace: Signal<StoredWorkspace>,
    manager: Manager,
    anchor: &ElementRef,
) -> Overlay {
    let lookup = manager.found;
    let answer = dynamic(move || match lookup.answer.get() {
        Answer::Looking => strip(format!("Looking for {}…", lookup.id.get()), Voice::Plain),
        Answer::Missing => strip(
            format!(
                "There is no layout {}. It may have been removed, or the code mistyped.",
                lookup.id.get()
            ),
            Voice::Waiting,
        ),
        Answer::Unserved => strip("Shared layouts are not available yet.", Voice::Plain),
        Answer::Unreachable => again(manager, "No connection to Lattice's server."),
        Answer::Failed(message) => again(manager, &format!("The layout did not load: {message}")),
        Answer::Found(layout, unknown) => shown(workspace, manager, layout, unknown),
    });
    let body = view()
        .test_id("found-layout")
        .flex_col()
        .child(back_row(manager))
        .child(answer);
    ui::floating_panel(
        anchor,
        Side::Left,
        PANEL_WIDTH,
        "Shared Layout",
        move || manager.close(),
        body,
    )
}

/// What went wrong, and a row that asks once more.
fn again(manager: Manager, said: &str) -> View {
    stacked(vec![
        strip(said, Voice::Failed),
        ui::button("Try again", Tone::Normal)
            .h(ui::ROW_HEIGHT)
            .w_full()
            .label("Look for the layout again")
            .on_press(move || manager.found.ask(manager.found.id.get_untracked())),
    ])
}

/// The layout found: what it is, over the row that opens it.
fn shown(
    workspace: Signal<StoredWorkspace>,
    manager: Manager,
    layout: Rc<SharedLayout>,
    unknown: usize,
) -> View {
    let summary = &layout.summary;
    let mut rows = vec![
        view().p(px(10.0)).child(layouts::shared_preview(
            "found-layout-preview",
            &summary.preview,
            || false,
        )),
        view()
            .px(px(10.0))
            .py(px(8.0))
            .text_size(px(13.0))
            .font_weight(FontWeight::SEMIBOLD)
            .child(text(summary.name.clone())),
    ];
    rows.extend(summary.signed_by.map(signed));
    rows.push(fact("Opened", times(summary)));
    rows.push(fact("Holds", held(summary)));
    if let Some(description) = &summary.description {
        rows.push(
            view()
                .px(px(10.0))
                .py(px(8.0))
                .text_size(px(11.0))
                .text_color(theme::TEXT_MUTED)
                .child(text(description.clone()).line_height(LineHeight::Multiple(1.5))),
        );
    }
    if unknown > 0 {
        let need = if unknown == 1 { "needs" } else { "need" };
        let widgets = counted(unknown as f64, "widget", "widgets");
        let said = format!("{widgets} {need} a newer Lattice, and will say so in place.");
        rows.push(strip(said, Voice::Waiting));
    }
    // Only a layout that could not be opened has anything to say: one that
    // was closes the panel.
    let error = dynamic(move || {
        let feedback = manager.feedback.get().filter(|feedback| feedback.error)?;
        Some(
            strip(feedback.message, Voice::Failed)
                .border_t_1()
                .border_color(theme::BORDER),
        )
    });
    let open = ui::button("Open layout", Tone::Accent)
        .h(ui::ROW_HEIGHT)
        .w_full()
        .flex_none()
        .border_t_1()
        .border_color(theme::BORDER)
        .label("Open layout")
        .hint("Adds its pages to yours")
        .on_press(move || manager.open_shared(workspace, &layout));
    view()
        .flex_col()
        .child(
            scroll()
                .max_h(move || px((window().height.0 - AROUND).max(160.0)))
                .child(stacked(rows)),
        )
        .child(error)
        .child(open)
}

/// Who signed it: the wallet, as every other that shows, whose card a press
/// opens. It says no more than that.
fn signed(address: Address) -> View {
    // As the exchanges its card asks write it.
    let account = Account {
        venue: rankings::VENUE.to_owned(),
        address: format!("{address:#x}"),
    };
    let names = WalletNames::get();
    let (named, whole) = (account.address.clone(), account.address.clone());
    let called = move || names.called(&named);
    let row = ui::label_column_row("Signed by").child(
        text({
            let called = called.clone();
            move || called().text
        })
        .flex_1()
        .min_w(px(0.0))
        .pr(px(10.0))
        .truncate()
        .tabular_nums()
        .text_color({
            let called = called.clone();
            move || called().color()
        }),
    );
    opens_card(row, &account, move || {
        format!("Signed by {}", called().text)
    })
    .test_id("found-layout-signer")
    .tooltip(ui::hint(move || names.spelled(&whole)))
}

/// A fact of the layout: its name in the label column, then the fact.
fn fact(name: &'static str, value: String) -> View {
    ui::label_column_row(name).child(
        text(value)
            .flex_1()
            .min_w(px(0.0))
            .pr(px(10.0))
            .number_of_lines(1),
    )
}

/// How often it was opened.
fn times(summary: &LayoutSummary) -> String {
    match summary.uses {
        0 => "not yet".to_owned(),
        uses => counted(uses as f64, "time", "times"),
    }
}

/// How much is in it.
fn held(summary: &LayoutSummary) -> String {
    format!(
        "{}, {}",
        counted(summary.pages as f64, "page", "pages"),
        counted(summary.widget_count as f64, "widget", "widgets")
    )
}

#[cfg(test)]
mod tests;
