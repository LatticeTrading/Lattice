use std::{cell::RefCell, rc::Rc, time::Duration};

use nsh_core::{
    element::color,
    platform::{Idiom, Os},
    prelude::*,
};
use nsh_testing::{DragOptions, Headless, WAIT};

use super::{
    axis::Span,
    frame::{Frame, Name},
    paint::{paint, runs},
    *,
};
use crate::widgets::common::books::testing::Record;

const SIZE: (f64, f64) = (400.0, 200.0);

fn axis(scale: Scale, ends: Ends) -> Axis {
    Axis {
        name: "",
        scale,
        ends,
        written: |value| format!("{value:.0}"),
    }
}

fn linear(ends: Ends) -> Axis {
    axis(Scale::Linear, ends)
}

fn figure(across: Axis, up: Axis, layers: Vec<Layer>) -> Figure {
    Figure {
        across,
        up,
        layers,
        markers: Vec::new(),
        corners: None,
        grid: true,
    }
}

fn line(points: &[(f64, Option<f64>)], gaps: Gaps) -> Line {
    Line {
        points: points.to_vec(),
        ink: theme::ACCENT,
        width: 1.5,
        dashed: false,
        gaps,
    }
}

fn dot(x: f64, y: f64) -> Dot {
    Dot {
        x,
        y,
        radius: 4.0,
        ink: theme::ACCENT,
        name: None,
        tail: Vec::new(),
    }
}

fn near(left: f64, right: f64) -> bool {
    (left - right).abs() < 1e-6
}

/// Where `value` is along the 400 points across of a plot of `across`.
fn place(across: &Axis, value: f64) -> Option<f64> {
    let on = figure(
        across.clone(),
        linear(Ends::Fixed(0.0, 1.0)),
        vec![Layer::Dots(vec![dot(1.0, 0.5)])],
    );
    Frame::of(&on, SIZE, None).left(across, value)
}

/// What the axis of a span names, by its value.
fn named(axis: &Axis, (from, to): Span, most: usize) -> Vec<String> {
    let span = (axis.on(from).unwrap(), axis.on(to).unwrap());
    let ticks = axis.ticks(span, most).into_iter();
    ticks.map(|(_, text)| text).collect()
}

#[test]
fn a_value_has_a_place_on_each_kind_of_axis() {
    let even = linear(Ends::Fixed(0.0, 200.0));
    assert!(near(place(&even, 50.0).unwrap(), 100.0));
    // A strike a tenth and ten times the middle are as far from it.
    let log = axis(Scale::Log, Ends::Fixed(1.0, 100.0));
    assert!(near(place(&log, 10.0).unwrap(), 200.0));
    assert_eq!(place(&log, 0.0), None);
    // Nine days are three quarters of the way to sixteen.
    let days = axis(Scale::Sqrt, Ends::Fixed(0.0, 16.0));
    assert!(near(place(&days, 9.0).unwrap(), 300.0));
    assert_eq!(place(&days, -1.0), None);
    // Four named places have a quarter of the plot each.
    let names = ["1M", "3M", "2Y", "10Y"].map(str::to_owned).to_vec();
    let places = axis(Scale::Names(names), Ends::Fit);
    assert!(near(place(&places, 0.0).unwrap(), 50.0));
    assert!(near(place(&places, 3.0).unwrap(), 350.0));
    // What a place reads back as.
    for axis in [&even, &log, &days, &places] {
        assert!(near(axis.at(axis.on(2.0).unwrap()), 2.0));
    }
}

#[test]
fn an_axis_ends_as_it_is_asked() {
    let ends = |ends: Ends, values: &[f64], zero: bool| {
        linear(ends).span(values.iter().copied(), zero).unwrap()
    };
    // Fitted: all of it and some room, from zero for bars.
    assert_eq!(ends(Ends::Fit, &[100.0, 200.0], false), (94.0, 206.0));
    assert_eq!(ends(Ends::Fit, &[100.0, 50.0], true), (0.0, 106.0));
    // Balanced: as far either side of zero.
    assert_eq!(ends(Ends::Balanced, &[-1.0, 0.5], false), (-1.12, 1.12));
    // One value alone still has a length about it.
    let alone = ends(Ends::Fit, &[5.0], false);
    assert!(alone.0 < 5.0 && alone.1 > 5.0);
    assert!(ends(Ends::Balanced, &[0.0], false).1 > 0.0);
    // Days end at today at the earliest.
    let days = axis(Scale::Sqrt, Ends::Fit);
    assert_eq!(days.span([0.0, 4.0].into_iter(), false).unwrap().0, 0.0);
    assert_eq!(linear(Ends::Fit).span([].into_iter(), true), None);
}

#[test]
fn an_axis_names_round_values() {
    let even = linear(Ends::Fit);
    assert_eq!(
        named(&even, (-12.0, 31.0), 5),
        ["-10", "0", "10", "20", "30"]
    );
    let log = axis(Scale::Log, Ends::Fit);
    assert_eq!(
        named(&log, (4.0, 210.0), 5),
        ["5", "10", "20", "50", "100", "200"]
    );
    // Too short for powers of ten: even steps.
    assert_eq!(named(&log, (61.0, 99.0), 4), ["70", "80", "90"]);
    let days = axis(Scale::Sqrt, Ends::Fit);
    assert_eq!(
        named(&days, (5.0, 200.0), 5),
        ["7", "14", "30", "60", "90", "180"]
    );
    // Names that would touch are left out, whatever their number.
    let names = (0..60).map(|at| format!("place {at}")).collect();
    let crowded = figure(
        axis(Scale::Names(names), Ends::Fit),
        linear(Ends::Fit),
        vec![Layer::Dots(vec![dot(0.0, 1.0)])],
    );
    let ticks = Frame::of(&crowded, SIZE, None).ticks_across;
    assert!(ticks.len() > 2);
    for pair in ticks.windows(2) {
        assert!(pair[0].start + pair[0].text.len() as f64 * 6.0 < pair[1].start);
    }
}

#[test]
fn the_nearest_dot_is_found() {
    let ends = || linear(Ends::Fixed(-1.0, 1.0));
    let large = Dot {
        radius: 40.0,
        ..dot(0.0, 0.0)
    };
    let dots = vec![large, dot(0.05, 0.0), dot(0.9, -0.9)];
    let figure = figure(ends(), ends(), vec![Layer::Dots(dots)]);
    let frame = Frame::of(&figure, SIZE, None);
    let item = |at| frame.hit(at, Aim::Nearest).map(|hit| hit.item);
    assert_eq!(item((375.0, 185.0)), Some(2));
    // Inside a large one, and on a small one that lies in it.
    assert_eq!(item((180.0, 80.0)), Some(0));
    assert_eq!(item((211.0, 100.0)), Some(1));
    // Near none.
    assert_eq!(item((50.0, 20.0)), None);
    // Read across, whatever is at the nearest place, however far up.
    let hit = frame.hit((330.0, 0.0), Aim::Across).unwrap();
    assert_eq!((hit.item, hit.x, hit.y), (2, 0.9, -0.9));
}

#[test]
fn a_dot_beyond_a_fixed_axis_sits_on_the_edge() {
    let figure = figure(
        linear(Ends::Fixed(-1.0, 1.0)),
        linear(Ends::Fixed(-1.0, 1.0)),
        vec![Layer::Dots(vec![dot(7.0, 0.0), dot(0.0, -9.0)])],
    );
    let frame = Frame::of(&figure, SIZE, None);
    assert_eq!(frame.dot(&figure, 7.0, 0.0), Some((400.0, 100.0)));
    assert_eq!(frame.dot(&figure, 0.0, -9.0), Some((200.0, 200.0)));
    // It still reads as what it is.
    let hit = frame.hit((399.0, 100.0), Aim::Nearest).unwrap();
    assert_eq!(hit.x, 7.0);
}

#[test]
fn a_line_leaves_a_gap_for_a_missing_value() {
    let points = [
        (0.0, Some(1.0)),
        (1.0, Some(2.0)),
        (2.0, None),
        (3.0, Some(4.0)),
    ];
    let runs_of = |gaps| {
        let held = line(&points, gaps);
        let figure = figure(
            linear(Ends::Fixed(0.0, 4.0)),
            linear(Ends::Fixed(0.0, 4.0)),
            vec![Layer::Line(held.clone())],
        );
        let frame = Frame::of(&figure, SIZE, None);
        // The value there is none of is no item, and is nowhere zero.
        assert_eq!(frame.spots.len(), 3);
        runs(&figure, &frame, &held)
    };
    let before = [(0.0, 150.0), (100.0, 100.0)];
    assert_eq!(runs_of(Gaps::Left), [&before[..], &[(300.0, 0.0)][..]]);
    assert_eq!(
        runs_of(Gaps::Joined),
        [[before[0], before[1], (300.0, 0.0)]]
    );

    // Values that are all missing draw nothing.
    let none = figure(
        linear(Ends::Fixed(0.0, 4.0)),
        linear(Ends::Fit),
        vec![Layer::Line(line(&[(1.0, None)], Gaps::Left))],
    );
    assert!(Frame::of(&none, SIZE, None).empty);
}

#[test]
fn a_name_keeps_off_the_corners() {
    let ends = || linear(Ends::Fixed(-1.0, 1.0));
    let named = |x: f64, y: f64| Dot {
        name: Some("Market".to_owned()),
        ..dot(x, y)
    };
    let dots = [(0.9, 0.93), (-0.9, 0.93), (0.9, -0.93), (-0.9, -0.93)];
    let dots = dots.map(|(x, y)| named(x, y)).to_vec();
    let figure = Figure {
        corners: Some(["Top left", "Top right", "Low right", "Low left"]),
        ..figure(ends(), ends(), vec![Layer::Dots(dots)])
    };
    let frame = Frame::of(&figure, SIZE, None);
    let (names, corners) = (frame.names(&figure), frame.corners(&figure));
    assert_eq!((names.len(), corners.len()), (4, 4));
    for name in &names {
        for corner in &corners {
            let beside =
                name.left >= corner.left + corner.width || corner.left >= name.left + name.width;
            assert!(
                beside || (name.middle - corner.middle).abs() >= 14.0,
                "{name:?} is on {corner:?}"
            );
        }
    }
}

#[test]
fn names_keep_off_each_other() {
    let close = |at: f64| Dot {
        name: Some(format!("Market {at}")),
        ..dot(at / 100.0, 0.0)
    };
    let figure = figure(
        linear(Ends::Fixed(-1.0, 1.0)),
        linear(Ends::Fixed(-1.0, 1.0)),
        vec![Layer::Dots((0..6).map(|at| close(at.into())).collect())],
    );
    let names = Frame::of(&figure, SIZE, None).names(&figure);
    assert_eq!(names.len(), 6);
    let apart = |one: &Name, other: &Name| {
        one.left + one.width <= other.left
            || other.left + other.width <= one.left
            || (one.middle - other.middle).abs() >= 14.0 - 1e-9
    };
    for (at, one) in names.iter().enumerate() {
        assert!(one.left >= 0.0 && one.left + one.width <= SIZE.0);
        assert!(names[..at].iter().all(|other| apart(one, other)));
    }
}

#[test]
fn a_zoom_keeps_the_place_under_the_pointer() {
    // Strikes from 10 to 200, of which the axis shows 50 to 150.
    let points: Vec<_> = (1..=20)
        .map(|at| (f64::from(at) * 10.0, Some(f64::from(at))))
        .collect();
    let bars = Bars {
        points,
        ink: theme::BID,
    };
    let figure = figure(
        linear(Ends::Fixed(50.0, 150.0)),
        linear(Ends::Fit),
        vec![Layer::Bars(bars)],
    );
    let axis = &figure.across;
    let rest = Frame::of(&figure, SIZE, None);
    assert_eq!(rest.shown(axis), (50.0, 150.0));
    assert!(near(rest.up.1, 15.0 * 1.06));

    let closer = rest.zoomed_by(axis, 0.5, 100.0);
    let zoomed = Frame::of(&figure, SIZE, closer);
    assert!(near(zoomed.left(axis, 75.0).unwrap(), 100.0));
    let (from, to) = zoomed.shown(axis);
    assert!(near(to - from, 50.0));
    // The values up fit the bars that show, which alone are read.
    assert!(near(zoomed.up.1, 11.0 * 1.06), "{:?}", zoomed.up);
    assert!(
        zoomed
            .spots
            .iter()
            .all(|spot| (from..=to).contains(&spot.x))
    );

    // Dragged to the right it shows lower values, down to the lowest.
    let dragged = zoomed.dragged(axis, zoomed.across, 80.0).unwrap();
    assert!(near(dragged.0, from - 10.0));
    let dragged = zoomed.dragged(axis, zoomed.across, 1e6).unwrap();
    assert!(near(dragged.0, 10.0));
    // Out as far as there is anything, and no closer than a fiftieth.
    let all = rest.zoomed_by(axis, 100.0, 0.0).unwrap();
    assert!(near(all.0, 10.0) && near(all.1, 200.0));
    let closest = rest.zoomed_by(axis, 0.0, 0.0).unwrap();
    assert!(near(closest.1 - closest.0, 190.0 / 50.0));
    // Back to what it shows at rest is no zoom.
    let back = zoomed.zoomed_by(axis, 2.0, 100.0);
    assert_eq!(back, None);
}

#[test]
fn stacked_bars_are_read_once_at_the_height_of_all() {
    let bars = |points| Bars {
        points,
        ink: theme::BID,
    };
    let figure = figure(
        linear(Ends::Fixed(0.0, 4.0)),
        linear(Ends::Fit),
        vec![Layer::Stack(vec![
            bars(vec![(1.0, Some(2.0)), (2.0, None), (3.0, None)]),
            bars(vec![(1.0, Some(3.0)), (2.0, Some(1.0)), (3.0, None)]),
        ])],
    );
    let frame = Frame::of(&figure, SIZE, None);
    let read: Vec<(usize, f64)> = frame.spots.iter().map(|s| (s.item, s.y)).collect();
    // A place none of them has a value at is not there to read.
    assert_eq!(read, [(0, 5.0), (1, 1.0)]);
    assert!(near(frame.up.0, 0.0) && near(frame.up.1, 5.0 * 1.06));
}

/// A figure with every kind of layer, over strikes 90 to 110.
fn every_layer() -> Figure {
    let up = Bars {
        points: vec![(90.0, Some(1.0)), (100.0, None), (110.0, Some(2.0))],
        ink: theme::BID,
    };
    let marker = |x, label: &str| Marker {
        x,
        label: label.to_owned(),
        ink: theme::WARNING,
    };
    Figure {
        markers: vec![
            marker(99.0, "Forward"),
            marker(100.0, "Max pain"),
            marker(500.0, "Off the plot"),
        ],
        corners: Some(["a", "b", "c", "d"]),
        ..figure(
            linear(Ends::Fixed(80.0, 120.0)),
            linear(Ends::Fixed(-2.0, 2.0)),
            vec![
                Layer::Band(Band {
                    points: vec![
                        (90.0, Some((-1.0, 1.0))),
                        (95.0, Some((-1.0, 2.0))),
                        (100.0, None),
                        (110.0, Some((0.0, 1.0))),
                    ],
                    ink: theme::POSITIVE,
                }),
                Layer::Bars(up),
                Layer::Stack(vec![
                    Bars {
                        points: vec![(90.0, Some(-0.5)), (100.0, None), (110.0, Some(-1.0))],
                        ink: theme::ASK,
                    },
                    Bars {
                        points: vec![(90.0, Some(-0.5)), (100.0, None), (110.0, Some(-0.5))],
                        ink: theme::WARNING,
                    },
                ]),
            ],
        )
    }
}

/// Paints [`every_layer`] with the theme an app has.
#[component]
fn Painted() -> impl IntoElement {
    let figure = every_layer();
    let frame = Frame::of(&figure, SIZE, None);
    let ink = |role: Role| color(role.get());
    let record = Record::of(&paint(&figure, &frame, None, (12.0, 12.0), &ink).finish());

    // Bars stand on zero, half way down: up and down from it, and none
    // where there is no value.
    let bars: Vec<[f32; 4]> = record.boxes.iter().map(|(place, _)| *place).collect();
    let close = |left: &[f32; 4], right: [f32; 4]| {
        left.iter()
            .zip(right)
            .all(|(one, other)| (one - other).abs() < 0.01)
    };
    // As wide as can be, though the strikes leave more room.
    for (bar, wanted) in bars.iter().zip([
        [88.0, 50.0, 24.0, 50.0],
        [288.0, 0.0, 24.0, 100.0],
        // Stacked: each starts where the one before it ends.
        [88.0, 100.0, 24.0, 25.0],
        [288.0, 100.0, 24.0, 50.0],
        [88.0, 125.0, 24.0, 25.0],
        [288.0, 150.0, 24.0, 25.0],
    ]) {
        assert!(close(bar, wanted), "{bars:?}");
    }
    // The band ends where it has no value.
    let bands: Vec<usize> = record
        .areas
        .iter()
        .map(|(corners, _)| corners.len())
        .collect();
    assert_eq!(bands[0], 4);
    // Both markers' labels, the second a line under the first; the one off
    // the plot has none.
    let (forward, pain) = (record.find("Forward"), record.find("Max pain"));
    assert_eq!((forward.y, pain.y), (7.0, 21.0));
    assert_eq!(record.count("Off the plot"), 0);
    let dashed = record.lines.iter().filter(|line| line.dashed).count();
    assert_eq!(dashed, 2);
    assert_eq!(["a", "b", "c", "d"].map(|word| record.count(word)), [1; 4]);
    text("painted")
}

#[test]
fn every_layer_is_painted_where_its_values_are() {
    let mut app = Headless::start(nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<
        Painted,
    >()))
    .unwrap();
    app.wait_for("painted").unwrap();
}

/// What the plot of [`Pressed`] sent, and its edges' words.
#[component]
fn Pressed() -> impl IntoElement {
    let sent = signal(String::new());
    let shown = signal(true);
    let drawn = computed(move || {
        let dots = if shown.get() {
            vec![dot(0.0, 0.0), dot(10.0, 10.0), dot(5.0, 5.0)]
        } else {
            Vec::new()
        };
        Shared::new(figure(
            linear(Ends::Fixed(0.0, 10.0)),
            linear(Ends::Fixed(0.0, 10.0)),
            vec![Layer::Dots(dots)],
        ))
    });
    let plot = XyPlot::new(drawn);
    let last = Rc::new(RefCell::new(0));
    view()
        .size_full()
        .flex_col()
        .child(text(move || format!("sent {}", sent.get())))
        .child(
            view()
                .test_id("empty")
                .h(px(20.0))
                .on_press(move || shown.set(false)),
        )
        .child(plot.view(XyLook {
            id: "bench",
            head: 0.0,
            label: Box::new(|| "Bench plot".to_owned()),
            status: computed(|| "Nothing to draw".into()),
            aim: Aim::Nearest,
            read: Box::new(|hit| Readout {
                title: format!("item {}", hit.item),
                rows: vec![("x".to_owned(), hit.x.to_string(), theme::TEXT)],
            }),
            press: Some(HitPress {
                offered: Box::new(move |_| sent.with(String::is_empty)),
                press: Box::new(move |hit| {
                    *last.borrow_mut() += 1;
                    sent.set(format!("{} time {}", hit.item, last.borrow()));
                }),
            }),
            zoom: true,
            edges: Some(Box::new(|(from, to)| {
                let past = |some: bool, word: &str| {
                    if some { word.to_owned() } else { String::new() }
                };
                [
                    past(from > 0.0, "some below"),
                    past(to < 10.0, "some above"),
                ]
            })),
        }))
}

#[test]
fn the_pointer_reads_presses_and_zooms() {
    let mut config = nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Pressed>());
    config.viewport = Size::new(px(600.0), px(400.0));
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    let mut app = Headless::start(config).unwrap();
    app.wait_for("id:bench-xy").unwrap();
    assert!(!app.shows("Nothing to draw") && !app.shows("some below"));

    // The dot in the middle, under the pointer: read, and pressed.
    app.hover("id:bench-xy").unwrap();
    app.wait_for("item 2").unwrap();
    assert!(app.shows("5"));
    let click = |app: &mut Headless| {
        let still = Point::new(px(0.0), px(0.0));
        app.drag("id:bench-xy", still, DragOptions::default())
            .unwrap();
    };
    click(&mut app);
    app.wait_for("sent 2 time 1").unwrap();
    // Not again while a press does nothing.
    app.wait(Duration::from_millis(600)).unwrap();
    click(&mut app);
    assert!(app.shows("sent 2 time 1"));

    // Zoomed in, there is something past both edges; a double click shows
    // it all again.
    for _ in 0..4 {
        app.wheel("id:bench-xy", Point::new(px(0.0), px(-120.0)))
            .unwrap();
    }
    app.wait_for("some below").unwrap();
    assert!(app.shows("some above"));
    app.wait(Duration::from_millis(600)).unwrap();
    click(&mut app);
    click(&mut app);
    app.wait_until("it all", WAIT, |screen| {
        !screen.texts().contains(&"some below")
    })
    .unwrap();

    app.press("id:empty").unwrap();
    app.wait_for("Nothing to draw").unwrap();
}
