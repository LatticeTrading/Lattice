//! The Price Alerts' view, a column of full-width blocks
//! (`docs/design.md`, Building a widget's view):
//!
//! ```text
//! ┌──────────────────────────────────────┬─────────────────────┐
//! │ ◧ BTC/USDT  PERP  USDT-M             │ Price above       ▾ │  36
//! ├───────────────────────────┬──────┬───┴──────┬──────────────┤
//! │ Price                     │ 1h ▾ │  Cancel  │     Save     │  36 and its line
//! ├───────────────────────────┴──────┴──────────┴──────────────┤
//! │▌ why the alert cannot be kept (while it cannot)            │
//! ├────────────────────────────────────────────────────────────┤
//! │▌ why prices cannot be read (while they cannot)             │
//! ├────────────────────────────────────────────────────────────┤
//! │ MARKET             WHEN        TO GO   STATE               │  28 and its line
//! ├──────────────────────────────────────────────────┬────┬────┤
//! │ ◧ BTC/USDT  PERP   ≥ 62,000    +1.24%  ARMED     │ ❙❙ │ ×  │  30 and its line
//! │ ◧ ETH/USDT  PERP   ↓ 5% / 1h   -3.10%  TRIGGERED │ ❙❙ │ ×  │
//! │                                                            │
//! ├────────────────────────────────────────────────────────────┤
//! │ Alerts run while this widget is in the workspace …         │
//! └────────────────────────────────────────────────────────────┘
//! ```
//!
//! - The form sets an alert: its market (the cell opens the market
//!   picker), what it waits for, the level, and for a move its window (the
//!   cell shows only then). `Add` keeps it. Pressing an alert's line puts
//!   it in the form, where `Save` changes it and `Cancel` lets it be. What
//!   cannot be kept says why in a strip under the form.
//! - A line is one alert: its market, its condition, how far the market
//!   is from firing it, and how it stands; then the cell that pauses it or
//!   runs it again, and × which deletes it. Its tooltip says what its
//!   market reads now.
//! - The strip under the list says what an alert cannot do: it runs only
//!   while the widget is in the workspace and the app is open.
//!
//! A pane at or under [`NARROW`] leaves out the state's column and the
//! markets' type: the figure that says how far then reads in the state's
//! color, and the pause cell says whether the alert is paused.
//!
//! A line is made once per alert as it is set and its cells follow its
//! row's values, so a new price rewrites text and makes no view.

use nsh_base::SelectItem;
use nsh_core::{element::ImageSrc, prelude::*};

use super::{
    session::{Row, State, Watcher},
    settings::{AlertSettings, Condition, Kind, Refused, Span},
};
use crate::{
    data::ferris::{MarketSelection, StatsFieldName},
    theme, ui,
    ui::Tone,
    widgets::{
        TabContext,
        common::{
            LogoStyle, MarketPicker, Shared,
            access::{Voice, strip},
            exchange_logo, market_name, tag_text,
        },
    },
};

/// What its test ids start with.
const ID: &str = "price-alerts";
/// A line of the list: 30 and its line.
const LINE_HEIGHT: f32 = 31.0;
/// The list's titles, and the line that says there are no alerts: 28 and
/// their line.
const TITLE_HEIGHT: f32 = 29.0;
/// The condition's column: `Fund ≥ 0.01%` at 11pt, and its padding (a
/// longer one is cut, and the line's tooltip says it whole).
const CONDITION_WIDTH: f32 = 96.0;
/// The column of how far a market is from firing: `-12.34%` at 12pt, and
/// its padding.
const GAP_WIDTH: f32 = 68.0;
/// The state's column: `TRIGGERED` as a tag, and its padding.
const STATE_WIDTH: f32 = 84.0;
/// A line's pause and × cells: as wide as the line is tall.
const CONTROL_WIDTH: f32 = 30.0;
/// A cell with a fixed width at the form's far edge (`Add`, `Cancel`).
const TRAILING: f32 = 60.0;
/// The narrowest the condition's select is: `Funding above` and its arrow.
const KIND_WIDTH: f32 = 132.0;
/// The narrowest the window's select is: `24h` and its arrow.
const SPAN_WIDTH: f32 = 64.0;
/// A cell's side padding in the list.
const PADDING: f32 = 8.0;
/// The room between a market's logo, its pair and its type, and after
/// them: a 320pt pane then shows `BTC/USDT` whole.
const NAME_GAP: f32 = 6.0;
/// At or under this width the list leaves out the state's column and the
/// markets' type.
const NARROW: f32 = 460.0;
/// How the widget draws exchange logos.
const LOGO: LogoStyle = LogoStyle {
    size: 14.0,
    color: theme::TEXT,
    initials_size: 7.0,
    boxed: true,
};
/// What the strip under the list says, and its tooltip.
const LIMIT: &str = "Alerts run while this widget is in the workspace and Lattice is open.";
const LIMIT_HINT: &str = "An alert is read while this widget is on any page of the workspace, shown or not. It is not read once the widget is closed or Lattice quits, and a rise or fall is measured over the prices read since the alert was armed.";
/// The pause cell's icons, drawn as the app's other 12pt icons are.
const PAUSE_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><path d="M4.25 2.5V9.5M7.75 2.5V9.5"/></svg>"#;
const RESUME_ICON: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M3.75 2.5L9.25 6L3.75 9.5Z"/></svg>"#;

/// What the form holds, and what its cells and the lines do with it.
#[derive(Clone)]
struct Form {
    tab: TabContext<AlertSettings>,
    /// The alert being set: its market, its kind, its level as it is
    /// typed, and its window.
    market: Signal<Option<MarketSelection>>,
    kind: Signal<Kind>,
    draft: Signal<String>,
    span: Signal<Span>,
    /// The alert the form changes; none while it sets a new one.
    editing: Signal<Option<u32>>,
    /// Why what it holds cannot be kept.
    problem: Signal<Option<Refused>>,
    /// Whether the market picker is open.
    picking: Signal<bool>,
}

impl Form {
    fn new(tab: &TabContext<AlertSettings>) -> Self {
        Self {
            tab: tab.clone(),
            market: signal(None),
            kind: signal(Kind::Above),
            draft: signal(String::new()),
            span: signal(Span::default()),
            editing: signal(None),
            problem: signal(None),
            picking: signal(false),
        }
    }

    /// Saves a change to the alerts (one that changes nothing saves
    /// nothing).
    fn change(&self, change: impl FnOnce(AlertSettings) -> AlertSettings) {
        self.tab.save(&change(self.tab.settings.get_untracked()));
    }

    /// Keeps what the form holds: as the alert it changes, or as one more.
    fn commit(&self) {
        let settings = self.tab.settings.get_untracked();
        let kept = self
            .market
            .get_untracked()
            .ok_or(Refused::NoMarket)
            .and_then(|market| {
                let condition = Condition::new(
                    self.kind.get_untracked(),
                    &self.draft.get_untracked(),
                    self.span.get_untracked(),
                )?;
                match self.editing.get_untracked() {
                    Some(id) => settings.replacing(id, market, condition),
                    None => settings.adding(market, condition),
                }
            });
        match kept {
            Ok(next) => {
                self.tab.save(&next);
                batch(|| {
                    self.draft.set(String::new());
                    self.editing.set(None);
                    self.problem.set(None);
                });
            }
            Err(refused) => self.problem.set(Some(refused)),
        }
    }

    /// Puts the alert `id` in the form, to be changed.
    fn edit(&self, id: u32) {
        let found = self
            .tab
            .settings
            .with_untracked(|settings| settings.alert(id).cloned());
        let Some(alert) = found else {
            return;
        };
        batch(|| {
            self.market.set(Some(alert.market));
            self.kind.set(alert.condition.kind());
            self.draft.set(alert.condition.typed().to_owned());
            if let Some(span) = alert.condition.span() {
                self.span.set(span);
            }
            self.editing.set(Some(id));
            self.problem.set(None);
        });
    }

    /// Lets the alert being changed be: the form sets a new one again.
    fn cancel(&self) {
        batch(|| {
            self.draft.set(String::new());
            self.editing.set(None);
            self.problem.set(None);
        });
    }
}

/// The Price Alerts of `watcher`, for the alerts its tab's settings keep.
pub(super) fn alerts_view(watcher: &Watcher, tab: &TabContext<AlertSettings>) -> View {
    let form = Form::new(tab);
    let (saved, shown) = (tab.settings, tab.shown);
    let (picking, editing) = (form.picking, form.editing);
    // A tab that is not shown has no picker open.
    effect(move || {
        if !shown.get() && picking.get_untracked() {
            picking.set(false);
        }
    });
    // An alert that is gone is no longer being changed.
    {
        let form = form.clone();
        effect(move || {
            let gone = editing
                .get()
                .is_some_and(|id| saved.with(|settings| settings.alert(id).is_none()));
            if gone {
                untracked(|| form.cancel());
            }
        });
    }
    let picker = {
        let form = form.clone();
        dynamic(move || picking.get().then(|| picker(&form)))
    };

    let width = signal(0.0_f32);
    let narrow = computed(move || width.get() <= NARROW);
    let problem = watcher.problem;
    let problem_strip = view()
        .flex_none()
        .border_b_1()
        .border_color(theme::BORDER)
        .test_id(&format!("{ID}-problem"))
        .style_when(move || problem.with(Option::is_none), |s| s.hidden())
        .child(dynamic(move || {
            problem.get().map(|said| strip(said, Voice::Waiting))
        }));
    let limit = view()
        .flex_none()
        .border_t_1()
        .border_color(theme::BORDER)
        .test_id(&format!("{ID}-limit"))
        .tooltip(ui::hint(|| LIMIT_HINT.to_owned()))
        .child(strip(LIMIT, Voice::Plain));

    view()
        .test_id(ID)
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .overflow_hidden()
        .bg(theme::BACKGROUND)
        .text_color(theme::TEXT)
        .text_size(px(12.0))
        .on_layout(move |bounds: &Bounds<Points>| width.set(bounds.size.width.0))
        .child(entry(&form, narrow))
        .child(problem_strip)
        .child(list(watcher.rows, &form, narrow))
        .child(limit)
        .child(picker)
}

/// The form: the market and the condition, then the level, the window and
/// what keeps them, then why they cannot be kept.
fn entry(form: &Form, narrow: Memo<bool>) -> View {
    let (kind, span, editing, problem) = (form.kind, form.span, form.editing, form.problem);

    let condition = {
        let trigger =
            select_trigger(move || kind.get().label().to_owned()).test_id(&format!("{ID}-kind"));
        ui::select_from(
            || {
                Kind::ALL
                    .into_iter()
                    .map(|kind| SelectItem::new(kind.id(), kind.label()))
                    .collect()
            },
            move || SharedString::from(kind.get().id()),
            move |picked| {
                if let Some(picked) = Kind::from_id(picked) {
                    batch(|| {
                        kind.set(picked);
                        problem.set(None);
                    });
                }
            },
            "Condition",
            trigger,
        )
        .flex_none()
        .min_w(px(KIND_WIDTH))
        .h_full()
        .border_l_1()
        .border_color(theme::BORDER)
    };
    let first = view()
        .h(ui::ROW_HEIGHT)
        .w_full()
        .flex_row()
        .child(market_cell(form, narrow))
        .child(condition);

    let commit = {
        let form = form.clone();
        move || form.commit()
    };
    let field = {
        let submit = commit.clone();
        ui::text_field(form.draft)
            .flex_1()
            .placeholder(move || {
                match kind.get() {
                    Kind::Above | Kind::Below => "Price",
                    Kind::Rise | Kind::Fall => "Percent, like 5",
                    Kind::FundingAbove | Kind::FundingBelow => "Percent per 8h, like 0.01",
                }
                .to_owned()
            })
            .label("Alert level")
            .test_id(&format!("{ID}-level"))
            .on_change(move |_: &str| {
                if problem.get_untracked().is_some() {
                    problem.set(None);
                }
            })
            .on_submit(move |_: &str| submit())
    };
    let window = {
        let trigger =
            select_trigger(move || span.get().id().to_owned()).test_id(&format!("{ID}-window"));
        let select = ui::select_from(
            || {
                Span::ALL
                    .into_iter()
                    .map(|span| SelectItem::new(span.id(), span.id()))
                    .collect()
            },
            move || SharedString::from(span.get().id()),
            move |picked| {
                if let Some(picked) = Span::from_id(picked) {
                    span.set(picked);
                }
            },
            "Window",
            trigger,
        )
        .h_full()
        .min_w(px(SPAN_WIDTH));
        view()
            .h_full()
            .flex_none()
            .border_l_1()
            .border_color(theme::BORDER)
            .style_when(move || !kind.get().is_move(), |s| s.hidden())
            .child(select)
    };
    let trailing = |label: &'static str, name: &'static str| {
        ui::button(label, Tone::Normal)
            .w(px(TRAILING))
            .flex_none()
            .justify_center()
            .border_l_1()
            .border_color(theme::BORDER)
            .label(name)
    };
    let cancel = {
        let form = form.clone();
        trailing("Cancel", "Cancel the change")
            .test_id(&format!("{ID}-cancel"))
            .style_when(move || editing.get().is_none(), |s| s.hidden())
            .on_press(move || form.cancel())
    };
    let add = trailing("Add", "Add alert")
        .test_id(&format!("{ID}-add"))
        .style_when(move || editing.get().is_some(), |s| s.hidden())
        .on_press(commit.clone());
    let save = trailing("Save", "Save alert")
        .text_color(theme::ACCENT)
        .test_id(&format!("{ID}-save"))
        .style_when(move || editing.get().is_none(), |s| s.hidden())
        .on_press(commit);
    // A point taller for its top line, so the field keeps its height.
    let second = view()
        .h(ui::ROW_HEIGHT + px(1.0))
        .w_full()
        .flex_row()
        .border_t_1()
        .border_color(theme::BORDER)
        .child(field)
        .child(window)
        .child(cancel)
        .child(add)
        .child(save);

    let refused = view()
        .border_t_1()
        .border_color(theme::BORDER)
        .test_id(&format!("{ID}-refused"))
        .style_when(move || problem.get().is_none(), |s| s.hidden())
        .child(dynamic(move || {
            problem
                .get()
                .map(|refused| strip(refused.message(), Voice::Waiting))
        }));

    view()
        .flex_none()
        .w_full()
        .flex_col()
        .border_b_1()
        .border_color(theme::BORDER)
        .text_size(px(11.0))
        .child(first)
        .child(second)
        .child(refused)
}

/// The trigger of one of the form's selects: what it shows, and its
/// arrow, filling its cell.
fn select_trigger(shown: impl Fn() -> String + 'static) -> View {
    view()
        .size_full()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .px(px(10.0))
        .text_color(theme::TEXT)
        .hover(|style| style.bg(theme::SURFACE))
        .active(|style| style.bg(theme::BORDER))
        .child(text(shown).number_of_lines(1))
        .child(text("▾").text_color(theme::TEXT_FAINT))
}

/// The form's market: the cell that opens the market picker, showing the
/// market the alert is set on once there is one.
fn market_cell(form: &Form, narrow: Memo<bool>) -> View {
    let (market, picking) = (form.market, form.picking);
    let shown = dynamic(move || {
        let row = view()
            .flex_1()
            .min_w(px(0.0))
            .flex_row()
            .items_center()
            .gap(px(8.0));
        match market.get() {
            Some(market) => named(row, &market, narrow),
            None => row.child(
                text("Select market")
                    .number_of_lines(1)
                    .text_color(theme::TEXT_FAINT),
            ),
        }
    });
    view()
        .h_full()
        .flex_1()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .px(px(10.0))
        .role(AccessibilityRole::Button)
        .label(move || match market.get() {
            Some(market) => format!("Change market: {}", market_name(&market)),
            None => "Select market".to_owned(),
        })
        .accessibility_state(move || AccessibilityState {
            expanded: Some(picking.get()),
            ..Default::default()
        })
        .test_id(&format!("{ID}-market"))
        .hover(|style| style.bg(theme::SURFACE))
        .active(|style| style.bg(theme::BORDER))
        .on_press(move || picking.set(true))
        .child(shown)
}

/// `market` after what `row` holds: its exchange's logo, its pair, its
/// type, and its settlement or expiry while the pane is not narrow.
fn named(row: View, market: &MarketSelection, narrow: Memo<bool>) -> View {
    row.child(exchange_logo(&market.exchange, LOGO))
        .child(text(market.symbol.clone()).min_w(px(0.0)).truncate())
        .child(
            tag_text(text(market.kind.label()))
                .flex_none()
                .text_color(theme::TEXT_FAINT),
        )
        .children(market.detail().map(|detail| {
            tag_text(text(detail))
                .flex_none()
                .text_color(theme::WARNING)
                .style_when(move || narrow.get(), |s| s.hidden())
        }))
}

/// The market picker: a pick is the form's market. It offers the markets
/// whose exchange's statistics say a last price, which is what an alert
/// reads.
fn picker(form: &Form) -> View {
    let (market, problem, picking) = (form.market, form.problem, form.picking);
    MarketPicker::new(move |picked: MarketSelection| {
        batch(|| {
            market.set(Some(picked));
            problem.set(None);
        });
    })
    .with_statistics(StatsFieldName::LastPrice)
    .current(market.get_untracked())
    .view(move || picking.set(false))
}

/// A title of the list.
fn title(name: &'static str) -> Text {
    text(name)
        .number_of_lines(1)
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .letter_spacing(px(0.8))
        .uppercase()
        .text_color(theme::TEXT_FAINT)
}

/// The list: its titles, which stay at the top while the lines scroll, and
/// a line per alert; one line that says so while there is none.
fn list(rows: Signal<Shared<Vec<Row>>>, form: &Form, narrow: Memo<bool>) -> View {
    let saved = form.tab.settings;
    let empty = computed(move || saved.with(|settings| settings.alerts().is_empty()));
    let cell = |width: f32| view().w(px(width)).flex_none().px(px(PADDING));
    let titles = view()
        .h(px(TITLE_HEIGHT))
        .w_full()
        .flex_row()
        .items_center()
        .sticky()
        .top(px(0.0))
        .z_index(1)
        .bg(theme::SURFACE)
        .border_b_1()
        .border_color(theme::BORDER)
        .style_when(move || empty.get(), |s| s.hidden())
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .pl(px(10.0))
                .pr(px(NAME_GAP))
                .child(title("Market")),
        )
        .child(cell(CONDITION_WIDTH).child(title("When")))
        .child(
            cell(GAP_WIDTH)
                .flex_row()
                .justify_end()
                .child(title("To go")),
        )
        .child(
            cell(STATE_WIDTH)
                .style_when(move || narrow.get(), |s| s.hidden())
                .child(title("State")),
        )
        // Over the lines' pause and × cells.
        .child(view().w(px(2.0 * CONTROL_WIDTH)).flex_none());
    let none = view()
        .h(px(TITLE_HEIGHT))
        .w_full()
        .flex()
        .items_center()
        .px(px(10.0))
        .border_b_1()
        .border_color(theme::BORDER)
        .text_size(px(11.0))
        .text_color(theme::TEXT_MUTED)
        .test_id(&format!("{ID}-none"))
        .style_when(move || !empty.get(), |s| s.hidden())
        .child(text("No alerts"));
    let lines = {
        let form = form.clone();
        each(
            move || rows.with(|rows| Vec::clone(&rows.0)),
            |row: &Row| row.key.clone(),
            move |row, _| line(row, &form, narrow),
        )
    };
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .relative()
        .child(
            scroll().absolute().inset_0().child(
                view()
                    .test_id(&format!("{ID}-list"))
                    .w_full()
                    .flex_col()
                    .child(titles)
                    .child(none)
                    .child(lines),
            ),
        )
}

/// The color a line says its alert's state in.
fn state_color(state: State) -> theme::Role {
    match state {
        State::Triggered => theme::WARNING,
        State::Armed => theme::TEXT,
        State::Past => theme::TEXT_MUTED,
        State::Paused | State::Waiting => theme::TEXT_FAINT,
    }
}

/// One alert's line: what it is (which, pressed, puts it in the form),
/// then the cell that pauses it or runs it again, and × which deletes it.
fn line(row: ReadSignal<Row>, form: &Form, narrow: Memo<bool>) -> View {
    // A line keeps its alert's id and market (its key tells them).
    let (id, market) = row.with_untracked(|row| (row.id, row.market.clone()));
    let name = market_name(&market);
    let editing = form.editing;
    let selected = move || editing.get() == Some(id);
    let state = move || row.with(|row| row.state);
    let paused = move || state() == State::Paused;
    let cell = |width: f32| {
        view()
            .h_full()
            .w(px(width))
            .flex_none()
            .flex_row()
            .items_center()
            .px(px(PADDING))
    };

    let pair = text(market.symbol.clone())
        .min_w(px(0.0))
        .truncate()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(move || {
            if selected() {
                theme::ACCENT.get()
            } else {
                theme::TEXT.get()
            }
        });
    let kind = tag_text(text(market.kind.label()))
        .flex_none()
        .text_color(theme::TEXT_FAINT)
        .style_when(move || narrow.get(), |s| s.hidden());
    let what = {
        let (form, name) = (form.clone(), name.clone());
        view()
            .h_full()
            .flex_1()
            .min_w(px(0.0))
            .flex_row()
            .items_center()
            .role(AccessibilityRole::Button)
            .label(move || {
                row.with(|row| format!("Edit alert: {name} {}, {}", row.said, row.state.label()))
            })
            .accessibility_state(move || AccessibilityState {
                selected: selected(),
                ..Default::default()
            })
            .test_id(&format!("{ID}-alert-{id}"))
            .tooltip(ui::hint(move || row.with(|row| row.reads.clone())))
            .hover(|style| style.bg(theme::SURFACE))
            .active(|style| style.bg(theme::BORDER))
            .style_when(selected, |s| s.bg(theme::SURFACE))
            .on_press(move || form.edit(id))
            .child(
                view()
                    .h_full()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex_row()
                    .items_center()
                    .gap(px(NAME_GAP))
                    .pl(px(10.0))
                    .pr(px(NAME_GAP))
                    .child(exchange_logo(&market.exchange, LOGO))
                    .child(pair)
                    .child(kind),
            )
            .child(
                cell(CONDITION_WIDTH).child(
                    text(move || row.with(|row| row.short.clone()))
                        .min_w(px(0.0))
                        .truncate()
                        .tabular_nums()
                        .text_size(px(11.0))
                        .text_color(theme::TEXT_MUTED),
                ),
            )
            .child(
                cell(GAP_WIDTH).justify_end().child(
                    text(move || row.with(|row| row.gap.clone()))
                        .number_of_lines(1)
                        .tabular_nums()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(move || state_color(state()).get())
                        .test_id(&format!("{ID}-gap-{id}")),
                ),
            )
            .child(
                cell(STATE_WIDTH)
                    .style_when(move || narrow.get(), |s| s.hidden())
                    .child(
                        tag_text(text(move || state().label().to_owned()))
                            .text_color(move || state_color(state()).get())
                            .test_id(&format!("{ID}-state-{id}")),
                    ),
            )
    };

    let icon = |markup: &'static str, hidden: bool| {
        svg(ImageSrc::svg_markup(markup))
            .size(px(12.0))
            .style_when(move || paused() == hidden, |s| s.hidden())
    };
    let pause = {
        let (form, name) = (form.clone(), name.clone());
        view()
            .h_full()
            .w(px(CONTROL_WIDTH))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .border_l_1()
            .border_color(theme::BORDER)
            .text_color(theme::TEXT_FAINT)
            .role(AccessibilityRole::Button)
            .label(move || {
                let verb = if paused() { "Resume" } else { "Pause" };
                row.with(|row| format!("{verb} alert: {name} {}", row.said))
            })
            .test_id(&format!("{ID}-pause-{id}"))
            .tooltip(ui::hint(move || {
                if paused() { "Resume" } else { "Pause" }.to_owned()
            }))
            .hover(|style| style.bg(theme::SURFACE).text_color(theme::TEXT))
            .active(|style| style.bg(theme::BORDER))
            .on_press(move || {
                let pausing = !paused();
                form.change(|settings| settings.pausing(id, pausing));
            })
            .child(icon(PAUSE_ICON, true))
            .child(icon(RESUME_ICON, false))
    };
    let delete = {
        let form = form.clone();
        ui::button("×", Tone::Quiet)
            .w(px(CONTROL_WIDTH))
            .flex_none()
            .justify_center()
            .border_l_1()
            .border_color(theme::BORDER)
            .label(move || row.with(|row| format!("Delete alert: {name} {}", row.said)))
            .test_id(&format!("{ID}-delete-{id}"))
            .on_press(move || form.change(|settings| settings.without(id)))
    };

    view()
        .h(px(LINE_HEIGHT))
        .w_full()
        .flex_row()
        .border_b_1()
        .border_color(theme::BORDER)
        .child(what)
        .child(pause)
        .child(delete)
}
