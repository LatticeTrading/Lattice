//! The Open Interest Tracker's other view: every recorded market as a dot on
//! a plot ([`xy_plot`](crate::widgets::common::xy_plot)), its price's change
//! across, its open interest's (counted in coins) up, and its size what is
//! open in dollars. The corner a dot is in is the positioning tag of its row
//! in the table ([`Tag`]), and the window is the tag's.
//!
//! - What it draws ([`Board`]) is worked out of one reply of the recorder
//!   ([`board`]): the markets of the exchanges picked with at least the open
//!   interest picked, and the user's own whatever is open on them. A market
//!   without both changes has no dot, and the strip says from when it will
//!   have one, or that its exchange has none ([`Board::said`]).
//! - An axis ends where all but the largest fiftieth of the changes fit
//!   ([`reach`]), as far on both sides; what lies beyond sits on the edge.
//! - Named are the user's own markets and the [`NAMED`] most notable others:
//!   the ones furthest from where the axes cross, a large market sooner than
//!   a small one ([`Spot::notable`]).
//! - The pointer reads a dot, and a press sends its market to the widget's
//!   link color.

use std::{collections::HashMap, rc::Rc};

use nsh_core::prelude::*;

use super::{
    session::{Change, Direction, Quadrant, Tag, Tracker},
    settings::{LeastOi, OpenInterestSettings, Window},
    view::{date_text, note},
};
use crate::{
    data::ferris::recorder::{Missing, Recorded, RecordedMarket},
    exchanges, format,
    theme::{self, Role},
    widgets::{
        TabContext,
        common::{
            Shared,
            choice::Choice,
            xy_plot::{
                Aim, Axis, Dot, Ends, Figure, Hit, HitPress, Layer, Readout, Scale, XyLook, XyPlot,
            },
        },
    },
};

/// How many markets are named besides the user's own.
const NAMED: usize = 12;
/// The share of the changes an axis has room for.
const WITHIN: f64 = 0.98;
/// The least an axis reaches either way: a tenth of a percent.
const LEAST_REACH: f64 = 0.001;
/// The radius of the market with the most open interest, and the least one
/// that can still be seen and pointed at, in points.
const LARGEST: f64 = 24.0;
const SMALLEST: f64 = 1.5;
/// How opaque a dot without a name is: many lie over each other.
const QUIET: f32 = 0.55;

/// What the quadrant is to show.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Wanted {
    pub window: Window,
    /// The one exchange picked; none is all of them.
    pub exchange: Option<String>,
    pub least: LeastOi,
    /// The catalog ids of the user's own markets.
    pub own: Vec<String>,
    /// The exchanges Ferris serves open interest of.
    pub served: Vec<String>,
}

/// One market's dot.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Spot {
    pub exchange: String,
    pub market_id: String,
    pub symbol: String,
    /// How far its price and its open interest moved over the window.
    pub price: f64,
    pub interest: f64,
    /// What is open, in dollars.
    pub worth: f64,
    pub own: bool,
    /// What is written beside it, on those that are named.
    pub name: Option<String>,
}

impl Spot {
    /// The tag its row has in the table.
    fn tag(&self) -> Tag {
        Tag::of(&Change::Moved(self.price), &Change::Moved(self.interest))
    }

    /// How much it is worth naming: how far out it is on axes that reach as
    /// far as `reach`, by the size of its dot.
    fn notable(&self, reach: (f64, f64)) -> f64 {
        let out = |moved: f64, reach: f64| (moved / reach).clamp(-1.0, 1.0);
        out(self.price, reach.0).hypot(out(self.interest, reach.1)) * self.worth.sqrt()
    }
}

/// Whether there is something to draw.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum Standing {
    /// The recorded markets are on their way.
    #[default]
    Loading,
    /// There are none, and why.
    Missing(Missing),
    Read,
}

/// Everything the quadrant draws and says.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Board {
    pub standing: Standing,
    pub window: Window,
    pub least: LeastOi,
    /// The dots, the largest first, so that none is hidden under a larger.
    pub spots: Vec<Spot>,
    /// How far each axis reaches either way: across, and up.
    pub reach: (f64, f64),
    /// When the recorder will have run for the window (Unix milliseconds),
    /// until it has.
    ready: Option<f64>,
    /// The exchanges with recorded markets of which none has both changes,
    /// and those with no recorded market, by name.
    without: Vec<String>,
    unrecorded: Vec<String>,
    /// How many markets that would be drawn have not both changes.
    lacking: usize,
}

/// How far an axis has to reach either way for all but the largest of
/// `changes`: their 98th percentile, by size.
pub(super) fn reach(changes: impl Iterator<Item = f64>) -> f64 {
    let mut sizes: Vec<f64> = changes.map(f64::abs).collect();
    sizes.sort_by(f64::total_cmp);
    let within = (sizes.len() as f64 * WITHIN).ceil() as usize;
    let last = within.checked_sub(1).and_then(|at| sizes.get(at));
    last.copied().unwrap_or(0.0).max(LEAST_REACH)
}

/// What a symbol is before its quote asset: `1000PEPE` of `1000PEPE/USDT`.
fn base(symbol: &str) -> &str {
    symbol.split('/').next().unwrap_or(symbol)
}

/// What the dots `named` of `spots` are called: by the base alone while no
/// other named one has it, else with the exchange, and with the whole symbol
/// where one exchange has two. With one exchange picked (`alone`) it is not
/// said.
fn call(spots: &mut [Spot], named: &[usize], alone: bool) {
    let with = |name: &str, spot: &Spot| {
        if alone {
            name.to_owned()
        } else {
            format!("{name} {}", exchanges::display_name(&spot.exchange))
        }
    };
    let name = |spot: &Spot, way: usize| match way {
        0 => base(&spot.symbol).to_owned(),
        1 => with(base(&spot.symbol), spot),
        _ => with(&spot.symbol, spot),
    };
    let mut left = named.to_vec();
    for way in 0..3 {
        let mut counts = HashMap::<String, usize>::new();
        for at in &left {
            *counts.entry(name(&spots[*at], way)).or_default() += 1;
        }
        left.retain(|at| {
            let called = name(&spots[*at], way);
            let taken = way < 2 && counts[&called] > 1;
            if !taken {
                spots[*at].name = Some(called);
            }
            taken
        });
    }
}

/// What the quadrant shows of `recorded` as of `now` (Unix milliseconds).
pub(super) fn board(recorded: &Recorded, wanted: &Wanted, now: f64) -> Board {
    let span = wanted.window.span();
    let moved = |market: &RecordedMarket| {
        let at = span as usize;
        market.price[at].zip(market.interest[at])
    };
    let among = |exchange: &str| {
        let picked = wanted.exchange.as_deref();
        picked.is_none_or(|picked| picked.eq_ignore_ascii_case(exchange))
    };
    // Of each exchange with recorded markets, whether one has both changes.
    let mut covered = HashMap::<&str, bool>::new();
    let mut spots = Vec::new();
    let mut lacking = 0;
    for market in recorded.markets.iter().filter(|m| among(&m.exchange)) {
        let moved = moved(market);
        *covered.entry(&market.exchange).or_default() |= moved.is_some();
        let own = wanted.own.contains(&market.market_id);
        let Some(worth) = market.oi_usd.filter(|worth| *worth > 0.0) else {
            continue;
        };
        if !own && worth < wanted.least.dollars() {
            continue;
        }
        let Some((price, interest)) = moved else {
            lacking += 1;
            continue;
        };
        spots.push(Spot {
            exchange: market.exchange.clone(),
            market_id: market.market_id.clone(),
            symbol: market.symbol.clone(),
            price,
            interest,
            worth,
            own,
            name: None,
        });
    }
    spots.sort_by(|a, b| b.worth.total_cmp(&a.worth));
    let reach = (
        reach(spots.iter().map(|spot| spot.price)),
        reach(spots.iter().map(|spot| spot.interest)),
    );

    let (mut named, mut others): (Vec<usize>, Vec<usize>) =
        (0..spots.len()).partition(|at| spots[*at].own);
    let notable = |at: &usize| spots[*at].notable(reach);
    others.sort_by(|a, b| notable(b).total_cmp(&notable(a)));
    named.extend(others.into_iter().take(NAMED));
    call(&mut spots, &named, wanted.exchange.is_some());

    let asked = wanted.served.iter().filter(|exchange| among(exchange));
    let (mut without, mut unrecorded) = (Vec::new(), Vec::new());
    for exchange in asked {
        let name = exchanges::display_name(exchange).to_owned();
        match covered.get(exchange.as_str()) {
            Some(true) => {}
            Some(false) => without.push(name),
            None => unrecorded.push(name),
        }
    }
    Board {
        standing: Standing::Read,
        window: wanted.window,
        least: wanted.least,
        spots,
        reach,
        ready: recorded.ready_at[span as usize].filter(|ready| now < *ready),
        without,
        unrecorded,
        lacking,
    }
}

impl Board {
    /// One with nothing to draw of what is `wanted`, as `standing` says.
    pub fn unread(standing: Standing, wanted: &Wanted) -> Self {
        Self {
            standing,
            window: wanted.window,
            least: wanted.least,
            ..Self::default()
        }
    }

    /// What the strip says of the markets that have no dot, with a time in
    /// `date`'s words.
    pub fn said(&self, date: impl Fn(f64) -> String) -> Option<String> {
        let window = self.window.id();
        let without = self.without.join(", ");
        let changes = match self.ready {
            Some(ready) if !self.without.is_empty() => Some(format!(
                "{window} changes from {} for {without}.",
                date(ready)
            )),
            Some(ready) if self.lacking > 0 => Some(format!(
                "{window} changes from {} for {} more {}.",
                date(ready),
                self.lacking,
                if self.lacking == 1 {
                    "market"
                } else {
                    "markets"
                }
            )),
            None if !self.without.is_empty() => {
                Some(format!("No {window} changes are recorded of {without}."))
            }
            _ => None,
        };
        let unrecorded = (!self.unrecorded.is_empty())
            .then(|| format!("Nothing is recorded of {}.", self.unrecorded.join(", ")));
        let said: Vec<String> = changes.into_iter().chain(unrecorded).collect();
        (!said.is_empty()).then(|| said.join(" "))
    }

    /// What the plot says in its middle while it has no dot.
    pub fn status(&self, date: impl Fn(f64) -> String) -> String {
        match &self.standing {
            Standing::Loading => "Loading the recorded markets…".to_owned(),
            Standing::Missing(missing) => missing.why(self.window.span(), date),
            Standing::Read => format!(
                "No market with at least {} of open interest has its {} changes.",
                self.least.label(),
                self.window.id()
            ),
        }
    }

    /// The dots of a layer, in order: the ones without a name lie under the
    /// ones with.
    fn layer(&self, named: bool) -> impl Iterator<Item = &Spot> {
        let spots = self.spots.iter();
        spots.filter(move |spot| spot.name.is_some() == named)
    }

    /// The market of the dot `hit`.
    fn at(&self, hit: &Hit) -> Option<&Spot> {
        self.layer(hit.layer == 1).nth(hit.item)
    }

    /// What it is to assistive tech: how many markets are in each corner.
    fn label(&self) -> String {
        let count = |quadrant: Quadrant| {
            let tag = Tag::Is(quadrant);
            let within = self.spots.iter().filter(|spot| spot.tag() == tag).count();
            format!("{within} {}", quadrant.label())
        };
        let corners = CORNERS.map(count).join(", ");
        format!("Positioning over {}: {corners}", self.window.id())
    }
}

/// The corners, clockwise from the top left one.
const CORNERS: [Quadrant; 4] = [
    Quadrant::ShortsOpening,
    Quadrant::LongsOpening,
    Quadrant::ShortsCovering,
    Quadrant::LongsClosing,
];

/// What a change is drawn in: rising, falling, or neither.
fn ink(moved: f64) -> Role {
    match Direction::of(moved) {
        Direction::Up => theme::POSITIVE,
        Direction::Down => theme::NEGATIVE,
        Direction::Flat => theme::TEXT_MUTED,
    }
}

/// The dots of `board`: an area by what is open, in the color of the way the
/// price went.
pub(super) fn figure(board: &Board) -> Figure {
    let most = board.spots.first().map_or(1.0, |spot| spot.worth);
    let axis = |name, reach: f64| Axis {
        name,
        scale: Scale::Linear,
        ends: Ends::Fixed(-reach, reach),
        written: format::signed_percent,
    };
    let dots = |named: bool| {
        let dot = |spot: &Spot| {
            let ink = ink(spot.price);
            Dot {
                x: spot.price,
                y: spot.interest,
                radius: (LARGEST * (spot.worth / most).sqrt()).max(SMALLEST),
                ink: if named { ink } else { ink.opacity(QUIET) },
                name: spot.name.clone(),
                tail: Vec::new(),
            }
        };
        Layer::Dots(board.layer(named).map(dot).collect())
    };
    Figure {
        across: axis("Price", board.reach.0),
        up: axis("OI in coins", board.reach.1),
        layers: vec![dots(false), dots(true)],
        markers: Vec::new(),
        corners: Some(CORNERS.map(Quadrant::label)),
        grid: true,
    }
}

/// What the box beside a dot says.
pub(super) fn read(board: &Board, hit: &Hit) -> Readout {
    let Some(spot) = board.at(hit) else {
        return Readout::default();
    };
    let window = board.window.id();
    let exchange = exchanges::display_name(&spot.exchange);
    let row = |name: String, value: String| (name, value, theme::TEXT_MUTED);
    Readout {
        title: format!("{} {exchange} · {}", spot.symbol, spot.tag().text()),
        rows: vec![
            row(
                format!("Price {window}"),
                format::signed_percent(spot.price),
            ),
            row(
                format!("OI {window}"),
                format::signed_percent(spot.interest),
            ),
            row("OI value".to_owned(), format::compact_usd(spot.worth)),
        ],
    }
}

/// The quadrant, under the strip that says what it lacks.
pub(super) fn quadrant_view(tracker: &Tracker, tab: &TabContext<OpenInterestSettings>) -> View {
    let (board, date) = (tracker.board, date_text());
    let drawn = computed(move || board.with(|board| Shared::new(figure(&board.0))));
    let (link, tab) = (tab.clone(), tab.clone());
    let finder = tracker.finder.clone();
    let market = Rc::new(move |hit: &Hit| {
        board.with(|board| {
            let spot = board.0.at(hit)?;
            finder.listed(&spot.exchange, &spot.market_id)
        })
    });
    let found = market.clone();
    let plot = XyPlot::new(drawn).view(XyLook {
        id: "open-interest-quadrant",
        head: 0.0,
        label: Box::new(move || board.with(|board| board.0.label())),
        status: computed(move || board.with(|board| board.0.status(date)).into()),
        aim: Aim::Nearest,
        read: Box::new(move |hit| board.with(|board| read(&board.0, hit))),
        press: Some(HitPress {
            offered: Box::new(move |hit| link.link_color().is_some() && found(hit).is_some()),
            press: Box::new(move |hit| {
                if let Some(market) = untracked(|| market(hit)) {
                    tab.link_market(&market);
                }
            }),
        }),
        zoom: false,
        edges: None,
    });
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .child(note(move || board.with(|board| board.0.said(date))))
        .child(plot)
}
