//! The Market Data's session ([`MarketDataSession`]): what streams and
//! polls its market, and the figures its view shows (the widget's data,
//! described in the parent module).

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use nsh_core::{prelude::*, time::unix_ms};

use super::{
    details::Details,
    figures::{Discovery, Held, Quote, Stats, day_of, live_of, stats_of},
    settings::MarketDataSettings,
};
use crate::{
    data::{
        Prices, SessionScope,
        ferris::{
            CandleFeed, Capabilities, Ferris, MarketSelection, MarketStatsScope, MarketType,
            StatsFieldName, StatsSnapshot, Timeframe, Venue, stats_scopes, universe::FeedSnap,
        },
        markets::Markets,
        net::{QueryState, Watch},
        prices::PriceKind,
    },
    widgets::common::Keyed,
};

/// How often the figures are made again while shown: the 24 hours move on,
/// and a statistic turns stale without new data.
const TICK: Duration = Duration::from_secs(1);
/// The candles the price is streamed from, and the last 24 hours read
/// from where the statistics do not carry them.
const BARS: Timeframe = Timeframe::H1;

/// The market's hourly candles as the session holds them.
struct Leased {
    market: MarketSelection,
    /// Whether their history was asked for: the last 24 hours are read
    /// from them only then.
    history: bool,
    feed: CandleFeed,
}

/// One scope the session polls, and its query's state.
#[derive(Clone)]
pub(in crate::widgets) struct Feed {
    scope: Rc<MarketStatsScope>,
    state: ReadSignal<QueryState<StatsSnapshot>>,
}

impl PartialEq for Feed {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.scope, &other.scope) && self.state == other.state
    }
}

/// Whose statistics are polled: an exchange's, for one product.
pub(in crate::widgets) type Polled = (String, MarketType);

/// One shared statistics watch per scope, by query key, with the scope it
/// was made for.
type Watches = Rc<Keyed<String, (Rc<MarketStatsScope>, Watch<StatsSnapshot>)>>;

/// A Market Data widget's session state: what its view shows (its leases
/// and watches live in the effects `new` starts).
pub(crate) struct MarketDataSession {
    /// Held so the capabilities stay watched, and refreshed, for as long as
    /// the session lives.
    _discovery: Watch<Capabilities>,
    /// The market shown: its settings'.
    pub(super) market: Memo<MarketSelection>,
    /// The price block, updated while the widget is visible.
    pub(super) quote: Signal<Quote>,
    /// The statistics, updated while the widget is visible.
    pub(super) stats: Signal<Stats>,
    /// The contract's details, where the settings show any.
    pub(super) details: Details,
}

impl MarketDataSession {
    /// A session following `settings`, the session's copy of the tab's.
    pub(super) fn new(
        scope: SessionScope,
        ferris: Ferris,
        prices: Prices,
        markets: Markets,
        settings: Signal<MarketDataSettings>,
    ) -> Self {
        let market = computed(move || settings.with(MarketDataSettings::market));
        let details = Details::new(scope, ferris.clone(), markets, settings, market);
        let discovery = ferris.watch_capabilities();
        let found = discovery.state();

        // Something the price block reads changed since it was made. A feed
        // says so from its socket's callback; the block is made a frame
        // later, at most once a frame.
        let dirty = Rc::new(Cell::new(true));
        let wake = signal(0_u64);
        let mark: Rc<dyn Fn()> = {
            let (dirty, wakes) = (dirty.clone(), Cell::new(0_u64));
            Rc::new(move || {
                if !dirty.replace(true) {
                    wakes.set(wakes.get().wrapping_add(1));
                    wake.try_set(wakes.get());
                }
            })
        };

        // The statistics of the market's exchange, for its product.
        let feeds = signal(Vec::<Feed>::new());
        let polled =
            computed(move || market.with(|market| Some((market.exchange.clone(), market.kind))));
        // Whose scopes `feeds` lists; `None` until the capabilities said.
        let scoped = signal(None::<Polled>);
        let every = &StatsFieldName::ALL;
        follow_scopes(scope, ferris.clone(), found, polled, every, feeds, scoped);
        let discovery_state = computed(move || {
            found.with(|state| match (&state.data, &state.error) {
                (None, None) => Discovery::Loading,
                (None, Some(error)) => Discovery::Failed(error.message.clone()),
                // Known once the scopes listed are this market's: until
                // then nothing says what its statistics carry.
                _ if scoped.with(|scoped| *scoped != polled.get()) => Discovery::Loading,
                _ => Discovery::Known,
            })
        });

        // Whether a figure of the last 24 hours is not in the market's
        // statistics (an older backend, a venue that publishes none, a
        // member it never fills): the candles' history is asked for only
        // then. Followed whether the widget shows or not.
        let wants_history = computed(move || {
            let known = discovery_state.get();
            let snaps = snaps_of(feeds);
            market.with(|market| stats_of(market, &known, &snaps, unix_ms()).wants_candles())
        });

        // The market's hourly candles, leased for as long as it is the
        // market shown: a hidden widget keeps them, so showing it is
        // instant. The bar forming is the price, streamed; the bars before
        // it are asked for only when a figure is theirs to say, and then
        // kept for as long as the market is shown.
        let candles: Rc<RefCell<Option<Leased>>> = Rc::default();
        {
            let (candles, mark) = (candles.clone(), mark.clone());
            effect(move || {
                let market = market.get();
                let history = wants_history.get();
                untracked(|| {
                    let kept = candles.borrow().as_ref().is_some_and(|leased| {
                        leased.market == market && (leased.history || !history)
                    });
                    if kept {
                        return;
                    }
                    let changed = mark.clone();
                    // Leased before the old one goes.
                    let feed = if history {
                        ferris.candles(&market, BARS, move || changed())
                    } else {
                        ferris.live_candles(&market, BARS, move || changed())
                    };
                    let previous = candles.borrow_mut().replace(Leased {
                        market,
                        history,
                        feed,
                    });
                    drop(previous);
                });
                mark();
            });
        }

        let quote = signal(Quote::default());
        let stats = signal(
            market.with_untracked(|market| stats_of(market, &Discovery::Loading, &[], unix_ms())),
        );
        scope.while_visible(move || {
            // Bumped every second.
            let tick = signal(0_u64);

            // The price the exchange's own stream says, where the app has
            // one: followed while the widget shows.
            let heard: Rc<Cell<Option<f64>>> = Rc::default();
            {
                let (prices, heard, mark) = (prices.clone(), heard.clone(), mark.clone());
                effect(move || {
                    let market = market.get();
                    // Owned by this run: let go with another market, or the
                    // widget hidden.
                    heard.set(None);
                    let feed = untracked(|| {
                        let (heard, mark) = (heard.clone(), mark.clone());
                        let instrument = instrument(&market)?;
                        prices.follow(
                            Venue::of(&market.exchange).id,
                            instrument,
                            PriceKind::Live,
                            move |price| {
                                heard.set(price);
                                mark();
                            },
                        )
                    });
                    cleanup(move || drop(feed));
                    mark();
                });
            }

            // The statistics are made again when they arrive, and each
            // second: a value turns stale when its window passes.
            {
                let mark = mark.clone();
                effect(move || {
                    tick.get();
                    let now = unix_ms();
                    let snaps = snaps_of(feeds);
                    let known = discovery_state.get();
                    let next = market.with(|market| stats_of(market, &known, &snaps, now));
                    stats.set(next);
                    // The price block reads their last price, and moves on
                    // with the clock.
                    mark();
                });
            }

            let make: Rc<dyn Fn()> = {
                let (dirty, candles, heard) = (dirty.clone(), candles.clone(), heard.clone());
                Rc::new(move || {
                    dirty.set(false);
                    let now = unix_ms() / 1_000.0;
                    let held = candles
                        .borrow()
                        .as_ref()
                        .map_or_else(Held::default, |leased| held(leased, now));
                    let (last, day, trouble) = stats.with_untracked(|stats| {
                        (stats.last, stats.day.clone(), stats.trouble.clone())
                    });
                    let live = live_of(heard.get(), held.last, last);
                    let next = market.with_untracked(|market| {
                        Quote::of(market, live, &held, day.as_ref(), trouble.as_deref())
                    });
                    quote.try_set(next);
                })
            };
            make();
            {
                let dirty = dirty.clone();
                effect(move || {
                    wake.get();
                    if dirty.get() {
                        let (make, dirty) = (make.clone(), dirty.clone());
                        spawn(async move {
                            next_frame().await;
                            if dirty.get() {
                                make();
                            }
                        });
                    }
                });
            }
            spawn(async move {
                let mut ticks = 0_u64;
                loop {
                    timer(TICK).await;
                    ticks = ticks.wrapping_add(1);
                    tick.try_set(ticks);
                }
            });
        });

        Self {
            _discovery: discovery,
            market,
            quote,
            stats,
            details,
        }
    }
}

/// The feeds' statistics as they stand (tracked).
pub(in crate::widgets) fn snaps_of(feeds: Signal<Vec<Feed>>) -> Vec<FeedSnap> {
    feeds.with(|feeds| {
        feeds
            .iter()
            .map(|feed| {
                feed.state.with(|state| {
                    FeedSnap::new(feed.scope.clone(), state.data.clone(), state.error.clone())
                })
            })
            .collect()
    })
}

/// What `leased` holds as of `now` (Unix seconds): the newest bar's close,
/// and the last 24 hours where its history was asked for.
fn held(leased: &Leased, now: f64) -> Held {
    let feed = &leased.feed;
    let (day, last) = feed.with_candles(|bars| {
        (
            leased.history.then(|| day_of(bars, now)).flatten(),
            bars.last().map(|bar| bar.close),
        )
    });
    Held {
        day,
        last,
        loading: feed.loading(),
        history_failed: feed.history_failed(),
        failed: feed.failed(),
    }
}

/// What the app's own stream of `market`'s exchange calls it
/// ([`Prices`]): a perpetual of the exchange's own book goes by its asset
/// there, as its positions and orders do. Other markets (spot, dated,
/// another deployer's) are not followed that way: their candles price
/// them.
fn instrument(market: &MarketSelection) -> Option<&str> {
    let own_book = market.dex.as_deref().is_none_or(str::is_empty);
    (market.kind == MarketType::Perp && own_book && !market.base.is_empty())
        .then_some(market.base.as_str())
}

/// Keeps one statistics watch per scope of the exchange and product
/// `polled` names (none while it names nothing), and `feeds` listing them: a
/// scope no longer needed is let go (the shared query keeps its value for a while, so watching it
/// again soon is instant), and a kept scope keeps its watch and its data.
/// `fields` are asked for. Two widgets asking a scope for the same ones share
/// the request: every one is what the Market Screener and the search's ranking
/// ask.
/// `scoped` says whose scopes `feeds` lists. Runs under the session, so
/// the watches live as long as it does.
pub(in crate::widgets) fn follow_scopes(
    session: SessionScope,
    ferris: Ferris,
    discovery: ReadSignal<QueryState<Capabilities>>,
    polled: Memo<Option<Polled>>,
    fields: &'static [StatsFieldName],
    feeds: Signal<Vec<Feed>>,
    scoped: Signal<Option<Polled>>,
) {
    let watches: Watches = Rc::default();
    let followed: RefCell<Option<(Rc<Capabilities>, Option<Polled>)>> = RefCell::new(None);
    effect(move || {
        let Some(capabilities) = discovery.with(|state| state.data.clone()) else {
            return;
        };
        let wanted = polled.get();
        // The capabilities are refetched every few minutes; the same
        // document and the same market change nothing.
        let same = followed
            .borrow()
            .as_ref()
            .is_some_and(|(document, polled)| {
                Rc::ptr_eq(document, &capabilities) && *polled == wanted
            });
        if same {
            return;
        }
        *followed.borrow_mut() = Some((capabilities.clone(), wanted.clone()));
        untracked(|| {
            let scopes = wanted.iter().flat_map(|(exchange, kind)| {
                stats_scopes(&capabilities, &[kind.product()], fields)
                    .into_iter()
                    .filter(|scope| scope.exchange.eq_ignore_ascii_case(exchange))
            });
            // A kept scope keeps its watch unless its cadence changed (the
            // new watch is made before the old one goes, so the value stays
            // cached between them).
            watches.follow(
                scopes.map(|scope| (scope.key.clone(), Rc::new(scope))),
                |(held, _), scope| {
                    let same = held.capability.poll_interval == scope.capability.poll_interval;
                    if same {
                        *held = scope.clone();
                    }
                    same
                },
                |scope| {
                    let watch =
                        session.run(|| ferris.queries().watch(ferris.market_stats_query(scope)));
                    (scope.clone(), watch)
                },
            );
            feeds.set(watches.with(|held| {
                held.iter()
                    .map(|(_, (scope, watch))| Feed {
                        scope: scope.clone(),
                        state: watch.state(),
                    })
                    .collect()
            }));
            scoped.set(wanted.clone());
        });
    });
}
