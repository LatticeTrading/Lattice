//! The Ethos Market's session ([`EthosMarketSession`]): the price history
//! of the market its settings name, its trades and holders ([`Lists`]),
//! Ethos's markets (which name the market and fill its picker), its plot, and what its picker has typed
//! in it (the widget's data, described in the parent module).

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{lists::Lists, settings::EthosMarketSettings};
use crate::{
    data::{
        SessionScope,
        ferris::{
            Candle, Ferris,
            ethos::{Market, MarketCandles, Markets},
        },
        net::Watch,
    },
    format,
    widgets::common::{
        Shared,
        ethos::{self, amount_text, level_label, price_text, score_text, whuf_text},
        figures::{NONE, Sign},
        plot::{self, Mode, Series, SeriesPlot},
        request::{self, Standing},
    },
};

/// What the plot says in its middle while it has no bar.
pub(super) const LOADING: &str = "Loading price history...";
pub(super) const UNAVAILABLE: &str = "Price history is unavailable.";
pub(super) const EMPTY: &str = "Ethos has no price history for this market.";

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
        let moved = plot::moved(bars);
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
    let amount = |name: &str, amount: Option<f64>| match (
        amount_text(amount, ethos::Unit::Whuf, rate),
        amount_text(amount, ethos::Unit::Usd, rate),
    ) {
        (None, _) => format!("{name} {NONE}"),
        (Some(whuf), None) => format!("{name} {whuf} WHUF"),
        (Some(whuf), Some(usd)) => format!("{name} {whuf} WHUF ({usd})"),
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
pub(super) struct MarketChoice {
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
pub(super) fn choices_of(list: &Markets, search: &str) -> Vec<MarketChoice> {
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
        .map(|market| MarketChoice {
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

/// A reply's bars as the series they are: plotted as they came, none
/// copied. No reply has none.
struct Bars(Option<Shared<MarketCandles>>);

impl AsRef<[Candle]> for Bars {
    fn as_ref(&self) -> &[Candle] {
        self.0.as_ref().map_or(&[], |reply| &reply.0.candles)
    }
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
    /// Its plot of the series, with the latest price and how far it moved.
    pub(super) plotted: SeriesPlot<Readout>,
    /// The market's trades and its holders, under the plot.
    pub(super) lists: Lists,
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
        let listing =
            computed(move || Standing::read(Some(listed), |list: &Markets| list.credit.stale));

        let lists = Lists::new(scope, &ferris, settings);

        let series = computed(move || {
            settings.with(|settings| (settings.market(), settings.interval(), settings.side()))
        });
        let feed = request::follow(scope, series, move |(market, interval, side)| {
            ferris.watch_ethos_candles(*market, *interval, *side)
        });
        let candles = computed(move || request::data_of(feed.get()).map(Shared));
        let standing =
            computed(move || Standing::read(feed.get(), |candles: &MarketCandles| candles.stale));
        let style = computed(move || settings.with(EthosMarketSettings::style));

        // New bars, another series or another style: the series is made
        // again.
        let plotted = SeriesPlot::new(scope, Mode::Signed, Readout::of(&[]), LOADING, move || {
            let reply = Bars(candles.get());
            let bars = reply.as_ref();
            Some(Series {
                key: series.get(),
                mode: style.get().mode(),
                // Green above what the series began at, red below.
                baseline: bars.first().map(|first| first.close),
                room: None,
                readout: Readout::of(bars),
                status: standing.with(|standing| {
                    standing.said(!bars.is_empty(), [LOADING, UNAVAILABLE, EMPTY])
                }),
                bars: Rc::new(reply),
            })
        });

        Self {
            markets,
            listing,
            standing,
            plotted,
            lists,
            picking: Picking {
                open: signal(false),
                text: signal(String::new()),
            },
            _markets: watch,
        }
    }
}
