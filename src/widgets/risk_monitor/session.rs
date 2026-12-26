//! The Risk Monitor's session ([`RiskSession`]): the margin report of each
//! account its settings name, what their instruments are marked at since
//! those reports were made, what its view shows of them together, and the
//! notifications of the positions that cross into a tighter band (the
//! widget's data, described in the parent module).
//!
//! What shows is made here ([`board_of`]), so the view only lays it out and
//! it is tested without one; the figures themselves are [`super::risk`]'s.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use nsh_core::{element::create_root, prelude::*};

use super::{
    risk::{Band, Health, Thresholds, Tracker, distance, health},
    settings::RiskMonitorSettings,
};
use crate::{
    data::{
        Portfolio, Prices, SessionScope,
        ferris::MarketSelection,
        portfolio::{Direction, MarginAccount, Position},
        prices::PriceKind,
    },
    format,
    notify::{Level, Notice, Notifications},
    widgets::{
        common::{
            Shared,
            accounts::{AccountSettings, Mark, NONE, Reports, follow_all, shown},
        },
        positions::session::{Heard, follow_prices},
    },
};

/// Who a notification of the widget's says it is from.
const ORIGIN: &str = "Risk Monitor";
/// How long the prices heard are gathered before the figures are made
/// again: a mark is said about once a second, every instrument's at the
/// same moment.
const GATHER: Duration = Duration::from_millis(250);

/// A distance to liquidation as it is written: `12.34%`.
pub(super) fn percent_text(percent: f64) -> String {
    format!("{}%", format::grouped(percent, 2))
}

/// An effective leverage as it is written: `1.55x`.
fn leverage_text(leverage: f64) -> String {
    format!("{}x", format::grouped(leverage, 2))
}

/// One position's row, as its cells show it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Row {
    /// What tells the row apart: its account, its instrument and which way
    /// it faces.
    pub key: Rc<str>,
    /// Whose it is.
    pub account: Rc<Mark>,
    /// Whether the row says whose it is: the widget shows several accounts.
    pub marked: bool,
    pub instrument: String,
    pub direction: Direction,
    /// Its leverage setting (`20x Isolated`), empty when not reported.
    pub leverage: String,
    pub size: String,
    pub value: String,
    pub mark: String,
    pub liquidation: String,
    /// How far its mark is from its liquidation price, in percent of the
    /// mark; `None` when there is no liquidation price to measure to.
    pub distance: Option<f64>,
    /// [`Self::distance`] as written, a dash for none.
    pub away: String,
    /// The band that puts it in; `None` with no distance.
    pub band: Option<Band>,
    /// The margin it holds.
    pub margin: String,
    /// Whether it is in the market the widget's link color was last sent.
    pub linked: bool,
}

/// One account's line: where its margin stands.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct AccountRow {
    pub key: Rc<str>,
    pub account: Rc<Mark>,
    pub equity: String,
    /// The margin its positions hold, with how much of its equity that is
    /// (`$1,224.97 (9.34%)`).
    pub margin: String,
    /// Its effective leverage (`0.47x`).
    pub leverage: String,
    /// Its free collateral.
    pub free: String,
    /// The distance to liquidation of the position nearest it.
    pub nearest: String,
    /// The band of that position; `None` when none has a distance.
    pub band: Option<Band>,
}

impl AccountRow {
    fn of(mark: &Rc<Mark>, stands: &Health, nearest: Option<f64>, limits: Thresholds) -> Self {
        let margin = match (stands.margin_used, stands.margin_share) {
            (Some(used), Some(share)) => {
                format!("{} ({})", format::usd(used), percent_text(share * 100.0))
            }
            (Some(used), None) => format::usd(used),
            (None, _) => NONE.to_owned(),
        };
        Self {
            key: Mark::key(Some(mark), ""),
            account: mark.clone(),
            equity: shown(stands.equity, format::usd),
            margin,
            leverage: shown(stands.leverage, leverage_text),
            free: shown(stands.free, format::usd),
            nearest: shown(nearest, percent_text),
            band: nearest.map(|nearest| limits.band(nearest)),
        }
    }
}

/// What the widget shows: its accounts' lines, its positions' rows, and
/// what it has to say of what it cannot show.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Board {
    /// A line per account, in the settings' order.
    pub accounts: Rc<Vec<AccountRow>>,
    /// A row per open position, the nearest its liquidation first.
    pub rows: Rc<Vec<Row>>,
    /// What is missing, in sentences: an account with no margin summary,
    /// positions with no liquidation price.
    pub notes: Vec<String>,
}

/// One account's report, as [`board_of`] takes it.
pub(super) struct Part<'a> {
    /// Whose it is.
    pub mark: Rc<Mark>,
    pub margin: &'a MarginAccount,
    /// What its exchange marks an instrument at now, for those a price was
    /// heard of since the report was made: a position in one shows as it
    /// stands there.
    pub prices: Option<&'a HashMap<String, f64>>,
}

/// Whether a position in `instrument` on `venue` is in `market`: the same
/// exchange, and the instrument named as the exchange names the market's
/// (its coin, as Hyperliquid and Lighter name a perpetual; its pair, as
/// TxFlow does; or the exchange's own symbol).
pub(super) fn holds(market: &MarketSelection, venue: &str, instrument: &str) -> bool {
    if !market.exchange.eq_ignore_ascii_case(venue) {
        return false;
    }
    let named = |name: &str| !name.is_empty() && name.eq_ignore_ascii_case(instrument);
    let coin = match &market.dex {
        Some(dex) => format!("{dex}:{}", market.base),
        None => market.base.clone(),
    };
    named(&coin)
        || named(&market.exchange_symbol)
        || named(&format!("{}-{}", market.base, market.quote))
}

/// What the widget shows of the accounts `parts` report: a line per
/// account, and a row per open position.
///
/// - A position whose instrument a price was heard of since its report
///   ([`Part::prices`]) is measured as it stands there
///   ([`Position::priced_at`]): its mark, its worth and its distance to
///   liquidation. Any other as reported; one that reports no mark is
///   marked at what it is worth over its size.
/// - The rows of the `linked` market come first, then the nearest its
///   liquidation, those with no liquidation price last, the worth more
///   before the worth less.
/// - A row says whose it is when the widget shows `several` accounts.
pub(super) fn board_of(
    parts: &[Part],
    several: bool,
    limits: Thresholds,
    linked: Option<&MarketSelection>,
) -> Board {
    let mut accounts = Vec::with_capacity(parts.len());
    let mut listed: Vec<(Row, f64)> = Vec::new();
    let mut notes = Vec::new();
    let mut keys = HashSet::new();
    for part in parts {
        let priced: Vec<Position> = part
            .margin
            .positions
            .iter()
            .map(|reported| {
                let heard = part
                    .prices
                    .and_then(|prices| prices.get(&reported.instrument));
                heard.map_or_else(|| reported.clone(), |price| reported.priced_at(*price))
            })
            .collect();
        let stands = health(part.margin, &priced);
        let mut nearest = None::<f64>;
        for position in &priced {
            let mark = position.mark_price.or_else(|| {
                let value = position.value?;
                (position.size > 0.0).then(|| value.abs() / position.size)
            });
            let away = distance(position.direction, mark, position.liquidation_price);
            if let Some(away) = away {
                nearest = Some(nearest.map_or(away, |nearest| nearest.min(away)));
            }
            // An address's accounts on one exchange are one account here,
            // and each may hold the market: the second is a row of its own.
            let own = format!("{}\n{}", position.instrument, position.direction.label());
            let mut key = Mark::key(Some(&part.mark), &own);
            let mut nth = 1;
            while !keys.insert(key.clone()) {
                nth += 1;
                key = Mark::key(Some(&part.mark), &format!("{own}\n{nth}"));
            }
            let row = Row {
                key,
                account: part.mark.clone(),
                marked: several,
                instrument: position.instrument.clone(),
                direction: position.direction,
                leverage: position.leverage.map_or_else(String::new, |leverage| {
                    format!(
                        "{}x {}",
                        format::quantity(leverage.value),
                        leverage.mode.label()
                    )
                }),
                size: format::quantity(position.size),
                value: shown(position.value, format::usd),
                mark: shown(mark, format::price_text),
                liquidation: shown(position.liquidation_price, format::price_text),
                distance: away,
                away: shown(away, percent_text),
                band: away.map(|away| limits.band(away)),
                margin: shown(position.margin_used, format::usd),
                linked: linked
                    .is_some_and(|market| holds(market, &part.mark.venue, &position.instrument)),
            };
            listed.push((row, position.value.unwrap_or(f64::NEG_INFINITY)));
        }
        if !stands.reported() {
            notes.push(format!("{} reports no margin summary.", part.mark.named));
        }
        accounts.push(AccountRow::of(&part.mark, &stands, nearest, limits));
    }
    let unmeasured = listed
        .iter()
        .filter(|(row, _)| row.distance.is_none())
        .count();
    if unmeasured > 0 {
        notes.push(format!(
            "No liquidation price is reported for {unmeasured} of {} open positions: the \
             exchange gives none, or the account's margin covers them at any price.",
            listed.len()
        ));
    }
    listed.sort_by(|(a, a_worth), (b, b_worth)| {
        let away = |row: &Row| row.distance.unwrap_or(f64::INFINITY);
        b.linked
            .cmp(&a.linked)
            .then_with(|| away(a).total_cmp(&away(b)))
            .then_with(|| b_worth.total_cmp(a_worth))
            .then_with(|| format::compare_text(&a.instrument, &b.instrument))
    });
    Board {
        accounts: Rc::new(accounts),
        rows: Rc::new(listed.into_iter().map(|(row, _)| row).collect()),
        notes,
    }
}

/// What a position that crossed into `band` tells the user: a warning for
/// the warning band, an error for the danger one.
pub(super) fn notice(row: &Row, band: Band, limits: Thresholds) -> Notice {
    let (level, name, limit) = match band {
        Band::Danger => (Level::Danger, "danger", limits.danger),
        Band::Warn | Band::Safe => (Level::Warning, "warning", limits.warn),
    };
    Notice::new(
        level,
        format!(
            "{} {} is {} from liquidation",
            row.instrument,
            row.direction.label().to_lowercase(),
            row.away
        ),
    )
    .body(format!(
        "{}: mark {}, liquidation {}. Inside the {name} band ({limit}%).",
        row.account.named, row.mark, row.liquidation
    ))
    .origin(ORIGIN)
}

/// A Risk Monitor's session state: its accounts' reports and what its view
/// shows of them (its watches live in the effects `follow_all` starts).
pub(crate) struct RiskSession {
    /// The exchanges that report accounts, which its account's rows list.
    pub(super) portfolio: Portfolio,
    /// The margin report of each account the settings name, and where they
    /// stand as one.
    pub(super) reports: Reports<MarginAccount>,
    /// What shows, made again with each report and with the prices heard
    /// since, while the widget shows or notifies; set only when it changed.
    pub(super) board: Signal<Shared<Board>>,
}

impl RiskSession {
    /// A session following `settings`, the session's copy of the tab's,
    /// which tells `center` of each position that crosses into a tighter
    /// band while the settings say so (nobody, where there is no center: a
    /// widget rendered on its own).
    pub(super) fn new(
        scope: SessionScope,
        portfolio: Portfolio,
        prices: Prices,
        center: Option<Notifications>,
        settings: Signal<RiskMonitorSettings>,
    ) -> Self {
        let accounts = computed(move || settings.with(|settings| settings.accounts().to_vec()));
        let reports = {
            let portfolio = portfolio.clone();
            follow_all(scope, accounts, move |account| {
                portfolio.watch_margin(account)
            })
        };
        let limits = computed(move || settings.with(RiskMonitorSettings::thresholds));
        let notifies = computed(move || settings.with(RiskMonitorSettings::notifies));
        let linked =
            computed(move || settings.with(|settings| settings.linked().cloned().map(Rc::new)));
        // A position is liquidated on its exchange's mark, so that is the
        // price it is measured at.
        let pricing = computed(|| PriceKind::Mark);
        let board = signal(Shared::new(Board::default()));
        // The band each position is held in, kept while the widget is
        // hidden too: what crossed is told once, shown or not.
        let tracker: Rc<RefCell<Tracker<Rc<str>>>> = Rc::default();

        // The prices are followed and the figures made while the widget
        // shows, and while it notifies whether it shows or not. A hidden
        // widget that tells nobody keeps its reports and makes nothing.
        let live = computed(move || scope.is_visible() || notifies.get());
        let work = {
            let portfolio = portfolio.clone();
            move || {
                let marks: Rc<RefCell<Heard>> = Rc::default();
                // A price was heard since the figures were made. The first
                // one wakes the effect below, which makes them again a
                // moment later however many more are heard before.
                let stale = Rc::new(Cell::new(false));
                let wake = signal(0_u64);
                let heard: Rc<dyn Fn()> = {
                    let (stale, wakes) = (stale.clone(), Cell::new(0_u64));
                    Rc::new(move || {
                        if !stale.replace(true) {
                            wakes.set(wakes.get().wrapping_add(1));
                            wake.try_set(wakes.get());
                        }
                    })
                };
                follow_prices(&prices, reports, pricing, &marks, &heard);

                // What was last shown, so that a price that moves no
                // figure sets nothing.
                let last: RefCell<Option<Rc<Board>>> = RefCell::new(None);
                let make: Rc<dyn Fn()> = {
                    let (portfolio, marks, stale, tracker) = (
                        portfolio.clone(),
                        marks.clone(),
                        stale.clone(),
                        tracker.clone(),
                    );
                    Rc::new(move || {
                        stale.set(false);
                        let several = accounts.with(|accounts| accounts.len() > 1);
                        let arrived = reports.arrived().unwrap_or_default();
                        let (limits, linked) = (limits.get(), linked.get());
                        let made = {
                            let marks = marks.borrow();
                            let parts: Vec<Part> = arrived
                                .iter()
                                .map(|(account, margin)| Part {
                                    mark: Mark::of(&portfolio, account),
                                    margin: margin.as_ref(),
                                    prices: marks.get(&account.venue),
                                })
                                .collect();
                            board_of(&parts, several, limits, linked.as_deref())
                        };
                        // What crossed into a tighter band since the figures
                        // were last made, while the settings say to tell it.
                        untracked(|| {
                            let crossed = if notifies.get() {
                                let distances =
                                    made.rows.iter().map(|row| (row.key.clone(), row.distance));
                                tracker.borrow_mut().read(limits, distances)
                            } else {
                                tracker.borrow_mut().clear();
                                Vec::new()
                            };
                            let Some(center) = center else {
                                return;
                            };
                            for (key, band) in crossed {
                                if let Some(row) = made.rows.iter().find(|row| row.key == key) {
                                    center.post(notice(row, band, limits));
                                }
                            }
                        });
                        let same = last.borrow().as_deref() == Some(&made);
                        if !same {
                            let made = Shared::new(made);
                            *last.borrow_mut() = Some(made.0.clone());
                            board.try_set(made);
                        }
                    })
                };
                // Each report makes the figures again, at once, and so does
                // a change of the thresholds or of the linked market.
                {
                    let make = make.clone();
                    effect(move || make());
                }
                // And so do the prices heard since, a few times a second
                // at most.
                effect(move || {
                    wake.get();
                    if stale.get() {
                        let make = make.clone();
                        spawn(async move {
                            timer(GATHER).await;
                            make();
                        });
                    }
                });
            }
        };
        effect(move || {
            if live.get() {
                let (running, ()) = create_root(|| ());
                cleanup(move || running.dispose());
                untracked(|| running.run(&work));
            }
        });

        Self {
            portfolio,
            reports,
            board,
        }
    }
}
