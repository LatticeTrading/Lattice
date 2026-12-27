use std::{
    collections::HashMap,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use nsh_core::{
    platform::{Idiom, Os},
    prelude::*,
    time::Clock as EngineClock,
};
use nsh_engine::{EngineConfig, HttpBody, HttpRequest};
use nsh_testing::{Headless, MemoryStorage, StubNetwork, StubReply, StubResponse, StubRoute, WAIT};
use serde_json::{Map, Value, json};

use super::{
    board::{Board, Cell, FULL_CHANGE, Label, Tone, strength},
    change::{change, day_ago},
    settings::{Grouping, HeatmapSettings, Measure, PRODUCTS},
    view::place,
};
use crate::{
    data::{
        DataServices,
        ferris::{
            Candle, Capabilities, FerrisConfig, MarketSelection, Product, StatsFieldName,
            StatsSnapshot,
            sectors::Sectors,
            stats_scopes,
            universe::{FeedSnap, Universe},
        },
    },
    format, layout,
    link::LinkColor,
    shell::clock::Clock,
    storage::StoredWorkspace,
    widgets::{Category, WidgetKind, WidgetSettings, picker::Picker},
};

#[test]
fn the_registry_lists_the_heatmap_as_a_market_widget_that_sends_to_a_color() {
    let kind = WidgetKind::from_id("market-heatmap").expect("the heatmap is registered");
    assert_eq!(kind, WidgetKind::MarketHeatmap);
    assert_eq!(kind.title(), "Market Heatmap");
    assert_eq!(kind.category(), Category::Market);
    // Linked to the default color until told otherwise, and to any other.
    let settings = WidgetSettings::new(kind);
    assert_eq!(settings.link(), Some(Some(LinkColor::DEFAULT)));
    let red = settings.with_link(Some(LinkColor::Red)).unwrap();
    assert_eq!(red.link(), Some(Some(LinkColor::Red)));
    assert_eq!(red.with_link(None).unwrap().link(), Some(None));
    // It takes no market sent to its color: it shows an exchange's markets,
    // not one.
    assert_eq!(red.with_market(&MarketSelection::binance_btc_usdt()), None);
}

#[test]
fn settings_save_only_what_differs_and_read_leniently() {
    // Defaults save nothing, however they are written out.
    let defaults = HeatmapSettings::default();
    assert_eq!(serde_json::to_value(&defaults).unwrap(), json!({}));
    assert_eq!(
        (
            defaults.exchange(),
            defaults.product(),
            defaults.measure(),
            defaults.count(),
            defaults.link(),
        ),
        (
            "bybit",
            Product::Perp,
            Measure::Volume,
            20,
            Some(LinkColor::Blue)
        )
    );
    let written = json!({
        "exchange": "bybit", "product": "perp", "sizeBy": "volume", "count": 20,
        "linkColor": "blue",
    });
    assert_eq!(HeatmapSettings::from(written), defaults);
    // One saved before there were sectors opens ungrouped, and is saved as
    // it was.
    let before = json!({ "exchange": "binance", "count": 50 });
    let opened = HeatmapSettings::from(before.clone());
    assert_eq!(opened.grouping(), Grouping::None);
    assert_eq!(serde_json::to_value(&opened).unwrap(), before);
    assert_eq!(
        HeatmapSettings::from(json!({ "groupBy": "none" })),
        defaults
    );

    // Every member, under its saved name, and back.
    let saved = json!({
        "exchange": "binance", "product": "future", "sizeBy": "openInterest",
        "groupBy": "sector", "count": 50, "linkColor": "red",
    });
    let settings = HeatmapSettings::from(saved.clone());
    assert_eq!(
        (
            settings.exchange(),
            settings.product(),
            settings.measure(),
            settings.count(),
            settings.link(),
        ),
        (
            "binance",
            Product::Future,
            Measure::OpenInterest,
            50,
            Some(LinkColor::Red)
        )
    );
    assert_eq!(settings.grouping(), Grouping::Sector);
    assert_eq!(serde_json::to_value(&settings).unwrap(), saved);
    // Linked to no color is saved as the Chart saves it.
    let unlinked = defaults.clone().with_link(None);
    assert_eq!(
        serde_json::to_value(&unlinked).unwrap(),
        json!({ "linkColor": "" })
    );
    assert_eq!(
        HeatmapSettings::from(json!({ "linkColor": "" })).link(),
        None
    );

    // A member of the wrong type, or naming what is not offered, is its
    // default; an exchange's id is read whatever its case.
    let damaged = HeatmapSettings::from(json!({
        "exchange": 7, "product": "option", "sizeBy": "marketCap", "count": 33,
        "groupBy": "color", "linkColor": "teal",
    }));
    assert_eq!(damaged, defaults);
    assert_eq!(HeatmapSettings::from(json!("heatmap")), defaults);
    assert_eq!(
        HeatmapSettings::from(json!({ "exchange": " Hyperliquid " })).exchange(),
        "hyperliquid"
    );
    assert_eq!(
        defaults.clone().with_product(Product::Spot).product(),
        Product::Perp
    );
}

/// An hourly bar that opened `hour` hours after `from`, at `open`.
fn bar(from: f64, hour: f64, open: f64, close: f64) -> Candle {
    Candle {
        time: from + hour * 3_600.0,
        open,
        high: open.max(close),
        low: open.min(close),
        close,
        volume: None,
    }
}

#[test]
fn the_price_a_day_ago_is_the_nearest_edge_of_the_hour_that_held_it() {
    const FROM: f64 = 1_700_000_000.0;
    let at = |hours: f64| FROM + hours * 3_600.0;
    // Hour n opens at 100 + n and closes where the next opens.
    let bars: Vec<Candle> = (0..27)
        .map(|hour| {
            bar(
                FROM,
                f64::from(hour),
                100.0 + f64::from(hour),
                101.0 + f64::from(hour),
            )
        })
        .collect();
    // A quarter into the third hour: its open is nearer. Three quarters
    // in: its close is. On the hour: that hour's open.
    assert_eq!(day_ago(&bars, at(26.25)), Some(102.0));
    assert_eq!(day_ago(&bars, at(26.75)), Some(103.0));
    assert_eq!(day_ago(&bars, at(27.0)), Some(103.0));
    // No bar began a day before: a market listed since, or no bars at all.
    assert_eq!(day_ago(&bars, at(23.5)), None);
    assert_eq!(day_ago(&[], at(26.0)), None);
    // A market that did not trade in that hour has no bar for it: what it
    // last traded at before is what it was worth.
    let gapped: Vec<Candle> = bars
        .iter()
        .copied()
        .filter(|bar| bar.time < at(2.0) || bar.time >= at(4.0))
        .collect();
    assert_eq!(day_ago(&gapped, at(27.5)), Some(102.0));
    // A price that is none is not one to measure from.
    assert_eq!(day_ago(&[bar(FROM, 0.0, 0.0, 0.0)], at(24.1)), None);

    assert_eq!(change(105.0, 100.0), Some(0.05));
    assert_eq!(change(90.0, 100.0), Some(-0.1));
    assert_eq!(change(0.0, 100.0), None);
    assert_eq!(change(100.0, 0.0), None);
}

/// A catalog's row for a market, and the id its statistics share.
fn catalog_row(exchange: &str, base: &str, quote: &str, kind: &str) -> Value {
    json!({
        "exchange": exchange,
        "symbol": format!("{base}/{quote}"),
        "base": base,
        "quote": quote,
        "type": kind,
        "active": true,
        "marketId": format!("{exchange}:{kind}:{base}{quote}"),
        "exchangeMarketId": format!("{base}{quote}"),
        "category": if kind == "spot" { Value::Null } else { json!("linear") },
        "settle": if kind == "spot" { Value::Null } else { json!(quote) },
        "info": { "exchangeSymbol": format!("{base}{quote}") },
    })
}

/// A market's selection, as the catalog lists it.
fn selection(exchange: &str, base: &str) -> MarketSelection {
    MarketSelection::from_catalog(&catalog_row(exchange, base, "USDT", "perp"), exchange)
        .expect("a catalog row with a symbol")
}

/// What a stubbed exchange supports: catalogs, hourly candles, and
/// statistics of its perpetuals' and futures' prices, volume and open
/// interest.
fn stub_exchange(id: &str) -> Value {
    let every = json!({ "state": "supported", "supportedProducts": ["perp", "spot", "future"] });
    let fields = json!({
        "lastPrice": { "state": "supported" },
        "volume24h": { "state": "supported" },
        "openInterest": { "state": "supported" },
    });
    json!({
        "exchange": id,
        "features": { "fetchMarkets": every, "fetchOhlcv": every },
        "marketStats": {
            "state": "supported",
            "scope": { "exchange": id, "params": {} },
            "fields": { "perp": fields, "future": fields },
            "pollIntervalMs": 5000,
            "staleAfterMs": 60000,
        },
    })
}

/// Bybit, Binance, and KuCoin without open interest.
fn capabilities() -> Value {
    let mut kucoin = stub_exchange("kucoin");
    for product in ["perp", "future"] {
        kucoin["marketStats"]["fields"][product]["openInterest"]["state"] = json!("unsupported");
    }
    json!({ "exchanges": [stub_exchange("bybit"), stub_exchange("binance"), kucoin] })
}

/// A market's statistics: its last price, and its volume and open interest
/// where it has them, received at `received`.
fn stub_stats(
    row: Value,
    last: &str,
    volume: Option<f64>,
    interest: Value,
    received: f64,
) -> Value {
    let (base, quote) = (row["base"].clone(), row["quote"].clone());
    let field = |value: Value| json!({ "state": "available", "value": value, "receivedTimestamp": received });
    let mut fields = Map::new();
    fields.insert(
        "lastPrice".to_owned(),
        field(json!({ "amount": last, "baseAsset": base, "quoteAsset": quote })),
    );
    if let Some(volume) = volume {
        fields.insert(
            "volume24h".to_owned(),
            field(json!({ "quoteVolume": volume })),
        );
    }
    if !interest.is_null() {
        fields.insert("openInterest".to_owned(), field(interest));
    }
    let mut market = row;
    market["fields"] = Value::Object(fields);
    market
}

/// The stubbed statistics of one of `exchange`'s scopes, by its request's
/// `params`: four linear perpetuals and one linear future, and nothing
/// inverse. Where Bybit's SOL has no open interest, Binance's is not read
/// yet; KuCoin's have none.
fn stub_snapshot(exchange: &str, params: &Value, received: f64) -> Value {
    let inverse = params["category"] == "inverse";
    let mut markets = match params["type"].as_str() {
        Some("perp") if !inverse => vec![
            // The value of what is open, as the venue reports it.
            stub_stats(
                catalog_row(exchange, "BTC", "USDT", "perp"),
                "60000",
                Some(5e9),
                json!({ "openInterestValue": 2e9 }),
                received,
            ),
            // An amount alone: worth what the market trades at.
            stub_stats(
                catalog_row(exchange, "ETH", "USDT", "perp"),
                "3000",
                Some(2e9),
                json!({ "openInterestAmount": 500_000.0 }),
                received,
            ),
            // No open interest.
            stub_stats(
                catalog_row(exchange, "SOL", "USDT", "perp"),
                "100",
                Some(5e8),
                Value::Null,
                received,
            ),
            // No volume.
            stub_stats(
                catalog_row(exchange, "DOGE", "USDT", "perp"),
                "0.1",
                None,
                json!({ "openInterestValue": 1e8 }),
                received,
            ),
        ],
        Some("future") if !inverse => vec![stub_stats(
            catalog_row(exchange, "BTC", "USDT", "future"),
            "61000",
            Some(1e8),
            json!({ "openInterestValue": 4e7 }),
            received,
        )],
        _ => Vec::new(),
    };
    for market in &mut markets {
        let base = market["base"].clone();
        let fields = market["fields"].as_object_mut().expect("its fields");
        if exchange == "kucoin" {
            fields.remove("openInterest");
        } else if exchange == "binance" && base == "SOL" {
            let unread = json!({ "state": "unavailable", "value": null, "reason": "not-read-yet" });
            fields.insert("openInterest".to_owned(), unread);
        }
    }
    json!({
        "timestamp": received,
        "coverage": { "returnedMarkets": markets.len(), "enumerationComplete": true },
        "markets": markets,
    })
}

/// The universe of `exchange`'s scopes of `product`, as the session
/// builds it.
fn universe(exchange: &str, product: Product) -> Universe {
    const AT: f64 = 1_700_000_000_000.0;
    let capabilities: Capabilities = serde_json::from_value(capabilities()).unwrap();
    let feeds = stats_scopes(&capabilities, &PRODUCTS, &StatsFieldName::ALL)
        .into_iter()
        .filter(|scope| scope.exchange == exchange && scope.partition.product == product)
        .map(|scope| {
            let params = Value::Object(scope.params.clone());
            let snapshot: StatsSnapshot =
                serde_json::from_value(stub_snapshot(exchange, &params, AT)).unwrap();
            FeedSnap::new(Rc::new(scope), Some(Rc::new(snapshot)), None)
        })
        .collect();
    Universe::build(feeds, AT + 1_000.0)
}

fn names(board: &Board) -> Vec<&str> {
    board.cells.iter().map(|cell| &*cell.name).collect()
}

#[test]
fn a_board_ranks_the_markets_that_have_the_measure_and_counts_the_rest() {
    let (listed, was) = (HashMap::new(), HashMap::new());
    let bybit = universe("bybit", Product::Perp);

    // By volume, in US dollars: the market without one is left out and
    // counted, not drawn as nothing.
    let board = Board::project(&bybit, Measure::Volume, 10, &listed, &was);
    assert_eq!(names(&board), ["BTC", "ETH", "SOL"]);
    assert_eq!((board.listed, board.left_out), (4, 1));
    assert_eq!((board.sized_by, board.unserved), (Measure::Volume, false));
    let weights: Vec<f64> = board.cells.iter().map(|cell| cell.weight).collect();
    assert_eq!(weights, [5e9, 2e9, 5e8]);
    assert_eq!(board.cells[0].figure(Measure::Volume), "$5.000B");
    assert_eq!(board.cells[0].price_text(), "60000.0");
    // The most that are asked for, the largest first.
    let top = Board::project(&bybit, Measure::Volume, 2, &listed, &was);
    assert_eq!(names(&top), ["BTC", "ETH"]);
    assert_eq!((top.listed, top.left_out), (4, 1));

    // By open interest: the value reported, or the amount at the market's
    // own price; the market with neither is the one left out.
    let board = Board::project(&bybit, Measure::OpenInterest, 10, &listed, &was);
    assert_eq!(names(&board), ["BTC", "ETH", "DOGE"]);
    let weights: Vec<f64> = board.cells.iter().map(|cell| cell.weight).collect();
    assert_eq!(weights, [2e9, 1.5e9, 1e8]);
    assert_eq!((board.left_out, board.unserved), (1, false));
    assert_eq!(board.awaited, 0);
    assert_eq!(board.cells[2].figure(Measure::Volume), "—");

    // Binance's is read market by market: the one not read yet is left out
    // and counted as on its way, while it is what the map is sized by.
    let binance = universe("binance", Product::Perp);
    let board = Board::project(&binance, Measure::OpenInterest, 10, &listed, &was);
    assert_eq!(names(&board), ["BTC", "ETH", "DOGE"]);
    assert_eq!((board.left_out, board.awaited), (1, 1));
    let asked = Board::project(&binance, Measure::Volume, 10, &listed, &was);
    assert_eq!(asked.awaited, 0);

    // An exchange that publishes none is sized by volume and says it is,
    // and shows no open interest.
    let kucoin = universe("kucoin", Product::Perp);
    let board = Board::project(&kucoin, Measure::OpenInterest, 10, &listed, &was);
    assert_eq!((board.sized_by, board.unserved), (Measure::Volume, true));
    assert_eq!(names(&board), ["BTC", "ETH", "SOL"]);
    assert!(board.cells.iter().all(|cell| cell.interest.is_none()));
    let asked = Board::project(&kucoin, Measure::Volume, 10, &listed, &was);
    assert!(!asked.unserved);

    // A future settled in its quote asset is sized by its quote volume.
    let futures = universe("bybit", Product::Future);
    let board = Board::project(&futures, Measure::Volume, 10, &listed, &was);
    assert_eq!(names(&board), ["BTC"]);
    assert_eq!(board.cells[0].weight, 1e8);
    assert_eq!(&*board.cells[0].tags, "FUTURE");

    // Nothing polled yet: nothing to show, and nothing called unserved.
    let empty = Board::project(&Universe::empty(), Measure::OpenInterest, 10, &listed, &was);
    assert!(empty.cells.is_empty() && !empty.unserved && !empty.answered);
}

#[test]
fn a_cell_is_colored_by_its_change_and_named_by_the_catalog() {
    let bybit = universe("bybit", Product::Perp);
    let id = |base: &str| -> Rc<str> { format!("bybit:perp:{base}USDT").into() };
    // BTC was 50,000 and is 60,000; ETH was a hundredth above 3,000; SOL
    // is where it was; nothing is known of DOGE's day.
    let was: HashMap<Rc<str>, f64> = [
        (id("BTC"), 50_000.0),
        (id("ETH"), 3_000.0 / 0.99),
        (id("SOL"), 100.0),
    ]
    .into();
    // The catalog lists BTC alone so far.
    let listed: HashMap<String, Rc<MarketSelection>> =
        [(id("BTC").to_string(), Rc::new(selection("bybit", "BTC")))].into();
    let board = Board::project(&bybit, Measure::OpenInterest, 10, &listed, &was);
    let cell = |name: &str| -> &Cell {
        board
            .cells
            .iter()
            .find(|cell| &*cell.name == name)
            .unwrap_or_else(|| panic!("no {name}"))
    };

    let btc = cell("BTC");
    assert_eq!(
        (btc.change_text().as_str(), btc.tone()),
        ("+20.00%", Tone::Up)
    );
    assert_eq!(btc.strength(), 1.0);
    assert_eq!((&*btc.symbol, &*btc.tags), ("BTC/USDT", "PERP USDT-M"));
    let eth = cell("ETH");
    assert_eq!(
        (eth.change_text().as_str(), eth.tone()),
        ("-1.00%", Tone::Down)
    );
    assert!((eth.strength() - 0.1_f64.sqrt()).abs() < 1e-6);
    // Not listed yet: named by its product, and no request can name it.
    assert_eq!(&*eth.tags, "PERP");
    let doge = cell("DOGE");
    assert_eq!(
        (doge.change_text().as_str(), doge.tone()),
        ("—", Tone::Unknown)
    );
    assert_eq!(doge.strength(), 0.0);
    let wanted = board.wanted();
    assert_eq!(wanted.len(), 1);
    assert_eq!(&*wanted[0].id, "bybit:perp:BTCUSDT");

    // A market where it was is flat, and so is one that moved less than
    // shows.
    let by_volume = Board::project(&bybit, Measure::Volume, 10, &listed, &was);
    let sol = by_volume
        .cells
        .iter()
        .find(|cell| &*cell.name == "SOL")
        .unwrap();
    assert_eq!(
        (sol.change_text().as_str(), sol.tone()),
        ("0.00%", Tone::Flat)
    );
    let mut barely = sol.clone();
    barely.change = Some(-0.00004);
    assert_eq!(barely.tone(), Tone::Flat);

    // The color is full at a full change either way, and rises fastest
    // near nothing.
    assert_eq!(strength(FULL_CHANGE), 1.0);
    assert_eq!(strength(-3.0 * FULL_CHANGE), 1.0);
    assert_eq!(strength(0.0), 0.0);
    assert_eq!(strength(f64::NAN), 0.0);
    assert!(strength(0.01) > 0.3 && strength(0.01) < strength(0.03));
}

#[test]
fn a_tile_writes_the_most_that_fits_whole() {
    // `BTC` and `+20.00%`.
    let fit = |width: f64, height: f64| Label::fit(width, height, 3, 7);
    assert_eq!(fit(200.0, 100.0), Label::Large);
    // The larger change is 50.4 points wide and the two lines 33.75 high,
    // each with 4 points of room either side.
    assert_eq!(fit(59.0, 42.0), Label::Large);
    assert_eq!(fit(58.0, 42.0), Label::Both);
    assert_eq!(fit(59.0, 41.5), Label::Both);
    // The smaller pair: 42 by 28.35.
    assert_eq!(fit(50.5, 36.5), Label::Both);
    assert_eq!(fit(49.5, 36.5), Label::Name);
    assert_eq!(fit(200.0, 36.0), Label::Name);
    // The name alone: 18 by 13.5.
    assert_eq!(fit(26.5, 22.0), Label::Name);
    assert_eq!(fit(25.5, 22.0), Label::None);
    assert_eq!(fit(26.5, 21.0), Label::None);
    // A longer name needs a wider tile: it is never cut.
    assert_eq!(Label::fit(26.5, 22.0, 8, 7), Label::None);
    assert_eq!(Label::fit(56.5, 22.0, 8, 7), Label::Name);
    assert!(Label::Large.both() && Label::Both.both() && !Label::Name.both());
}

#[test]
fn placed_tiles_cover_the_map_and_a_point_past_its_far_edges() {
    let bybit = universe("bybit", Product::Perp);
    let board = Board::project(
        &bybit,
        Measure::Volume,
        10,
        &HashMap::new(),
        &HashMap::new(),
    );
    let map = place(&board, 600.0, 400.0);
    assert!(map.titles.is_empty());
    let tiles = map.tiles;
    assert_eq!(tiles.len(), 3);
    // Whole points, from the map's corner to a point past its far edges,
    // where the tiles' own lines fall.
    let area: f32 = tiles.iter().map(|tile| tile.width * tile.height).sum();
    assert_eq!(area, 601.0 * 401.0);
    for tile in &tiles {
        for edge in [tile.left, tile.top, tile.width, tile.height] {
            assert_eq!(edge, edge.round());
        }
        assert!(tile.left >= 0.0 && tile.top >= 0.0);
        assert!(tile.left + tile.width <= 601.0 && tile.top + tile.height <= 401.0);
    }
    // In proportion to the volumes, to the point they are rounded to.
    let share = tiles[0].width * tiles[0].height / area;
    assert!((share - 5.0 / 7.5).abs() < 0.01, "{share}");
    // The largest first, at the corner, with room for its name and change.
    assert_eq!((tiles[0].left, tiles[0].top), (0.0, 0.0));
    assert_eq!(tiles[0].label, Label::Large);
    // No room, no tiles.
    assert!(place(&board, 0.0, 400.0).tiles.is_empty());
    assert!(place(&board, 600.0, 0.5).tiles.is_empty());
}

/// Ferris's reply about `exchange`'s sectors: BTC and SOL are in Layer 1,
/// DOGE in AI, and ETH in none.
fn stub_sectors(exchange: &str) -> Value {
    let id = |base: &str| format!("{exchange}:perp:{base}USDT");
    json!({
        "exchange": exchange,
        "listVersion": 1,
        "fetchedAt": RECEIVED,
        "stale": false,
        "sectors": [
            { "id": "layer1", "name": "Layer 1" },
            { "id": "ai", "name": "AI" },
            { "id": "stocks", "name": "Stocks" },
        ],
        "markets": { id("BTC"): "layer1", id("SOL"): "layer1", id("DOGE"): "ai" },
    })
}

#[test]
fn a_group_holds_a_sectors_markets_and_its_change_counts_each_by_its_size() {
    let bybit = universe("bybit", Product::Perp);
    let id = |base: &str| -> Rc<str> { format!("bybit:perp:{base}USDT").into() };
    // BTC rose by a fifth; SOL fell by a tenth; nothing is known of ETH's
    // day.
    let was = [(id("BTC"), 50_000.0), (id("SOL"), 100.0 / 0.9)].into();
    let mut board = Board::project(&bybit, Measure::Volume, 10, &HashMap::new(), &was);
    let ungrouped = names(&board).join(" ");
    board.group(&Sectors::read(&stub_sectors("bybit")).unwrap());
    // The same markets in the same order, whatever they are grouped by.
    assert_eq!(names(&board).join(" "), ungrouped);
    let [first, other] = board.groups.as_slice() else {
        panic!("{:?}", board.groups);
    };
    // BTC at 5B and SOL at 0.5B: (5 × 20% − 0.5 × 10%) / 5.5.
    assert_eq!(
        (&*first.name, first.cells.as_slice()),
        ("Layer 1", &[0, 2][..])
    );
    assert_eq!((first.weight, first.unmeasured), (5.5e9, 0));
    assert_eq!(first.change_text(), "+17.27%");
    assert_eq!(
        first.said(Measure::Volume),
        "Layer 1: 2 markets shown, $5.500B 24h volume together. +17.27% in 24 hours, each \
         market counted by its size."
    );
    // A market in no sector is in Other, and one whose change is not known
    // counts as none: not as one that did not move.
    assert_eq!((&*other.name, other.cells.as_slice()), ("Other", &[1][..]));
    assert_eq!((other.change, other.unmeasured), (None, 1));
    assert_eq!(other.change_text(), "—");
    assert_eq!(board.cells[1].tags_text(), "PERP · Other");

    // Beside others it is left out of the sum, and said to be.
    let mut board = Board::project(&bybit, Measure::Volume, 10, &HashMap::new(), &was);
    let together = json!({
        "sectors": [{ "id": "all", "name": "All" }],
        "markets": {
            "bybit:perp:BTCUSDT": "all", "bybit:perp:ETHUSDT": "all", "bybit:perp:SOLUSDT": "all",
        },
    });
    board.group(&Sectors::read(&together).unwrap());
    assert_eq!(board.groups.len(), 1);
    assert_eq!(board.groups[0].change_text(), "+17.27%");
    assert!(
        board.groups[0]
            .said(Measure::Volume)
            .ends_with("by its size; 1 without a change left out.")
    );
}

#[test]
fn grouped_tiles_and_their_titles_fill_the_map_without_overlap() {
    // Fifty markets of very different sizes, in five sectors.
    let one = Board::project(
        &universe("bybit", Product::Perp),
        Measure::Volume,
        1,
        &HashMap::new(),
        &HashMap::new(),
    );
    let cells: Vec<Cell> = (0..50_u32)
        .map(|at| Cell {
            id: format!("m{at}").into(),
            weight: 1e10 / f64::from(1 + at * at),
            ..one.cells[0].clone()
        })
        .collect();
    let sectors = ["Layer 1", "DeFi", "AI", "Stocks"];
    let markets: Map<String, Value> = (0..50)
        .filter_map(|at| Some((format!("m{at}"), json!(sectors.get(at * 7 % 5)?))))
        .collect();
    let reply = json!({
        "sectors": sectors.map(|name| json!({ "id": name, "name": name })),
        "markets": markets,
    });
    let mut board = Board {
        cells,
        ..Board::default()
    };
    board.group(&Sectors::read(&reply).unwrap());
    assert_eq!(board.groups.len(), 5);

    let mut titled = Vec::new();
    for (width, height) in [
        (1280.0, 720.0),
        (600.0, 400.0),
        (320.0, 900.0),
        (900.0, 90.0),
        (60.0, 50.0),
    ] {
        let map = place(&board, width, height);
        assert_eq!(map.tiles.len(), 50);
        let boxes: Vec<[f32; 4]> = map
            .tiles
            .iter()
            .map(|tile| [tile.left, tile.top, tile.width, tile.height])
            .chain(
                map.titles
                    .iter()
                    .map(|title| [title.left, title.top, title.width, 16.0]),
            )
            .collect();
        let covered: f32 = boxes.iter().map(|[_, _, wide, high]| wide * high).sum();
        assert_eq!(
            covered,
            (width + 1.0) * (height + 1.0),
            "{width} by {height}"
        );
        for (at, one) in boxes.iter().enumerate() {
            assert!(one[0] >= 0.0 && one[0] + one[2] <= width + 1.0, "{one:?}");
            assert!(one[1] >= 0.0 && one[1] + one[3] <= height + 1.0, "{one:?}");
            for edge in one {
                assert_eq!(*edge, edge.round());
            }
            for other in &boxes[at + 1..] {
                let across = (one[0] + one[2]).min(other[0] + other[2]) - one[0].max(other[0]);
                let down = (one[1] + one[3]).min(other[1] + other[3]) - one[1].max(other[1]);
                assert!(across <= 0.0 || down <= 0.0, "{one:?} over {other:?}");
            }
        }
        // Every tile of a titled sector is under its title.
        for title in &map.titles {
            for tile in title.group.cells.iter().map(|&at| &map.tiles[at]) {
                if tile.width * tile.height > 0.0 {
                    assert!(tile.left >= title.left && tile.top >= title.top + 16.0);
                    assert!(tile.left + tile.width <= title.left + title.width);
                }
            }
        }
        titled.push(map.titles.len());
    }
    // A block too small for its title does without.
    assert_eq!(titled[0], 5);
    assert_eq!(titled[4], 0);
}

/// A Ferris no test reaches: its HTTP is the test's stub network, and
/// nothing listens where its socket would connect.
const FERRIS: &str = "https://ferris.test";

/// A workspace of one widget of each of `kinds`, as new, with its data
/// services as the shell provides them.
fn workspace_of(kinds: &[WidgetKind]) -> View {
    let services = DataServices::provide_with(FerrisConfig {
        http_base: FERRIS.to_owned(),
        ws_url: "ws://127.0.0.1:9/v1/ws".to_owned(),
        ..FerrisConfig::production()
    });
    provide_context(Clock::restore());
    let mut workspace = StoredWorkspace::default();
    layout::normalize(&mut workspace);
    for kind in kinds {
        layout::spawn(&mut workspace, *kind);
    }
    let workspace = signal(workspace);
    let picker = Picker::new();
    services
        .sessions
        .follow(move || layout::widget_ids(&workspace.get()));
    view()
        .size_full()
        .flex_col()
        .child(layout::workspace(workspace, picker))
        .child(picker.view(workspace))
}

/// A workspace of one Market Heatmap.
#[component]
fn Harness() -> impl IntoElement {
    workspace_of(&[WidgetKind::MarketHeatmap])
}

/// A Market Heatmap beside the two other widgets that poll every field of
/// a scope: a Market Data and a Market Screener.
#[component]
fn SideBySide() -> impl IntoElement {
    workspace_of(&[
        WidgetKind::MarketHeatmap,
        WidgetKind::MarketData,
        WidgetKind::MarketScreener,
    ])
}

/// A request's JSON body.
fn body(request: &HttpRequest) -> Value {
    match &request.body {
        HttpBody::Bytes(bytes) => serde_json::from_slice(bytes).unwrap_or_default(),
        _ => Value::Null,
    }
}

/// Answers the stubbed Ferris's `POST`s: catalogs, statistics received
/// five seconds ago, and hourly candles at what each market traded at a
/// day ago (BTC 50,000, ETH a hundredth above 3,000, the rest 100).
fn stub_ferris(request: HttpRequest, reply: StubReply) {
    let asked = body(&request);
    let exchange = asked["exchange"].as_str().unwrap_or_default();
    let answer = if request.url.ends_with("/v1/fetchMarkets") {
        json!(["BTC", "ETH", "SOL", "DOGE"].map(|base| catalog_row(exchange, base, "USDT", "perp")))
    } else if request.url.ends_with("/v1/fetchMarketStats") {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |since| since.as_secs_f64() * 1000.0);
        stub_snapshot(exchange, &asked["params"], now - 5_000.0)
    } else if request.url.ends_with("/v1/fetchOHLCV") {
        let symbol = asked["symbol"].as_str().unwrap_or_default();
        let price = if symbol.starts_with("BTC") {
            50_000.0
        } else if symbol.starts_with("ETH") {
            3_000.0 / 0.99
        } else {
            100.0
        };
        let (since, until) = (
            asked["since"].as_f64().unwrap_or_default(),
            asked["until"].as_f64().unwrap_or_default(),
        );
        let hour = 3_600_000.0;
        let first = (since / hour).floor() * hour;
        let bars: Vec<Value> = (0..)
            .map(|at| first + f64::from(at) * hour)
            .take_while(|time| *time <= until)
            .map(|time| json!([time, price, price, price, price, 1.0]))
            .collect();
        json!(bars)
    } else {
        json!([])
    };
    let mut response = StubResponse::default();
    response.status = 200;
    response.body = serde_json::to_vec(&answer).expect("the answer is JSON");
    reply.send(response);
}

/// Where a view with a test id is laid out: its left, top, width and
/// height.
fn bounds(app: &Headless, test_id: &str) -> [f32; 4] {
    let node = app
        .screen()
        .layout_nodes()
        .into_iter()
        .find(|node| node.test_id.as_deref() == Some(test_id))
        .unwrap_or_else(|| panic!("no view `{test_id}`"));
    let bounds = node.bounds;
    [
        bounds.origin.x.0,
        bounds.origin.y.0,
        bounds.size.width.0,
        bounds.size.height.0,
    ]
}

#[test]
fn the_map_shows_an_exchanges_markets_and_reads_out_the_tile_pointed_at() {
    let mut discovered = StubResponse::default();
    discovered.status = 200;
    discovered.body = serde_json::to_vec(&capabilities()).expect("the capabilities are JSON");
    let network = Arc::new(StubNetwork::new([
        (
            format!("GET {FERRIS}/v1/capabilities"),
            StubRoute::Response(discovered),
        ),
        (
            format!("POST {FERRIS}/v1/*"),
            StubRoute::Handler(Arc::new(stub_ferris)),
        ),
    ]));
    let asked = {
        let network = network.clone();
        move |endpoint: &str| -> Vec<Value> {
            let requests = network.requests().into_iter();
            requests
                .filter(|request| request.url.ends_with(endpoint))
                .map(|request| body(&request))
                .collect()
        }
    };
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.viewport = Size::new(px(1280.0), px(800.0));
    config.storage = Some(MemoryStorage::new([]));
    config.network = Some(network.clone());
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    let mut app = Headless::start(config).unwrap();

    // Bybit's perpetuals by volume, each with its day's change once its
    // hours have answered; the market without a volume is left out.
    app.wait_for("+20.00%").unwrap();
    app.wait_for("-1.00%").unwrap();
    app.wait_for("0.00%").unwrap();
    for shown in ["BTC", "ETH", "SOL"] {
        assert!(app.shows(shown), "{shown}");
    }
    assert!(!app.shows("DOGE"));
    assert!(app.shows("Bybit · Perpetuals · 3 of 4 by 24h volume (1 without)"));
    assert!(app.shows("-10.00%") && app.shows("+10.00%"));
    // The statistics are the screener's requests (every field it asks
    // for), of Bybit's perpetuals alone; the hours are asked once a market
    // shown, of the day and three hours more.
    let polled = asked("/v1/fetchMarketStats");
    assert!(!polled.is_empty());
    assert!(
        polled
            .iter()
            .all(|body| body["exchange"] == "bybit" && body["params"]["type"] == "perp"),
        "{polled:?}"
    );
    let hours = asked("/v1/fetchOHLCV");
    assert_eq!(hours.len(), 3, "{hours:?}");
    for body in &hours {
        assert_eq!(body["timeframe"], "1h");
        let span = body["until"].as_f64().unwrap() - body["since"].as_f64().unwrap();
        assert_eq!(span, 27.0 * 3_600_000.0);
    }

    // The tiles fill the map under the strip, and a point past its far
    // edges; none overlaps another; each is as large as its market trades.
    let [strip, map] = ["market-heatmap-strip", "market-heatmap-map"].map(|id| bounds(&app, id));
    assert_eq!(strip[3], 29.0);
    assert_eq!(map[1], strip[1] + strip[3]);
    let tiles = [0, 1, 2].map(|at| bounds(&app, &format!("market-heatmap-tile-{at}")));
    let covered: f32 = tiles.iter().map(|tile| tile[2] * tile[3]).sum();
    let (wide, high) = (map[2].floor() + 1.0, map[3].floor() + 1.0);
    assert_eq!(covered, wide * high, "{tiles:?} in {map:?}");
    for (at, tile) in tiles.iter().enumerate() {
        assert!(tile[0] >= map[0] && tile[1] >= map[1], "{tile:?}");
        assert!(tile[0] + tile[2] <= map[0] + wide && tile[1] + tile[3] <= map[1] + high);
        for other in &tiles[at + 1..] {
            let across = (tile[0] + tile[2]).min(other[0] + other[2]) - tile[0].max(other[0]);
            let down = (tile[1] + tile[3]).min(other[1] + other[3]) - tile[1].max(other[1]);
            assert!(across <= 0.0 || down <= 0.0, "{tile:?} over {other:?}");
        }
    }
    let shares = tiles.map(|tile| tile[2] * tile[3] / covered);
    for (share, volume) in shares.iter().zip([5.0, 2.0, 0.5]) {
        assert!((share - volume / 7.5).abs() < 0.01, "{shares:?}");
    }

    // Pointing at a tile reads its market out in the strip, in place of
    // what the map is of.
    app.hover("id:market-heatmap-tile-1").unwrap();
    app.wait_for("ETH/USDT").unwrap();
    assert!(app.shows("PERP USDT-M"));
    for shown in ["3000.00", "-1.00%", "$2.000B", "$1.500B"] {
        app.wait_for(&format!("id:market-heatmap-strip >> text:{shown}"))
            .unwrap();
    }
    app.wait_for_gone("id:market-heatmap-summary", WAIT)
        .unwrap();
    app.wait_for(
        "label:ETH/USDT PERP USDT-M, -1.00% in 24 hours, volume $2.000B, open interest $1.500B",
    )
    .unwrap();
    // A press does too, for a screen without a pointer.
    app.press("id:market-heatmap-tile-0").unwrap();
    app.wait_for("BTC/USDT").unwrap();
    app.wait_for("id:market-heatmap-strip >> text:60000.0")
        .unwrap();
    app.wait_for("id:market-heatmap-strip >> text:+20.00%")
        .unwrap();
    // Off the map, the strip says what the map is of again.
    app.hover("id:market-heatmap-strip").unwrap();
    app.wait_for("id:market-heatmap-summary").unwrap();
    assert!(!app.shows("BTC/USDT"));

    // The settings: by open interest the market without one goes and the
    // one without a volume comes.
    app.press("Widget settings").unwrap();
    app.wait_for("id:market-heatmap-settings").unwrap();
    for row in ["Link Color", "Exchange", "Product", "Size By", "Markets"] {
        assert!(app.shows(row), "{row}");
    }
    app.press("id:market-heatmap-settings >> label:Size By")
        .unwrap();
    app.press("role:option[Open interest]").unwrap();
    app.wait_for("DOGE").unwrap();
    app.wait_for("Bybit · Perpetuals · 3 of 4 by open interest (1 without)")
        .unwrap();
    assert!(!app.shows("SOL"));

    // Binance's too, but for the market not read yet, which is on its way.
    app.press("id:market-heatmap-settings >> label:Exchange")
        .unwrap();
    app.press("role:option[Binance]").unwrap();
    app.wait_for("Binance · Perpetuals · 3 of 4 by open interest (1 without)")
        .unwrap();
    assert!(app.shows(
        "The open interest of 1 of 4 markets is not read yet: it comes in the first minutes, the \
         largest markets first."
    ));

    // KuCoin publishes none: its map is sized by volume, and says so.
    app.press("id:market-heatmap-settings >> label:Exchange")
        .unwrap();
    app.press("role:option[KuCoin]").unwrap();
    app.wait_for("KuCoin · Perpetuals · 3 of 4 by 24h volume (1 without)")
        .unwrap();
    assert!(app.shows(
        "KuCoin does not publish open interest for its perpetuals: the tiles are sized by 24h \
         volume."
    ));
    assert!(app.shows("SOL") && !app.shows("DOGE"));

    // Fewer markets, the largest first.
    app.press("id:market-heatmap-settings >> label:Markets")
        .unwrap();
    app.press("role:option[Top 10]").unwrap();
    app.wait_for("Top 10").unwrap();
    app.press("label:Close Market Heatmap settings").unwrap();
    app.wait_for_gone("id:market-heatmap-settings", WAIT)
        .unwrap();

    // A narrow pane keeps the strip on one line: the color scale goes.
    app.wait_for("id:market-heatmap-scale").unwrap();
    app.set_viewport(Size::new(px(360.0), px(500.0))).unwrap();
    app.wait_for_gone("id:market-heatmap-scale", WAIT).unwrap();
    let strip = bounds(&app, "market-heatmap-strip");
    assert_eq!(strip[3], 29.0);
}

#[test]
fn a_map_is_grouped_once_its_settings_say_so_and_says_when_it_cannot_be() {
    let mut discovered = StubResponse::default();
    discovered.status = 200;
    discovered.body = serde_json::to_vec(&capabilities()).expect("the capabilities are JSON");
    let mut sectors = StubResponse::default();
    sectors.status = 200;
    sectors.body = serde_json::to_vec(&stub_sectors("bybit")).expect("the sectors are JSON");
    // An older Ferris does not know the route.
    let mut unknown = StubResponse::default();
    unknown.status = 404;
    let network = Arc::new(StubNetwork::new([
        (
            format!("GET {FERRIS}/v1/capabilities"),
            StubRoute::Response(discovered),
        ),
        (
            format!("GET {FERRIS}/v1/sectors?exchange=bybit"),
            StubRoute::Response(sectors),
        ),
        (
            format!("GET {FERRIS}/v1/sectors?exchange=binance"),
            StubRoute::Response(unknown),
        ),
        (
            format!("POST {FERRIS}/v1/*"),
            StubRoute::Handler(Arc::new(stub_ferris)),
        ),
    ]));
    let asked = {
        let network = network.clone();
        move || {
            let requests = network.requests().into_iter();
            requests
                .filter(|request| request.url.contains("/v1/sectors"))
                .count()
        }
    };
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.viewport = Size::new(px(1280.0), px(800.0));
    config.storage = Some(MemoryStorage::new([]));
    config.network = Some(network);
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    let mut app = Headless::start(config).unwrap();

    // As new it is not grouped, and asks for no sectors.
    app.wait_for("+20.00%").unwrap();
    assert_eq!(asked(), 0);
    assert!(!app.shows("Layer 1"));

    // Grouped: Layer 1 holds BTC and SOL under its title, ETH is in Other.
    app.press("Widget settings").unwrap();
    app.wait_for("id:market-heatmap-settings").unwrap();
    app.press("id:market-heatmap-settings >> label:Group By")
        .unwrap();
    app.press("role:option[Sector]").unwrap();
    app.wait_for("Layer 1").unwrap();
    app.wait_for("Other").unwrap();
    // (5B × 20% + 0.5B × 0%) / 5.5B.
    app.wait_for("id:market-heatmap-sector-0 >> text:+18.18%")
        .unwrap();
    assert_eq!(asked(), 1);
    let title = bounds(&app, "market-heatmap-sector-0");
    let [btc, eth, sol] = [0, 1, 2].map(|at| bounds(&app, &format!("market-heatmap-tile-{at}")));
    assert_eq!(title[3], 16.0);
    for tile in [btc, sol] {
        assert!(tile[1] >= title[1] + 16.0 && tile[0] + tile[2] <= title[0] + title[2]);
    }
    assert!(eth[0] >= title[0] + title[2] || eth[1] >= btc[1] + btc[3]);
    app.press("label:Close Market Heatmap settings").unwrap();
    app.wait_for_gone("id:market-heatmap-settings", WAIT)
        .unwrap();
    // The readout names the sector.
    app.hover("id:market-heatmap-tile-1").unwrap();
    app.wait_for("PERP USDT-M · OTHER").unwrap();

    // An exchange whose sectors the server does not have: the same markets,
    // ungrouped, and why.
    app.press("Widget settings").unwrap();
    app.wait_for("id:market-heatmap-settings").unwrap();
    app.press("id:market-heatmap-settings >> label:Exchange")
        .unwrap();
    app.press("role:option[Binance]").unwrap();
    app.wait_for(
        "Sectors could not be loaded: this server does not serve them yet. The map is not grouped.",
    )
    .unwrap();
    app.wait_for("id:market-heatmap-tile-0").unwrap();
    assert!(!app.shows("Layer 1"));

    // Ungrouped again, nothing is said of sectors.
    app.press("id:market-heatmap-settings >> label:Group By")
        .unwrap();
    app.press("role:option[None]").unwrap();
    app.wait_for_gone(
        "Sectors could not be loaded: this server does not serve them yet. The map is not grouped.",
        WAIT,
    )
    .unwrap();
}

/// When the stubbed statistics of the tests below were received.
const RECEIVED: f64 = 1_700_000_000_000.0;

/// A statistics field available with `value`, received at `received`.
fn available(value: Value, received: f64) -> Value {
    json!({ "state": "available", "value": value, "receivedTimestamp": received })
}

/// A 24h price change with the members given, the rest null.
fn day_value(percent: Option<f64>, open: Option<f64>, range: Option<(f64, f64)>) -> Value {
    json!({
        "changePercent": percent,
        "highPrice": range.map(|(_, high)| high),
        "lowPrice": range.map(|(low, _)| low),
        "openPrice": open,
        "previousClosePrice": null,
    })
}

/// The stubbed exchanges, their statistics carrying a 24h price change
/// and a mark price too, as a backend from 2026-12-10 on advertises them.
fn day_capabilities() -> Value {
    let mut exchanges = vec![stub_exchange("bybit"), stub_exchange("binance")];
    for exchange in &mut exchanges {
        for product in ["perp", "future"] {
            for field in ["priceChange24h", "markPrice"] {
                exchange["marketStats"]["fields"][product][field] = json!({ "state": "supported" });
            }
        }
    }
    json!({ "exchanges": exchanges })
}

/// What each stubbed market's statistics say of its last 24 hours, by its
/// base asset, received at `received`: BTC the venue's own percentage, ETH
/// the day's opening price alone (and a mark price a twentieth above it,
/// while it last traded half as high again), SOL nothing the venue fills,
/// and DOGE nothing right now.
fn day_fields(base: &str, received: f64) -> Value {
    match base {
        "BTC" => json!({ "priceChange24h": available(
            day_value(Some(5.0), Some(57_142.9), Some((57_000.0, 61_000.0))),
            received,
        ) }),
        "ETH" => json!({
            "priceChange24h": available(day_value(None, Some(2_000.0), None), received),
            "markPrice": available(
                json!({ "amount": "2100", "baseAsset": "ETH", "quoteAsset": "USDT" }),
                received,
            ),
        }),
        "SOL" => json!({ "priceChange24h": available(day_value(None, None, None), received) }),
        _ => json!({ "priceChange24h": {
            "state": "unavailable", "value": null, "reason": "missing-upstream-row",
        } }),
    }
}

/// `snapshot` with each market's fields of [`day_fields`] added.
fn with_day(mut snapshot: Value, received: f64) -> Value {
    for market in snapshot["markets"].as_array_mut().into_iter().flatten() {
        let base = market["base"].as_str().unwrap_or_default().to_owned();
        let fields = day_fields(&base, received);
        for (name, field) in fields.as_object().into_iter().flatten() {
            market["fields"][name] = field.clone();
        }
    }
    snapshot
}

/// The universe of Bybit's perpetuals with their 24h price changes,
/// evaluated `after` milliseconds after they were received.
fn day_universe(after: f64) -> Universe {
    let capabilities: Capabilities = serde_json::from_value(day_capabilities()).unwrap();
    let feeds = stats_scopes(&capabilities, &PRODUCTS, &StatsFieldName::ALL)
        .into_iter()
        .filter(|scope| scope.exchange == "bybit" && scope.partition.product == Product::Perp)
        .map(|scope| {
            assert!(scope.fields.contains(&StatsFieldName::PriceChange24h));
            let params = Value::Object(scope.params.clone());
            let snapshot = with_day(stub_snapshot("bybit", &params, RECEIVED), RECEIVED);
            let snapshot: StatsSnapshot = serde_json::from_value(snapshot).unwrap();
            FeedSnap::new(Rc::new(scope), Some(Rc::new(snapshot)), None)
        })
        .collect();
    Universe::build(feeds, RECEIVED + after)
}

#[test]
fn a_cell_is_colored_by_its_statistics_where_they_carry_a_change() {
    let id = |base: &str| -> Rc<str> { format!("bybit:perp:{base}USDT").into() };
    let listed: HashMap<String, Rc<MarketSelection>> = ["BTC", "ETH", "SOL", "DOGE"]
        .map(|base| (id(base).to_string(), Rc::new(selection("bybit", base))))
        .into();
    let find = |board: &Board, name: &str| -> Cell {
        let found = board.cells.iter().find(|cell| &*cell.name == name);
        found.unwrap_or_else(|| panic!("no {name}")).clone()
    };
    // Candles that would say otherwise, were they asked: SOL's alone are.
    let was: HashMap<Rc<str>, f64> = [(id("BTC"), 1.0), (id("ETH"), 1.0), (id("SOL"), 80.0)].into();

    let fresh = day_universe(1_000.0);
    let board = Board::project(&fresh, Measure::Volume, 10, &listed, &was);
    // The venue's own percentage, whatever the last price is of the open.
    let btc = find(&board, "BTC");
    assert_eq!(
        (
            btc.change_text().as_str(),
            btc.tone(),
            btc.hours,
            &btc.unread
        ),
        ("+5.00%", Tone::Up, false, &None)
    );
    // The day's open alone: the mark price against it, not the last price.
    let eth = find(&board, "ETH");
    assert_eq!(
        (eth.change_text().as_str(), eth.hours, &eth.unread),
        ("+5.00%", false, &None)
    );
    // A member the venue does not fill is the candles' to say: the one
    // market whose hours are asked for.
    let sol = find(&board, "SOL");
    assert_eq!((sol.change_text().as_str(), sol.hours), ("+25.00%", true));
    let wanted = board.wanted();
    assert_eq!(wanted.len(), 1, "{wanted:?}");
    assert_eq!(&*wanted[0].id, "bybit:perp:SOLUSDT");
    assert_eq!(board.uncolored, None);
    let unasked = Board::project(&fresh, Measure::Volume, 10, &listed, &HashMap::new());
    assert_eq!(find(&unasked, "SOL").tone(), Tone::Unknown);

    // A change the venue has none of right now is absent with its reason,
    // never nothing moved, and no candles are asked for in its place.
    let by_interest = Board::project(&fresh, Measure::OpenInterest, 10, &listed, &was);
    let doge = find(&by_interest, "DOGE");
    assert_eq!(
        (doge.change, doge.tone(), doge.hours),
        (None, Tone::Unknown, false)
    );
    let why = doge.unread.as_deref().expect("why it has no change");
    assert!(why.contains("missing-upstream-row"), "{why}");
    assert_eq!(
        by_interest.uncolored,
        Some((1, doge.unread.clone().unwrap()))
    );
    assert!(by_interest.wanted().is_empty());

    // Statistics past their freshness window: what the venue filled is
    // absent and says since when; what it never fills is the candles' as
    // before.
    let old = day_universe(61_000.0);
    let board = Board::project(&old, Measure::Volume, 10, &listed, &was);
    for name in ["BTC", "ETH"] {
        let cell = find(&board, name);
        assert_eq!((cell.change, cell.hours), (None, false), "{name}");
        let why = cell.unread.as_deref().expect("why it has no change");
        assert!(why.contains("not been refreshed since"), "{why}");
    }
    assert_eq!(board.uncolored.as_ref().map(|(count, _)| *count), Some(2));
    assert_eq!(find(&board, "SOL").change_text(), "+25.00%");
    assert_eq!(board.wanted().len(), 1);
}

/// [`stub_ferris`], its statistics carrying each market's last 24 hours
/// ([`day_fields`]).
fn stub_ferris_with_day(request: HttpRequest, reply: StubReply) {
    if !request.url.ends_with("/v1/fetchMarketStats") {
        return stub_ferris(request, reply);
    }
    let asked = body(&request);
    let exchange = asked["exchange"].as_str().unwrap_or_default();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |since| since.as_secs_f64() * 1000.0);
    let received = now - 5_000.0;
    let answer = with_day(
        stub_snapshot(exchange, &asked["params"], received),
        received,
    );
    let mut response = StubResponse::default();
    response.status = 200;
    response.body = serde_json::to_vec(&answer).expect("the answer is JSON");
    reply.send(response);
}

#[test]
fn a_map_of_an_exchange_whose_statistics_carry_the_change_asks_for_no_candles() {
    let mut discovered = StubResponse::default();
    discovered.status = 200;
    discovered.body = serde_json::to_vec(&day_capabilities()).expect("the capabilities are JSON");
    let network = Arc::new(StubNetwork::new([
        (
            format!("GET {FERRIS}/v1/capabilities"),
            StubRoute::Response(discovered),
        ),
        (
            format!("POST {FERRIS}/v1/*"),
            StubRoute::Handler(Arc::new(stub_ferris_with_day)),
        ),
    ]));
    let asked = {
        let network = network.clone();
        move |endpoint: &str| -> Vec<Value> {
            let requests = network.requests().into_iter();
            requests
                .filter(|request| request.url.ends_with(endpoint))
                .map(|request| body(&request))
                .collect()
        }
    };
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<SideBySide>());
    config.viewport = Size::new(px(1280.0), px(800.0));
    config.storage = Some(MemoryStorage::new([]));
    config.network = Some(network.clone());
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    let started = Instant::now();
    let mut app = Headless::start(config).unwrap();

    // The map is colored from its statistics: BTC's own percentage and
    // ETH's mark price against its open. The Market Data beside it reads
    // BTC's change, high and low out of the same statistics.
    app.wait_for(
        "label:BTC/USDT PERP USDT-M, +5.00% in 24 hours, volume $5.000B, open interest $2.000B",
    )
    .unwrap();
    app.wait_for(
        "label:ETH/USDT PERP USDT-M, +5.00% in 24 hours, volume $2.000B, open interest $1.500B",
    )
    .unwrap();
    app.wait_for("57,000.0").unwrap();
    app.wait_for("61,000.0").unwrap();
    assert!(app.shows("Bybit · Perpetuals · 3 of 4 by 24h volume (1 without)"));

    // One request per scope between the three widgets, the new field in
    // it: asking for it split nothing.
    let polled = asked("/v1/fetchMarketStats");
    let scope = |body: &Value| (body["exchange"].to_string(), body["params"].to_string());
    let mut bodies: Vec<&Value> = Vec::new();
    for body in &polled {
        if !bodies.contains(&body) {
            bodies.push(body);
        }
    }
    for body in &bodies {
        let same = bodies.iter().filter(|other| scope(other) == scope(body));
        assert_eq!(same.count(), 1, "{bodies:?}");
        let fields = body["fields"].as_array().expect("its fields");
        assert!(fields.contains(&json!("priceChange24h")), "{body}");
    }
    // (The stubbed statistics are polled every five seconds.)
    let linear = polled
        .iter()
        .filter(|body| body["exchange"] == "bybit" && body["params"] == json!({ "type": "perp" }));
    let polls = 1 + (started.elapsed().as_secs() / 5) as usize;
    assert!(linear.count() <= polls, "{polled:?}");

    // SOL's statistics fill no member: its hours are the one history
    // asked for, by the map. No other market's are, by either widget.
    app.wait_for(&format!(
        "label:SOL/USDT PERP USDT-M, 0.00% in 24 hours, volume {}, open interest —",
        format::compact_usd(5e8)
    ))
    .unwrap();
    let hours = asked("/v1/fetchOHLCV");
    assert_eq!(hours.len(), 1, "{hours:?}");
    assert!(
        hours[0]["symbol"]
            .as_str()
            .is_some_and(|symbol| symbol.starts_with("SOL")),
        "{hours:?}"
    );
}

#[test]
fn a_market_newer_than_the_catalog_has_the_catalog_asked_again() {
    let mut discovered = StubResponse::default();
    discovered.status = 200;
    discovered.body = serde_json::to_vec(&capabilities()).expect("the capabilities are JSON");
    let clock = EngineClock::manual(SystemTime::now());
    let listed = AtomicBool::new(false);
    let network = Arc::new(
        StubNetwork::new([
            (
                format!("GET {FERRIS}/v1/capabilities"),
                StubRoute::Response(discovered),
            ),
            (
                format!("POST {FERRIS}/v1/*"),
                StubRoute::Handler(Arc::new(move |request: HttpRequest, reply| {
                    let asked = body(&request);
                    let catalog = request.url.ends_with("/v1/fetchMarkets");
                    if !catalog || asked["exchange"] != "bybit" {
                        return stub_ferris(request, reply);
                    }
                    // The first catalog is from before SOL was listed.
                    let bases: &[&str] = if listed.swap(true, Ordering::Relaxed) {
                        &["BTC", "ETH", "DOGE", "SOL"]
                    } else {
                        &["BTC", "ETH", "DOGE"]
                    };
                    let rows: Vec<Value> = bases
                        .iter()
                        .map(|base| catalog_row("bybit", base, "USDT", "perp"))
                        .collect();
                    let mut response = StubResponse::default();
                    response.status = 200;
                    response.body = serde_json::to_vec(&rows).expect("the answer is JSON");
                    reply.send(response);
                })),
            ),
        ])
        .with_clock(clock.clone()),
    );
    let mut config = EngineConfig::new(nsh_testing::windowed_root::<Harness>());
    config.viewport = Size::new(px(1280.0), px(800.0));
    config.storage = Some(MemoryStorage::new([]));
    config.network = Some(network.clone());
    config.clock = clock;
    config.environment.os = Os::Windows;
    config.environment.idiom = Idiom::Desktop;
    let mut app = Headless::start(config).unwrap();

    // The statistics show SOL, the catalog does not list it yet.
    app.run_for(Duration::from_secs(30)).unwrap();
    let sol = |app: &Headless, tags: &str| {
        let label =
            format!("label:SOL/USDT {tags}, 0.00% in 24 hours, volume $500.0M, open interest —");
        app.screen().matches(&label).unwrap()
    };
    assert!(!sol(&app, "PERP USDT-M"));
    // Found by the poll after the catalog is a minute old, far sooner than
    // a catalog nobody misses anything in is asked for.
    app.run_for(Duration::from_secs(60)).unwrap();
    assert!(sol(&app, "PERP USDT-M"));
    let catalogs = network.requests().into_iter().filter(|request| {
        request.url.ends_with("/v1/fetchMarkets") && body(request)["exchange"] == "bybit"
    });
    assert_eq!(catalogs.count(), 2);
}
