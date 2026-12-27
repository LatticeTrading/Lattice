//! The Relative Performance's view, top to bottom:
//!
//! - what is to be said, as strips hidden while there is nothing to say:
//!   why a market was not added or taken out, the markets with no candles,
//!   the ones still loading while others show;
//! - in a rotation, a plot of its own ([`rotation_plot`]) under the same
//!   header: a dot and its tail a market, named beside it, read under the
//!   pointer, and pressed to send its market to the widget's link color;
//! - else the plot, which is the shared one ([`plot_view`]: the axes, the
//!   status, the crosshair and the pointer's handling, all as the Chart's;
//!   its own line is the start's level, 0%), with over it:
//!   - the markets' lines, on one canvas ([`paint`]): each through its
//!     value at every bucket of the plot's scene, in its market's color;
//!   - the lines' labels at the plot's right edge, each in its line's
//!     color, where the session put them;
//!   - its header: the badge that picks the view, a button a range, the one plotted in the accent, the
//!     candles the lines are made of, and the button that adds a market.

use std::rc::Rc;

use nsh_core::{element::color, prelude::*};

use super::{
    controls::{Controls, Picking},
    rotation::Corner,
    session::{Chart, LABEL_HEIGHT, LABEL_SIZE, Label, Line, RelativePerformanceSession, Standing},
    settings::{Compared, Range, RelativePerformanceSettings, VIEW},
};
use crate::{
    data::ferris::{MarketKey, Timeframe},
    format, theme,
    widgets::{
        TabContext,
        common::{
            Pen, Shared,
            access::{Voice, strip_when},
            choice::choice_badge,
            plot::{self, PlotLook, Scene, Times, plot_view},
            xy_plot::{
                Aim, Axis, Dot, Ends, Figure, Hit, HitPress, Layer, Readout, Scale, XyLook, XyPlot,
            },
        },
    },
};

/// What its test ids start with.
pub(super) const ID: &str = "relative-performance";
/// How wide a line is, in points.
const WIDTH: f32 = 1.5;
/// A header button's height, and how far apart the header's parts are.
const CHIP_HEIGHT: f32 = 18.0;
const GAP: f32 = 4.0;
/// How far a label is from the plot's right edge.
const LABEL_INSET: f32 = 4.0;
/// The room a rotation leaves for the header over its plot.
const HEAD: f32 = 22.0;
/// How large a market's dot is, and the benchmark's.
const DOT: f64 = 4.5;
const BENCHMARK_DOT: f64 = 3.0;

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
    let refused = strip_when(
        move || refusal.get().map(|refused| refused.message().to_owned()),
        Voice::Waiting,
    );
    let missing = strip_when(move || chart.with(|chart| chart.0.notice()), Voice::Waiting);
    let loading = strip_when(move || chart.with(|chart| chart.0.waiting()), Voice::Plain);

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
        .child(compared(session, tab, &controls))
        .child(controls.picker())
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

/// The plot of the view the settings pick and, laid over it (after it, so
/// over its surfaces: a press on a button is its own), the header.
fn compared(
    session: &Rc<RelativePerformanceSession>,
    tab: &TabContext<RelativePerformanceSettings>,
    controls: &Controls,
) -> View {
    let saved = tab.settings;
    let picked = computed(move || saved.with(RelativePerformanceSettings::view));
    // Unmeasured counts as wide, so the first frame has the whole header.
    let width = signal(f32::INFINITY);
    let plots = {
        let (session, tab) = (session.clone(), tab.clone());
        dynamic(move || match picked.get() {
            Compared::Lines => plot(&session, &tab),
            Compared::Rotation => rotation_plot(&session, &tab),
        })
    };
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .relative()
        .flex_col()
        .on_layout(move |bounds: &Bounds<Points>| {
            let measured = bounds.size.width.0;
            if width.get_untracked() != measured {
                width.set(measured);
            }
        })
        .child(plots)
        .child(header(width, tab, controls))
}

/// The plot, with the lines and their labels over it.
fn plot(
    session: &Rc<RelativePerformanceSession>,
    tab: &TabContext<RelativePerformanceSettings>,
) -> View {
    let saved = tab.settings;
    let status = session.status;
    let look = PlotLook {
        id: ID,
        grid: computed(move || saved.with(RelativePerformanceSettings::grid)),
        // A bar is the start's level: the lines' values are their labels'.
        bar_prices: computed(|| false),
        status: computed(move || status.get().into()),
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
    plot_view(&session.plot, look, over)
}

/// What a rotation draws of `chart`: a dot a market, its tail behind it and
/// its name beside it, the benchmark's where the axes cross. Nothing while
/// the benchmark would be alone.
pub(super) fn figure(chart: &Chart, grid: bool) -> Figure {
    let axis = |name| Axis {
        name,
        scale: Scale::Linear,
        ends: Ends::Balanced,
        written: format::signed_percent,
    };
    let benchmark = chart.turned.map(|turned| turned.benchmark);
    let mut dots: Vec<Dot> = Vec::new();
    if chart.draws() {
        for (at, line) in chart.lines.iter().enumerate() {
            let Some(((x, y), tail)) = line.tail.split_last() else {
                continue;
            };
            dots.push(Dot {
                x: *x,
                y: *y,
                radius: if benchmark == Some(at) {
                    BENCHMARK_DOT
                } else {
                    DOT
                },
                ink: line.tint.role(),
                name: Some(line.name.clone()),
                tail: tail.to_vec(),
            });
        }
    }
    Figure {
        across: axis("Strength"),
        up: axis("Change"),
        layers: vec![Layer::Dots(dots)],
        markers: Vec::new(),
        corners: Some(Corner::ALL.map(Corner::label)),
        grid,
    }
}

/// The line the dot `hit` is of `chart`'s [`figure`] is drawn for, with its
/// place among the lines.
fn line_of<'a>(chart: &'a Chart, hit: &Hit) -> Option<(usize, &'a Line)> {
    let mut drawn = chart.lines.iter().enumerate();
    drawn
        .by_ref()
        .filter(|(_, line)| !line.tail.is_empty())
        .nth(hit.item)
}

/// What the box beside a dot says: its market and the corner it is in, how
/// strong it is against the benchmark by its own average, and what that
/// changed by.
fn read(chart: &Chart, hit: &Hit) -> Readout {
    let (Some((at, line)), Some(turned)) = (line_of(chart, hit), chart.turned) else {
        return Readout::default();
    };
    if at == turned.benchmark {
        return Readout {
            title: format!("{} · Benchmark", line.name),
            rows: Vec::new(),
        };
    }
    let corner = Corner::of((hit.x, hit.y)).label();
    let row = |name: &str, value| (name.to_owned(), value, theme::TEXT_MUTED);
    let against = &chart.lines[turned.benchmark].name;
    let bars = format!("{} × {}", turned.reach.back, chart.timeframe);
    Readout {
        title: format!("{} · {corner}", line.name),
        rows: vec![
            row(
                &format!("{}/{against} vs average", line.name),
                format::signed_percent(hit.x),
            ),
            row(&format!("Change, {bars}"), format::signed_points(hit.y)),
        ],
    }
}

/// What a rotation says to assistive tech: each market's corner.
fn said(chart: &Chart) -> String {
    let Some(turned) = chart.turned.filter(|_| chart.draws()) else {
        return "Rotation".to_owned();
    };
    let placed = |(at, line): (usize, &Line)| {
        let now = *line.tail.last()?;
        let corner = Corner::of(now).label();
        (at != turned.benchmark).then(|| format!("{} {corner}", line.name))
    };
    let markets: Vec<String> = chart.lines.iter().enumerate().filter_map(placed).collect();
    format!(
        "Rotation against {}: {}",
        chart.lines[turned.benchmark].name,
        markets.join(", ")
    )
}

/// The rotation's plot: a press on a dot sends its market to the tab's link
/// color.
fn rotation_plot(
    session: &Rc<RelativePerformanceSession>,
    tab: &TabContext<RelativePerformanceSettings>,
) -> View {
    let (saved, chart, status) = (tab.settings, session.chart, session.status);
    let drawn = computed(move || {
        let grid = saved.with(RelativePerformanceSettings::grid);
        chart.with(|chart| Shared::new(figure(&chart.0, grid)))
    });
    let (link, tab) = (tab.clone(), tab.clone());
    XyPlot::new(drawn).view(XyLook {
        id: ID,
        head: HEAD,
        label: Box::new(move || chart.with(|chart| said(&chart.0))),
        status: computed(move || status.get().into()),
        aim: Aim::Nearest,
        read: Box::new(move |hit| chart.with(|chart| read(&chart.0, hit))),
        press: Some(HitPress {
            offered: Box::new(move |_| link.link_color().is_some()),
            press: Box::new(move |hit| {
                let market = chart.with_untracked(|chart| {
                    line_of(&chart.0, hit).map(|(_, line)| line.market.clone())
                });
                if let Some(market) = market {
                    tab.link_market(&market);
                }
            }),
        }),
        zoom: false,
        edges: None,
    })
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
        plot::stroke(&mut pen, scene, scene.prices, &line.values, *ink, WIDTH);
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

/// The header, in the top left corner of the plot, whose view is `width`
/// points wide: the badge that says what is plotted and picks it, a button a
/// range, the candles it is made of, and the button that adds a market. It
/// stays inside the plot's area in a pane too narrow for it.
fn header(
    width: Signal<f32>,
    tab: &TabContext<RelativePerformanceSettings>,
    controls: &Controls,
) -> View {
    let saved = tab.settings;
    let (left, top) = plot::HEADER_ORIGIN;
    let made_of = text(move || saved.with(|settings| format!("{} candles", settings.timeframe())))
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
        .max_w(move || px((width.get() - left - plot::RIGHT).max(0.0)))
        .flex_row()
        .items_center()
        .gap(px(GAP))
        .overflow_hidden()
        .text_size(px(11.0))
        .child(
            choice_badge(tab, &format!("{ID}-view"), &VIEW, signal(false))
                .h(px(CHIP_HEIGHT))
                .text_size(px(11.0)),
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
