//! A shared layout somebody was given the code or the link of: a panel in the
//! middle of the window shows what it is, and waits.
//!
//! [`Manager::look_up`] opens the panel at it, from the manager's field as from
//! a link. It says how the asking stands ([`Answer`]) and then what the layout
//! is: its pages drawn small, one at a time, what it holds, what it is called
//! and who signed it. `Add Layout` adds its pages to the workspace
//! ([`shared::open`]), closes the panel and tells Ferris that it was opened;
//! nothing opens without that press. What is drawn and counted is read from the
//! document itself, as it would be added ([`shared::contents`]).
//!
//! One layout is looked up at a time: asking for another, leaving the panel's
//! face or closing it ends the request under way, so its answer never shows.

use std::rc::Rc;

use alloy::primitives::Address;
use nsh_core::{Checked, prelude::*};

use super::{CELL_WIDTH, Face, Manager, layouts, page_cell, page_cells, persist};
use crate::{
    data::{
        DataServices,
        ferris::{Ferris, SharedLayout, layouts::NOT_FOUND, rankings},
        net::{ApiError, TaskHandle},
        portfolio::Account,
    },
    layout::shared::{self, Contents},
    storage::StoredWorkspace,
    theme,
    ui::{self, Tone},
    widgets::common::{
        access::{Voice, stacked, strip},
        accounts::{WalletNames, opens_card},
        bitcoin::counted,
    },
};

/// The panel's width where the window has room for it.
const WIDTH: f32 = 480.0;

/// What a window keeps free on each side of the panel.
const FREE: f32 = 16.0;

/// What is above and below the panel's body: its title bar and borders, and what
/// the window keeps free.
const AROUND: f32 = 40.0 + 2.0 + 2.0 * FREE;

/// The drawing of a page, larger than on the cards.
const PREVIEW_HEIGHT: Points = px(200.0);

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
    /// The layout, and what opening it adds.
    Found(Rc<SharedLayout>, Rc<Contents>),
    /// A layout that cannot be opened, and why.
    Damaged(String),
}

impl Answer {
    fn of(answer: Result<SharedLayout, ApiError>) -> Self {
        match answer {
            Ok(layout) => match shared::contents(&layout.layout) {
                Ok(contents) => Self::Found(Rc::new(layout), Rc::new(contents)),
                Err(why) => Self::Damaged(why),
            },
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
    /// How many answers came, which the panel is centered again after.
    answers: Signal<usize>,
    /// Which page of the layout is drawn, from 0.
    page: Signal<usize>,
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
            answers: signal(0),
            page: signal(0),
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
            let answer = Answer::of(looked_up(&ferris, &id).await);
            batch(|| {
                self.page.set(0);
                self.answer.set(answer);
                self.answers.update(|answers| *answers += 1);
            });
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

/// The panel at the layout looked up, in the middle of the window.
pub(super) fn panel(workspace: Signal<StoredWorkspace>, manager: Manager) -> Overlay {
    let lookup = manager.found;
    // Read where the panel is made: one of another width is a new one.
    let width = computed(|| (window().width.0 - 2.0 * FREE).min(WIDTH));
    let width = px(width.get());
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
        Answer::Damaged(why) => strip(why, Voice::Failed),
        Answer::Found(layout, contents) => shown(lookup, width, &layout, &contents),
    });
    // Only a layout that could not be added has anything to say: one that was
    // closes the panel.
    let error = dynamic(move || {
        let feedback = manager.feedback.get().filter(|feedback| feedback.error)?;
        Some(
            strip(feedback.message, Voice::Failed)
                .flex_none()
                .border_t_1()
                .border_color(theme::BORDER),
        )
    });
    let body = view()
        .test_id("found-layout")
        .max_h(move || px(window().height.0 - AROUND))
        .flex_col()
        .child(scroll().flex_shrink(1.0).min_h(px(0.0)).child(answer))
        .child(error)
        .child(ways_out(workspace, manager));
    ui::recentered_panel(
        width,
        "Shared Layout",
        lookup.answers,
        move || manager.close(),
        body,
    )
}

/// The row under it all: the way back, and with a layout found the cell that
/// adds it.
fn ways_out(workspace: Signal<StoredWorkspace>, manager: Manager) -> View {
    let half = |label: String, tone| {
        ui::button(label, tone)
            .flex_1()
            .min_w(px(0.0))
            .justify_center()
    };
    let (face, name) = manager.back();
    let back = half(format!("‹ Back to {name}"), Tone::Normal)
        .label(format!("Back to {name}"))
        .on_press(move || manager.show(face));
    let add = dynamic(move || {
        let Answer::Found(layout, _) = manager.found.answer.get() else {
            return None;
        };
        Some(
            half("Add Layout".to_owned(), Tone::Accent)
                .border_l_1()
                .border_color(theme::BORDER)
                .hint("Adds its pages to yours")
                .on_press(move || manager.open_shared(workspace, &layout)),
        )
    });
    view()
        .h(ui::ROW_HEIGHT + px(1.0))
        .w_full()
        .flex_none()
        .flex_row()
        .border_t_1()
        .border_color(theme::BORDER)
        .child(back)
        .child(add)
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

/// The layout found: the page looked at, and what it is.
fn shown(lookup: Lookup, width: Points, layout: &SharedLayout, contents: &Rc<Contents>) -> View {
    let summary = &layout.summary;
    let drawing = {
        let contents = contents.clone();
        dynamic(move || {
            let page = contents.pages.get(lookup.page.get())?;
            Some(layouts::shared_preview(
                "found-layout-preview",
                PREVIEW_HEIGHT,
                page,
                || false,
            ))
        })
    };
    let mut rows = vec![view().p(px(10.0)).child(drawing)];
    if contents.pages.len() > 1 {
        let cells = (0..contents.pages.len()).map(|index| {
            let number = index + 1;
            let selected = move || lookup.page.get() == index;
            page_cell(number, CELL_WIDTH, selected)
                .role(AccessibilityRole::Radio)
                .accessibility_state(move || AccessibilityState {
                    checked: Some(if selected() {
                        Checked::True
                    } else {
                        Checked::False
                    }),
                    ..Default::default()
                })
                .label(format!("Preview page {number}"))
                .on_press(move || lookup.page.set(index))
        });
        let cells = cells.collect();
        rows.push(view().child(page_cells("Preview", "Page to preview", width, cells)));
    }
    rows.push(ui::label_column_text("Holds", held(contents)));
    rows.push(ui::label_column_text("Name", summary.name.clone()));
    if let Some(description) = &summary.description {
        rows.push(ui::label_column_text("About", description.clone()));
    }
    let signer = summary.signed_by.map(signed);
    rows.extend(signer.map(|row| view().child(row)));
    if contents.unknown > 0 {
        let need = if contents.unknown == 1 {
            "needs"
        } else {
            "need"
        };
        let widgets = counted(contents.unknown as f64, "widget", "widgets");
        let said = format!("{widgets} {need} a newer Lattice, and will say so in place.");
        rows.push(strip(said, Voice::Waiting));
    }
    stacked(rows)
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

/// How much is in it.
fn held(contents: &Contents) -> String {
    format!(
        "{}, {}",
        counted(contents.pages.len() as f64, "page", "pages"),
        counted(contents.widgets as f64, "widget", "widgets")
    )
}

#[cfg(test)]
mod tests;
