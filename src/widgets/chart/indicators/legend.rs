//! The indicators' legend: a row an indicator, in the order they were
//! added, as TradingView lists a chart's: those drawn over the bars under
//! the plot's header ([`legend`]), one drawn in a pane in its pane's top
//! left corner ([`pane_legends`]).
//!
//! A row says what the indicator is (`EMA 20`: its kind and its inputs)
//! and the value of each of its lines, in the line's color, at the bar under
//! the pointer, or at the newest bar while the pointer is off the plot (a
//! trend's line in the color of the side of the bars it is on there, a
//! column in its own). After them, faintly,
//! is what it says about its lines ([`Note`]: why it shows nothing, as
//! Volume on a tick chart or of a market whose venue sends none, or the
//! time they start from) or, while the pick of its anchor is armed
//! ([`Pick`]), what the next click on the plot does. With
//! the pointer over the row its controls show beside them: one hides the
//! indicator or shows it again (hidden, it stays in the legend, dimmed,
//! with that control), one opens its settings ([`super::panel`]) and one
//! removes it. Every change is saved in the chart's settings at once.
//!
//! The rows are laid over the plot's view, after it, so a press on one is
//! its own; the hovered bar's prices show under them ([`legend_height`]).

use std::rc::Rc;

use nsh_core::{prelude::*, time::unix_ms};

use super::{
    Hue, Indicator, Note, Opened, Pick, Placement, Said, change, icon, panel, placed, said,
};
use crate::{
    shell::clock::{self, Clock},
    theme, ui,
    widgets::{
        TabContext,
        chart::{ChartSettings, session::ChartSession},
        common::plot,
    },
};

/// A row's height, and how far its text is from its edges.
pub(crate) const ROW: f32 = 18.0;
const PAD: f32 = 4.0;
/// A control's side, and its icon's.
const CONTROL: f32 = 16.0;
const ICON: f32 = 12.0;
/// How opaque the ground under a pane's row is.
const GROUND: f32 = 0.8;
/// How far two values of a row in different colors are apart: two of its
/// characters, as two in one color are.
const BETWEEN: f32 = 13.0;
/// What a row says while the pick of its indicator's anchor is armed.
const PICKING: &str = "Click a bar to anchor it";

/// How many points under the plot's header the rows of `indicators` take:
/// those of the ones drawn over the bars.
pub(crate) fn legend_height(indicators: &[Indicator]) -> f32 {
    placed(indicators, Placement::Over).len() as f32 * ROW
}

/// The legend of the chart of `session` in `tab`: a row an indicator of
/// its settings that is drawn over the bars, under the plot's header and
/// kept to the plot's area (one too small for them all cuts them short).
/// `pick` is the pick of an anchored one's bar, `opened` whose settings are
/// open, and `above` a row of the chart's own over them.
pub(crate) fn legend(
    session: &Rc<ChartSession>,
    tab: &TabContext<ChartSettings>,
    pick: Pick,
    opened: Opened,
    above: impl IntoElement,
) -> View {
    let saved = tab.settings;
    let over = computed(move || saved.with(|chart| placed(chart.indicators(), Placement::Over)));
    let size = session.plot.size;
    let (left, top) = plot::UNDER_HEADER;
    let (area_left, area_top) = plot::AREA_ORIGIN;
    let (session, tab) = (session.clone(), tab.clone());
    view()
        .absolute()
        .left(px(left - PAD))
        .top(px(top))
        .max_w(move || px((size.get().0 - (left - PAD - area_left)).max(0.0)))
        .max_h(move || px((size.get().1 - (top - area_top)).max(0.0)))
        .flex_col()
        .items_start()
        .overflow_hidden()
        .test_id("chart-legend")
        .child(above)
        .child(each(
            move || over.get(),
            |at: &usize| *at,
            move |at, _| row(&session, &tab, pick, opened, at.get_untracked()),
        ))
}

/// The rows of the indicators of the chart of `session` in `tab` that are
/// drawn in panes, each in the top left corner of its own and kept to it.
/// Each is laid over the plot's view by itself, as wide as it is, so the
/// plot under the rest of its pane keeps the pointer.
pub(crate) fn pane_legends(
    session: &Rc<ChartSession>,
    tab: &TabContext<ChartSettings>,
    pick: Pick,
    opened: Opened,
) -> AnyElement {
    let saved = tab.settings;
    let below = computed(move || saved.with(|chart| placed(chart.indicators(), Placement::Below)));
    let (size, strips) = (session.plot.size, session.plot.panes);
    let (left, _) = plot::UNDER_HEADER;
    let (area_left, area_top) = plot::AREA_ORIGIN;
    let (session, tab) = (session.clone(), tab.clone());
    each(
        move || below.get(),
        |at: &usize| *at,
        move |at, _| {
            let at = at.get_untracked();
            // Its pane: as far down the panes as it is down the ones
            // drawn below.
            let strip = computed(move || {
                let pane = below.with(|below| below.iter().position(|held| *held == at));
                pane.and_then(|pane| strips.with(|strips| strips.get(pane).copied()))
            });
            view()
                .absolute()
                .left(px(left - PAD))
                .top(move || px(area_top + strip.get().map_or(0.0, |strip| strip.top) + 4.0))
                .max_w(move || px((size.get().0 - (left - PAD - area_left)).max(0.0)))
                .max_h(move || px((strip.get().map_or(0.0, |strip| strip.height) - 4.0).max(0.0)))
                .overflow_hidden()
                // Its pane's lines and levels go under it, not through it.
                .bg(theme::BACKGROUND.opacity(GROUND))
                .style_when(move || strip.get().is_none(), |s| s.hidden())
                .child(row(&session, &tab, pick, opened, at))
        },
    )
}

/// The row of the settings' indicator `at`.
fn row(
    session: &Rc<ChartSession>,
    tab: &TabContext<ChartSettings>,
    pick: Pick,
    opened: Opened,
    at: usize,
) -> View {
    let saved = tab.settings;
    let shown = computed(move || saved.with(|settings| settings.indicators().get(at).cloned()));
    let title = computed(move || {
        shown.with(|shown| shown.as_ref().map_or_else(String::new, Indicator::title))
    });
    let hidden =
        computed(move || shown.with(|shown| shown.as_ref().is_some_and(Indicator::hidden)));
    let (lines, scene, pointer) = (session.indicators, session.plot.scene, session.plot.pointer);
    let (size, (left, _), (area_left, _)) =
        (session.plot.size, plot::UNDER_HEADER, plot::AREA_ORIGIN);
    // Where the pointer is across the plot.
    let across = computed(move || pointer.get().map(|(x, _)| x));
    // What it says at the bar under the pointer, else at the newest;
    // nothing while it is hidden or not computed yet.
    let values = computed(move || {
        let lines = lines.get();
        let said = shown.with(|shown| {
            let x = across.get();
            scene.with(|scene| said(&lines.0, at, shown.as_ref()?, &scene.0, x))
        });
        said.unwrap_or_default()
    });
    // What it says after its values: what the next click does while its
    // anchor is being picked, else what it says about its lines.
    let clock = use_context::<Clock>();
    let note = computed(move || {
        if pick.armed() == Some(at) {
            return PICKING.to_owned();
        }
        let lines = lines.get();
        let note = shown.with(|shown| lines.0.note_of(at, shown.as_ref()?));
        match note {
            Some(Note::Says(said)) => said.to_owned(),
            Some(Note::Refused(why)) => why.to_string(),
            Some(Note::Past { said, from }) => {
                // Where it begins is said where that is on the plot.
                let left = scene.with(|scene| {
                    let (first, _) = scene.0.bars_shown()?;
                    Some(scene.0.bucket_holding(first)?.time)
                });
                let from = from.filter(|from| left.is_some_and(|left| *from > left));
                let from = from.map(|time| {
                    let prefs = clock.map(Clock::get).unwrap_or_default();
                    format!("from {}", clock::format_date(time as i64, prefs))
                });
                match from {
                    Some(from) if said.is_empty() => from,
                    Some(from) => format!("{said} · {from}"),
                    None => said,
                }
            }
            Some(Note::Over { from, to, said }) => {
                let prefs = clock.map(Clock::get).unwrap_or_default();
                let (to, now) = (to.map(|to| to as i64), (unix_ms() / 1_000.0) as i64);
                let stretch = clock::format_stretch(from as i64, to, now, prefs);
                if said.is_empty() {
                    stretch
                } else {
                    format!("{stretch} \u{b7} {said}")
                }
            }
            Some(Note::From(time)) => {
                let prefs = clock.map(Clock::get).unwrap_or_default();
                format!("from {}", clock::format_day_time(time as i64, prefs))
            }
            None => String::new(),
        }
    });
    let gear = element_ref();
    let visible = tab.shown;
    let settings = {
        let tab = tab.clone();
        dynamic(move || {
            (opened.is(at) && visible.get())
                .then(|| panel::panel(&tab, at, pick, opened, &gear))
                .flatten()
        })
    };

    let (hide, remove) = (tab.clone(), tab.clone());
    let hides = control(
        move || {
            if hidden.get() {
                include_str!("../../../../assets/icons/eye-off.svg")
            } else {
                include_str!("../../../../assets/icons/eye.svg")
            }
        },
        move || {
            let verb = if hidden.get() { "Show" } else { "Hide" };
            format!("{verb} {}", title.get())
        },
    )
    // Hidden, it is what brings the indicator back: it stays.
    .style_when(move || hidden.get(), |s| s.opacity(1.0))
    .test_id(&format!("chart-indicator-{at}-hide"))
    .on_press(move || {
        change(&hide, at, |indicator| {
            let hidden = indicator.hidden();
            Some(indicator.with_hidden(!hidden))
        });
    });
    let sets = control(
        || include_str!("../../../../assets/icons/settings.svg"),
        move || format!("{} settings", title.get()),
    )
    .element_ref(&gear)
    .style_when(
        move || opened.is(at),
        |s| s.opacity(1.0).text_color(theme::ACCENT),
    )
    .accessibility_state(move || AccessibilityState {
        expanded: Some(opened.is(at)),
        has_popup: true,
        ..Default::default()
    })
    .test_id(&format!("chart-indicator-{at}-settings"))
    .on_press(move || opened.toggle(at));
    let removes = control(
        || include_str!("../../../../assets/icons/remove.svg"),
        move || format!("Remove {}", title.get()),
    )
    .hover(|s| s.bg(theme::BORDER).text_color(theme::DANGER))
    .test_id(&format!("chart-indicator-{at}-remove"))
    .on_press(move || {
        opened.close();
        change(&remove, at, |_| None);
    });

    row_view()
        // Kept to the plot itself: its note is cut, not its controls.
        .max_w(move || px((size.get().0 - (left - PAD - area_left)).max(0.0)))
        .test_id(&format!("chart-indicator-{at}"))
        .child(
            text(move || title.get())
                .flex_none()
                .number_of_lines(1)
                .text_color(move || {
                    if hidden.get() {
                        theme::TEXT_FAINT.get()
                    } else {
                        theme::TEXT_MUTED.get()
                    }
                }),
        )
        .child(
            view()
                .flex_none()
                .flex_row()
                .gap(px(BETWEEN))
                .style_when(
                    move || values.with(|said| said.0.is_empty()),
                    |s| s.hidden(),
                )
                .test_id(&format!("chart-indicator-{at}-values"))
                .child(each(
                    move || (0..values.with(|said| said.0.len())).collect::<Vec<_>>(),
                    |run: &usize| *run,
                    move |run, _| value(values, run.get_untracked()),
                )),
        )
        .child(
            // It gives way to the controls after it in a narrow pane.
            text(move || note.get())
                .flex_shrink(1.0)
                .min_w(px(0.0))
                .truncate()
                .tooltip(ui::hint(move || note.get()))
                .text_color(move || {
                    if pick.armed() == Some(at) {
                        theme::ACCENT.get()
                    } else {
                        theme::TEXT_FAINT.get()
                    }
                })
                .style_when(move || note.with(String::is_empty), |s| s.hidden())
                .test_id(&format!("chart-indicator-{at}-note")),
        )
        .child(
            view()
                .flex_none()
                .flex_row()
                .items_center()
                .child(hides)
                .child(sets)
                .child(removes),
        )
        .child(settings)
}

/// A row of the legend, with nothing in it yet: what its controls show with
/// the pointer over.
pub(crate) fn row_view() -> View {
    view()
        .h(px(ROW))
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(PAD))
        .text_size(px(11.0))
        .group()
        .hover(|s| s.bg(theme::SURFACE.opacity(0.85)))
}

/// The run `run` of the values a row says (`said`), in its color.
fn value(said: Memo<Said>, run: usize) -> Text {
    let of = move || said.with(|said| said.0.get(run).cloned());
    text(move || of().map_or_else(String::new, |(text, _)| text))
        .number_of_lines(1)
        .text_color(move || match of() {
            Some((_, Hue::Rises(true))) => theme::BID.get(),
            Some((_, Hue::Rises(false))) => theme::ASK.get(),
            Some((_, Hue::Of(color))) => color.role().get(),
            Some((_, Hue::Muted)) | None => theme::TEXT_MUTED.get(),
        })
}

/// A control of a row: the icon `markup` gives, named `name`, which shows
/// while the pointer is over its row.
pub(crate) fn control(
    markup: impl Fn() -> &'static str + 'static,
    name: impl Fn() -> String + Clone + 'static,
) -> View {
    let hint = name.clone();
    view()
        .size(px(CONTROL))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .text_color(theme::TEXT_MUTED)
        .opacity(0.0_f32)
        .group_hover(|s| s.opacity(1.0))
        .role(AccessibilityRole::Button)
        .label(name)
        .tooltip(ui::hint(hint))
        .hover(|s| s.bg(theme::BORDER).text_color(theme::TEXT))
        .active(|s| s.bg(theme::TEXT_FAINT.opacity(0.4)))
        .child(icon(markup, ICON))
}
