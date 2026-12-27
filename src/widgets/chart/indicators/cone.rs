//! The expected move: the range that options imply for the price up to each
//! of their expiries, opening to the right of the newest bar. It assumes that
//! prices are lognormal, and says neither where the price will go nor what it
//! will touch on the way.
//!
//! An expiry gives the volatility at its forward price ([`Expiry`]). Total
//! variance, the volatility squared times the time left, runs in a straight
//! line from nothing now to each expiry's and on to the next's; the middle
//! runs from the newest price to each one's forward, straight in logarithms.
//! The range is the middle times `exp(±n × √variance)`, one and two standard
//! deviations ([`Cone::at`]). It ends at the first expiry [`FAR`] or more
//! away, or the last there is. One about to expire ([`NEAR`]) is left out.
//!
//! It is painted under the lines on a canvas of its own ([`layer`]), as it is
//! no value a bar: the range of one deviation filled in the indicator's
//! color, that of two fainter, the middle dashed, and each expiry a line
//! across it with its date (the UTC one contracts expire on).
//!
//! The options are not the chart's: the session follows them while a chart
//! shows this ([`Implied`]).

use std::rc::Rc;

use nsh_core::{element::color, prelude::*};

use super::{
    Computed, Over, both,
    series::{Note, Output},
    volume::OF_TWO,
};
use crate::{
    link::LinkColor,
    shell::clock::format_month_day,
    widgets::{
        chart::session::ChartSession,
        common::{
            Pen, SMALL_FONT,
            plot::{self, Scene},
            width_of,
        },
    },
};

/// What it is, for its settings to say.
pub(super) const ABOUT: &str = "Range implied by options, assuming a lognormal price";

/// What its row says while there is none.
const LOADING: &str = "Loading";
const ON_TICKS: &str = "Not on a tick chart";
const NO_EXPIRIES: &str = "No expiry with a volatility";

/// Where its options may be from, in the order its input lists them
/// ([`OptionsVenue::ALL`](crate::data::ferris::options::OptionsVenue::ALL)'s).
pub(super) const SOURCES: [&str; 3] = ["Deribit", "Bybit", "Binance"];

/// How far away the first expiry is that ends it, and the nearest there is, in
/// seconds.
const FAR: f64 = 30.0 * 86_400.0;
const NEAR: f64 = 3_600.0;
/// How many points its edges go through besides the expiries': evenly spaced
/// in how wide it is, so that it is round where it opens.
const POINTS: usize = 256;

/// What options say of the price at one of their expiries.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Expiry {
    /// Unix seconds.
    pub time: f64,
    /// The price options take for the middle, in the chart's own unit.
    pub forward: f64,
    /// The variance until then: the volatility squared times the years.
    pub variance: f64,
}

/// What the chart's session has of the options.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Implied {
    Loading,
    /// There is none to be had, and why.
    Refused(Rc<str>),
    /// The expiries, soonest first, and what is to be known of them.
    Of(Vec<Expiry>, String),
}

/// The range over a series: where it is in time and in price.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cone {
    /// Where it opens: when, and at which price.
    from: f64,
    price: f64,
    pub expiries: Vec<Expiry>,
    /// How many standard deviations it shows.
    pub deviations: usize,
    /// The newest bar's time and number, and how long one lasts.
    newest: (f64, usize),
    step: f64,
    /// Points of it from where it opens to its end: the slot each is at, the
    /// middle, and one standard deviation there, in logarithms.
    pub points: Vec<(f64, f64, f64)>,
}

impl Cone {
    /// The middle and one standard deviation (in logarithms) at `time`; none
    /// before it opens and past its end.
    pub fn at(&self, time: f64) -> Option<(f64, f64)> {
        if time < self.from {
            return None;
        }
        let next = self
            .expiries
            .iter()
            .position(|expiry| time <= expiry.time)?;
        let opens = Expiry {
            time: self.from,
            forward: self.price,
            variance: 0.0,
        };
        let before = next.checked_sub(1).map_or(opens, |at| self.expiries[at]);
        let next = self.expiries[next];
        let part = (time - before.time) / (next.time - before.time);
        let along = |from: f64, to: f64| from + (to - from) * part;
        let middle = along(before.forward.ln(), next.forward.ln()).exp();
        Some((middle, along(before.variance, next.variance).sqrt()))
    }

    /// The slot `time` is at, as the plot's time goes on past its newest bar.
    pub fn slot(&self, time: f64) -> f64 {
        let (newest, number) = self.newest;
        number as f64 + (time - newest) / self.step
    }

    /// The lowest and highest its widest range goes over slots `from..to`;
    /// none where it is not there.
    pub fn reach(&self, from: usize, to: usize) -> Option<(f64, f64)> {
        let time = |slot: usize| {
            let (newest, number) = self.newest;
            newest + (slot as f64 - number as f64) * self.step
        };
        let edges = [self.at(time(from)), self.at(time(to))];
        let slots = from as f64..=to as f64;
        let within = self.points.iter().filter(|(slot, ..)| slots.contains(slot));
        let within = within.map(|(_, middle, spread)| (*middle, *spread));
        let all = within.chain(edges.into_iter().flatten());
        let ranges = all.map(|(middle, spread)| bounds(middle, spread, self.deviations));
        both(ranges)
    }
}

/// `middle` `deviations` standard deviations down and up, one being `spread`.
pub(super) fn bounds(middle: f64, spread: f64, deviations: usize) -> (f64, f64) {
    let factor = (deviations as f64 * spread).exp();
    (middle / factor, middle * factor)
}

/// It over `over`'s bars, `deviations` wide, or why there is none.
pub(super) fn over(over: &Over, deviations: usize) -> Output {
    let Some(step) = over.step.filter(|_| !over.ticks) else {
        return Note::Says(ON_TICKS).into();
    };
    if over.pair {
        return Note::Says(OF_TWO).into();
    }
    let (expiries, said) = match &over.outside.implied {
        None | Some(Implied::Loading) => return Note::Says(LOADING).into(),
        Some(Implied::Refused(why)) => return Note::Refused(why.clone()).into(),
        Some(Implied::Of(expiries, said)) => (expiries, said),
    };
    let (Some(newest), Some(now)) = (over.bars.last(), over.outside.now) else {
        return Note::Says(LOADING).into();
    };
    let from = now.max(newest.time);
    let ahead = expiries.iter().filter(|expiry| expiry.time >= from + NEAR);
    let mut expiries: Vec<Expiry> = ahead.copied().collect();
    if let Some(last) = expiries.iter().position(|expiry| expiry.time >= from + FAR) {
        expiries.truncate(last + 1);
    }
    let Some(end) = expiries.last().map(|expiry| expiry.time) else {
        return Note::Says(NO_EXPIRIES).into();
    };
    let mut cone = Cone {
        from,
        price: newest.close,
        expiries,
        deviations,
        newest: (newest.time, over.bars.len() - 1),
        step,
        points: Vec::new(),
    };
    let even = (0..=POINTS).map(|at| {
        let part = at as f64 / POINTS as f64;
        from + (end - from) * part * part
    });
    let mut times: Vec<f64> = even
        .chain(cone.expiries.iter().map(|expiry| expiry.time))
        .collect();
    times.sort_by(f64::total_cmp);
    let points = times.into_iter().filter_map(|time| {
        let (middle, spread) = cone.at(time.min(end))?;
        Some((cone.slot(time), middle, spread))
    });
    cone.points = points.collect();
    Output {
        cone: Some(cone),
        note: (!said.is_empty()).then(|| Note::Past {
            said: said.clone(),
            from: None,
        }),
        ..Output::default()
    }
}

/// How opaque the range is over all it covers and, over that, within one
/// deviation; its lines; and how far out of the plot, in its heights, a
/// corner is at most.
const WIDE: f32 = 0.07;
const NARROW: f32 = 0.1;
const LINES: f32 = 0.55;
const OUTSIDE: f64 = 64.0;
/// A date's size, how far over the range it is, how far down the plot its
/// foot is at least, and the least room between two.
const DATE: f64 = 10.0;
const DATE_OVER: f64 = 4.0;
const DATE_FOOT: f64 = 12.0;
const DATE_APART: f64 = 8.0;

/// A range on the plot, in points from its area's top left.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Drawn {
    pub color: LinkColor,
    /// Its points: how far across, and how far down the middle is.
    pub middle: Vec<(f64, f64)>,
    /// How far down its lower and its upper edge are at each of those, one
    /// deviation out and then, where it shows them, two.
    pub edges: Vec<Vec<(f64, f64)>>,
    /// Its expiries on the plot, the furthest first.
    pub expiries: Vec<Crossed>,
}

/// An expiry on the plot: a line across the range.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Crossed {
    /// How far across it is, and from and to how far down.
    pub x: f64,
    pub from: f64,
    pub to: f64,
    /// Its date and where that starts, where there is room for it.
    pub date: Option<(String, f64, f64)>,
}

/// The ranges among `computed`'s indicators that are on the plot showing
/// `scene`.
pub(crate) fn drawn(scene: &Scene, computed: &Computed) -> Vec<Drawn> {
    let (width, height) = (f64::from(scene.width), f64::from(scene.height));
    let down = |price: f64| {
        let far = OUTSIDE * height;
        scene.y_of(price).clamp(-far, height + far)
    };
    let cones = computed.each().filter_map(|(indicator, output)| {
        let cone = output.cone.as_ref()?;
        let across = |slot: f64| scene.x_of(slot);
        // Those on the plot, with one past each of its edges.
        let points = &cone.points;
        let first = points.partition_point(|(slot, ..)| across(*slot) < 0.0);
        let last = points.partition_point(|(slot, ..)| across(*slot) <= width);
        let points = &points[first.saturating_sub(1)..(last + 1).min(points.len())];
        if points.len() < 2 || first == cone.points.len() || last == 0 {
            return None;
        }
        let edge = |deviations: usize| {
            let of = points.iter().map(|(_, middle, spread)| {
                let (low, high) = bounds(*middle, *spread, deviations);
                (down(low), down(high))
            });
            of.collect::<Vec<_>>()
        };
        let mut free = f64::INFINITY;
        let mut expiries = Vec::new();
        // The furthest is the one that is always named.
        for expiry in cone.expiries.iter().rev() {
            let x = across(cone.slot(expiry.time));
            if !(0.0..=width).contains(&x) {
                continue;
            }
            let spread = expiry.variance.sqrt();
            let (low, high) = bounds(expiry.forward, spread, cone.deviations);
            let (low, high) = (down(low), down(high));
            let says = format_month_day(expiry.time as i64);
            let wide = width_of(&says, DATE);
            let at = (x - wide / 2.0).min(width - wide).max(0.0);
            let date = (at + wide + DATE_APART <= free).then(|| {
                free = at;
                let foot = (high - DATE_OVER).clamp(DATE_FOOT, height - DATE_OVER);
                (says, at, foot)
            });
            expiries.push(Crossed {
                x,
                from: high,
                to: low,
                date,
            });
        }
        Some(Drawn {
            color: indicator.color(),
            middle: (points.iter())
                .map(|(slot, middle, _)| (across(*slot), down(*middle)))
                .collect(),
            edges: (1..=cone.deviations).map(edge).collect(),
            expiries,
        })
    });
    cones.collect()
}

/// `drawn` painted on the plot's area, `size` across and down.
fn paint(drawn: &[Drawn], (width, height): (f32, f32)) -> Painter {
    let mut pen = Pen(Painter::new());
    pen.clip(0.0, 0.0, f64::from(width), f64::from(height));
    pen.font(SMALL_FONT);
    let line = |pen: &mut Pen, points: &[(f64, f64)]| {
        let Some(((x, y), rest)) = points.split_first() else {
            return;
        };
        pen.with(|painter| {
            let start = painter.begin_path().move_to(*x as f32, *y as f32);
            let along = rest.iter().fold(start, |painter, (x, y)| {
                painter.line_to(*x as f32, *y as f32)
            });
            along.stroke()
        });
    };
    for one in drawn {
        let role = one.color.role();
        let edges = |deviations: &[(f64, f64)]| {
            let across = one.middle.iter().map(|(x, _)| *x).zip(deviations);
            let (low, high): (Vec<_>, Vec<_>) = across
                .map(|(x, (low, high))| ((x, *low), (x, *high)))
                .unzip();
            (low, high)
        };
        for (at, deviations) in one.edges.iter().enumerate().rev() {
            let (low, high) = edges(deviations);
            let mut corners = high.clone();
            corners.extend(low.iter().rev());
            let opacity = if at > 0 { WIDE } else { NARROW };
            pen.fill(color(role.opacity(opacity).get()));
            pen.area(&corners);
            if at == 0 {
                pen.stroke(color(role.opacity(LINES).get()));
                line(&mut pen, &low);
                line(&mut pen, &high);
            }
        }
        pen.stroke(color(role.opacity(LINES).get()));
        pen.with(|painter| painter.line_dash(&[px(3.0), px(3.0)]));
        line(&mut pen, &one.middle);
        pen.with(|painter| painter.line_dash(&[]));
        for Crossed { x, from, to, date } in &one.expiries {
            pen.stroke(color(role.opacity(LINES).get()));
            pen.line(*x, *from, *x, *to);
            if let Some((says, x, y)) = date {
                pen.fill(color(role.get()));
                pen.text(says, *x, *y);
            }
        }
    }
    pen.0
}

/// The canvas of the ranges among `session`'s indicators, over the plot's
/// area; none while it shows none.
pub(super) fn layer(session: &Rc<ChartSession>) -> View {
    let (scene, lines) = (session.plot.scene, session.indicators);
    let drawn = computed(move || {
        lines.with(|lines| {
            let any = lines.0.each().any(|(_, output)| output.cone.is_some());
            if !any {
                return Vec::new();
            }
            scene.with(|scene| drawn(&scene.0, &lines.0))
        })
    });
    let shown = computed(move || !drawn.with(Vec::is_empty));
    let size = computed(move || scene.with(|scene| (scene.0.width, scene.0.height)));
    plot::area().child(dynamic(move || {
        shown.get().then(|| {
            canvas(move || drawn.with(|drawn| paint(drawn, size.get())))
                .absolute()
                .size_full()
                .test_id("chart-expected-move")
        })
    }))
}
