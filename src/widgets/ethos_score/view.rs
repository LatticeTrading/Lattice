//! The Ethos Score's view, a column of full-width blocks:
//!
//! - what is wrong with its data, as a warning strip, hidden while nothing
//!   is: Ethos not answering the backend, a refresh that failed (the last
//!   data stays plotted), or nothing to plot at all;
//! - the plot, which is the shared one ([`plot_block`]: the line on shader
//!   tiles, the axes, the newest score's tag, the status, the crosshair
//!   and the pointer's handling, all as the Chart's), with across it a
//!   dashed line at each score where a level begins, named at its right
//!   end ([`levels`]); in its top left corner its header: the person's
//!   badge, which opens the picker ([`super::picker`]), then the span's
//!   badge, which says the span plotted (`1Y`) and opens the menu of
//!   them ([`choice_badge`]); and under it, a line each: the score now
//!   with its level, and how many points it moved over the span (green
//!   up, red down);
//! - a strip: the person's handle, the other accounts of the coin the widget
//!   follows with their scores, and the reviews the person received (all of
//!   it in its tooltip), then Ethos's credit, which opens their page there.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    coin::{self, Charted},
    picker,
    session::{self, EthosScoreSession, Readout},
    settings::{EthosScoreSettings, SPAN},
};
use crate::{
    data::ferris::ethos::{LEVELS, SITE_URL},
    theme, ui,
    widgets::{
        TabContext,
        common::{
            Shared, access,
            choice::{Choice, choice_badge},
            credit_strip,
            ethos::{self, CREDIT, level_label, score_text},
            plot::{self, LINE, PlotLook, Scene, Times, figure, plot_block},
            search_picker::picker_badge,
            source_credit, strip_cell,
        },
    },
};

/// What its test ids start with.
const ID: &str = "ethos-score";
/// How many figures' lines are under the header.
const FIGURES: usize = 2;
/// A level's name at its line: its box's height and its text's size.
const LEVEL_LABEL: f32 = 12.0;
const LEVEL_SIZE: f32 = 9.0;

/// A score on the plot's axis and beside its crosshair: whole.
fn axis_text(score: f64) -> String {
    score_text(score.round())
}

/// The Ethos Score of `session`, as its tab's settings say.
pub(super) fn score_view(
    session: &Rc<EthosScoreSession>,
    tab: &TabContext<EthosScoreSettings>,
) -> View {
    let (standing, person, coin) = (session.standing, session.person, session.coin.standing);
    view()
        .test_id(ID)
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .overflow_hidden()
        .bg(theme::BACKGROUND)
        .text_color(theme::TEXT)
        // The score's trouble first; the others' only while it has none.
        .child(
            access::warning(move || {
                standing
                    .with(|standing| standing.warning(&ethos::WORDS, "score"))
                    .or_else(|| person.with(|person| person.warning(&ethos::WORDS, "person")))
                    .or_else(|| coin.with(|coin| coin.warning(&ethos::WORDS, "coin's accounts")))
            })
            .test_id(&format!("{ID}-warning")),
        )
        .child(plot(session, tab))
        .child(strip(session))
}

/// The plot, with the levels across it, its badges and the figures under
/// them.
fn plot(session: &Rc<EthosScoreSession>, tab: &TabContext<EthosScoreSettings>) -> View {
    let saved = tab.settings;
    let (status, charted) = (session.plotted.status, session.coin.charted);
    let look = PlotLook {
        id: ID,
        grid: computed(move || saved.with(EthosScoreSettings::grid)),
        // A point is one score, which the crosshair's tag on the axis
        // names.
        bar_prices: computed(|| false),
        status: computed(move || match charted.get() {
            Charted::Nobody(why) => why.into(),
            Charted::Person(_) => status.get().into(),
        }),
        pointer: None,
        legend: computed(|| FIGURES as f32 * LINE),
        // A point is a day or a week: a time of day says nothing.
        times: computed(|| Times::Date),
        values: axis_text,
    };
    let marked = computed(move || saved.with(EthosScoreSettings::levels));
    let span_badge = choice_badge(tab, &format!("{ID}-span"), &SPAN, signal(false));
    plot_block(
        &session.plotted.plot,
        look,
        vec![levels(session.plotted.plot.scene, marked)],
        vec![person_badge(session, tab), span_badge],
        figures(session.plotted.readout, saved),
    )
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
fn figures(readout: Signal<Readout>, saved: Memo<EthosScoreSettings>) -> Vec<View> {
    let now = figure(
        "Score",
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
        move || saved.with(|settings| settings.span().label().to_owned()),
        move || readout.with(|readout| readout.change.clone()),
        move || readout.with(|readout| readout.sign).color(),
    )
    .test_id(&format!("{ID}-change"));
    vec![now, moved]
}

/// The badge that names the person charted and opens the picker of them:
/// the name Ethos gives them once it has answered, their userkey until
/// then; the coin it follows while that has nobody to chart.
fn person_badge(session: &Rc<EthosScoreSession>, tab: &TabContext<EthosScoreSettings>) -> View {
    let (profile, charted, coin) = (session.profile, session.coin.charted, session.coin.name);
    let name = computed(move || {
        profile
            .with(|profile| {
                profile
                    .as_ref()
                    .map(|profile| profile.0.person.name.clone())
            })
            .unwrap_or_else(|| match charted.get() {
                Charted::Person(userkey) => userkey,
                Charted::Nobody(_) => coin.get().unwrap_or_default(),
            })
    });
    let (session, tab) = (session.clone(), tab.clone());
    picker_badge(
        tab.shown,
        &format!("{ID}-person"),
        "Person",
        "Change person",
        session.search.open,
        name,
        move |anchor| picker::panel(&session, &tab, anchor),
    )
}

/// The strip under the plot: what Ethos says of the person, which takes
/// what room there is, then Ethos's credit.
fn strip(session: &Rc<EthosScoreSession>) -> View {
    let profile = session.profile;
    let (charted, accounts, name) = (
        session.coin.charted,
        session.coin.accounts,
        session.coin.name,
    );
    let line = move || {
        let others = charted.with(|charted| {
            let userkey = match charted {
                Charted::Person(userkey) => Some(userkey.as_str()),
                Charted::Nobody(_) => None,
            };
            accounts.with(|accounts| {
                accounts.as_ref().map_or_else(Vec::new, |accounts| {
                    coin::others(&accounts.0.accounts, userkey)
                })
            })
        });
        profile.with(|profile| match profile {
            Some(profile) => session::person_line(&profile.0.person, others),
            None => others.join(" · "),
        })
    };
    let detail = move || {
        accounts
            .with(|accounts| {
                let accounts = &accounts.as_ref()?.0.accounts;
                let coin = coin::detail(&name.get()?, accounts);
                // Whole, where the strip had to cut it.
                let person = profile.with(|profile| {
                    let person = &profile.as_ref()?.0.person;
                    Some(session::person_line(person, Vec::new()))
                });
                Some(match person {
                    Some(person) => format!("{person}\n{coin}"),
                    None => coin,
                })
            })
            .unwrap_or_else(|| "What Ethos says of the person charted".to_owned())
    };
    let page = move || {
        profile.with_untracked(|profile| {
            profile.as_ref().map_or_else(
                || SITE_URL.to_owned(),
                |profile| profile.0.page().to_owned(),
            )
        })
    };
    credit_strip(
        strip_cell(text(line).tabular_nums())
            .tooltip(ui::hint(detail))
            .test_id(&format!("{ID}-person-details")),
        source_credit(CREDIT, page).test_id(&format!("{ID}-credit")),
    )
}
