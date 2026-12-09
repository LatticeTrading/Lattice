//! The Relative Performance's view, top to bottom:
//!
//! - what is to be said, as strips hidden while there is nothing to say:
//!   why a market was not added or taken out, the markets with no candles,
//!   the ones still loading while others show;
//! - the plot, which is the shared one ([`plot_view`]: the axes, the
//!   status, the crosshair and the pointer's handling, all as the Chart's;
//!   its own line is the start's level, 0%), with over it:
//!   - the markets' lines, on one canvas ([`paint`]): each through its
//!     value at every bucket of the plot's scene, in its market's color;
//!   - the lines' labels at the plot's right edge, each in its line's
//!     color, where the session put them;
//!   - its header: a button a range, the one plotted in the accent, the
//!     candles the lines are made of, and the button that adds a market.

use std::rc::Rc;

use nsh_core::{LineHeight, canvas::LineJoin, element::color, prelude::*};

use super::{
    controls::{Controls, Picking},
    performance,
    session::{Chart, LABEL_HEIGHT, LABEL_SIZE, Label, RelativePerformanceSession, Standing},
    settings::{Range, RelativePerformanceSettings},
};
use crate::{
    data::ferris::{MarketKey, Timeframe},
    theme,
    widgets::{
        TabContext,
        common::{
            Pen, Shared,
            plot::{self, PlotLook, Scene, Times, plot_view},
        },
    },
};

/// What its test ids start with.
pub(super) const ID: &str = "relative-performance";
/// How wide a line is, in points.
const WIDTH: f32 = 1.5;
/// How far off the plot (in plot heights) a value is drawn at most, as
/// the plot's own prices are: nothing is asked of the canvas beyond it.
const FAR: f64 = 64.0;
/// A header button's height, and how far apart the header's parts are.
const CHIP_HEIGHT: f32 = 18.0;
const GAP: f32 = 4.0;
/// How far a label is from the plot's right edge.
const LABEL_INSET: f32 = 4.0;

/// The Relative Performance of `session`, as its tab's settings say.
pub(super) fn performance_view(
    session: &Rc<RelativePerformanceSession>,
    tab: &TabContext<RelativePerformanceSettings>,
) -> View {
    let controls = Controls::new(session, tab);
    let picking = controls.picking;
    // A tab that is not shown has no picker open.
    let shown = tab.shown;
    effect(move || {
        if !shown.get() && picking.with_untracked(Option::is_some) {
            picking.set(None);
        }
    });

    let (chart, refusal) = (session.chart, session.refusal);
    let refused = warning(move || refusal.get().map(|refused| refused.message().to_owned()));
    let missing = warning(move || chart.with(|chart| chart.0.notice()));
    let loading = note(move || chart.with(|chart| chart.0.waiting()));

    view()
        .test_id(ID)
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .overflow_hidden()
        .bg(theme::BACKGROUND)
        .text_color(theme::TEXT)
        .text_size(px(11.0))
        .child(refused)
        .child(missing)
        .child(loading)
        .child(plot(session, tab, &controls))
        .child(controls.picker())
}

/// A strip over the plot saying `content` in small muted text, with a line
/// under it; hidden while there is nothing to say.
fn note(content: impl Fn() -> Option<String> + 'static) -> View {
    let content = computed(content);
    view()
        .flex_none()
        .w_full()
        .px(px(10.0))
        .py(px(5.0))
        .border_b_1()
        .border_color(theme::BORDER)
        .text_color(theme::TEXT_MUTED)
        .role(AccessibilityRole::Text)
        .style_when(move || content.with(Option::is_none), |s| s.hidden())
        .child(
            text(move || content.get().unwrap_or_default()).line_height(LineHeight::Multiple(1.5)),
        )
}

/// A [`note`] that warns: the warning color, on a tint of it, behind a
/// thick left edge.
fn warning(content: impl Fn() -> Option<String> + 'static) -> View {
    note(content)
        .border_l(px(3.0))
        .border_l_color(theme::WARNING)
        .bg(theme::WARNING.opacity(0.1))
        .text_color(theme::WARNING)
}

/// How the plot names its bars' times: bars a day or longer by their date,
/// shorter ones by their day and time.
pub(super) fn times_of(timeframe: Timeframe) -> Times {
    if timeframe.seconds() >= Timeframe::D1.seconds() {
        Times::Date
    } else {
        Times::DayTime
    }
}

/// The plot, with the lines and their labels over it and, laid over its
/// view (after it, so over its surfaces: a press on a button is its own),
/// the header.
fn plot(
    session: &Rc<RelativePerformanceSession>,
    tab: &TabContext<RelativePerformanceSettings>,
    controls: &Controls,
) -> View {
    let saved = tab.settings;
    let status = session.status;
    let look = PlotLook {
        id: ID,
        grid: computed(move || saved.with(RelativePerformanceSettings::grid)),
        // A bar is the start's level: the lines' values are their labels'.
        bar_prices: computed(|| false),
        status: computed(move || status.get()),
        pointer: None,
        legend: computed(|| 0.0),
        times: computed(move || times_of(saved.with(RelativePerformanceSettings::timeframe))),
        values: crate::format::signed_percent,
    };
    let over = view()
        .absolute()
        .size_full()
        .child(lines(session))
        .child(labels(session));
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .relative()
        .flex_col()
        .child(plot_view(&session.plot, look, over))
        .child(header(session, tab, controls))
}

/// Where a line goes on the plot showing `scene`: a point over the middle
/// of each bucket it has a value in (the newest of the bucket's bars), in
/// points from the plot's top left, oldest first. Buckets it has no value
/// in are passed over, so the line runs straight on to its next point.
pub(super) fn polyline(scene: &Scene, values: &[Option<f64>]) -> Vec<(f32, f32)> {
    let height = f64::from(scene.height);
    let (top, bottom) = (-FAR * height, (FAR + 1.0) * height);
    (scene.first_bucket..scene.first_bucket + scene.buckets.len())
        .filter_map(|at| {
            let (x, bar) = scene.bucket_end(at)?;
            let value = performance::value_in(values, at * scene.bucket, bar + 1)?;
            Some((x as f32, scene.y_of(value).clamp(top, bottom) as f32))
        })
        .collect()
}

/// `chart`'s lines painted in order (later ones over earlier ones) on the
/// plot showing `scene`, each in its color of `inks`.
fn paint(scene: &Scene, chart: &Chart, inks: &[Hsla]) -> Painter {
    let mut pen = Pen(Painter::new());
    pen.save();
    pen.clip(0.0, 0.0, f64::from(scene.width), f64::from(scene.height));
    for (line, ink) in chart.lines.iter().zip(inks) {
        if line.standing != Standing::Ready {
            continue;
        }
        let points = polyline(scene, &line.values);
        let Some(((x, y), rest)) = points.split_first() else {
            continue;
        };
        pen.with(|painter| {
            let start = painter
                .stroke_color(*ink)
                .line_width(WIDTH)
                .line_join(LineJoin::Round)
                .begin_path()
                .move_to(*x, *y);
            rest.iter()
                .fold(start, |painter, (x, y)| painter.line_to(*x, *y))
                .stroke()
        });
    }
    pen.restore();
    pen.0
}

/// The canvas of the markets' lines, over the plot's area: painted again
/// when the plot moves, its lines change or the theme does.
fn lines(session: &Rc<RelativePerformanceSession>) -> View {
    let (scene, chart) = (session.plot.scene, session.chart);
    let painted = computed(move || {
        let chart = chart.get();
        let inks: Vec<Hsla> = chart
            .0
            .lines
            .iter()
            .map(|line| color(line.tint.role().get()))
            .collect();
        scene.with(|scene| Shared::new(paint(&scene.0, &chart.0, &inks)))
    });
    plot::area().child(
        canvas(move || painted.with(|painted| painted.0.as_ref().clone()))
            .absolute()
            .size_full()
            .test_id(&format!("{ID}-lines")),
    )
}

/// The lines' labels, over the plot's area at its right edge: one a line,
/// made once per market and following where the session puts it.
fn labels(session: &Rc<RelativePerformanceSession>) -> View {
    let labels = session.labels;
    let keys = computed(move || {
        labels.with(|labels| {
            labels
                .iter()
                .map(|label| label.key.clone())
                .collect::<Vec<_>>()
        })
    });
    plot::area().child(each(
        move || keys.get(),
        |key: &MarketKey| key.clone(),
        move |key, _| label(labels, key.get_untracked()),
    ))
}

/// The label of the line of the market `key` names: its market's name and
/// what it made, in its line's color, on the plot's background so it
/// reads over the lines under it.
fn label(labels: Signal<Vec<Label>>, key: MarketKey) -> View {
    let shown = computed(move || {
        labels.with(|labels| labels.iter().find(|label| label.key == key).cloned())
    });
    let said = move || {
        shown.with(|label| {
            label
                .as_ref()
                .map_or_else(String::new, |label| label.text.clone())
        })
    };
    let top = move || {
        let middle = shown.with(|label| label.as_ref().map_or(0.0, |label| label.middle));
        px(middle - LABEL_HEIGHT / 2.0)
    };
    let ink = move || {
        shown.with(|label| match label {
            Some(label) => label.tint.role().get(),
            None => theme::TEXT.get(),
        })
    };
    view()
        .absolute()
        .right(px(LABEL_INSET))
        .top(top)
        .h(px(LABEL_HEIGHT))
        .flex()
        .items_center()
        .px(px(4.0))
        .bg(theme::BACKGROUND.opacity(0.85))
        .role(AccessibilityRole::Text)
        .label(said)
        .child(
            text(said)
                .number_of_lines(1)
                .tabular_nums()
                .font_weight(FontWeight::MEDIUM)
                .text_size(px(LABEL_SIZE))
                .text_color(ink),
        )
}

/// The header, in the plot's top left corner: what is plotted, a button a
/// range, the candles the lines are made of, and the button that adds a
/// market. It stays inside the plot's area in a pane too narrow for it.
fn header(
    session: &Rc<RelativePerformanceSession>,
    tab: &TabContext<RelativePerformanceSettings>,
    controls: &Controls,
) -> View {
    let saved = tab.settings;
    let size = session.plot.size;
    let (area_left, _) = plot::AREA_ORIGIN;
    let (left, top) = plot::HEADER_ORIGIN;
    let made_of =
        text(move || saved.with(|settings| format!("{} candles", settings.timeframe().as_str())))
            .flex_none()
            .number_of_lines(1)
            .text_color(theme::TEXT_FAINT)
            .test_id(&format!("{ID}-timeframe"));
    let (full, open) = (controls.clone(), controls.clone());
    let add = chip("+ Market", || false)
        .label("Add market to compare")
        .test_id(&format!("{ID}-add"))
        .accessibility_state(move || AccessibilityState {
            has_popup: true,
            ..Default::default()
        })
        .style_when(move || full.full(), |s| s.hidden())
        .on_press(move || open.open(Picking::Add));
    view()
        .test_id(&format!("{ID}-header"))
        .absolute()
        .left(px(left))
        .top(px(top))
        .max_w(move || px((size.get().0 - (left - area_left)).max(0.0)))
        .flex_row()
        .items_center()
        .gap(px(GAP))
        .overflow_hidden()
        .text_size(px(11.0))
        .child(
            text("% change")
                .flex_none()
                .number_of_lines(1)
                .text_color(theme::TEXT),
        )
        .children(Range::ALL.map(|range| range_chip(tab.clone(), range)))
        .child(made_of)
        .child(add)
}

/// A header button saying `name`, in the accent while `chosen`. The caller
/// names it and gives it its press.
fn chip(name: &'static str, chosen: impl Fn() -> bool + Copy + 'static) -> View {
    view()
        .h(px(CHIP_HEIGHT))
        .flex_none()
        .flex()
        .items_center()
        .px(px(6.0))
        .bg(theme::SURFACE)
        .border_1()
        .border_color(theme::BORDER)
        .text_color(theme::TEXT_MUTED)
        .role(AccessibilityRole::Button)
        .hover(|s| s.border_color(theme::TEXT_FAINT))
        .active(|s| s.bg(theme::BORDER))
        .style_when(chosen, |s| {
            s.text_color(theme::ACCENT).border_color(theme::ACCENT)
        })
        .child(text(name).number_of_lines(1).tabular_nums())
}

/// The button of one range: a press plots it.
fn range_chip(tab: TabContext<RelativePerformanceSettings>, range: Range) -> View {
    let saved = tab.settings;
    let plotted = move || saved.with(|settings| settings.range() == range);
    chip(range.label(), plotted)
        .label(format!("Range {}", range.label()))
        .test_id(&format!("{ID}-range-{}", range.id()))
        .accessibility_state(move || AccessibilityState {
            selected: plotted(),
            ..Default::default()
        })
        .on_press(move || {
            let settings = saved.get_untracked();
            if settings.range() != range {
                tab.save(&settings.with_range(range));
            }
        })
}
