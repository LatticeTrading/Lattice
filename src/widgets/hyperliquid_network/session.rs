//! The Hyperliquid Network's session: its watch, how it stands, and what
//! its view's cells read (the widget's data, described in the parent
//! module).

use nsh_core::prelude::*;

use crate::{
    data::{
        SessionScope,
        ferris::{
            Ferris,
            hyperliquid_network::{AuctionKind, Network},
        },
        net::{QueryState, Watch},
    },
    format,
    shell::clock::{self, ClockPrefs},
    widgets::common::{
        bitcoin::short,
        figures::{NONE, span},
        request::{Standing, Words, unserved},
    },
};

/// What is said with a server from before it had these figures.
pub(super) const UNSERVED: &str = "Hyperliquid's figures are not available from Lattice's server.";
/// The words the request is warned of in.
pub(super) const WORDS: Words = Words {
    source: "Hyperliquid or DefiLlama",
    last: "these are the last",
    kept: "showing them as they last came",
};

/// One of the figures, a cell each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Figure {
    /// The HYPE the Assistance Fund holds.
    Fund,
    /// What it bought in 24 hours.
    Bought,
    /// The revenue of the last full day, and of 30.
    Revenue,
    Revenue30,
    Staked,
    Supply,
    PerpAuction,
    SpotAuction,
}

impl Figure {
    pub const ALL: [Self; 8] = [
        Self::Fund,
        Self::Bought,
        Self::Revenue,
        Self::Revenue30,
        Self::Staked,
        Self::Supply,
        Self::PerpAuction,
        Self::SpotAuction,
    ];

    /// What its test ids end in.
    pub fn id(self) -> &'static str {
        match self {
            Self::Fund => "fund",
            Self::Bought => "bought",
            Self::Revenue => "revenue",
            Self::Revenue30 => "revenue-30d",
            Self::Staked => "staked",
            Self::Supply => "supply",
            Self::PerpAuction => "perp-auction",
            Self::SpotAuction => "spot-auction",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Fund => "Assistance Fund",
            Self::Bought => "Bought 24h",
            Self::Revenue => "Revenue",
            Self::Revenue30 => "30d Revenue",
            Self::Staked => "Staked",
            Self::Supply => "Circulating",
            Self::PerpAuction => "Perp Auction",
            Self::SpotAuction => "Spot Auction",
        }
    }

    /// What it is, for its tooltip.
    fn meaning(self) -> &'static str {
        match self {
            Self::Fund => {
                "The HYPE the Assistance Fund holds, which Hyperliquid's trading fees buy, and \
                 what a coin of it cost on average by Hyperliquid's count."
            }
            Self::Bought => "What the Assistance Fund bought HYPE for in the last 24 hours.",
            Self::Revenue => {
                "What Hyperliquid earned on the last full day (UTC), as DefiLlama counts it."
            }
            Self::Revenue30 => "What Hyperliquid earned over 30 days, as DefiLlama counts it.",
            Self::Staked => {
                "The HYPE staked with validators, and what staking yields a year. HYPE that does \
                 not circulate yet is staked too, so it can be more than circulates."
            }
            Self::Supply => "The HYPE that circulates, and all there is.",
            Self::PerpAuction => {
                "What the right to list a perpetual costs now, and when the auction ends. The \
                 price falls until somebody pays it."
            }
            Self::SpotAuction => {
                "What the right to list a spot token costs now, and when the auction ends. The \
                 price falls until somebody pays it."
            }
        }
    }

    /// Who is asked for it.
    fn source(self) -> &'static str {
        match self {
            Self::Revenue | Self::Revenue30 => "DefiLlama",
            _ => "Hyperliquid",
        }
    }

    /// What it reads of `network`; nothing for what is missing.
    fn read(self, network: &Network) -> Read {
        match self {
            Self::Fund => {
                let fund = network.fund.as_ref();
                Read {
                    text: fund.and_then(|fund| fund.hype).map(hype),
                    note: fund
                        .and_then(|fund| fund.average_cost())
                        .map(|cost| format!("@ {}", format::usd(cost))),
                    ..Read::default()
                }
            }
            Self::Bought => Read {
                text: network
                    .fund
                    .as_ref()
                    .and_then(|fund| fund.bought_24h_usd)
                    .map(format::compact_usd),
                ..Read::default()
            },
            Self::Revenue => {
                let revenue = network.revenue.as_ref();
                Read {
                    text: revenue
                        .and_then(|revenue| revenue.day_usd)
                        .map(format::compact_usd),
                    // A UTC day whatever the clock is set to.
                    note: revenue.and_then(|revenue| revenue.day_ms).map(|day| {
                        clock::format_date((day / 1000.0).floor() as i64, ClockPrefs::default())
                    }),
                    ..Read::default()
                }
            }
            Self::Revenue30 => Read {
                text: network
                    .revenue
                    .as_ref()
                    .and_then(|revenue| revenue.days_30_usd)
                    .map(format::compact_usd),
                ..Read::default()
            },
            Self::Staked => {
                let staking = network.staking.as_ref();
                Read {
                    text: staking.and_then(|staking| staking.hype).map(hype),
                    note: staking
                        .and_then(|staking| staking.apr_percent)
                        .map(|apr| format!("{apr:.2}% APR")),
                    more: staked(network),
                    ends_at: None,
                }
            }
            Self::Supply => {
                let supply = network.supply.as_ref();
                Read {
                    text: supply.and_then(|supply| supply.circulating).map(hype),
                    note: supply
                        .and_then(|supply| supply.total)
                        .map(|total| format!("of {}", short(total))),
                    ..Read::default()
                }
            }
            Self::PerpAuction => auction(network, AuctionKind::Perp),
            Self::SpotAuction => auction(network, AuctionKind::Spot),
        }
    }
}

/// What a figure reads of a reply.
#[derive(Default)]
struct Read {
    text: Option<String>,
    note: Option<String>,
    /// What its tooltip says besides what it is.
    more: Option<String>,
    /// When its auction ends, in seconds since the Unix epoch.
    ends_at: Option<i64>,
}

/// An amount of HYPE in short: `50.57M HYPE`.
fn hype(amount: f64) -> String {
    format!("{} HYPE", short(amount))
}

/// What the tooltip of the staked HYPE says of the validators, and of how
/// much of all HYPE is staked.
fn staked(network: &Network) -> Option<String> {
    let staking = network.staking.as_ref()?;
    let total = network.supply.as_ref().and_then(|supply| supply.total);
    let share = staking
        .hype
        .zip(total.filter(|total| *total > 0.0))
        .map(|(staked, total)| format!("{:.1}% of all HYPE", staked / total * 100.0));
    let counted = |count: Option<f64>, what: &str| count.map(|count| format!("{count:.0} {what}"));
    let said: Vec<String> = [
        share,
        counted(staking.validators, "validators"),
        counted(staking.active, "active"),
        counted(staking.jailed, "jailed"),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!said.is_empty()).then(|| said.join(", "))
}

/// What the cell of the auction of `kind` reads: its price to a tenth.
fn auction(network: &Network, kind: AuctionKind) -> Read {
    let Some(auction) = network.auction(kind) else {
        return Read::default();
    };
    let price = |hype: f64| {
        let figure = format::grouped(hype, 1);
        format!("{} HYPE", figure.strip_suffix(".0").unwrap_or(&figure))
    };
    Read {
        text: auction.current_hype.map(price),
        more: auction
            .start_hype
            .map(|start| format!("It began at {}", price(start))),
        ends_at: auction.ends_ms.map(|ends| (ends / 1000.0).floor() as i64),
        note: None,
    }
}

/// A figure's cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Cell {
    pub text: String,
    note: String,
    /// What it is, and for a dash why.
    pub hint: String,
    pub known: bool,
    /// When its auction ends, in seconds since the Unix epoch.
    ends_at: Option<i64>,
}

impl Cell {
    /// The note beside its title; an auction's is the time left, which
    /// follows `now`, in seconds since the Unix epoch.
    pub fn note(&self, now: impl FnOnce() -> i64) -> String {
        match self.ends_at.map(|ends| ends - now()) {
            Some(left) if left > 0 => format!("{} left", span(left as f64 * 1000.0)),
            // The next one is known once it is asked for again.
            Some(_) => "ended".to_owned(),
            None => self.note.clone(),
        }
    }
}

/// The cells of `network`, one a [`Figure`] in their order: dashes for what
/// is missing, with the reason, which without any reply is how its request
/// `stands`.
pub(super) fn cells_of(network: Option<&Network>, stands: &Standing) -> Vec<Cell> {
    Figure::ALL
        .into_iter()
        .map(|figure| {
            let read = network.map(|network| figure.read(network));
            let read = read.unwrap_or_default();
            let more = match (&read.text, network, stands) {
                (Some(_), ..) => read.more,
                (None, Some(_), _) => Some(format!("{} did not say.", figure.source())),
                (None, None, Standing::Missing) => Some(UNSERVED.to_owned()),
                (None, None, Standing::Failed(error)) => {
                    Some(format!("Could not load it: {error}"))
                }
                (None, None, _) => Some("Loading…".to_owned()),
            };
            let meaning = figure.meaning();
            Cell {
                known: read.text.is_some(),
                text: read.text.unwrap_or_else(|| NONE.to_owned()),
                note: read.note.unwrap_or_default(),
                hint: more.map_or_else(|| meaning.to_owned(), |more| format!("{meaning}\n{more}")),
                ends_at: read.ends_at,
            }
        })
        .collect()
}

/// A Hyperliquid Network's session state: its watch, and what its view
/// reads.
pub(crate) struct HyperliquidNetworkSession {
    pub(super) network: ReadSignal<QueryState<Network>>,
    pub(super) standing: Memo<Standing>,
    /// One a [`Figure`], in their order, made again while the widget shows.
    pub(super) cells: Signal<Vec<Cell>>,
    /// Held while the widget is in the workspace.
    _watch: Watch<Network>,
}

impl HyperliquidNetworkSession {
    pub(super) fn new(scope: SessionScope, ferris: &Ferris) -> Self {
        let watch = scope.run(|| ferris.watch_hyperliquid_network());
        let network = watch.state();
        let standing = computed(move || {
            Standing::read_or_missing(
                Some(network),
                |network: &Network| network.credit.stale,
                |error| unserved(error).then_some(Standing::Missing),
            )
        });
        let cells = signal(cells_of(None, &Standing::Loading));
        scope.while_visible(move || {
            effect(move || {
                let network = network.with(|state| state.data.clone());
                let next = standing.with(|standing| cells_of(network.as_deref(), standing));
                if cells.with_untracked(|cells| *cells != next) {
                    cells.set(next);
                }
            });
        });
        Self {
            network,
            standing,
            cells,
            _watch: watch,
        }
    }
}
