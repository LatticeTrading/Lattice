<p align="center">
  <img src="icon.svg" width="112" height="112" alt="Lattice" />
</p>

<h1 align="center">Lattice</h1>

<p align="center">
  <strong>A pretty good trading terminal.</strong><br />
  <a href="https://www.latticeterminal.com/">latticeterminal.com</a>
</p>

<p align="center">
  <a href="https://github.com/LatticeTrading/Lattice/releases/latest"><img src="https://img.shields.io/github/v/release/LatticeTrading/Lattice?include_prereleases&style=flat-square&logo=github&logoColor=white&label=Release&labelColor=17191c&color=d3eb6f" alt="Release" /></a>
  <a href="https://www.latticeterminal.com/"><img src="https://img.shields.io/badge/Web-Open%20Lattice-d3eb6f?style=flat-square&labelColor=17191c" alt="Web: open Lattice" /></a>
  <img src="https://img.shields.io/badge/Windows-10%2B-0078d4?style=flat-square&logo=windows&logoColor=white&labelColor=17191c" alt="Windows 10+" />
  <img src="https://img.shields.io/badge/Linux-x86_64-fcc624?style=flat-square&logo=linux&logoColor=black&labelColor=17191c" alt="Linux x86_64" />
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0-d3eb6f?style=flat-square&labelColor=17191c" alt="License: GPL-3.0" /></a>
  <img src="https://img.shields.io/github/downloads/LatticeTrading/Lattice/total?style=flat-square&logo=github&logoColor=white&label=Downloads&labelColor=17191c&color=d3eb6f" alt="Downloads" />
  <img src="https://img.shields.io/badge/NSH-0.10.1-6366f1?style=flat-square&labelColor=17191c" alt="Native Shell 0.10.1" />
</p>

<p align="center">
  <img src=".github/screenshots/main.png" width="900" alt="A Lattice workspace: the order book and trade stream beside a tick chart and a candle chart of BTC/USDT on Bybit" />
</p>

---

## Platforms

| Platform | Minimum | Get it |
| --- | --- | --- |
| Web | A current browser | [latticeterminal.com](https://www.latticeterminal.com/), nothing to install |
| Windows | 10 1809+, x86_64 | Installer `.exe` or portable `.zip` from [Releases](https://github.com/LatticeTrading/Lattice/releases/latest) |
| Linux | x86_64, GTK 4.14+ | One-line script, `.deb`, `.rpm` or `.tar.xz`, see [Install](#install) |

## Why Lattice

- **It is your layout -** Tile charts, order books, screeners and nearly 40
  widgets in all, however you like, over as many pages as you need.
- **It is every market at once -** Live data from 14 exchanges, including
  Binance, Bybit, Hyperliquid and Lighter, side by side in one workspace.
- **It trades too -** Place and manage perpetuals orders on Hyperliquid and
  Lighter, or follow any public address without connecting a wallet.
- **It is your wallet -** Lattice never sees your wallet's key. You approve a
  separate trading key, saved unencrypted on your device, that cannot send
  your funds to anyone else.
- **It is native -** Rust on [Native Shell](https://nsh.dev) (NSH), with the
  same app on the desktop and in the browser.

## Install

Every release has its builds on
[its page](https://github.com/LatticeTrading/Lattice/releases/latest).

### Windows (10 1809+, 64-bit)

- **`Lattice-setup.exe`** installs for your user, with no admin needed.
- **`Lattice-<version>-windows-x86_64.zip`** is portable: unzip it and run
  `Lattice.exe`.

The app is not code-signed yet, so SmartScreen may warn you: choose
**More info**, then **Run anyway**.

### Linux (x86_64, GTK 4.14+)

```sh
curl -fsSL https://raw.githubusercontent.com/LatticeTrading/Lattice/main/scripts/install-linux.sh | sh
```

That installs the app for your user in `~/.local/opt/Lattice` and adds a
launcher entry. Run the script with `--uninstall` to remove it; your layouts
and settings stay. There are also a `.deb`, an `.rpm` and a portable
`.tar.xz`.

### Updates

Lattice looks for a new version when it starts and shows what changed.
Install it right away, when you quit, or ignore it; Settings has how often it
looks. A `.deb` or `.rpm` install opens the download instead. The web app
offers a refresh when a newer version is up.

## Development

You need [Rust](https://rustup.rs) (the repository picks its version) and, on
Linux, **GTK 4**. The web build also needs the **`nsh`** command, version
0.10.1 ([nsh.dev](https://nsh.dev)), `clang`, `llvm-ar`, and `wasm-bindgen` at
the version in `Cargo.lock`.

```sh
cargo run                         # the desktop build
nsh package . --target web --run  # the web build, served locally
cargo test                        # the tests
```

## Contributing

Bug reports and pull requests are welcome on [GitHub Issues](https://github.com/LatticeTrading/Lattice/issues).

## Community

- [latticeterminal.com](https://www.latticeterminal.com/) — the app
- [Releases](https://github.com/LatticeTrading/Lattice/releases) — desktop downloads and changelogs
- [Ferris](https://github.com/LatticeTrading/Ferris) — the backend that serves its market data
- [Native Shell](https://nsh.dev) — the framework Lattice is built on

## License

[GPL-3.0](LICENSE). Bundled assets and code from others keep their own
licenses, listed in [`assets/README.md`](assets/README.md) and
[`vendor/wgpu-hal`](vendor/wgpu-hal).
