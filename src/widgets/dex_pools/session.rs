//! The DEX Pools' session ([`DexPoolsSession`]): its watch, how it stands,
//! the price its pools are held against and the table its view shows (the
//! widget's data, described in the parent module).

use std::{cell::Cell, rc::Rc, time::Duration};

use nsh_core::{prelude::*, time::unix_ms};

use super::settings::{Column, DexPoolsSettings};
use crate::{
    data::{
        Markets, SessionScope, Shared,
        ferris::{
            Candle, Ferris, MarketSelection, Timeframe,
            dex_pools::{ASK_AGAIN, DexPools, Pool, PoolsOf, is_unmapped},
            universe::is_dollar,
        },
        markets::MarketId,
    },
    exchanges, format,
    widgets::common::{
        request::{self, Standing, Words},
        table::{self, Rows, Table, TableSettings, Tone, none},
    },
};

/// What is said of a server that has no pools.
pub(super) const UNAVAILABLE: &str = "DEX pools are not available from Lattice's server.";
/// The words the pools are warned of in.
const WORDS: Words = Words {
    last: "these are the last",
    kept: "showing them as they last came",
    ..Words::about("GeckoTerminal")
};
/// The candles whose newest close is the market's price.
const BARS: Timeframe = Timeframe::H1;
/// How long after its candle began a price is still the market's: the next
/// hour may have had no trade yet, and more is a market that stands still or
/// a feed that does.
const FRESH_SECONDS: f64 = 2.0 * 3_600.0;
/// How often the price is read as its candles change, at most: the pools'
/// prices beside it are minutes old.
const READ: Duration = Duration::from_millis(500);

/// The table's rows: the pools.
impl Rows for DexPools {
    type Row = Pool;

    fn rows(&self) -> &[Pool] {
        &self.pools
    }
}

/// What the pools' prices are held against.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Reference {
    /// The market's price, in dollars.
    Price(f64),
    /// It is quoted in something that is no dollar.
    Foreign,
    /// It has no price now.
    Unpriced,
}

impl Reference {
    /// How far `pool`, the price of one coin, is from it in basis points,
    /// when one of the market's is `multiplier` coins.
    pub fn gap(self, pool: Option<f64>, multiplier: Option<f64>) -> Option<f64> {
        let Self::Price(market) = self else {
            return None;
        };
        let bps = (pool? / (market / multiplier?) - 1.0) * 10_000.0;
        bps.is_finite().then_some(bps)
    }
}

/// The price of the newest of `bars` at `now` (Unix seconds), while it is
/// still the market's.
pub(super) fn price_of(bars: &[Candle], now: f64) -> Option<f64> {
    let bar = bars.last()?;
    (bar.close > 0.0 && now - bar.time < FRESH_SECONDS).then_some(bar.close)
}

/// A gap as its cell writes it: `+100 bps`, `-3.2 bps`; to a tenth below a
/// hundred.
pub(super) fn gap_text(bps: f64) -> String {
    let tenths = (bps * 10.0).round() / 10.0;
    if tenths == 0.0 {
        "0.0 bps".to_owned()
    } else if tenths.abs() < 100.0 {
        format!("{tenths:+.1} bps")
    } else {
        let sign = if bps < 0.0 { '-' } else { '+' };
        format!("{sign}{} bps", format::grouped(bps.abs(), 0))
    }
}

/// What `row`'s cell of `column` reads, its price held against `reference`,
/// of which one is `multiplier` coins.
pub(super) fn cell_of(
    row: &Pool,
    column: Column,
    reference: Reference,
    multiplier: Option<f64>,
) -> (String, Tone) {
    let named = |name: &Option<String>| {
        name.as_ref()
            .map_or_else(none, |name| (name.clone(), Tone::Muted))
    };
    let figure = |value: Option<f64>, write: fn(f64) -> String| {
        value.map_or_else(none, |value| (write(value), Tone::Plain))
    };
    match column {
        Column::Pair => (row.pair.clone(), Tone::Plain),
        Column::Dex => named(&row.dex),
        Column::Chain => named(&row.chain),
        Column::Liquidity => figure(row.liquidity, format::compact_usd),
        Column::Volume => figure(row.volume, format::compact_usd),
        Column::Price => figure(row.price, format::price_text),
        // No color: a gap is no gain.
        Column::Gap => figure(reference.gap(row.price, multiplier), gap_text),
    }
}

/// What there is to ask of the market the settings name.
#[derive(Clone, Debug, PartialEq)]
enum Wanted {
    Ask(PoolsOf),
    /// Its exchange's catalog, which has its id, is on its way.
    Awaited,
    /// The catalog did not come; it is asked for again.
    Failed,
    /// The catalog has no such market.
    Unlisted,
}

/// `Bybit BTC/USDT`.
pub(super) fn name(market: &MarketSelection) -> String {
    let exchange = exchanges::display_name(&market.exchange);
    format!("{exchange} {}", market.symbol)
}

/// A DEX Pools' session state.
pub(crate) struct DexPoolsSession {
    pub(super) market: Memo<MarketSelection>,
    /// What the prices are held against, followed while the widget shows.
    pub(super) reference: Signal<Reference>,
    pub(super) standing: Memo<Standing>,
    /// What is wrong, in a sentence; nothing while all is well.
    pub(super) trouble: Memo<Option<String>>,
    /// What there is to know besides: chains on their way, a coin with none.
    pub(super) note: Memo<Option<String>>,
    /// The pools, in the order the settings name, made again while the
    /// widget shows.
    pub(super) table: Signal<Shared<Table<DexPools>>>,
}

/// What is said while `pending` chains are still to come.
pub(super) fn waiting(pending: usize) -> Option<String> {
    match pending {
        0 => None,
        1 => Some("Loading 1 more chain…".to_owned()),
        more => Some(format!("Loading {more} more chains…")),
    }
}

impl DexPoolsSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        markets: &Markets,
        settings: Signal<DexPoolsSettings>,
    ) -> Self {
        let finder = markets.finder();
        let market = computed(move || settings.with(DexPoolsSettings::market));
        let least = computed(move || settings.with(|settings| settings.least().dollars()));
        let sorting = computed(move || settings.with(|s| (s.sort(), s.descending())));

        let wanted = computed(move || {
            market.with(|market| match finder.market_id(market) {
                MarketId::Known(market_id) => Wanted::Ask(PoolsOf {
                    symbol: market.base.clone(),
                    market_id,
                    least: least.get(),
                }),
                MarketId::Awaited => Wanted::Awaited,
                MarketId::Failed => Wanted::Failed,
                MarketId::Unlisted => Wanted::Unlisted,
            })
        });
        let asked = computed(move || match wanted.get() {
            Wanted::Ask(of) => Some(of),
            Wanted::Awaited | Wanted::Failed | Wanted::Unlisted => None,
        });
        let feed = {
            let ferris = ferris.clone();
            request::follow_some(scope, asked, move |of| ferris.watch_dex_pools(of))
        };
        // While chains are on their way it is asked again for the rest, a
        // while after each reply.
        {
            let ferris = ferris.clone();
            scope.while_visible(move || {
                let ferris = ferris.clone();
                effect(move || {
                    let more = feed.get().is_some_and(|state| {
                        state.with(|state| {
                            let data = state.data.as_deref();
                            !state.fetching && data.is_some_and(|data| !data.pending.is_empty())
                        })
                    });
                    let Some(of) = asked.get().filter(|_| more) else {
                        return;
                    };
                    let ferris = ferris.clone();
                    spawn(async move {
                        timer(ASK_AGAIN).await;
                        ferris.queries().refresh(&of.key());
                    });
                });
            });
        }

        let failure = move |is: fn(&crate::data::net::ApiError) -> bool| {
            feed.get()
                .is_some_and(|state| state.with(|state| state.error.as_ref().is_some_and(is)))
        };
        let standing = computed(move || match wanted.get() {
            Wanted::Ask(_) => Standing::read_or_missing(
                feed.get(),
                |pools: &DexPools| pools.credit.stale,
                |error| is_unmapped(error).then_some(Standing::Missing),
            ),
            Wanted::Awaited => Standing::Loading,
            Wanted::Failed | Wanted::Unlisted => Standing::Missing,
        });
        let trouble = computed(move || {
            let exchange =
                || market.with(|market| exchanges::display_name(&market.exchange).to_owned());
            match wanted.get() {
                Wanted::Awaited => None,
                Wanted::Failed => Some(format!("Could not load {}'s markets.", exchange())),
                Wanted::Unlisted => Some(format!(
                    "{} is not among the markets Lattice's server lists.",
                    market.with(name)
                )),
                Wanted::Ask(_) if failure(is_unmapped) => None,
                Wanted::Ask(_) if failure(request::unserved) => Some(UNAVAILABLE.to_owned()),
                Wanted::Ask(_) => standing.with(|standing| standing.warning(&WORDS, "pools")),
            }
        });
        let list = computed(move || request::data_of(feed.get()).map(Shared));
        let note = computed(move || {
            if failure(is_unmapped) {
                return Some(market.with(|market| format!("No pools mapped for {}.", market.base)));
            }
            waiting(list.with(|list| list.as_ref().map_or(0, |list| list.0.pending.len())))
        });

        let table = table::kept(
            scope,
            move || list.get().map(|list| list.0),
            move |list| {
                let (column, descending) = sorting.get();
                table::order_of(list, column, descending, |_| true)
            },
        );

        let reference = signal(Reference::Unpriced);
        scope.while_visible(move || {
            let ferris = ferris.clone();
            effect(move || {
                let market = market.get();
                if !is_dollar(&market.quote) {
                    reference.set(Reference::Foreign);
                    return;
                }
                reference.set(Reference::Unpriced);
                follow_price(&ferris, &market, reference);
            });
        });

        Self {
            market,
            reference,
            standing,
            trouble,
            note,
            table,
        }
    }
}

/// Keeps `reference` at the price of `market`, for as long as the owner this
/// is called under lives. Its candles are asked for with their history: the
/// stream alone says nothing of a market until its next trade.
fn follow_price(ferris: &Ferris, market: &MarketSelection, reference: Signal<Reference>) {
    // The candles changed since the price was read. The first change wakes
    // the effect below, which reads it a moment later, however many more
    // come before.
    let changed = Rc::new(Cell::new(false));
    let wake = signal(0_u64);
    let feed = {
        let (changed, wakes) = (changed.clone(), Cell::new(0_u64));
        untracked(|| {
            ferris.candles(market, BARS, move || {
                if !changed.replace(true) {
                    wakes.set(wakes.get().wrapping_add(1));
                    wake.try_set(wakes.get());
                }
            })
        })
    };
    let read = Rc::new(move || {
        changed.set(false);
        let now = unix_ms() / 1_000.0;
        let price = feed.with_candles(|bars| price_of(bars, now));
        reference.try_set(price.map_or(Reference::Unpriced, Reference::Price));
    });
    read();
    effect(move || {
        if wake.get() == 0 {
            return;
        }
        let read = read.clone();
        spawn(async move {
            timer(READ).await;
            read();
        });
    });
}
