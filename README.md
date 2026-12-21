# Lattice

Native Rust trading terminal built with **Native Shell (NSH) 0.10.1**, a port
of the lattice-pro web app. Lattice has one shared Rust UI for native desktop
and WebAssembly web targets.

The shell has the multi-page workspace, responsive grid with movable and
resizable panes, tabs, themes, and versioned persistence (layout codes
included). Market data comes from the Ferris backend through a shared data
layer (HTTP, WebSocket, polling). Seven widgets are ported: the Chart
(candles and ticks, the candles drawn as candles, Heikin-Ashi, hollow
candles, bars, a line or an area; with drawing tools: a trend line, a horizontal line,
a rectangle, a Fibonacci retracement and a measurement; indicators: an
SMA, an EMA, a TEMA, Bollinger Bands, Donchian Channels, a VWAP,
Supertrend, Keltner Channels, a Hull moving average, the Ichimoku Cloud,
a VWAP anchored to a bar picked on the chart, Volume and an RSI, each
drawn over the bars or in a pane of its own under them; and a fast mode, which
makes the newest candle from the market's
live trades), the Premium/Arb Chart (the difference between two
markets' prices, on the Chart's plot), the Order Book (one or two markets'
depth on a price ladder) and the Depth Chart (their running depth as curves
about the mid price), all four drawn on the GPU through NSH's WGSL shader
views, the Market Screener, the Trade Stream and the Funding Rates (a
watchlist of perpetuals' funding); the others still to port have empty folders
under `src/widgets/`. Four of Lattice's own widgets read what the backend
publishes since 2026-12-10, each only where its capabilities advertise it: the
Market Heatmap and the Market Data take a market's 24h change, high and low
from its exchange's statistics (hourly candles only for a figure an exchange
does not publish), the Basis Monitor counts down to the exchange's own next
funding time (a computed schedule where it gives none), and the Liquidation
Feed reads forced closes from the `liquidations` channel: every market of
Binance at once, a market at a time on Bybit, Extended and Lighter, and it
says so where an exchange publishes none. Two widgets show DefiLlama's data, which Ferris proxies
and caches (the app never asks DefiLlama itself): the DeFi Protocols
(protocols ranked by total value locked, searched and filtered by category)
and the Protocol TVL (one protocol's TVL over time, on the Chart's plot, with
its share by chain); each credits DefiLlama and opens its page there.
Three widgets show Ethos Network's data, proxied and cached by Ferris the
same way: the Ethos Markets (the reputation markets ranked, each with its
person, what trust and distrust in them cost, the day's change, volume,
backing, and the person's credibility score and level), the Ethos Market (one
market's trust or distrust price over time, on the Chart's plot) and the
Ethos Score (one person's credibility score over time, on the Chart's plot,
with the scores where its levels begin marked); each credits Ethos and opens
its page there.
The Fear & Greed Index shows alternative.me's daily reading of the crypto
market's mood, which Ferris proxies and caches the same way: the latest
value on a dial with its class, the readings of a day, a week and a month
before, and its history since 2018 on the Chart's plot over the five
classes' bands (the gauge, the history or both, as its settings say); it
credits alternative.me and opens its page there.
Four more show Bitcoin's network, on mempool.space's data proxied and cached
the same way: the Bitcoin Fees (the recommended fee rates in sat/vB, fractions
kept, with the backlog and the next blocks projected from it), the Bitcoin
Mempool (the backlog, the transactions, the inflow or the lowest fee accepted
over time, on the Chart's plot), the Bitcoin Hashrate (the hashrate or the
difficulty over time, with the difficulty epoch's progress and the next
retarget's estimate) and the Bitcoin Mining Pools (the pools ranked by the
blocks they found over a period, with their share); each credits mempool.space
and opens its page there, and says so while it shows the backend's last copy.
Four portfolio widgets watch accounts by their public
addresses: the Positions, the Account Summary (total value, margin health,
exposure, fees, staking and balances), the Trade History (the latest trades,
fees and closed PnL) and the Account Performance (value or profit over
time, on the Chart's plot). Each shows one account or several together, on
one exchange or on several: what they hold listed in one table, each row
marked with its account, and what they are worth and made added up.
Lists of addresses can be kept as named groups ("Groups", beside Add where
accounts are set), each address with the exchanges it is watched on, and a
whole group given to a widget at once.
An account's data is asked of its exchange directly rather than of Ferris, so
the exchange's rate limit is each user's own; Hyperliquid is the first
exchange and Lighter the second (an L1 address's accounts there together:
their margin, positions, balances, history and trades, from the requests
Lighter answers without an auth token) and TxFlow the third (an address's
perpetuals margin, positions, trades, vault shares, fee tier and its day,
week and month figures; no token balances or history chart, which TxFlow's
API does not publish),
behind an exchange-neutral portfolio layer the widgets read. The
Everything Bar's symbol search finds any
market and sends it to the widgets linked to the bar's link color (the
Chart, from its pane header's link button); its connection indicator shows
the health of the app's data sources and opens a panel of everything the
widgets stream and poll. Next to the wordmark the bar connects the user's
browser wallet (Rabby, MetaMask, any EIP-1193 wallet) through
[alloy](https://alloy.rs): the web build asks the wallets of its own page,
and the desktop build opens a page it serves on this machine in the user's
browser, which carries its requests to the wallet there. The wallet's key is
never in the app. The connected account can trade: the Trade Panel places
and cancels orders for it (limit and market, each with a take profit and a
stop loss if wanted, on Hyperliquid's perpetuals first and on Lighter's),
sets its leverage and margin mode per market, and places exits for a
position it holds; the
Positions reduces and closes the account's own positions at the market's
price, from their rows, and says the take profit and stop loss that wait on
each. Every position it shows, anybody's, is valued at its market's live
price between two reports of its account: on Hyperliquid the middle of the
best bid and offer, each time either changes (several times a second for a
busy market), or the exchange's own mark price if the settings ask for it
(about once a second, which is Hyperliquid's pace). The Trade Panel shows
the same live price beside its market. Prices have a source of their own
per exchange, apart from accounts and trading. Both
widgets are behind an exchange-neutral trading layer, as the portfolio layer
is for reading. Trading is enabled per exchange with one signature in the
wallet, which approves an agent key the app keeps on this device, so
trading stays enabled between runs: connecting the account again is enough
while the exchange still lists the agent, and disabling trading forgets it.
The agent can place and cancel orders and cannot withdraw; its key is saved
in the app's storage in the clear, as Hyperliquid's own site keeps its
agent. On Lighter the key is an API key of Lighter's own kind, registered
for the wallet's main account at an index nothing else holds and kept the
same way; Lighter's signatures (Schnorr over ECgFp5 with Poseidon2, which
Lighter publishes in Go alone) are made in Rust in the app, checked against
Lighter's own signer. Such a key trades, and can have funds paid out only
to the wallet that owns the account. An account that trades is followed
live over the exchange's
WebSocket: its open orders, margin and fills arrive as the market changes
them, into the same shared requests every widget watching the account
reads, with polling as the fallback. No exchange SDK is linked: each
exchange's signing and wire format is written over alloy and checked
against that exchange's own SDK's test vectors. On desktop the platform's
normal title bar keeps minimize,
maximize/restore, and close; on web the browser owns the window chrome.

Before changing code, read `docs/nsh-development.md`, the development guide
(architecture, data layer, widgets, conventions). Before building or
restyling a widget's view, a panel or a menu, read `docs/design.md`, the
visual design guide (flush blocks, dividers, menus, sizes, states, and the
code to copy). `docs/` is local only and not tracked by git.

## NSH project

`nsh.json` is the app configuration. It declares the Rust crate and `App` root;
NSH uses that same root for its desktop runners and its web runtime.

```json
{
  "name": "Lattice",
  "id": "com.latticetrading.lattice",
  "version": "0.1.0",
  "build": 1,
  "rust": ".",
  "root": "App",
  "appearance": "dark",
  "window": {
    "restoreBounds": true
  }
}
```

`window.restoreBounds` has the desktop window open where it was last left
(size, position and maximized state, kept in the app's storage).

The web package is a static site generated by NSH:

```sh
nsh package . --target web
nsh package . --target web --run
```

The native desktop package uses the target's NSH runner. On Windows:

```sh
nsh run . --target windows
nsh package . --target windows --run
```

`cargo run` remains a direct desktop smoke launcher and mounts the same `App`
root. NSH's Rust app workflow requires its platform toolchain; web packaging
also requires the WebAssembly toolchain and `clang`/`llvm-ar` as described in
the NSH documentation, plus the `wasm-bindgen` CLI at the version in
`Cargo.lock` (the browser WebSocket goes through `web-sys`).

## Checks

```sh
cargo fmt --all -- --check
cargo check --locked --all-targets
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

The repository toolchain is Rust 1.99.1 and includes the
`wasm32-unknown-unknown` target. Do not launch GUI smoke tests from automation;
visual and native-caption acceptance remains a user-run check.

## Source map

- `nsh.json`: NSH app identity, Rust root, and appearance.
- `rustfmt.toml`: the 2024 edition and style, so a file formatted by itself matches `cargo fmt`.
- `themes/`: one JSON file per theme.
- `src/lib.rs`: the registered NSH UI set and shared `App` root.
- `src/main.rs`, `src/app.rs`: optional direct Cargo desktop launcher.
- `src/shell.rs`, `src/shell/`: the shell, Everything Bar (with its symbol search, link button, wallet and notifications' bell), Settings panel, clock, and the notification popups.
- `src/notify.rs`, `src/notify/`: the notifications' center, which anything posts to, and how the user has them pop up.
- `src/ui.rs`, `src/ui/`: shared controls (text field, button, tooltip hint, settings rows, floating panels, the link button, list scrolling).
- `src/layout.rs`, `src/layout/grid.rs`: workspace pages, tabs, panes, and responsive geometry.
- `src/storage.rs`: versioned NSH storage-service persistence.
- `src/theme.rs`, `src/theme/roles.rs`: the theme engine and its color roles.
- `src/assets.rs`, `assets/`: compile-time fonts and app assets (icons, exchange logos).
- `src/data.rs`, `src/data/`: the data layer (`net/`: shared HTTP, WebSocket, polling, live-feed and rate-limit plumbing; `ferris/`: the Ferris integration, with per-exchange rules in `ferris/venues.rs`, the liquidations channel in `ferris/liquidations.rs`, the DefiLlama data it proxies in `ferris/defillama.rs`, the Ethos Network data it proxies in `ferris/ethos.rs`, the Fear & Greed Index it proxies in `ferris/fear_greed.rs` and mempool.space's Bitcoin data in `ferris/bitcoin.rs`, and what those four replies are read with in `ferris/reply.rs`; `hyperliquid/`: Hyperliquid's own API, asked by the app itself within its rate limit; `lighter/`: Lighter's, asked the same way, with `crypto/` for its signature scheme, `tx.rs` and `key.rs` for the transactions an API key of the app's signs, `trading.rs` for it as a trading venue, and `stream.rs` with `live.rs` and `pricing.rs` for its WebSocket; `txflow/`: TxFlow's, the same again; `portfolio/`: what an account holds and has made, in one shape whatever its exchange, the trait an exchange's integration implements to report accounts, and several accounts' reports combined into one; `trading.rs`, `trading/`: orders for the connected wallet's account in one shape whatever the exchange, and the trait an exchange's integration implements to be traded on (Hyperliquid's is `hyperliquid/trading.rs`, with `exchange.rs`, `signing.rs`, `agent.rs` and `pack.rs`, and `stream.rs` with `live.rs` for its WebSocket); `prices.rs`: what an instrument is priced at on an exchange now, followed live whatever the exchange; `session.rs`: per-widget data sessions; `shared.rs`, `keyed.rs`: a value shared by reference, and watches and leases kept one per key; `markets.rs`: the app's one directory of every market, which the search and the market picker read; `wallet.rs`, `wallet/`: the user's browser wallet through alloy, `web.rs` for the page's own wallets and `bridge.rs` with `bridge.html` for the desktop's page in the user's browser).
- `src/widgets.rs`, `src/widgets/`: the widget registry, the widget picker, shared widget parts (`common/`: market picker, exchange logos, number field, double clicks, a widget's choices and the badges, selects and menus that pick them in `common/choice.rs`, a sortable table in `common/table/`, the searching picker a badge opens in `common/search_picker.rs`, the strip that ends in an outside source's credit in `common/source_credit.rs`, how a request watched through Ferris stands in `common/request.rs`, with `common/figures.rs` and `common/stats.rs` for the figures such widgets show, what the Bitcoin and the Ethos widgets each share in `common/bitcoin/` and `common/ethos.rs`, in `common/books/` what the widgets that draw order books share, in `common/plot/` the GPU plot the charts share, in `common/accounts/` what the widgets that show an account share, and in `common/access.rs` the rows that connect a wallet and enable an exchange for it), and one folder per widget (`account_performance/`, `account_summary/`, `basis_monitor/`, `bitcoin_fees/`, `bitcoin_hashrate/`, `bitcoin_mempool/`, `bitcoin_mining_pools/`, `book_imbalance/`, `chart/`, `correlation_matrix/`, `defi_protocols/`, `depth_chart/`, `ethos_market/`, `ethos_markets/`, `ethos_score/`, `fear_greed/`, `funding_arb/`, `funding_rates/`, `liquidation_feed/`, `market_data/`, `market_heatmap/`, `market_screener/`, `open_interest/`, `open_orders/`, `order_book/`, `pnl_calendar/`, `positions/`, `premium_arb_chart/`, `price_alerts/`, `price_delta_monitor/`, `protocol_tvl/`, `relative_performance/`, `risk_monitor/`, `trade_history/`, `trade_panel/`, `trade_stream/`, `whale_tape/`).
- `src/link.rs`: color linking (the link colors, and the Everything Bar's).
- `src/exchanges.rs`, `src/format.rs`: exchange names and logos; number formatting.
- `src/platform/`: future native integrations (empty).

## NSH documentation used for this migration

- Native Shell project structure and `nsh.json` configuration
- Building Rust apps and shared roots
- Desktop windows and title bars
- WebAssembly runtime and web packaging
- Styles, fonts, assets, storage, scrolling, and touch/press input

The canonical docs are at <https://nsh.dev/docs> and the NSH repository at
<https://github.com/longbridge/nsh>.
