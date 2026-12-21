//! The Fear & Greed Index's view, a column of full-width blocks:
//!
//! - what there is to say of its data, as a strip, hidden while all is
//!   well: a hint that alternative.me is not answering the backend or that
//!   a refresh failed (the last index stays shown), or, in the warning
//!   color, that there is nothing to show at all;
//! - the body, which is the gauge ([`super::gauge`]), the history or both,
//!   as the settings say. With both, the gauge is at the plot's left in a
//!   pane wide enough for it ([`SIDE_FROM`]) and a band over the plot
//!   otherwise;
//! - the history is the shared plot ([`plot_view`]: the line on shader
//!   tiles, green over the middle of the scale and red under it, the axes,
//!   the newest value's tag, the status, the crosshair and the pointer's
//!   handling, all as the Chart's), over the index's five classes as bands
//!   across it, each tinted in its color and named at its right. In its
//!   top left corner its header, the range's badge, which says the range
//!   plotted (`1Y`) and opens the menu of them; under it, a line each: the
//!   latest reading, or the one under the pointer with its day, and how
//!   far the index moved over the range;
//! - a strip, in every layout: the latest reading's day and when the next
//!   is due, then the credit alternative.me requires beside its data,
//!   which opens the index's page there.

use std::rc::Rc;

use nsh_core::{
    Checked, LineHeight,
    overlay::{Align, Placement},
    prelude::*,
};

use super::{
    gauge::{self, tint},
    session::{self, FearGreedSession, Moved, Shown},
    settings::{FearGreedSettings, Range},
};
use crate::{
    data::ferris::fear_greed::{Band, SOURCE, SOURCE_URL},
    shell::clock::Clock,
    theme, ui,
    widgets::{
        TabContext,
        common::{
            accounts::menu_badge,
            figures::NONE,
            plot::{self, PlotLook, Times, plot_view},
            request::Standing,
            source_credit,
        },
    },
};

/// What its test ids start with.
const ID: &str = "fear-greed";
/// The narrowest body that has the gauge beside the plot, and the gauge's
/// width there.
pub(super) const SIDE_FROM: f32 = 560.0;
const SIDE_WIDTH: f32 = 236.0;
/// The gauge's height over the plot.
const BAND_HEIGHT: f32 = 112.0;
/// A figure's line under the header, its text's size, and how many there
/// are.
const LINE: f32 = 15.0;
const FIGURE_SIZE: f32 = 11.0;
const FIGURES: usize = 2;
/// The range menu's narrowest, and a row's height (the Chart's timeframe
/// menu's).
const MENU_WIDTH: f32 = 96.0;
const ROW_HEIGHT: f32 = 26.0;
/// The strip under the body: 28 and its line.
const STRIP_HEIGHT: f32 = 29.0;
/// How strong a class's band is tinted across the plot, and its name.
const BAND_TINT: f32 = 0.08;
const BAND_NAME: f32 = 0.85;
/// The lowest band that is named.
const NAMED_FROM: f64 = 13.0;
/// What the range's badge and menu are named.
const RANGE: &str = "Range";

/// The Fear & Greed Index of `session`, as its tab's settings say.
pub(super) fn index_view(
    session: &Rc<FearGreedSession>,
    tab: &TabContext<FearGreedSettings>,
) -> View {
    let standing = session.standing;
    view()
        .test_id(ID)
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .overflow_hidden()
        .bg(theme::BACKGROUND)
        .text_color(theme::TEXT)
        .child(notice(standing))
        .child(body(session, tab))
        .child(strip(session))
}

/// The strip over the body saying how the index stands, with a line under
/// it, behind a thick left edge: a hint in muted text about an index that
/// shows, the warning color on a tint of it when there is none to show.
/// Hidden while there is nothing to say.
fn notice(standing: Memo<Standing>) -> View {
    // Only a request that failed with nothing to show is an error: the
    // rest is a hint about an index that shows.
    let content =
        computed(move || standing.with(|standing| standing.warning(&session::WORDS, "index")));
    let failed =
        computed(move || standing.with(|standing| matches!(standing, Standing::Failed(_))));
    view()
        .flex_none()
        .w_full()
        .px(px(10.0))
        .py(px(5.0))
        .border_b_1()
        .border_color(theme::BORDER)
        .border_l(px(3.0))
        .border_l_color(theme::TEXT_FAINT)
        .bg(theme::SURFACE)
        .text_size(px(11.0))
        .text_color(theme::TEXT_MUTED)
        .style_when(
            move || failed.get(),
            |s| {
                s.border_l_color(theme::WARNING)
                    .bg(theme::WARNING.opacity(0.1))
                    .text_color(theme::WARNING)
            },
        )
        .role(move || {
            if failed.get() {
                AccessibilityRole::Alert
            } else {
                AccessibilityRole::Status
            }
        })
        .test_id(&format!("{ID}-notice"))
        .style_when(move || content.with(Option::is_none), |s| s.hidden())
        .child(
            text(move || content.get().unwrap_or_default()).line_height(LineHeight::Multiple(1.5)),
        )
}

/// The gauge, the history or both, in the room between the strips.
fn body(session: &Rc<FearGreedSession>, tab: &TabContext<FearGreedSettings>) -> View {
    let saved = tab.settings;
    let show = computed(move || saved.with(FearGreedSettings::show));
    let width = signal(0.0_f32);
    // With both, the gauge is beside the plot where the body is wide.
    let beside = computed(move || width.get() >= SIDE_FROM);
    let side = move || show.get().chart() && beside.get();
    let over = move || show.get().chart() && !beside.get();
    let gauge = view()
        .test_id(&format!("{ID}-gauge-pane"))
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex()
        .border_color(theme::BORDER)
        .style_when(move || !show.get().gauge(), |s| s.hidden())
        .style_when(move || !show.get().chart(), |s| s.flex_1())
        .style_when(side, |s| {
            s.flex_none().w(px(SIDE_WIDTH)).h_full().border_r_1()
        })
        .style_when(over, |s| {
            s.flex_none().w_full().h(px(BAND_HEIGHT)).border_b_1()
        })
        .child(gauge::gauge(session.summary, session.standing));
    let chart = view()
        .test_id(&format!("{ID}-chart-pane"))
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex_col()
        .style_when(move || !show.get().chart(), |s| s.hidden())
        .child(chart(session, tab));
    view()
        .test_id(&format!("{ID}-body"))
        .flex_1()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex()
        .style_when(move || beside.get(), |s| s.flex_row())
        .style_when(move || !beside.get(), |s| s.flex_col())
        .on_layout(move |bounds: &Bounds<Points>| {
            let measured = bounds.size.width.0;
            if width.get_untracked() != measured {
                width.set(measured);
            }
        })
        .child(gauge)
        .child(chart)
}

/// The plot, with the bands and the figures over it and, laid over its
/// view (after it, so over its surfaces: a press on the badge is its own),
/// the header.
fn chart(session: &Rc<FearGreedSession>, tab: &TabContext<FearGreedSettings>) -> View {
    let saved = tab.settings;
    let status = session.status;
    let look = PlotLook {
        id: ID,
        grid: computed(move || saved.with(FearGreedSettings::grid)),
        // A point is one value, which the figures over the plot say.
        bar_prices: computed(|| false),
        status: computed(move || status.get()),
        pointer: None,
        legend: computed(|| FIGURES as f32 * LINE),
        // A point is a day: a time of day says nothing.
        times: computed(|| Times::Date),
        values: session::axis_text,
    };
    let range = computed(move || saved.with(FearGreedSettings::range));
    let over = view()
        .absolute()
        .size_full()
        .child(bands(session))
        .child(figures(session, range));
    // The header stays inside the plot's area in a pane too narrow for it.
    let size = session.plot.size;
    let (area_left, _) = plot::AREA_ORIGIN;
    let (left, top) = plot::HEADER_ORIGIN;
    let header = view()
        .test_id(&format!("{ID}-header"))
        .absolute()
        .left(px(left))
        .top(px(top))
        .max_w(move || px((size.get().0 - (left - area_left)).max(0.0)))
        .flex_row()
        .items_center()
        .overflow_hidden()
        .child(range_badge(tab));
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .relative()
        .flex_col()
        .child(plot_view(&session.plot, look, over))
        .child(header)
}

/// The index's five classes across the plot's area, each a band tinted in
/// its color from its lowest value to its highest, named at its right
/// edge where it is tall enough. They follow the plot's scale, and show
/// once it has a point.
fn bands(session: &Rc<FearGreedSession>) -> View {
    let scene = session.plot.scene;
    let plotted = computed(move || scene.with(|scene| scene.0.bars > 0));
    plot::area()
        .test_id(&format!("{ID}-bands"))
        .overflow_hidden()
        .style_when(move || !plotted.get(), |s| s.hidden())
        .children(Band::ALL.map(|band| {
            // Where it is down the plot: its top and its height.
            let place = computed(move || {
                let (from, to) = band.span();
                scene.with(|scene| {
                    let height = f64::from(scene.0.height);
                    let top = scene.0.y_of(to).clamp(0.0, height);
                    let bottom = scene.0.y_of(from).clamp(0.0, height);
                    (top as f32, (bottom - top).max(0.0) as f32)
                })
            });
            view()
                .test_id(&format!("{ID}-band-{}", band.id()))
                .absolute()
                .left(px(0.0))
                .right(px(0.0))
                .top(move || px(place.get().0))
                .h(move || px(place.get().1))
                .overflow_hidden()
                .flex_row()
                .items_center()
                .justify_end()
                .px(px(6.0))
                .bg(tint(band).opacity(BAND_TINT))
                .child(
                    text(band.label())
                        .number_of_lines(1)
                        .text_size(px(10.0))
                        .text_color(tint(band).opacity(BAND_NAME))
                        .style_when(
                            move || f64::from(place.get().1) < NAMED_FROM,
                            |s| s.hidden(),
                        ),
                )
        }))
}

/// Under the header, a line each: the latest reading (the one under the
/// pointer, with its day, while it is over the plot), and how far the
/// index moved over the range.
fn figures(session: &Rc<FearGreedSession>, range: Memo<Range>) -> View {
    let (left, top) = plot::UNDER_HEADER;
    let (summary, bars, moved) = (session.summary, session.bars, session.moved);
    let (pointer, scene) = (session.plot.pointer, session.plot.scene);
    let hovered = computed(move || {
        let (x, _) = pointer.get()?;
        let at = scene.with(|scene| scene.0.bar_near(x))?;
        bars.with(|bars| bars.0.get(at).map(session::shown_of))
    });
    // What the first line reads, and whether it is the pointer's.
    let read = computed(move || match hovered.get() {
        Some(shown) => (Some(shown), true),
        None => (summary.with(|summary| summary.current.clone()), false),
    });
    let ink = move || match read.with(|(shown, _)| shown.as_ref().map(|shown| shown.band)) {
        Some(band) => tint(band).get(),
        None => theme::TEXT_MUTED.get(),
    };
    let reading = line()
        .test_id(&format!("{ID}-reading"))
        .child(name(move || {
            read.with(|(shown, pointed)| match shown {
                Some(shown) if *pointed => shown.day(),
                _ => "Latest".to_owned(),
            })
        }))
        .child(
            figure(move || {
                read.with(|(shown, _)| {
                    shown
                        .as_ref()
                        .map_or_else(|| NONE.to_owned(), |shown| shown.text.clone())
                })
            })
            .text_color(ink),
        )
        .child(
            figure(move || {
                read.with(|(shown, _)| shown.as_ref().map_or("", Shown::label).to_owned())
            })
            .text_color(ink),
        );
    let change = line()
        .test_id(&format!("{ID}-change"))
        .child(name(move || range.get().label().to_owned()))
        .child(
            figure(move || moved.with(|moved| moved.change.clone()))
                .text_color(move || moved.with(|moved: &Moved| moved.sign).color()),
        );
    view()
        .absolute()
        .left(px(left))
        .top(px(top))
        .flex_col()
        .text_size(px(FIGURE_SIZE))
        .child(reading)
        .child(change)
}

/// One line of figures.
fn line() -> View {
    view()
        .h(px(LINE))
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(6.0))
}

/// What a line's figure is, in faint text.
fn name(read: impl Fn() -> String + 'static) -> Text {
    text(read)
        .flex_none()
        .number_of_lines(1)
        .text_color(theme::TEXT_FAINT)
}

/// A figure of a line.
fn figure(read: impl Fn() -> String + 'static) -> Text {
    text(read)
        .flex_none()
        .number_of_lines(1)
        .tabular_nums()
        .font_weight(FontWeight::MEDIUM)
}

/// The badge that says the range plotted and opens the menu of them.
fn range_badge(tab: &TabContext<FearGreedSettings>) -> View {
    let (saved, tab) = (tab.settings, tab.clone());
    let range = computed(move || saved.with(FearGreedSettings::range));
    let open = signal(false);
    // A tab that is not shown, or shows no plot, has no menu open.
    let shown = tab.shown;
    effect(move || {
        let plotted = shown.get() && saved.with(|settings| settings.show().chart());
        if !plotted && open.get_untracked() {
            open.set(false);
        }
    });
    let anchor = element_ref();
    let menu = dynamic(move || open.get().then(|| range_menu(&tab, &anchor, open)));
    menu_badge(open)
        .element_ref(&anchor)
        .label(move || format!("{RANGE} {}", range.get().label()))
        .test_id(&format!("{ID}-range"))
        .tooltip(ui::hint(|| RANGE.to_owned()))
        .child(
            text(move || range.get().label().to_owned())
                .number_of_lines(1)
                .tabular_nums(),
        )
        .child(menu)
}

/// The range menu below `anchor` (its badge), which `open` says is open:
/// in an overlay, so it takes its presses wherever it hangs.
fn range_menu(
    tab: &TabContext<FearGreedSettings>,
    anchor: &ElementRef,
    open: Signal<bool>,
) -> Overlay {
    let rows = Range::ALL.map(|range| range_row(tab.clone(), range, open));
    overlay()
        .anchor(anchor)
        .placement(Placement::Bottom)
        .align(Align::Start)
        .offset(px(2.0))
        .on_press_outside(move |_: &Point<Points>| open.set(false))
        .on_cancel(move || open.set(false))
        .child(
            view()
                .test_id(&format!("{ID}-range-menu"))
                .min_w(px(MENU_WIDTH))
                .flex_col()
                .py(px(4.0))
                .bg(theme::PANEL)
                .border_1()
                .border_color(theme::BORDER)
                .text_size(px(11.0))
                .text_color(theme::TEXT)
                .role(AccessibilityRole::Menu)
                .label(RANGE)
                .children(rows),
        )
}

/// One range of the menu, in the accent while it is the one plotted. A
/// press plots it and closes the menu.
fn range_row(tab: TabContext<FearGreedSettings>, range: Range, open: Signal<bool>) -> View {
    let saved = tab.settings;
    let plotted = move || saved.with(|settings| settings.range() == range);
    view()
        .h(px(ROW_HEIGHT))
        .w_full()
        .flex_row()
        .items_center()
        .px(px(10.0))
        .role(AccessibilityRole::Menuitem)
        .label(range.label())
        .accessibility_state(move || AccessibilityState {
            checked: Some(if plotted() {
                Checked::True
            } else {
                Checked::False
            }),
            ..Default::default()
        })
        .test_id(&format!("{ID}-range-{}", range.id()))
        .hover(|s| s.bg(theme::SURFACE))
        .active(|s| s.bg(theme::BORDER))
        .style_when(plotted, |s| s.text_color(theme::ACCENT))
        .on_press(move || {
            open.set(false);
            let settings = saved.get_untracked();
            if settings.range() != range {
                tab.save(&settings.with_range(range));
            }
        })
        .child(text(range.label()).number_of_lines(1).tabular_nums())
}

/// The strip under the body: the latest reading's day and when the next
/// is due, which take what room there is, then alternative.me's credit,
/// which keeps its own.
fn strip(session: &Rc<FearGreedSession>) -> View {
    let (summary, index) = (session.summary, session.index);
    let clock = use_context::<Clock>();
    let dated = move || {
        let prefs = clock.map(Clock::get).unwrap_or_default();
        summary.with(|summary| summary.line(prefs))
    };
    let page = move || {
        index.with_untracked(|index| {
            index
                .as_ref()
                .map_or_else(|| SOURCE_URL.to_owned(), |index| index.0.source_url.clone())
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
                .tooltip(ui::hint(|| {
                    "One reading a UTC day, from 0 (extreme fear) to 100 (extreme greed)."
                        .to_owned()
                }))
                .test_id(&format!("{ID}-dated"))
                .child(text(dated).min_w(px(0.0)).truncate()),
        )
        .child(source_credit(SOURCE, page).test_id(&format!("{ID}-credit")))
}
