//! Open interest by price: how much of it came and went while the market was
//! at each price, over the stretch of time on the plot, as bars from the
//! plot's right edge, what was added nearest it and what was removed beyond,
//! in the bars' two colors.
//!
//! What came is what was added on balance: a new position that takes a closed
//! one's place leaves no trace. So nothing here is called an entry.
//!
//! It is not the chart's bars': the session asks Ferris's recorder for it
//! ([`Interest`]). It is painted on a canvas of its own under the lines
//! ([`layer`]), as it is no value a bar; the longest bar that shows takes
//! [`WIDEST`] of the plot, whatever it stands for.

use std::rc::Rc;

use nsh_core::{element::color, prelude::*};

use super::{
    Computed, Over, interest,
    series::{Note, Output},
};
use crate::{
    data::ferris::oi_profile::Profile,
    theme,
    widgets::{
        chart::session::ChartSession,
        common::{
            Pen,
            plot::{self, Scene},
        },
    },
};

/// What it is, for its settings to say.
pub(super) const ABOUT: &str = "Open interest added and removed at each price. A new position \
                                that replaces a closed one leaves no trace";

/// What its row says while there is none.
const LOADING: &str = "Loading";
const OF_TWO: &str = "No open interest";
const NOTHING: &str = "Nothing recorded yet for this stretch";
/// What it says beside what there is.
const STALE: &str = "not up to date";
const BEHIND: &str = "could not refresh";

/// How much of the plot's width the longest bar that shows takes.
const WIDEST: f64 = 0.3;
/// How opaque the bars are: candles read through them.
const FAINT: f32 = 0.22;
/// How tall a bar is from which on there is a gap to the next.
const APART: f64 = 3.0;

/// What the chart's session has of the open interest by price.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Interest {
    Loading,
    /// There is none to be had, and why.
    Refused(&'static str),
    Of {
        profile: Rc<Profile>,
        /// The stretch asked for (Unix seconds), up to now where it has no
        /// end.
        stretch: (f64, Option<f64>),
        /// The last request failed: it is an older one's.
        behind: bool,
    },
}

/// It over `over`'s bars, or why there is none.
pub(super) fn over(over: &Over) -> Output {
    if over.pair {
        return Note::Says(OF_TWO).into();
    }
    let (profile, (from, to), behind) = match &over.outside.interest {
        None | Some(Interest::Loading) => return Note::Says(LOADING).into(),
        Some(Interest::Refused(why)) => return Note::Says(why).into(),
        Some(Interest::Of {
            profile,
            stretch,
            behind,
        }) => (profile, *stretch, *behind),
    };
    let Some(covered) = profile.covered_from.filter(|_| !profile.rows.is_empty()) else {
        return Note::Says(NOTHING).into();
    };
    let gaps = match profile.skipped {
        none if none < 1.0 => None,
        one if one < 2.0 => Some("1 gap not counted".to_owned()),
        some => Some(format!("{some:.0} gaps not counted")),
    };
    let old = if behind {
        Some(BEHIND)
    } else {
        profile.stale.then_some(STALE)
    };
    let said: Vec<String> = gaps.into_iter().chain(old.map(str::to_owned)).collect();
    Output {
        profile: Some(profile.clone()),
        note: Some(Note::Over {
            from: from.max(covered / 1_000.0),
            to,
            said: said.join(" \u{b7} "),
        }),
        ..Output::default()
    }
}

/// What its row says of `profile`: what came on balance, with the coin.
pub(super) fn said(profile: &Profile, net: f64) -> String {
    format!("{} {}", interest::text(net), profile.coin)
        .trim_end()
        .to_owned()
}

/// A bar on the plot, in points from its area's top left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Bar {
    pub y: f64,
    pub height: f64,
    /// How long the two parts are, from the right edge on.
    pub added: f64,
    pub removed: f64,
}

/// The bars of `computed`'s indicators that are on the plot showing `scene`.
pub(crate) fn bars(scene: &Scene, computed: &Computed) -> Vec<Bar> {
    let (width, height) = (f64::from(scene.width), f64::from(scene.height));
    let mut shown = computed
        .each()
        .filter_map(|(_, output)| output.profile.as_ref());
    let Some(profile) = shown.next() else {
        return Vec::new();
    };
    let placed = profile.rows.iter().filter_map(|row| {
        let (top, bottom) = (scene.y_of(row.high), scene.y_of(row.low));
        let on = bottom > 0.0 && top < height && row.added + row.removed > 0.0;
        on.then_some((top.max(0.0), bottom.min(height), row))
    });
    let placed: Vec<_> = placed.collect();
    let longest = placed.iter().map(|(_, _, row)| row.added + row.removed);
    let longest = longest.fold(0.0, f64::max);
    let bars = placed.into_iter().map(|(top, bottom, row)| {
        let tall = bottom - top;
        let gap = if tall >= APART { 1.0 } else { 0.0 };
        let long = |amount: f64| amount / longest * width * WIDEST;
        Bar {
            y: top,
            height: tall - gap,
            added: long(row.added),
            removed: long(row.removed),
        }
    });
    bars.collect()
}

/// `bars` painted from the right edge of the plot's area, `width` across.
fn paint(bars: &[Bar], width: f64) -> Painter {
    let mut pen = Pen(Painter::new());
    pen.fill(color(theme::BID.opacity(FAINT).get()));
    for bar in bars {
        pen.rect(width - bar.added, bar.y, bar.added, bar.height);
    }
    pen.fill(color(theme::ASK.opacity(FAINT).get()));
    for bar in bars {
        let left = width - bar.added - bar.removed;
        pen.rect(left, bar.y, bar.removed, bar.height);
    }
    pen.0
}

/// The canvas of the open interest by price of `session`, over the plot's
/// area; none while it shows none.
pub(super) fn layer(session: &Rc<ChartSession>) -> View {
    let (scene, lines) = (session.plot.scene, session.indicators);
    let drawn = computed(move || {
        lines.with(|lines| {
            let any = lines.0.each().any(|(_, output)| output.profile.is_some());
            if !any {
                return Vec::new();
            }
            scene.with(|scene| bars(&scene.0, &lines.0))
        })
    });
    let shown = computed(move || !drawn.with(Vec::is_empty));
    let width = computed(move || scene.with(|scene| f64::from(scene.0.width)));
    plot::area().child(dynamic(move || {
        shown.get().then(|| {
            canvas(move || drawn.with(|bars| paint(bars, width.get())))
                .absolute()
                .size_full()
                .test_id("chart-interest-profile")
        })
    }))
}
