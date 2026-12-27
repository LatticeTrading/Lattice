//! The Yield Curve's view, a column of full-width blocks:
//!
//! - what is wrong with the yields, as a warning strip, hidden while nothing
//!   is;
//! - the plot ([`XyPlot`]): the maturities side by side, the yield up; the
//!   latest curve in the accent, the real one in another color, and what
//!   each is compared with faint. Over it the badge that picks how long ago
//!   that is; the pointer reads every curve at the maturity nearest it;
//! - a cell each for two yields and two differences, with how far each
//!   moved since then;
//! - a strip: each curve's stroke and its day, then the Treasury's credit.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    curve::{Curve, Curves, MATURITIES, THREE_MONTHS_TO_TEN, TWO_TO_TEN, yield_of},
    session::{WORDS, YieldCurveSession},
    settings::{COMPARE, YieldCurveSettings},
};
use crate::{
    data::ferris::series::{LatestSeries, SeriesUnit},
    format,
    theme::{self, Role},
    widgets::{
        TabContext,
        common::{
            Shared,
            access::warning,
            choice::{Choice, choice_badge},
            credit_strip,
            figures::NONE,
            latest::{Since, change_of, day_of, find, value_of, written},
            plot::HEADER_ORIGIN,
            source_credit, stats,
            table::frame,
            units,
            xy_plot::{
                Aim, Axis, Dot, Ends, Figure, Gaps, Layer, Line, Readout, Scale, XyLook, XyPlot,
            },
        },
    },
};

/// What its test ids start with.
const ID: &str = "yield-curve";
/// The room the plot leaves for the badge over it.
const HEAD: f32 = 22.0;
const WIDTH: f32 = 1.5;
/// How large the latest curve's maturities are.
const DOT: f64 = 2.5;
/// The curves' colors, and how opaque what they are compared with is.
const NOMINAL: Role = theme::ACCENT;
const REAL: Role = theme::WARNING;
const FAINT: f32 = 0.5;
/// The narrowest pane with the cells side by side.
const WIDE: f32 = 580.0;
const STROKE: f32 = 14.0;
const HOME: &str = "https://home.treasury.gov";

/// A yield as the plot and the box write it: `5.04%`.
fn yield_text(percent: f64) -> String {
    format!("{}%", format::grouped(percent, 2))
}

/// What the plot draws of `curves`: a maturity with none is a gap its line
/// runs past.
pub(super) fn figure(curves: &Curves, grid: bool) -> Figure {
    let line = |curve: &Curve, ink: Role| {
        let yields = curve.yields.iter().enumerate();
        Layer::Line(Line {
            points: yields.map(|(at, percent)| (at as f64, *percent)).collect(),
            ink,
            width: WIDTH,
            dashed: false,
            gaps: Gaps::Joined,
        })
    };
    let dots = |curve: &Curve, ink: Role| {
        let known = curve.yields.iter().enumerate();
        let known = known.filter_map(|(at, percent)| Some((at, (*percent)?)));
        Layer::Dots(
            known
                .map(|(at, percent)| Dot {
                    x: at as f64,
                    y: percent,
                    radius: DOT,
                    ink,
                    name: None,
                    tail: Vec::new(),
                })
                .collect(),
        )
    };
    let mut layers = Vec::new();
    // Without a latest curve there is nothing to compare.
    if !curves.is_empty() {
        let real = curves.real.iter().map(|(now, before)| (now, before, REAL));
        let all = real.chain([(&curves.latest, &curves.before, NOMINAL)]);
        for (now, before, ink) in all {
            layers.push(line(before, ink.opacity(FAINT)));
            layers.push(line(now, ink));
            layers.push(dots(now, ink));
        }
    }
    Figure {
        across: Axis {
            name: "Maturity",
            scale: Scale::Names(MATURITIES.map(str::to_owned).to_vec()),
            ends: Ends::Fit,
            written: |_| String::new(),
        },
        up: Axis {
            name: "Yield",
            scale: Scale::Linear,
            ends: Ends::Fit,
            written: yield_text,
        },
        layers,
        markers: Vec::new(),
        corners: None,
        grid,
    }
}

/// What the box says of the maturity at `place` of [`MATURITIES`]: what each
/// curve has there, by its day, and how far apart they are.
pub(super) fn read(curves: &Curves, place: usize) -> Readout {
    let mut rows = Vec::new();
    let mut both = |now: &Curve, before: &Curve, kind: &str, ink: Role| {
        let at = |curve: &Curve| curve.yields.get(place).copied().flatten();
        let said = |yields: Option<f64>| yields.map_or_else(|| NONE.to_owned(), yield_text);
        let named = |curve: &Curve| {
            let day = curve.day.map_or_else(|| NONE.to_owned(), day_of);
            format!("{kind}{day}")
        };
        let (latest, then) = (at(now), at(before));
        rows.push((named(now), said(latest), ink));
        rows.push((named(before), said(then), theme::TEXT_MUTED));
        if let Some((latest, then)) = latest.zip(then) {
            let (moved, _) = units::moved(SeriesUnit::Yield, false, then, latest);
            rows.push((format!("{kind}Change"), moved, theme::TEXT_MUTED));
        }
    };
    both(&curves.latest, &curves.before, "", NOMINAL);
    if let Some((now, before)) = &curves.real
        && now.yields.get(place).copied().flatten().is_some()
    {
        both(now, before, "Real ", REAL);
    }
    let maturity = MATURITIES.get(place).copied().unwrap_or_default();
    Readout {
        title: maturity.to_owned(),
        rows,
    }
}

/// The Yield Curve of `session`, as its tab's settings say.
pub(super) fn yields_view(
    session: &Rc<YieldCurveSession>,
    tab: &TabContext<YieldCurveSettings>,
) -> View {
    let standing = session.standing;
    let width = signal(0.0_f32);
    frame(ID)
        .on_layout(move |bounds: &Bounds<Points>| width.set(bounds.size.width.0))
        .child(
            warning(move || standing.with(|standing| standing.warning(&WORDS, "yields")))
                .test_id(&format!("{ID}-warning")),
        )
        .child(plot(session, tab))
        .child(cells(session, tab, width))
        .child(strip(session))
}

/// The plot, with the badge that picks what to compare with over it.
fn plot(session: &Rc<YieldCurveSession>, tab: &TabContext<YieldCurveSettings>) -> View {
    let (saved, curves) = (tab.settings, session.curves);
    let drawn = computed(move || {
        let grid = saved.with(YieldCurveSettings::grid);
        curves.with(|curves| Shared::new(figure(curves, grid)))
    });
    let plot = XyPlot::new(drawn).view(XyLook {
        id: ID,
        head: HEAD,
        label: Box::new(move || {
            curves.with(|curves| match curves.latest.day {
                Some(day) => format!("US Treasury yields by maturity, {}", day_of(day)),
                None => "US Treasury yields by maturity".to_owned(),
            })
        }),
        status: session.status,
        aim: Aim::Across,
        // A maturity's number is its place.
        read: Box::new(move |hit| curves.with(|curves| read(curves, hit.x as usize))),
        press: None,
        zoom: false,
        edges: None,
    });
    let (left, top) = HEADER_ORIGIN;
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .relative()
        .flex_col()
        .child(plot)
        .child(
            view()
                .absolute()
                .left(px(left))
                .top(px(top))
                .flex_row()
                .child(choice_badge(
                    tab,
                    &format!("{ID}-compare"),
                    &COMPARE,
                    signal(false),
                )),
        )
}

/// The cells under the plot: a title, the series and what it is.
const CELLS: [(&str, &str, &str); 4] = [
    (
        "2Y",
        "2y",
        "What a Treasury with two years to maturity yields.",
    ),
    (
        "10Y",
        "10y",
        "What a Treasury with ten years to maturity yields.",
    ),
    (
        "2Y to 10Y",
        TWO_TO_TEN,
        "The 10-year yield less the 2-year one: below zero, the curve is inverted.",
    ),
    (
        "3M to 10Y",
        THREE_MONTHS_TO_TEN,
        "The 10-year yield less the 3-month one: below zero, the curve is inverted.",
    ),
];

/// What a cell of the series `id` reads, how far that moved `since`, and
/// what it was then.
pub(super) fn cell_of(latest: &[LatestSeries], id: &str, since: Since) -> [String; 3] {
    let series = find(latest, id);
    let value = series.and_then(value_of);
    let moved = series.and_then(|series| Some(change_of(series, since)?.0));
    let then = series.and_then(|series| {
        let then = series.before(since.days())?;
        let read = written(series, then.value);
        Some(format!("{}: {read}", day_of(then)))
    });
    [
        value.unwrap_or_else(|| NONE.to_owned()),
        moved.unwrap_or_default(),
        then.unwrap_or_else(|| format!("Nothing was published {}.", since.label())),
    ]
}

/// Two yields and two differences, a cell each.
fn cells(
    session: &Rc<YieldCurveSession>,
    tab: &TabContext<YieldCurveSettings>,
    width: Signal<f32>,
) -> AnyElement {
    let (saved, latest) = (tab.settings, session.latest);
    let columns = computed(move || if width.get() >= WIDE { 4 } else { 2 });
    stats::stat_grid(format!("{ID}-cells"), columns, move || {
        CELLS
            .into_iter()
            .map(|(title, series, hint)| {
                let id = if series.starts_with("us.") {
                    series.to_owned()
                } else {
                    yield_of(series)
                };
                let cell = computed(move || {
                    let since = saved.with(YieldCurveSettings::compare);
                    latest.with(|latest| {
                        let latest = latest.as_ref().map(|latest| latest.0.as_slice());
                        cell_of(latest.unwrap_or_default(), &id, since)
                    })
                });
                stats::stat(
                    &format!("{ID}-{}", series.replace('.', "-")),
                    title,
                    move || cell.with(|cell| cell[1].clone()),
                    move || cell.with(|cell| cell[0].clone()),
                    || theme::TEXT.get(),
                    move || cell.with(|cell| format!("{hint}\n{}", cell[2])),
                )
            })
            .collect()
    })
}

/// The strip: each curve's stroke with its day, then the credit.
fn strip(session: &Rc<YieldCurveSession>) -> View {
    let (curves, latest) = (session.curves, session.latest);
    let days = move || {
        curves.with(|curves| {
            let real = curves.real.iter().map(|(now, _)| ("Real", now, REAL));
            let shown = [
                ("", &curves.latest, NOMINAL),
                ("", &curves.before, NOMINAL.opacity(FAINT)),
            ];
            shown
                .into_iter()
                .chain(real)
                .filter_map(|(kind, curve, ink)| {
                    let day = day_of(curve.day?);
                    Some((
                        if kind.is_empty() {
                            day
                        } else {
                            kind.to_owned()
                        },
                        ink,
                    ))
                })
                .collect::<Vec<_>>()
        })
    };
    let days = computed(days);
    let said = view()
        .h_full()
        .flex_1()
        .min_w(px(0.0))
        .overflow_hidden()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .px(px(10.0))
        .test_id(&format!("{ID}-days"))
        .child(dynamic(move || {
            days.get()
                .into_iter()
                .map(|(day, ink)| {
                    view()
                        .flex_none()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(view().w(px(STROKE)).h(px(2.0)).bg(ink))
                        .child(text(day).number_of_lines(1))
                })
                .collect::<Vec<_>>()
        }));
    let page = move || {
        let page = latest.with_untracked(|latest| {
            let mut series = latest.as_ref()?.0.iter();
            series.find_map(|series| series.source.page.clone())
        });
        page.unwrap_or_else(|| HOME.to_owned())
    };
    credit_strip(said, source_credit("US Treasury", page))
}
