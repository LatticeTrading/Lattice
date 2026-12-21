use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use nsh_core::{
    prelude::*,
    shader::{ShaderLayer, UniformValue},
};
use nsh_engine::shader::{Frame, PixelFormat, Renderer, ShaderView};

use super::{
    panes::{self, Pane, Scale, Strip},
    scene::{Mode, Scene},
    shader::{self, Palette},
    timeline::Timeline,
    viewport::{Prices, Viewport},
};
use crate::data::ferris::Candle;

fn candle(time: f64, open: f64, high: f64, low: f64, close: f64) -> Candle {
    Candle {
        time,
        open,
        high,
        low,
        close,
        volume: None,
    }
}

/// `count` one-minute bars, each opening at its number and closing one
/// above it.
fn series(count: usize) -> Vec<Candle> {
    (0..count)
        .map(|at| {
            let open = at as f64;
            candle(open * 60.0, open, open + 2.0, open - 1.0, open + 1.0)
        })
        .collect()
}

#[test]
fn the_viewport_shows_the_newest_slots_and_pans_within_the_series() {
    let view = Viewport::showing(220.0);
    assert_eq!(view.window(1_600), (1_380.0, 1_600.0));
    // The oldest bar stops at the left edge, the newest one too.
    assert_eq!(view.panned(5_000.0, 1_600).pan, 1_380.0);
    assert_eq!(view.panned(-5_000.0, 1_600).pan, -219.0);
    // Fewer bars than slots: nothing older to look at.
    assert_eq!(view.panned(10.0, 100).pan, 0.0);
}

#[test]
fn zooming_keeps_the_slot_under_the_pointer() {
    let view = Viewport::showing(200.0).panned(500.0, 2_000);
    let (left, _) = view.window(2_000);
    let zoomed = view.zoomed(0.5, 0.25, 2_000);
    assert_eq!(zoomed.visible, 100.0);
    let (zoomed_left, _) = zoomed.window(2_000);
    assert_eq!(zoomed_left + 0.25 * 100.0, left + 0.25 * 200.0);
    // At the newest bar, zooming out opens no empty slots after it.
    assert_eq!(Viewport::showing(200.0).zoomed(2.0, 0.5, 2_000).pan, 0.0);
    // Where there are some, the newest bar keeps its place across the plot.
    let ahead = Viewport::showing(200.0)
        .panned(-50.0, 2_000)
        .zoomed(2.0, 0.5, 2_000);
    assert_eq!((ahead.visible, ahead.pan), (400.0, -100.0));
    // The old chart's limits.
    assert_eq!(view.zoomed(0.001, 0.5, 2_000).visible, 24.0);
    assert_eq!(view.zoomed(1e9, 0.5, 2_000).visible, 25_000.0);
}

#[test]
fn the_time_axis_drag_and_new_bars_move_the_viewport() {
    let origin = Viewport::showing(100.0).panned(40.0, 1_000);
    let wider = Viewport::stretched(origin, 220.0, 1_000);
    assert!((wider.visible - 100.0 * std::f64::consts::E).abs() < 1e-9);
    assert_eq!(wider.pan, 40.0);
    // A plot at the newest bar follows it; one looking back stays put.
    assert_eq!(Viewport::showing(100.0).held(3, 1_003).pan, 0.0);
    assert_eq!(origin.held(3, 1_003).pan, 43.0);
}

#[test]
fn prices_fit_scale_and_move_as_the_old_chart_did() {
    assert_eq!(
        Prices::fitting(100.0, 200.0),
        Prices {
            low: 92.0,
            high: 208.0
        }
    );
    // A flat range is opened by 1% of its price first.
    let flat = Prices::fitting(50.0, 50.0);
    assert!((flat.low - 49.42).abs() < 1e-9 && (flat.high - 50.58).abs() < 1e-9);

    let range = Prices {
        low: 100.0,
        high: 200.0,
    };
    assert_eq!(range.fraction(175.0), 0.25);
    assert_eq!(range.price_at(0.25), 175.0);
    // Dragging half the plot's height down shows prices half a span up.
    assert_eq!(
        range.dragged(50.0, 100.0),
        Prices {
            low: 150.0,
            high: 250.0
        }
    );
    // The wheel keeps the price under the pointer where it is.
    let zoomed = range.zoomed(0.5, 0.25, 1.0);
    assert_eq!(zoomed.span(), 50.0);
    assert_eq!(zoomed.price_at(0.25), 175.0);
    // Scaling stops at the least span.
    assert_eq!(range.scaled(-10_000.0, 2.0).span(), 2.0);
    assert_eq!(range.scaled(0.0, 2.0), range);
}

#[test]
fn a_timeline_gives_each_slot_its_time_and_each_time_its_slot() {
    // A hundred one-minute bars from time 0.
    let bars = series(100);
    let times = Timeline::new(&bars, Some(60.0));
    // A slot starts when its bar opens and lasts until the next one does.
    assert_eq!(times.time_at(10.0), Some(600.0));
    assert_eq!(times.time_at(10.5), Some(630.0));
    assert_eq!(times.slot_of(630.0), Some(10.5));
    // Past either end, where there is no bar, time goes on at the step.
    assert_eq!(times.time_at(-2.0), Some(-120.0));
    assert_eq!(times.slot_of(-120.0), Some(-2.0));
    assert_eq!(times.time_at(103.0), Some(6_180.0));
    assert_eq!(times.slot_of(6_180.0), Some(103.0));

    // A gap in the series is one slot, as it is drawn.
    let mut gapped = series(3);
    gapped[2].time = 600.0;
    let times = Timeline::new(&gapped, Some(60.0));
    assert_eq!(times.slot_of(330.0), Some(1.5));
    assert_eq!(times.time_at(1.5), Some(330.0));
    // A series without a step of its own goes on at its bars' mean one.
    let times = Timeline::new(&gapped, None);
    assert_eq!(times.time_at(4.0), Some(1_200.0));
    assert_eq!(times.slot_of(-300.0), Some(-1.0));
    // Bars of one time: the last of them is the slot of that time.
    gapped[1].time = 0.0;
    assert_eq!(Timeline::new(&gapped, None).slot_of(0.0), Some(1.0));

    // Nothing without a bar, or for what is no number.
    assert_eq!(Timeline::new(&[], Some(60.0)).slot_of(0.0), None);
    assert_eq!(Timeline::new(&[], Some(60.0)).time_at(0.0), None);
    let times = Timeline::new(&bars, Some(60.0));
    assert_eq!(times.slot_of(f64::NAN), None);
    assert_eq!(times.time_at(f64::INFINITY), None);
}

#[test]
fn a_scene_places_slots_and_prices_on_the_plot_and_back() {
    let bars = series(2_000);
    let view = Viewport {
        prices: Some(Prices {
            low: 0.0,
            high: 2_000.0,
        }),
        ..Viewport::showing(1_000.0)
    };
    // Slots 1000 to 2000 across 500 points, prices 2000 to 0 down 300.
    let scene = Scene::build(&bars, &view, Mode::Candles, 500.0, 300.0);
    assert_eq!(scene.x_of(1_500.0), 250.0);
    assert_eq!(scene.slot_at(250.0), 1_500.0);
    assert_eq!(scene.y_of(1_500.0), 75.0);
    assert_eq!(scene.price_at(75.0), 1_500.0);
    // Off the plot too: what is drawn may reach past its edges.
    assert_eq!(scene.x_of(900.0), -50.0);
    assert_eq!(scene.price_at(-150.0), 3_000.0);
}

#[test]
fn narrow_slots_merge_into_buckets_counted_from_the_first_bar() {
    let bars = series(2_000);
    // 1000 slots on 500 points: two points a candle needs four bars each.
    let view = Viewport::showing(1_000.0);
    let scene = Scene::build(&bars, &view, Mode::Candles, 500.0, 300.0);
    assert_eq!(scene.bucket, 4);
    assert_eq!((scene.left, scene.right), (1_000.0, 2_000.0));
    // The buckets under the plot and one before it.
    assert_eq!((scene.first_bucket, scene.buckets.len()), (249, 251));
    let merged = scene.buckets[1];
    assert_eq!(merged, candle(60_000.0, 1_000.0, 1_005.0, 999.0, 1_004.0));
    // Half a bucket's pan leaves every bucket its bars.
    let panned = Scene::build(&bars, &view.panned(2.0, 2_000), Mode::Candles, 500.0, 300.0);
    assert_eq!(panned.first_bucket, 248);
    assert_eq!(panned.buckets[1..3], scene.buckets[..2]);
    // The prices fit the buckets that show.
    assert_eq!(scene.fit, Prices::fitting(999.0, 2_001.0));
    assert_eq!(scene.prices, scene.fit);
}

#[test]
fn tiles_cut_the_plot_and_carry_their_buckets() {
    let bars = series(2_000);
    let view = Viewport {
        prices: Some(Prices {
            low: 0.0,
            high: 2_000.0,
        }),
        ..Viewport::showing(1_000.0)
    };
    let scene = Scene::build(&bars, &view, Mode::Candles, 500.0, 300.0);
    let [left, right] = scene.tiles.as_slice() else {
        panic!("500 points are two tiles: {:?}", scene.tiles.len());
    };
    assert_eq!((left.left, left.width), (0.0, 250.0));
    assert_eq!((right.left, right.width), (250.0, 250.0));
    // Each has the buckets under it, one before and the two after its
    // edge (the series ends at the right tile's).
    assert_eq!((left.first, left.per, left.count), (1.0, 125.0, 128));
    assert_eq!((right.first, right.per, right.count), (1.0, 125.0, 126));
    assert_eq!(left.values.len(), left.count * 4);
    // Bucket 250 (bars 1000 to 1003) is the left tile's second: its open,
    // high, low and close as fractions down the plot.
    assert_eq!(left.values[4..8], [0.5, 0.4975, 0.5005, 0.498]);
    // The right tile starts one bucket before its edge, where the left
    // one's last but one is.
    assert_eq!(right.values[..4], left.values[125 * 4..126 * 4]);

    // A line has a close per bucket, a point apart at its narrowest.
    let line = Scene::build(&bars, &view, Mode::Line, 500.0, 300.0);
    assert_eq!(line.bucket, 2);
    assert_eq!(line.tiles[0].values.len(), line.tiles[0].count);
    assert_eq!(line.tiles[0].count, 253);
}

#[test]
fn the_crosshair_and_the_time_axis_find_their_bars() {
    let bars = series(100);
    // Fifty slots: the newest forty bars, then ten empty ones.
    let view = Viewport::showing(50.0).panned(-10.0, 100);
    let scene = Scene::build(&bars, &view, Mode::Candles, 500.0, 300.0);
    assert_eq!(scene.bucket, 1);
    // Bar 60 fills the first ten points.
    assert_eq!(scene.bucket_near(4.0), Some((5.0, bars[60])));
    assert_eq!(scene.bucket_near(399.0), Some((395.0, bars[99])));
    // Past the newest bar, the newest one.
    assert_eq!(scene.bucket_near(480.0), Some((395.0, bars[99])));
    let marks = scene.time_marks(3);
    assert_eq!(
        marks,
        [
            (5.0, bars[60].time),
            (205.0, bars[80].time),
            (395.0, bars[99].time)
        ]
    );
    assert_eq!(Scene::empty(Mode::Candles).bucket_near(0.0), None);
    assert!(Scene::empty(Mode::Line).time_marks(7).is_empty());
}

#[test]
fn a_widgets_own_series_is_read_at_its_bars_and_fitted_with_them() {
    let bars = series(100);
    let view = Viewport::showing(50.0).panned(-10.0, 100);
    let scene = Scene::build(&bars, &view, Mode::Candles, 500.0, 300.0);
    // The bar under the pointer, as the crosshair finds it, and each
    // bucket's middle with its bar; none for a bucket without a bar.
    assert_eq!(scene.bar_near(4.0), Some(60));
    assert_eq!(scene.bar_near(480.0), Some(99));
    assert_eq!(scene.bucket_end(60), Some((5.0, 60)));
    assert_eq!(scene.bucket_end(59), Some((-5.0, 59)));
    assert_eq!(scene.bucket_end(100), None);
    assert_eq!(Scene::empty(Mode::Candles).bar_near(0.0), None);

    // Where bars share a bucket (four each), it is the newest of them,
    // over the bucket's middle.
    let bars = series(2_000);
    let view = Viewport::showing(1_000.0);
    let scene = Scene::build(&bars, &view, Mode::Candles, 500.0, 300.0);
    assert_eq!(scene.bar_near(0.0), Some(1_003));
    assert_eq!(scene.bucket_end(250), Some((1.0, 1_003)));
    assert_eq!(scene.bucket_end(499), Some((499.0, 1_999)));

    // The fitted prices make room for what else the widget draws on the
    // bars under the plot, which it is asked about by their numbers.
    let wider = Scene::build_with(
        &bars,
        None,
        &view,
        Mode::Candles,
        500.0,
        300.0,
        |from, to| {
            assert_eq!((from, to), (1_000, 2_000));
            Some((500.0, 2_500.0))
        },
    );
    assert_eq!(wider.fit, Prices::fitting(500.0, 2_500.0));
    assert_eq!(wider.prices, wider.fit);
    let within = |_, _| Some((1_200.0, 1_300.0));
    let within = Scene::build_with(&bars, None, &view, Mode::Candles, 500.0, 300.0, within);
    assert_eq!(within.fit, scene.fit);
    // Nothing is asked about a plot without a bar.
    let none = |_, _| -> Option<(f64, f64)> { panic!("no bar is under the plot") };
    Scene::build_with(&[], None, &view, Mode::Candles, 500.0, 300.0, none);
}

#[test]
fn panes_take_their_shares_under_the_area_which_keeps_the_rest() {
    // A plot without panes is all area.
    assert_eq!(panes::layout(300.0, &[]), (300.0, Vec::new()));
    // One takes its share of the height, under the area.
    let strip = |top: f32, height: f32| Strip { top, height };
    assert_eq!(
        panes::layout(300.0, &[0.2]),
        (240.0, vec![strip(240.0, 60.0)])
    );
    // Several stack top to bottom, on whole points.
    assert_eq!(
        panes::layout(301.0, &[0.2, 0.1]),
        (211.0, vec![strip(211.0, 60.0), strip(271.0, 30.0)])
    );
    // Together they leave the area two fifths: each gives up the same
    // part of its own.
    assert_eq!(
        panes::layout(300.0, &[0.4, 0.4]),
        (120.0, vec![strip(120.0, 90.0), strip(210.0, 90.0)])
    );
    // A share is kept within what a pane takes, to a thousandth.
    assert_eq!(panes::share(0.01), 0.08);
    assert_eq!(panes::share(0.9), 0.6);
    assert_eq!(panes::share(0.2504), 0.25);
    assert_eq!(panes::share(f32::NAN), panes::DEFAULT_SHARE);
    // Whatever is asked, the area is left a point at least.
    let (area, strips) = panes::layout(1.0, &[0.6]);
    assert!(area >= 1.0 && strips.len() == 1);
}

#[test]
fn a_dragged_pane_is_as_tall_as_the_pointer_asks() {
    // What a divider's drag does: pane `at` of `shares` takes the share
    // that draws it `height` of 1,000 points tall, the others theirs.
    let drag = |shares: &mut [f32], at: usize, height: f32| {
        shares[at] = panes::share_drawing(1_000.0, shares, at, height);
        let (_, strips) = panes::layout(1_000.0, shares);
        strips[at].height
    };
    // Four at the default take more than the most together, each giving
    // up the same part: 150 points each. Dragged 10 points up, then 10
    // down, one is 10 taller or shorter.
    let mut shares = [0.2; 4];
    assert_eq!(panes::layout(1_000.0, &shares).1[0].height, 150.0);
    assert_eq!(drag(&mut shares, 0, 160.0), 160.0);
    assert_eq!(drag(&mut shares, 0, 140.0), 140.0);
    // Two, one of them past two fifths: either is as tall as asked, and
    // once they no longer take more than the most together, a share is
    // its part of the height.
    let mut shares = [0.5, 0.2];
    let (_, strips) = panes::layout(1_000.0, &shares);
    assert_eq!((strips[0].height, strips[1].height), (429.0, 171.0));
    assert_eq!(drag(&mut shares, 1, 181.0), 181.0);
    assert_eq!(drag(&mut shares, 0, 409.0), 409.0);
    assert_eq!(drag(&mut shares, 1, 91.0), 91.0);
    assert_eq!(shares[1], 0.091);
    // A height no share draws takes the most, or the least.
    assert_eq!(panes::share_drawing(1_000.0, &[0.2; 4], 0, 650.0), 0.6);
    assert_eq!(panes::share_drawing(1_000.0, &[0.2; 4], 0, 5.0), 0.08);
}

#[test]
fn a_pane_places_and_names_the_values_of_its_own_scale() {
    let whole = |value: f64| format!("{value:.0}");
    let pane = |height: f32, low: f64, high: f64, marks: &'static [f64]| Pane {
        top: 240.0,
        height,
        scale: Some(Scale {
            values: Prices { low, high },
            marks,
            text: whole,
        }),
    };
    // Values run from its bottom to its top, under the plot's area.
    let index = pane(60.0, 0.0, 100.0, &[70.0, 30.0]);
    assert_eq!(index.y_of(100.0), Some(240.0));
    assert_eq!(index.y_of(0.0), Some(300.0));
    assert_eq!(index.y_of(70.0), Some(258.0));
    assert!(index.holds(240.0) && index.holds(300.0) && !index.holds(239.0));
    // The crosshair says the value under the pointer.
    assert_eq!(index.said(270.0).as_deref(), Some("50"));
    assert_eq!(index.said(240.0).as_deref(), Some("100"));
    // Its axis names its marks, top to bottom, by how far down it they
    // are.
    assert_eq!(
        index.labels(),
        [(18.0, "70".to_owned()), (42.0, "30".to_owned())]
    );
    // One with no marks of its own names three values of what it shows.
    let fitted = pane(60.0, 0.0, 200.0, &[]);
    assert_eq!(
        fitted.labels(),
        [
            (15.0, "150".to_owned()),
            (30.0, "100".to_owned()),
            (45.0, "50".to_owned())
        ]
    );
    // A label that would touch the one above it, or hang out of the
    // pane, is left out.
    let short = pane(30.0, 0.0, 200.0, &[]);
    assert_eq!(short.labels(), [(15.0, "100".to_owned())]);
    assert!(pane(60.0, 0.0, 100.0, &[100.0, 0.0]).labels().is_empty());

    // A pane with nothing in it, or with a range that is none, places
    // and names nothing.
    let empty = Pane {
        top: 240.0,
        height: 60.0,
        scale: None,
    };
    assert_eq!((empty.y_of(1.0), empty.said(250.0)), (None, None));
    assert!(empty.labels().is_empty());
    let flat = pane(60.0, 5.0, 5.0, &[]);
    assert!(flat.y_of(5.0).is_none() && flat.labels().is_empty());

    // A scene carries its panes: the one under a place, and how much of
    // them is under the plot. Without them it is as it was.
    let bars = series(100);
    let view = Viewport::showing(50.0);
    let bare = Scene::build(&bars, &view, Mode::Candles, 500.0, 240.0);
    assert!(bare.panes.is_empty() && bare.below() == 0.0 && bare.pane_at(100.0).is_none());
    let scene = Scene::build(&bars, &view, Mode::Candles, 500.0, 240.0)
        .with_panes(vec![index, pane(40.0, 0.0, 1.0, &[])]);
    assert_eq!(scene.below(), 100.0);
    assert_eq!(scene.pane_at(250.0).map(|pane| pane.height), Some(60.0));
    assert!(scene.pane_at(100.0).is_none());
    // The bars and buckets a widget reads its own series at.
    assert_eq!(scene.bars_shown(), Some((50, 100)));
    assert_eq!(scene.shown(), Some((50, 99)));
    assert_eq!(scene.pitch(), 10.0);
    assert_eq!(scene.bucket_holding(99), Some(&bars[99]));
    assert_eq!(scene.bucket_holding(10), None);
    // The newest bucket is kept with the newest bars panned out of view.
    let view = Viewport {
        pan: 20.0,
        ..Viewport::showing(50.0)
    };
    let panned = Scene::build(&bars, &view, Mode::Candles, 500.0, 240.0);
    assert!(panned.bucket_holding(98).is_none());
    assert_eq!(panned.bucket_holding(99), Some(&bars[99]));
}

/// Opaque colors that tell the layers apart.
fn palette() -> Palette {
    Palette {
        rising: [0.0, 1.0, 0.0, 1.0].into(),
        falling: [1.0, 0.0, 0.0, 1.0].into(),
        line: [0.0, 0.0, 1.0, 1.0].into(),
        grid: [1.0, 1.0, 1.0, 0.4].into(),
    }
}

/// The shader's layer for the one tile of `scene`.
fn layer(scene: &Scene, grid: bool) -> ShaderLayer {
    let program = shader::program().expect("the chart's shader compiles");
    let uniforms = shader::uniforms(scene, &scene.tiles[0], grid, &palette());
    let mut warnings = Vec::new();
    let layer = ShaderLayer::new(program, &[("d".into(), uniforms)], &mut warnings);
    assert_eq!(warnings, Vec::<String>::new());
    layer
}

/// Four candles on a 96 by 64 point plot whose prices are its pixels from
/// the bottom: 24 points a slot.
fn four_candles() -> Scene {
    let bars = [
        candle(0.0, 16.0, 56.0, 8.0, 48.0),
        candle(60.0, 40.0, 44.0, 12.0, 20.0),
        candle(120.0, 20.0, 22.0, 18.0, 21.0),
        candle(180.0, 21.0, 34.0, 20.0, 30.0),
    ];
    let view = Viewport {
        prices: Some(Prices {
            low: 0.0,
            high: 64.0,
        }),
        ..Viewport::showing(4.0)
    };
    Scene::build(&bars, &view, Mode::Candles, 96.0, 64.0)
}

#[test]
fn the_shader_compiles_and_takes_a_tile_in_one_array() {
    let program = shader::program().expect("the chart's shader compiles");
    assert_eq!(program.uniform_size(), 4_096);
    assert!(
        !program.animated(),
        "it draws only when its uniforms change"
    );
    assert!(program.inputs().is_empty());

    let scene = four_candles();
    let layer = layer(&scene, true);
    let word = |at: usize| f32::from_bits(layer.uniforms[at]);
    // The view: the tile starts at its first bucket, four across, four
    // candles.
    assert_eq!([word(0), word(1), word(2), word(3)], [0.0, 4.0, 4.0, 0.0]);
    // The plot: the tile's left edge, the plot's width, the grid's
    // columns and rows.
    assert_eq!([word(4), word(5), word(6), word(7)], [0.0, 96.0, 7.0, 6.0]);
    // The falling candles' color.
    assert_eq!(
        [word(12), word(13), word(14), word(15)],
        [1.0, 0.0, 0.0, 1.0]
    );
    // The baseline, down the plot: a price of nothing is its bottom.
    assert_eq!(word(24), 1.0);
    // The first candle after the head: open, high, low, close down the plot.
    assert_eq!(
        [word(28), word(29), word(30), word(31)],
        [0.75, 0.125, 0.875, 0.25]
    );
    // Whatever a tile holds fits the array.
    let full = Scene::build(
        &series(5_000),
        &Viewport::showing(5_000.0),
        Mode::Candles,
        480.0,
        64.0,
    );
    assert!(matches!(
        shader::uniforms(&full, &full.tiles[0], true, &palette()),
        UniformValue::List(slots) if slots.len() <= 256
    ));
}

/// `layer` drawn by NSH's renderer (wgpu) at `width` by `height` pixels;
/// none on a machine without a GPU.
fn drawn(layer: ShaderLayer, width: f32, height: f32) -> Option<Frame> {
    let renderer = Renderer::new(PixelFormat::Rgba)?;
    let mut view = ShaderView::default();
    view.set_layer(Some(Arc::new(layer)));
    view.set_size(Size::new(px(width), px(height)), 1.0);
    let started = Instant::now();
    while !view.render(&renderer, Instant::now()) {
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the GPU returned no frame"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    Some(view.frame().clone())
}

/// The pixel at (`x`, `y`) of `frame`: premultiplied red, green, blue and
/// alpha.
fn pixel(frame: &Frame, x: u32, y: u32) -> [u8; 4] {
    let at = (y * frame.width + x) as usize * 4;
    frame.tight()[at..at + 4]
        .try_into()
        .expect("a pixel is four bytes")
}

const CLEAR: [u8; 4] = [0, 0, 0, 0];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

#[test]
fn the_gpu_draws_candles_where_the_scene_puts_them() {
    let scene = four_candles();
    let Some(frame) = drawn(layer(&scene, false), 96.0, 64.0) else {
        eprintln!("no GPU here: the chart's pixels were not checked");
        return;
    };
    assert_eq!((frame.width, frame.height), (96, 64));
    // The first candle rose from 16 to 48: its body is rows 16 to 47,
    // sixteen pixels about column 12; its wick rows 8 to 55 of column 12.
    assert_eq!(pixel(&frame, 12, 30), GREEN);
    assert_eq!(pixel(&frame, 5, 16), GREEN);
    assert_eq!(pixel(&frame, 19, 47), GREEN);
    assert_eq!(pixel(&frame, 4, 30), CLEAR);
    assert_eq!(pixel(&frame, 20, 30), GREEN);
    assert_eq!(pixel(&frame, 21, 30), CLEAR);
    assert_eq!(pixel(&frame, 12, 15), GREEN);
    assert_eq!(pixel(&frame, 12, 8), GREEN);
    assert_eq!(pixel(&frame, 12, 7), CLEAR);
    assert_eq!(pixel(&frame, 12, 55), GREEN);
    assert_eq!(pixel(&frame, 12, 56), CLEAR);
    assert_eq!(pixel(&frame, 11, 10), CLEAR);
    // The second fell from 40 to 20: rows 24 to 43 about column 36.
    assert_eq!(pixel(&frame, 36, 30), RED);
    assert_eq!(pixel(&frame, 36, 20), RED);
    assert_eq!(pixel(&frame, 36, 19), CLEAR);
    assert_eq!(pixel(&frame, 44, 43), RED);
    assert_eq!(pixel(&frame, 45, 43), CLEAR);
    assert_eq!(pixel(&frame, 24, 30), CLEAR);
    // Nothing else: the plot is clear where no candle is.
    assert_eq!(pixel(&frame, 50, 34), CLEAR);

    // The grid: white hairlines at 40% every seventh of the width and
    // sixth of the height, under the candles.
    let gridded = drawn(layer(&scene, true), 96.0, 64.0).expect("the GPU answered before");
    let grid = [102, 102, 102, 102];
    assert_eq!(pixel(&gridded, 13, 2), grid);
    assert_eq!(pixel(&gridded, 2, 10), grid);
    assert_eq!(pixel(&gridded, 2, 2), CLEAR);
    assert_eq!(pixel(&gridded, 13, 30), GREEN);
}

#[test]
fn the_gpu_draws_a_line_through_the_closes() {
    // Three ticks 48 points apart, through pixel centers: level along row
    // 16, then down to row 48.
    let tick = |time: f64, price: f64| candle(time, price, price, price, price);
    let bars = [tick(0.0, 47.5), tick(1.0, 47.5), tick(2.0, 15.5)];
    let view = Viewport {
        prices: Some(Prices {
            low: 0.0,
            high: 64.0,
        }),
        ..Viewport::showing(3.0)
    };
    let scene = Scene::build(&bars, &view, Mode::Line, 144.0, 64.0);
    let Some(frame) = drawn(layer(&scene, false), 144.0, 64.0) else {
        eprintln!("no GPU here: the chart's pixels were not checked");
        return;
    };
    // From (24, 16.5) to (72, 16.5), a point and a half thick.
    assert_eq!(pixel(&frame, 48, 16), BLUE);
    assert_eq!(pixel(&frame, 48, 14), CLEAR);
    assert_eq!(pixel(&frame, 48, 18), CLEAR);
    // On to (120, 48.5), through the middle of pixel (73, 17).
    assert_eq!(pixel(&frame, 73, 17), BLUE);
    assert_eq!(pixel(&frame, 100, 20), CLEAR);
    // Nothing before the first tick or under the line.
    assert_eq!(pixel(&frame, 10, 16), CLEAR);
    assert_eq!(pixel(&frame, 0, 48), CLEAR);
}

#[test]
fn bars_drawn_another_way_are_fitted_and_cut_while_the_series_stays() {
    // Four bars from 10 to 20, each drawn twice as far from 15.
    let bars = [
        candle(0.0, 12.0, 18.0, 10.0, 16.0),
        candle(60.0, 16.0, 20.0, 14.0, 15.0),
        candle(120.0, 15.0, 17.0, 11.0, 12.0),
        candle(180.0, 12.0, 14.0, 10.0, 13.0),
    ];
    let twice = |price: f64| 15.0 + (price - 15.0) * 2.0;
    let drawn: Vec<Candle> = bars
        .iter()
        .map(|bar| {
            candle(
                bar.time,
                twice(bar.open),
                twice(bar.high),
                twice(bar.low),
                twice(bar.close),
            )
        })
        .collect();
    let view = Viewport::showing(4.0);
    let plain = Scene::build(&bars, &view, Mode::Candles, 96.0, 64.0);
    let build = |drawn: Option<&[Candle]>| {
        Scene::build_with(&bars, drawn, &view, Mode::Candles, 96.0, 64.0, |_, _| None)
    };
    let scene = build(Some(&drawn));
    // The prices fit what is drawn, so none of it is cut off...
    assert_eq!(plain.fit, Prices::fitting(10.0, 20.0));
    assert_eq!(scene.fit, Prices::fitting(5.0, 25.0));
    assert_eq!(scene.prices, scene.fit);
    // ...and the tiles have the drawn bars' prices down the plot...
    let down = |price: f64| scene.prices.fraction(price) as f32;
    assert_eq!(
        scene.tiles[0].values[..4],
        [down(9.0), down(21.0), down(5.0), down(17.0)]
    );
    // ...while what the plot says of its series is the series': the
    // hovered bar's prices and the newest close.
    assert!(scene.redrawn && !plain.redrawn);
    assert_eq!(scene.buckets, plain.buckets);
    assert_eq!(scene.bucket_near(0.0).map(|(_, bar)| bar), Some(bars[0]));
    assert_eq!(scene.last, plain.last);
    assert_eq!(scene.last.map(|last| last.close), Some(13.0));
    // What else a widget draws is still made room for.
    let wider = Scene::build_with(
        &bars,
        Some(&drawn),
        &view,
        Mode::Candles,
        96.0,
        64.0,
        |from, to| {
            assert_eq!((from, to), (0, 4));
            Some((0.0, 30.0))
        },
    );
    assert_eq!(wider.fit, Prices::fitting(0.0, 30.0));
    // No bars to draw instead, or not one for each bar: the series' own.
    for own in [build(None), build(Some(&drawn[..3]))] {
        assert!(!own.redrawn);
        assert_eq!(own.fit, plain.fit);
        assert_eq!(own.tiles, plain.tiles);
    }

    // Zoomed out, the drawn bars merge into the buckets the series' do,
    // counted from its first bar: panning changes neither.
    let bars = series(2_000);
    let drawn: Vec<Candle> = bars
        .iter()
        .map(|bar| candle(bar.time, bar.open, bar.high + 100.0, bar.low, bar.close))
        .collect();
    let scene_at = |pan: f64| {
        let view = Viewport::showing(1_000.0).panned(pan, 2_000);
        Scene::build_with(
            &bars,
            Some(&drawn),
            &view,
            Mode::Candles,
            500.0,
            300.0,
            |_, _| None,
        )
    };
    let (newest, back) = (scene_at(0.0), scene_at(2.0));
    assert_eq!((newest.bucket, back.bucket), (4, 4));
    // Bucket 300 is bars 1200 to 1203: drawn from 1200 up to 1305.
    let high_of = |scene: &Scene| {
        let at = 300 - scene.first_bucket;
        (scene.buckets[at].high, scene.tiles[0].values[at * 4 + 1])
    };
    assert_eq!(high_of(&newest).0, 1_205.0);
    assert_eq!(
        high_of(&newest).1,
        newest.prices.fraction(1_305.0).clamp(-64.0, 64.0) as f32
    );
    assert_eq!(high_of(&back).0, 1_205.0);
    assert_eq!(newest.fit.high, Prices::fitting(999.0, 2_101.0).high);
}

#[test]
fn each_mode_tells_the_shader_how_it_is_drawn() {
    let bars = series(8);
    let view = Viewport::showing(8.0);
    // The view's fourth word and the second after the baseline.
    let said = |mode: Mode| {
        let scene = Scene::build(&bars, &view, mode, 96.0, 64.0);
        let layer = layer(&scene, false);
        let word = |at: usize| f32::from_bits(layer.uniforms[at]);
        (word(3), word(25), scene.tiles[0].values.len())
    };
    // Candles, whole, hollow or as bars: four prices a bar.
    assert_eq!(said(Mode::Candles), (0.0, 0.0, 32));
    assert_eq!(said(Mode::Hollow), (0.0, 1.0, 32));
    assert_eq!(said(Mode::Bars), (0.0, 2.0, 32));
    // A line, with its area or about a baseline: a close a bar.
    assert_eq!(said(Mode::Line), (1.0, 0.0, 8));
    assert_eq!(said(Mode::Area), (1.0, 1.0, 8));
    assert_eq!(said(Mode::Signed), (2.0, 0.0, 8));
    assert_eq!(said(Mode::SignedArea), (3.0, 0.0, 8));
}

#[test]
fn the_gpu_draws_hollow_candles_and_bars() {
    let mut scene = four_candles();
    scene.mode = Mode::Hollow;
    let Some(frame) = drawn(layer(&scene, false), 96.0, 64.0) else {
        eprintln!("no GPU here: the chart's pixels were not checked");
        return;
    };
    // The first candle rose: its body (rows 16 to 47, columns 5 to 20) is
    // an outline a pixel thick, and its wick stops at it.
    for (x, y) in [(5, 30), (20, 30), (12, 16), (12, 47), (5, 16), (20, 47)] {
        assert_eq!(pixel(&frame, x, y), GREEN, "({x}, {y})");
    }
    for (x, y) in [(6, 30), (19, 30), (12, 17), (12, 46), (12, 30), (4, 30)] {
        assert_eq!(pixel(&frame, x, y), CLEAR, "({x}, {y})");
    }
    assert_eq!(pixel(&frame, 12, 8), GREEN);
    assert_eq!(pixel(&frame, 12, 55), GREEN);
    assert_eq!(pixel(&frame, 11, 10), CLEAR);
    // The second fell: whole, as a plain candle's.
    assert_eq!(pixel(&frame, 36, 30), RED);
    assert_eq!(pixel(&frame, 44, 43), RED);
    assert_eq!(pixel(&frame, 45, 43), CLEAR);

    scene.mode = Mode::Bars;
    let frame = drawn(layer(&scene, false), 96.0, 64.0).expect("the GPU answered before");
    // The first bar: its line down column 12 from the high to the low, a
    // tick to the left on the row it opened at (the body's last) and one
    // to the right on the row it closed at (its first).
    for (x, y) in [(12, 8), (12, 30), (12, 55), (5, 47), (11, 47), (13, 16)] {
        assert_eq!(pixel(&frame, x, y), GREEN, "({x}, {y})");
    }
    assert_eq!(pixel(&frame, 20, 16), GREEN);
    for (x, y) in [(13, 47), (11, 16), (4, 47), (21, 16), (8, 30), (16, 30)] {
        assert_eq!(pixel(&frame, x, y), CLEAR, "({x}, {y})");
    }
    assert_eq!(pixel(&frame, 12, 7), CLEAR);
    assert_eq!(pixel(&frame, 12, 56), CLEAR);
    // The second fell from 40 to 20 (rows 24 to 43), between 44 and 12.
    assert_eq!(pixel(&frame, 36, 20), RED);
    assert_eq!(pixel(&frame, 30, 24), RED);
    assert_eq!(pixel(&frame, 42, 43), RED);
    assert_eq!(pixel(&frame, 42, 24), CLEAR);
    assert_eq!(pixel(&frame, 30, 43), CLEAR);
    assert_eq!(pixel(&frame, 30, 30), CLEAR);
}

#[test]
fn the_gpu_fills_the_area_under_a_line() {
    // The line of `the_gpu_draws_a_line_through_the_closes`, level along
    // row 16 and then down to row 48.
    let tick = |time: f64, price: f64| candle(time, price, price, price, price);
    let bars = [tick(0.0, 47.5), tick(1.0, 47.5), tick(2.0, 15.5)];
    let view = Viewport {
        prices: Some(Prices {
            low: 0.0,
            high: 64.0,
        }),
        ..Viewport::showing(3.0)
    };
    let scene = Scene::build(&bars, &view, Mode::Area, 144.0, 64.0);
    let Some(frame) = drawn(layer(&scene, false), 144.0, 64.0) else {
        eprintln!("no GPU here: the chart's pixels were not checked");
        return;
    };
    // The line as it was, and nothing above it.
    assert_eq!(pixel(&frame, 48, 16), BLUE);
    assert_eq!(pixel(&frame, 48, 10), CLEAR);
    assert_eq!(pixel(&frame, 100, 20), CLEAR);
    // Under it its color, faint, and fainter toward the plot's bottom.
    let [red, green, near, alpha] = pixel(&frame, 48, 22);
    assert_eq!((red, green), (0, 0));
    assert!(near == alpha && (40..80).contains(&alpha), "{alpha}");
    let [.., far] = pixel(&frame, 48, 60);
    assert!(far > 0 && far < alpha, "{far}");
    // Nothing before the first point.
    assert_eq!(pixel(&frame, 10, 40), CLEAR);
}
