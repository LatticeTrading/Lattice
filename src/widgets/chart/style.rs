//! How a candle chart draws its candles ([`Style`]), and the badge that
//! picks it.
//!
//! A style is a way of drawing the same candles, not other data: the
//! chart's indicators are computed from the venue's candles whatever the
//! style, its drawings stay on their times and prices, and the newest
//! price's line and the hovered bar's prices are the venue's. A tick chart
//! is a line already and has no style.
//!
//! - Candles: as the venue gives them.
//! - Heikin-Ashi: each candle averaged with the ones before it
//!   ([`heikin_ashi`]). The plot draws those bars and fits its prices to
//!   them, while everything it says of a bar stays the venue's
//!   ([`Plot::frame_with`](crate::widgets::common::plot::Plot::frame_with)).
//!   A Heikin-Ashi bar reaches at least as high and as low as its candle,
//!   so the venue's newest price is never off a plot that fits them.
//! - Hollow candles: a rising candle's body is an outline.
//! - Bars: a line from the high to the low, with a tick to its left at the
//!   open and one to its right at the close.
//! - Line, Area: a line through the closes, the area under it filled or
//!   not.
//!
//! All but Heikin-Ashi are a mode of the plot's
//! ([`Mode`]); Heikin-Ashi is candles of other bars ([`Redrawn`]), which
//! the session makes again when a bar changed, never for a pan or a zoom.
//! Zoomed out, the Heikin-Ashi bars are made from the venue's candles
//! first and merged into the plot's buckets afterwards: both are counted
//! from the series' first bar, so panning changes neither.
//!
//! Adding a style: its arm in each of [`Style`]'s methods, and either a
//! mode of the plot's or its bars in [`Redrawn::of`].
//!
//! The badge ([`badge`]) is the last beside the plot's header
//! ([`badges`]), right of fast mode's: it says the style in capitals and
//! opens the menu of them ([`choice_menu`]), as the timeframe's does. A
//! tick chart has none.

use std::cell::{Cell, Ref, RefCell};

use nsh_core::prelude::*;
use serde::{Serialize, Serializer};

use super::{ChartSettings, badges, settings::Interval};
use crate::{
    data::ferris::Candle,
    ui,
    widgets::{
        TabContext,
        common::{
            choice::{Choice, Offer, choice_menu},
            plot::Mode,
        },
    },
};

/// How a candle chart's candles are drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Style {
    #[default]
    Candles,
    HeikinAshi,
    Hollow,
    Bars,
    Line,
    Area,
}

impl Style {
    /// Every style, in the order the menu lists them.
    pub const ALL: [Self; 6] = [
        Self::Candles,
        Self::HeikinAshi,
        Self::Hollow,
        Self::Bars,
        Self::Line,
        Self::Area,
    ];

    /// What settings save for it.
    pub fn id(self) -> &'static str {
        match self {
            Self::Candles => "candles",
            Self::HeikinAshi => "heikin-ashi",
            Self::Hollow => "hollow",
            Self::Bars => "bars",
            Self::Line => "line",
            Self::Area => "area",
        }
    }

    /// Its name, as the menu lists it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Candles => "Candles",
            Self::HeikinAshi => "Heikin-Ashi",
            Self::Hollow => "Hollow candles",
            Self::Bars => "Bars",
            Self::Line => "Line",
            Self::Area => "Area",
        }
    }

    /// What the badge says while it is the chart's.
    fn word(self) -> &'static str {
        match self {
            Self::Candles => "CANDLES",
            Self::HeikinAshi => "HEIKIN-ASHI",
            Self::Hollow => "HOLLOW",
            Self::Bars => "BARS",
            Self::Line => "LINE",
            Self::Area => "AREA",
        }
    }

    /// The style a saved id names; none for one Lattice does not know.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|style| style.id() == id)
    }

    /// The plot's mode that draws it.
    pub fn mode(self) -> Mode {
        match self {
            Self::Candles | Self::HeikinAshi => Mode::Candles,
            Self::Hollow => Mode::Hollow,
            Self::Bars => Mode::Bars,
            Self::Line => Mode::Line,
            Self::Area => Mode::Area,
        }
    }
}

impl Serialize for Style {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.id())
    }
}

impl Choice for Style {
    const ALL: &'static [Self] = &Style::ALL;

    fn id(self) -> &'static str {
        Style::id(self)
    }

    fn label(self) -> &'static str {
        Style::label(self)
    }
}

/// `bars` as Heikin-Ashi draws them, in `drawn` (emptied first): a bar
/// closes at the mean of its candle's open, high, low and close and opens
/// at the mean of the bar before's open and close (the first at the mean
/// of its own candle's), and its high and low are the furthest of its
/// candle's and its own open and close. Times and volumes are the
/// candles'.
pub(super) fn heikin_ashi(bars: &[Candle], drawn: &mut Vec<Candle>) {
    drawn.clear();
    drawn.reserve(bars.len());
    // The bar before's open and close.
    let mut before: Option<(f64, f64)> = None;
    for bar in bars {
        let close = (bar.open + bar.high + bar.low + bar.close) / 4.0;
        let (opened, closed) = before.unwrap_or((bar.open, bar.close));
        let open = (opened + closed) / 2.0;
        before = Some((open, close));
        drawn.push(Candle {
            open,
            high: bar.high.max(open).max(close),
            low: bar.low.min(open).min(close),
            close,
            ..*bar
        });
    }
}

/// A chart's bars as its style draws them, for a style that draws other
/// bars than the venue's (Heikin-Ashi): kept between frames, and made
/// again only once a bar changed ([`Self::mark`]), in one pass over the
/// series, as its indicators are. (A feed does not say which bar changed,
/// and a bar depends on every one before it.)
pub(super) struct Redrawn {
    bars: RefCell<Vec<Candle>>,
    /// A bar changed since they were made, or they are not made.
    stale: Cell<bool>,
}

impl Default for Redrawn {
    fn default() -> Self {
        Self {
            bars: RefCell::default(),
            stale: Cell::new(true),
        }
    }
}

impl Redrawn {
    /// Says a bar changed since the bars were made.
    pub fn mark(&self) {
        self.stale.set(true);
    }

    /// `bars` as `style` draws them, a bar each; none for a style that
    /// draws the bars as they are, or for a tick chart (which has no
    /// style), and then it keeps nothing: what it kept is freed, even if a
    /// bar changed this frame.
    pub fn of(&self, style: Option<Style>, bars: &[Candle]) -> Option<Ref<'_, [Candle]>> {
        if style != Some(Style::HeikinAshi) {
            self.stale.set(true);
            *self.bars.borrow_mut() = Vec::new();
            return None;
        }
        if self.stale.replace(false) || self.bars.borrow().len() != bars.len() {
            heikin_ashi(bars, &mut self.bars.borrow_mut());
        }
        Some(Ref::map(self.bars.borrow(), Vec::as_slice))
    }

    /// How many bars it keeps.
    #[cfg(test)]
    pub fn kept(&self) -> usize {
        self.bars.borrow().len()
    }
}

/// The menu's narrowest: the styles' names are longer than a badge's menu
/// is wide.
const MENU_WIDTH: f32 = 128.0;

/// What the badge and the menu are named.
const NAME: &str = "Chart style";
/// The style as the menu picks it.
const STYLE: Offer<ChartSettings, Style> = Offer {
    name: NAME,
    choices: &Style::ALL,
    read: ChartSettings::style,
    write: ChartSettings::with_style,
};

/// How wide the badge is while it says `style`.
pub(super) fn badge_width(style: Style) -> f32 {
    badges::width(style.word().len(), 0.0)
}

/// The badge that says the style the chart in `tab` draws its candles in
/// and opens the menu of them, `left` points from the plot's view's left
/// edge; none on a tick chart.
pub(super) fn badge(tab: &TabContext<ChartSettings>, left: impl Fn() -> f32 + 'static) -> View {
    let saved = tab.settings;
    let style = computed(move || saved.with(ChartSettings::style));
    let ticks = move || saved.with(|settings| settings.interval() == Interval::Tick);
    let open = signal(false);
    let anchor = element_ref();
    let menu = choice_menu(tab, "chart-style", &STYLE, MENU_WIDTH, &anchor, open);
    badges::floating(left, move || badge_width(style.get()), open)
        .element_ref(&anchor)
        .label(move || format!("{NAME} {}", style.get().label()))
        .test_id("chart-style")
        .tooltip(ui::hint(|| NAME.to_owned()))
        .style_when(ticks, |s| s.hidden())
        .child(text(move || style.get().word().to_owned()).number_of_lines(1))
        .child(menu)
}
