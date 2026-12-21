//! The Ethos Market's session ([`EthosMarketSession`]): the price history
//! of the market its settings name, Ethos's markets (which name the
//! market and fill its picker), its plot, and what its picker has typed
//! in it (the widget's data, described in the parent module).

use std::{cell::RefCell, rc::Rc};

use nsh_core::prelude::*;

use super::settings::{EthosMarketSettings, Style};
use crate::{
    data::{
        SessionScope,
        ferris::{
            Candle, Ferris,
            ethos::{Interval, Market, MarketCandles, Markets, Side},
        },
        net::Watch,
    },
    format,
    widgets::common::{
        Shared,
        ethos::{self, Standing, amount_text, level_label, price_text, score_text, whuf_text},
        figures::{NONE, Sign},
        plot::{Mode, Plot, Viewport},
    },
};

/// The slots a plot with nothing to draw yet looks at.
const UNFITTED: f64 = 100.0;

/// What the plot says in its middle while it has no bar.
pub(super) const LOADING: &str = "Loading price history...";
pub(super) const UNAVAILABLE: &str = "Price history is unavailable.";
pub(super) const EMPTY: &str = "Ethos has no price history for this market.";

/// What the plot says in its middle of a history that stands as
/// `standing`, with no bar to plot; nothing once it has one.
pub(super) fn said(standing: &Standing, plotted: bool) -> &'static str {
    match standing {
        _ if plotted => "",
        Standing::Loading => LOADING,
        Standing::Failed(_) | Standing::Unknown => UNAVAILABLE,
        Standing::Ready | Standing::Stale | Standing::Behind(_) => EMPTY,
    }
}

/// How `style` draws the series: bars, or a line green above its baseline
/// and red below.
pub(super) fn mode_of(style: Style) -> Mode {
    match style {
        Style::Line => Mode::Signed,
        Style::Area => Mode::SignedArea,
        Style::Candles => Mode::Candles,
    }
}

/// How far back `bars` reach, in short: hours under two days (`36H`),
/// days from there (`14D`). Nothing for fewer than two bars.
pub(super) fn reach_of(bars: &[Candle]) -> String {
    let (Some(first), Some(last)) = (bars.first(), bars.last()) else {
        return String::new();
    };
    let hours = ((last.time - first.time) / 3600.0).round();
    match hours {
        hours if hours < 1.0 => String::new(),
        hours if hours < 48.0 => format!("{hours:.0}H"),
        hours => format!("{:.0}D", (hours / 24.0).round()),
    }
}

/// What the widget says of the series plotted, under its header.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Readout {
    /// The latest price (`0.4145`), the series' last close.
    pub price: String,
    /// How far back the series reaches (`14D`): what the change is named.
    pub reach: String,
    /// How far the price moved over the series (`+12.40%`).
    pub change: String,
    /// What colors [`Self::change`], by what shows of it.
    pub sign: Sign,
}

impl Readout {
    /// The readout of `bars`; dashes with nothing plotted, and no change
    /// from a series that began at nothing.
    pub fn of(bars: &[Candle]) -> Self {
        let moved = match (bars.first(), bars.last()) {
            (Some(first), Some(last)) if bars.len() > 1 && first.close > 0.0 => {
                Some((last.close - first.close) / first.close)
            }
            _ => None,
        };
        Self {
            price: bars
                .last()
                .map_or_else(|| NONE.to_owned(), |last| price_text(last.close)),
            reach: match reach_of(bars) {
                reach if reach.is_empty() => "Change".to_owned(),
                reach => reach,
            },
            change: moved.map_or_else(|| NONE.to_owned(), format::signed_percent),
            sign: moved.map_or(Sign::Flat, Sign::of_percent),
        }
    }
}

/// What the strip under the plot says of `market`: what was traded in it
/// over the day, what it holds, and its person's score and level; the
/// parts it has no figure for left out.
pub(super) fn market_line(market: &Market) -> String {
    let mut parts = Vec::new();
    if let Some(volume) = market.volume_24h {
        parts.push(format!("24h vol {} WHUF", whuf_text(volume)));
    }
    if let Some(backing) = market.backing {
        parts.push(format!("Backing {} WHUF", whuf_text(backing)));
    }
    if let Some(score) = market.score() {
        let level = market
            .subject
            .as_ref()
            .and_then(|subject| subject.level.as_deref())
            .map(|level| format!(" {}", level_label(level)))
            .unwrap_or_default();
        parts.push(format!("Score {}{level}", score_text(score)));
    }
    parts.join(" · ")
}

/// Everything the strip's tooltip says of `market`, a line each, amounts
/// in WHUF and, at `rate` dollars a WHUF, in dollars.
pub(super) fn market_detail(market: &Market, rate: Option<f64>) -> String {
    let amount = |name: &str, amount: Option<f64>| {
        let whuf = amount_text(amount, ethos::Unit::Whuf, rate);
        match amount_text(amount, ethos::Unit::Usd, rate) {
            _ if whuf == NONE => format!("{name} {NONE}"),
            usd if usd == NONE => format!("{name} {whuf} WHUF"),
            usd => format!("{name} {whuf} WHUF ({usd})"),
        }
    };
    let price = |name: &str, price: Option<f64>| {
        format!(
            "{name} {}",
            price.map_or_else(|| NONE.to_owned(), price_text)
        )
    };
    [
        price("Trust", market.trust_price),
        price("Distrust", market.distrust_price),
        amount("24h volume", market.volume_24h),
        amount("Total volume", market.volume_total),
        amount("Backing", market.backing),
    ]
    .join("\n")
}

/// One market the picker offers.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Choice {
    /// What picking it charts.
    pub id: u64,
    pub name: String,
    /// Its person's handle, beside their name.
    pub handle: String,
    /// What trust in them costs.
    pub trust: Option<f64>,
}

/// The markets of `list` that `search` names (every one, for none), the
/// most traded over the day first, as the list has them.
pub(super) fn choices_of(list: &Markets, search: &str) -> Vec<Choice> {
    let search = search.trim().to_lowercase();
    list.markets
        .iter()
        .filter(|market| {
            search.is_empty()
                || market
                    .subject
                    .as_ref()
                    .is_some_and(|subject| subject.matches(&search))
        })
        .map(|market| Choice {
            id: market.id,
            name: market.name(),
            handle: market
                .subject
                .as_ref()
                .and_then(|subject| subject.handle())
                .unwrap_or_default(),
            trust: market.trust_price,
        })
        .collect()
}

/// The picker's state, kept by the session so it is as it was left when
/// the widget's page shows again.
#[derive(Clone, Copy)]
pub(super) struct Picking {
    /// Whether the picker is open.
    pub open: Signal<bool>,
    /// What is typed in its search, which narrows the markets it lists
    /// (it asks for nothing: one reply holds every market).
    pub text: Signal<String>,
}

/// The series the plot last started over for, and how it stood then.
#[derive(Clone, PartialEq)]
struct Fitted {
    /// What was plotted: which market's, of which bars, on which side.
    series: (u64, Interval, Side),
    /// How many bars it had.
    bars: usize,
    /// How many times the user had moved the viewport.
    moves: u64,
}

/// An Ethos Market's session state: its market's price history, Ethos's
/// markets, its plot, and what its view says of the series plotted (the
/// history's watch lives in the effect `new` starts).
pub(crate) struct EthosMarketSession {
    /// Every market as they last came: what names the one charted and
    /// fills the picker.
    pub(super) markets: Memo<Option<Shared<Markets>>>,
    /// How the markets stand.
    pub(super) listing: Memo<Standing>,
    /// How the price history stands.
    pub(super) standing: Memo<Standing>,
    /// Its plot. Where it looks starts over, on the whole series, when
    /// another series is plotted, and follows the series as it grows until
    /// the user moves it.
    pub(super) plot: Rc<Plot>,
    /// The latest price and how far it moved, updated while it shows.
    pub(super) readout: Signal<Readout>,
    /// What the plot says in its middle while it has no bar.
    pub(super) status: Signal<&'static str>,
    /// The picker's state.
    pub(super) picking: Picking,
    /// The markets' watch, held while the widget is in the workspace.
    _markets: Watch<Markets>,
}

impl EthosMarketSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        settings: Signal<EthosMarketSettings>,
    ) -> Self {
        // Every market: one watch, shared by every widget showing them.
        let watch = scope.run(|| ferris.watch_ethos_markets());
        let listed = watch.state();
        let markets = computed(move || listed.with(|state| state.data.clone()).map(Shared));
        let listing = computed(move || {
            listed.with(|state| {
                Standing::of(
                    state.data.as_deref().map(|list| list.credit.stale),
                    state.error.as_ref(),
                )
            })
        });

        let series = computed(move || {
            settings.with(|settings| (settings.market(), settings.interval(), settings.side()))
        });
        let feed = ethos::follow(scope, series, move |(market, interval, side)| {
            ferris.watch_ethos_candles(*market, *interval, *side)
        });
        let candles = computed(move || {
            feed.get()
                .and_then(|state| state.with(|state| state.data.clone()))
                .map(Shared)
        });
        let standing = ethos::standing_of(feed, |candles: &MarketCandles| candles.stale);
        let style = computed(move || settings.with(EthosMarketSettings::style));

        let plot = Plot::new(Mode::Signed, UNFITTED);
        let readout = signal(Readout::of(&[]));
        let status = signal(LOADING);
        let fitted: Rc<RefCell<Option<Fitted>>> = Rc::default();
        {
            let plot = plot.clone();
            scope.while_visible(move || {
                // New bars, another series or another style: the plot
                // draws again.
                {
                    let plot = plot.clone();
                    effect(move || {
                        candles.with(|_| ());
                        standing.with(|_| ());
                        series.get();
                        style.get();
                        plot.mark();
                    });
                }
                let (drawn, fitted) = (plot.clone(), fitted.clone());
                plot.drive(move || {
                    let plot = &drawn;
                    let style = style.get_untracked();
                    let (candles, standing) = untracked(|| (candles.get(), standing.get()));
                    let bars: &[Candle] = candles
                        .as_ref()
                        .map_or(&[], |candles| candles.0.candles.as_slice());
                    // Another series starts over on the whole of it; the
                    // same one grown is followed until the user looks
                    // elsewhere.
                    let series = series.get_untracked();
                    let refit = match &*fitted.borrow() {
                        None => true,
                        Some(last) => {
                            last.series != series
                                || (last.bars != bars.len() && last.moves == plot.moves())
                        }
                    };
                    if refit {
                        *fitted.borrow_mut() = Some(Fitted {
                            series,
                            bars: bars.len(),
                            moves: plot.moves(),
                        });
                        plot.viewport
                            .set(Viewport::showing(bars.len().max(2) as f64));
                    }
                    let (held, scene) = plot.frame(bars, 0, mode_of(style));
                    // Green above what the series began at, red below.
                    let scene = scene.with_baseline(bars.first().map_or(0.0, |first| first.close));
                    batch(|| {
                        plot.show(held, scene);
                        readout.try_set(Readout::of(bars));
                        status.try_set(said(&standing, !bars.is_empty()));
                    });
                });
            });
        }

        Self {
            markets,
            listing,
            standing,
            plot,
            readout,
            status,
            picking: Picking {
                open: signal(false),
                text: signal(String::new()),
            },
            _markets: watch,
        }
    }
}
