//! The Ethos Score's view, a column of full-width blocks:
//!
//! - what is wrong with its data, as a warning strip, hidden while nothing
//!   is: Ethos not answering the backend, a refresh that failed (the last
//!   data stays plotted), or nothing to plot at all;
//! - the plot, which is the shared one ([`plot_view`]: the line on shader
//!   tiles, the axes, the newest score's tag, the status, the crosshair
//!   and the pointer's handling, all as the Chart's), with across it a
//!   dashed line at each score where a level begins, named at its right
//!   end ([`levels`]); in its top left corner its header: the person's
//!   badge, which opens the picker ([`super::picker`]), then the span's
//!   badge, which says the span plotted (`1Y`) and opens the menu of
//!   them, as the Chart's timeframe badge does; and under it, a line
//!   each: the score now with its level, and how many points it moved
//!   over the span (green up, red down);
//! - a strip: the person's handle and the reviews they received, then
//!   Ethos's credit, which opens their page there.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    picker,
    session::{self, EthosScoreSession, Readout},
    settings::EthosScoreSettings,
};
use crate::{
    data::ferris::ethos::{LEVELS, SITE_URL, Span},
    theme, ui,
    widgets::{
        TabContext,
        common::{
            Shared, access,
            accounts::menu_badge,
            ethos::{self, CREDIT, choice_badge, figure, level_label, score_text},
            plot::{self, PlotLook, Scene, Times, plot_view},
            source_credit,
        },
    },
};

/// What its test ids start with.
const ID: &str = "ethos-score";
/// How far apart the header's badges are.
const GAP: f32 = 6.0;
/// A figure's line under the header, its text's size, and how many there
/// are.
const LINE: f32 = 15.0;
const FIGURE_SIZE: f32 = 11.0;
const FIGURES: usize = 2;
/// The strip under the plot: 28 and its line.
const STRIP_HEIGHT: f32 = 29.0;
/// A level's name at its line: its box's height and its text's size.
const LEVEL_LABEL: f32 = 12.0;
const LEVEL_SIZE: f32 = 9.0;
/// The spans as their menu lists them: each one's id and what the
/// controls call it.
const SPANS: [(&str, &str); 4] = [("30d", "30D"), ("90d", "90D"), ("1y", "1Y"), ("all", "All")];

/// What the controls call `span`.
pub(super) fn span_label(span: Span) -> &'static str {
    SPANS
        .iter()
        .find(|(id, _)| *id == span.id())
        .map_or(span.id(), |(_, label)| label)
}

/// A score on the plot's axis and beside its crosshair: whole.
fn axis_text(score: f64) -> String {
    score_text(score.round())
}

/// The Ethos Score of `session`, as its tab's settings say.
pub(super) fn score_view(
    session: &Rc<EthosScoreSession>,
    tab: &TabContext<EthosScoreSettings>,
) -> View {
    let (standing, person) = (session.standing, session.person);
    // A tab that is not shown has no picker open.
    let (shown, open) = (tab.shown, session.search.open);
    effect(move || {
        if !shown.get() && open.get_untracked() {
            open.set(false);
        }
    });
    view()
        .test_id(ID)
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .overflow_hidden()
        .bg(theme::BACKGROUND)
        .text_color(theme::TEXT)
        // The score's trouble first; the person's only while it has none.
        .child(
            access::warning(move || {
                standing
                    .with(|standing| standing.warning(&ethos::WORDS, "score"))
                    .or_else(|| person.with(|person| person.warning(&ethos::WORDS, "person")))
            })
            .test_id(&format!("{ID}-warning")),
        )
        .child(plot(session, tab))
        .child(strip(session))
}

/// The plot, with the levels and the figures over it and, laid over its
/// view (after it, so over its surfaces: a press on a badge is its own),
/// the header.
fn plot(session: &Rc<EthosScoreSession>, tab: &TabContext<EthosScoreSettings>) -> View {
    let saved = tab.settings;
    let status = session.status;
    let look = PlotLook {
        id: ID,
        grid: computed(move || saved.with(EthosScoreSettings::grid)),
        // A point is one score, which the crosshair's tag on the axis
        // names.
        bar_prices: computed(|| false),
        status: computed(move || status.get()),
        pointer: None,
        legend: computed(|| FIGURES as f32 * LINE),
        // A point is a day or a week: a time of day says nothing.
        times: computed(|| Times::Date),
        values: axis_text,
    };
    let marked = computed(move || saved.with(EthosScoreSettings::levels));
    let over = view()
        .absolute()
        .size_full()
        .child(levels(session.plot.scene, marked))
        .child(figures(session.readout, saved));
    // The header stays inside the plot's area in a pane too narrow for it.
    let size = session.plot.size;
    let (area_left, _) = plot::AREA_ORIGIN;
    let (left, top) = plot::HEADER_ORIGIN;
    let span = {
        let tab = tab.clone();
        choice_badge(
            "ethos-score-span",
            "Span",
            &SPANS,
            move || saved.with(|settings| settings.span().id()),
            Rc::new(move |id| {
                if let Some(span) = Span::from_id(id) {
                    tab.save(&saved.get_untracked().with_span(span));
                }
            }),
        )
    };
    let header = view()
        .test_id(&format!("{ID}-header"))
        .absolute()
        .left(px(left))
        .top(px(top))
        .max_w(move || px((size.get().0 - (left - area_left)).max(0.0)))
        .flex_row()
        .items_center()
        .gap(px(GAP))
        .overflow_hidden()
        .child(person_badge(session, tab))
        .child(span);
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .relative()
        .flex_col()
        .child(plot_view(&session.plot, look, over))
        .child(header)
}

/// The levels across the plot's area: at each score where one begins, a
/// faint dashed line with the level's name over its right end, hidden
/// while the score is off the plot, it has no point, or `marked` says the
/// levels do not show. The lowest level begins at nothing and has no line.
fn levels(scene: Signal<Shared<Scene>>, marked: Memo<bool>) -> View {
    let lines = LEVELS.iter().skip(1).map(move |(level, least)| {
        let (level, least) = (*level, *least);
        // Where the line is down the plot; `None` while it does not show.
        let down = computed(move || {
            if !marked.get() {
                return None;
            }
            scene.with(|scene| {
                let (scene, y) = (&scene.0, scene.0.y_of(least) as f32);
                (scene.bars > 0 && (0.0..=scene.height).contains(&y)).then_some(y)
            })
        });
        let hidden = move || down.with(Option::is_none);
        let top = move || down.get().unwrap_or(0.0);
        let line = view()
            .absolute()
            .left(px(0.0))
            .right(px(0.0))
            .top(move || px(top() - 0.5))
            .border_t_1()
            .border_dashed()
            .border_color(theme::TEXT_FAINT.opacity(0.5))
            .style_when(hidden, |s| s.hidden());
        // Over the line, or under it where there is no room over it.
        let name = text(format!("{} {}", level_label(level), score_text(least)))
            .absolute()
            .right(px(4.0))
            .top(move || {
                let top = top();
                px(if top < LEVEL_LABEL {
                    top + 1.0
                } else {
                    top - LEVEL_LABEL
                })
            })
            .h(px(LEVEL_LABEL))
            .inline_style(ui::middle())
            .number_of_lines(1)
            .tabular_nums()
            .text_size(px(LEVEL_SIZE))
            .text_color(theme::TEXT_FAINT)
            .test_id(&format!("{ID}-level-{level}"))
            .style_when(hidden, |s| s.hidden());
        [line.into_element(), name.into_element()]
    });
    plot::area()
        .overflow_hidden()
        .test_id(&format!("{ID}-levels"))
        .children(lines.flatten())
}

/// The score now with its level, and how many points it moved over the
/// span, a line each under the header.
fn figures(readout: Signal<Readout>, saved: Memo<EthosScoreSettings>) -> View {
    let (left, top) = plot::UNDER_HEADER;
    let now = figure(
        LINE,
        || "Score".to_owned(),
        move || {
            readout.with(|readout| match readout.level.as_str() {
                "" => readout.score.clone(),
                level => format!("{} {level}", readout.score),
            })
        },
        || theme::TEXT.get(),
    )
    .test_id(&format!("{ID}-value"));
    let moved = figure(
        LINE,
        move || saved.with(|settings| span_label(settings.span()).to_owned()),
        move || readout.with(|readout| readout.change.clone()),
        move || readout.with(|readout| readout.sign).color(),
    )
    .test_id(&format!("{ID}-change"));
    view()
        .absolute()
        .left(px(left))
        .top(px(top))
        .flex_col()
        .text_size(px(FIGURE_SIZE))
        .child(now)
        .child(moved)
}

/// The badge that names the person charted and opens the picker of them:
/// the name Ethos gives them once it has answered, their userkey until
/// then.
fn person_badge(session: &Rc<EthosScoreSession>, tab: &TabContext<EthosScoreSettings>) -> View {
    let (saved, profile) = (tab.settings, session.profile);
    let name = computed(move || {
        profile
            .with(|profile| {
                profile
                    .as_ref()
                    .map(|profile| profile.0.person.name.clone())
            })
            .unwrap_or_else(|| saved.with(|settings| settings.user().to_owned()))
    });
    let open = session.search.open;
    let anchor = element_ref();
    let panel = {
        let (session, tab) = (session.clone(), tab.clone());
        dynamic(move || open.get().then(|| picker::panel(&session, &tab, &anchor)))
    };
    menu_badge(open)
        .element_ref(&anchor)
        .label(move || format!("Change person: {}", name.get()))
        .test_id(&format!("{ID}-person"))
        .tooltip(ui::hint(|| "Person".to_owned()))
        .child(text(move || name.get()).number_of_lines(1))
        .child(panel)
}

/// The strip under the plot: what Ethos says of the person, which takes
/// what room there is, then Ethos's credit.
fn strip(session: &Rc<EthosScoreSession>) -> View {
    let profile = session.profile;
    let line = move || {
        profile.with(|profile| {
            profile
                .as_ref()
                .map(|profile| session::person_line(&profile.0.person))
                .unwrap_or_default()
        })
    };
    let page = move || {
        profile.with_untracked(|profile| {
            profile.as_ref().map_or_else(
                || SITE_URL.to_owned(),
                |profile| profile.0.page().to_owned(),
            )
        })
    };
    view()
        .h(px(STRIP_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .border_t_1()
        .border_color(theme::BORDER)
        .bg(theme::SURFACE)
        .text_size(px(11.0))
        .text_color(theme::TEXT_MUTED)
        .child(
            view()
                .h_full()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .px(px(10.0))
                .test_id(&format!("{ID}-person-details"))
                .child(text(line).min_w(px(0.0)).truncate().tabular_nums()),
        )
        .child(source_credit(CREDIT, page).test_id(&format!("{ID}-credit")))
}
