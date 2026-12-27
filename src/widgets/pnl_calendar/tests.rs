use nsh_core::{prelude::*, time::unix_ms};
use nsh_testing::Headless;
use serde_json::json;

use super::{
    calendar::{
        DAY_MS, DayCell, DayPnl, Ledger, Month, Page, SLOTS, Slot, Summary, What, date, day_of,
        short, short_usd,
    },
    settings::PnlCalendarSettings,
    view::{LONGEST, NARROW, NARROW_PADDING, PADDING, ROOMY, Room, TIGHT, told},
};
use crate::{
    data::portfolio::{Account, Fill, Fills, TradeSide},
    widgets::{
        WidgetKind,
        common::accounts::{
            AccountSettings, Tone,
            testing::{
                IDLE, LIMITED, TRADER, USER, account, accounts, asked, asked_lighter, asked_txflow,
                count, on, start, txflow_account, workspace_of,
            },
        },
    },
};

#[test]
fn settings_save_the_account_alone_and_read_leniently() {
    let defaults = PnlCalendarSettings::default();
    assert_eq!(serde_json::to_value(&defaults).unwrap(), json!({}));
    let watched = Account {
        venue: "hyperliquid".to_owned(),
        address: USER.to_owned(),
    };
    let settings = defaults.clone().with_accounts([watched.clone()]);
    assert_eq!(settings.accounts(), std::slice::from_ref(&watched));
    assert_eq!(serde_json::to_value(&settings).unwrap(), account(USER));
    assert_eq!(PnlCalendarSettings::from(account(USER)), settings);
    assert_eq!(PnlCalendarSettings::from(json!({ "account": 7 })), defaults);
    assert_eq!(PnlCalendarSettings::from(json!("accounts")), defaults);
}

/// The month `month` of `year`.
fn month(year: i64, month: i64) -> Month {
    Month { year, month }
}

/// The day `day` of `month` of `year`.
fn day(year: i64, in_month: i64, day: i64) -> i64 {
    month(year, in_month).first() + day - 1
}

/// A time of that day in UTC, in Unix milliseconds.
fn at(year: i64, in_month: i64, on: i64, hour: u32, minute: u32) -> f64 {
    day(year, in_month, on) as f64 * DAY_MS + f64::from(hour * 60 + minute) * 60_000.0
}

/// A trade at `time_ms` that closed `closed` and paid `fee` in its asset.
fn fill(id: &str, time_ms: f64, closed: Option<f64>, fee: Option<(f64, &str)>) -> Fill {
    Fill {
        id: id.to_owned(),
        time_ms,
        instrument: "BTC".to_owned(),
        side: TradeSide::Sell,
        action: None,
        price: 60_000.0,
        size: 0.01,
        fee: fee.map(|(fee, _)| fee),
        fee_asset: fee.map(|(_, asset)| asset.to_owned()),
        closed_pnl: closed,
        taker: None,
        liquidated: false,
    }
}

fn near(figure: f64, wanted: f64) -> bool {
    (figure - wanted).abs() < 1e-9
}

#[test]
fn a_day_starts_at_midnight_on_the_clock() {
    assert_eq!(day_of(0.0, 0), 0);
    assert_eq!(day_of(-1.0, 0), -1, "the last millisecond of 1969");
    assert_eq!(day_of(DAY_MS - 1.0, 0), 0);
    assert_eq!(day_of(DAY_MS, 0), 1);

    // In UTC a trade at 23:30 is of its day; an hour east it is tomorrow's.
    let (the_13th, late) = (day(2025, 3, 13), at(2025, 3, 13, 23, 30));
    assert_eq!(day_of(late, 0), the_13th);
    assert_eq!(day_of(late, 60), the_13th + 1);
    assert_eq!(day_of(late, -60), the_13th);
    // West of UTC the small hours are still yesterday.
    let early = at(2025, 3, 13, 0, 30);
    assert_eq!(day_of(early, 0), the_13th);
    assert_eq!(day_of(early, -300), the_13th - 1);
    // A zone half an hour off turns over on its own half hour.
    assert_eq!(day_of(at(2025, 3, 13, 18, 29), 330), the_13th);
    assert_eq!(day_of(at(2025, 3, 13, 18, 30), 330), the_13th + 1);

    assert_eq!(date(the_13th), "Mar 13 2025");
    assert_eq!(date(day_of(1_708_622_000_000.0, 0)), "Feb 22 2024");
}

#[test]
fn months_begin_end_and_follow_one_another() {
    // Every day is in the month that begins on or before it and ends after.
    for day in -800..60_000 {
        let found = Month::of(day);
        assert!(found.first() <= day && day < found.next().first(), "{day}");
        assert_eq!(found.previous().next(), found);
        assert_eq!(found.next().first() - found.first(), found.days());
        assert!((28..=31).contains(&found.days()), "{day}");
    }

    // Lengths, leap years included.
    assert_eq!(month(2024, 2).days(), 29);
    assert_eq!(month(2025, 2).days(), 28);
    assert_eq!(month(2100, 2).days(), 28);
    assert_eq!(month(2000, 2).days(), 29);
    assert_eq!(month(2025, 12).days(), 31);
    assert_eq!(month(2025, 4).days(), 30);

    // The year turns over, and months order as they come.
    assert_eq!(month(2025, 12).next(), month(2026, 1));
    assert_eq!(month(2026, 1).previous(), month(2025, 12));
    assert!(month(2025, 12) < month(2026, 1) && month(2026, 1) < month(2026, 2));
    assert_eq!(month(2026, 1).first() - month(2025, 12).first(), 31);

    // Weeks start on Monday: February 2027 begins on one and is four weeks,
    // February 2024 on a Thursday, February 2026 on a Sunday, and March
    // 2025 on a Saturday, which with 31 days makes six.
    let laid = |year, in_month| {
        let month = month(year, in_month);
        (month.leading(), month.weeks())
    };
    assert_eq!(laid(2027, 2), (0, 4));
    assert_eq!(laid(2024, 2), (3, 5));
    assert_eq!(laid(2026, 2), (6, 5));
    assert_eq!(laid(2025, 3), (5, 6));

    assert_eq!(month(2025, 3).title(), "March 2025");
    assert_eq!(month(2025, 9).short(), "Sep 2025");
}

/// An account's trades around the turn of January into February 2025.
fn turn_of_the_month() -> Fills {
    Fills(vec![
        // Sent twice: it counts once.
        fill("b", at(2025, 2, 1, 0, 0), Some(-40.0), Some((0.5, "USDC"))),
        // No time: it is of no day.
        fill("g", f64::NAN, Some(1_000.0), None),
        // Its fee is in an asset with no price here.
        fill("e", at(2025, 2, 1, 15, 0), None, Some((0.002, "HYPE"))),
        // A rebate.
        fill("d", at(2025, 2, 1, 14, 0), Some(10.0), Some((-0.1, "USDC"))),
        // It opened a position: it closed nothing, and paid a fee.
        fill("c", at(2025, 2, 1, 12, 0), None, Some((0.25, "USDC"))),
        fill("b", at(2025, 2, 1, 0, 0), Some(-40.0), Some((0.5, "USDC"))),
        // The last minute of January.
        fill(
            "a",
            at(2025, 1, 31, 23, 59),
            Some(100.0),
            Some((1.0, "USDC")),
        ),
    ])
}

#[test]
fn trades_are_summed_into_the_days_they_are_of() {
    let fills = turn_of_the_month();
    let (january_31, february_1) = (day(2025, 1, 31), day(2025, 2, 1));

    let ledger = Ledger::of(&[&fills], 0);
    let last = ledger.day(january_31).unwrap();
    assert_eq!(
        *last,
        DayPnl {
            closed: 100.0,
            fees: 1.0,
            trades: 1,
            other_fees: 0
        }
    );
    assert!(near(last.net(), 99.0));
    let first = ledger.day(february_1).unwrap();
    assert_eq!((first.trades, first.other_fees), (4, 1));
    assert!(near(first.closed, -30.0), "{}", first.closed);
    assert!(near(first.fees, 0.65), "{}", first.fees);
    assert!(near(first.net(), -30.65), "{}", first.net());
    assert_eq!(ledger.day(day(2025, 2, 2)), None);
    assert_eq!(ledger.first, Some(january_31));
    assert_eq!(ledger.whole_from, Some(january_31));

    // The months keep to their own days.
    let january = Summary::of(&ledger, month(2025, 1));
    assert_eq!((january.trading_days, january.total), (1, Some(99.0)));
    let february = Summary::of(&ledger, month(2025, 2));
    assert_eq!(february.trading_days, 1);
    assert!(near(february.total.unwrap(), -30.65));

    // An hour east of UTC the last minute of January is in February.
    let east = Ledger::of(&[&fills], 60);
    assert_eq!(east.day(january_31), None);
    assert_eq!(east.day(february_1).unwrap().trades, 5);
    assert!(near(east.day(february_1).unwrap().net(), 68.35));
    assert_eq!(east.first, Some(february_1));
    assert_eq!(Summary::of(&east, month(2025, 1)), Summary::NONE);
    // An hour west, February's first minute is still January's.
    let west = Ledger::of(&[&fills], -60);
    assert_eq!(west.day(january_31).unwrap().trades, 2);
    assert!(near(west.day(january_31).unwrap().net(), 58.5));
    assert_eq!(west.day(february_1).unwrap().trades, 3);

    // Another account's trades are added to the days, a trade of the same
    // id included; its own reach back only to its oldest.
    let other = Fills(vec![
        fill("z", at(2025, 2, 10, 9, 0), Some(5.0), None),
        fill("b", at(2025, 2, 1, 0, 0), Some(-40.0), Some((0.5, "USDC"))),
    ]);
    let recent = Fills(vec![fill("y", at(2025, 2, 10, 8, 0), Some(1.0), None)]);
    let both = Ledger::of(&[&fills, &other, &recent], 0);
    assert_eq!(both.day(february_1).unwrap().trades, 5);
    assert!(near(both.day(day(2025, 2, 10)).unwrap().net(), 6.0));
    assert_eq!(both.first, Some(january_31));
    assert_eq!(both.whole_from, Some(day(2025, 2, 10)));

    // No trades, no days.
    let none = Ledger::of(&[&Fills::default()], 0);
    assert_eq!((none.first, none.whole_from), (None, None));
    assert_eq!(none, Ledger::default());
}

/// An account's trades of March 2025, with one in the month either side.
fn march() -> Fills {
    let closed = |id: &str, time_ms: f64, closed: f64| fill(id, time_ms, Some(closed), None);
    Fills(vec![
        closed("after", at(2025, 4, 1, 0, 0), 999.0),
        closed("11", at(2025, 3, 11, 10, 0), -40.0),
        closed("10b", at(2025, 3, 10, 18, 0), 150.0),
        closed("10a", at(2025, 3, 10, 9, 0), 100.0),
        // It closed a dollar and paid a dollar: nothing either way.
        fill("5", at(2025, 3, 5, 9, 0), Some(1.0), Some((1.0, "USDC"))),
        closed("4", at(2025, 3, 4, 9, 0), -40.0),
        closed("3", at(2025, 3, 3, 9, 0), 100.0),
        closed("before", at(2025, 2, 28, 23, 59), -999.0),
    ])
}

#[test]
fn a_month_comes_to_its_total_its_win_rate_and_its_best_and_worst_day() {
    let ledger = Ledger::of(&[&march()], 0);
    let summary = Summary::of(&ledger, month(2025, 3));
    assert_eq!(
        summary,
        Summary {
            total: Some(270.0),
            wins: 2,
            losses: 2,
            best: Some((day(2025, 3, 10), 250.0)),
            // Of two days alike, the earlier.
            worst: Some((day(2025, 3, 4), -40.0)),
            trading_days: 5,
        }
    );
    // The day that made nothing is a trading day, and neither up nor down.
    assert_eq!(summary.win_rate(), Some(0.5));

    // A month with one day: it is the best and the worst.
    let april = Summary::of(&ledger, month(2025, 4));
    assert_eq!(april.best, Some((day(2025, 4, 1), 999.0)));
    assert_eq!(april.worst, april.best);
    assert_eq!((april.wins, april.losses), (1, 0));
    assert_eq!(april.win_rate(), Some(1.0));
    let february = Summary::of(&ledger, month(2025, 2));
    assert_eq!(february.win_rate(), Some(0.0));
    assert_eq!(february.total, Some(-999.0));

    // A month with none, and one whose only day made nothing.
    let may = Summary::of(&ledger, month(2025, 5));
    assert_eq!(may, Summary::NONE);
    assert_eq!(may.win_rate(), None);
    let flat = Fills(vec![fill("5", at(2025, 3, 5, 9, 0), None, None)]);
    let flat = Summary::of(&Ledger::of(&[&flat], 0), month(2025, 3));
    assert_eq!((flat.trading_days, flat.total), (1, Some(0.0)));
    assert_eq!(flat.win_rate(), None);
}

/// The day numbered `number` of `page`'s month.
fn cell(page: &Page, number: i64) -> DayCell {
    page.slots
        .iter()
        .find_map(|slot| match slot {
            Slot::Day(day) if day.number == number => Some(*day),
            _ => None,
        })
        .unwrap_or_else(|| panic!("the page has no day {number}"))
}

/// How the day numbered `number` is toned and how deep it is colored.
fn colored(page: &Page, number: i64) -> Option<(Tone, u8)> {
    match cell(page, number).what {
        What::Traded { tone, shade, .. } => Some((tone, shade)),
        _ => None,
    }
}

#[test]
fn a_page_lays_a_month_out_and_says_how_far_back_it_reaches() {
    let ledger = Ledger::of(&[&march()], 0);
    let today = day(2025, 3, 12);
    let page = Page::of(Some(&ledger), true, month(2025, 3), today, false);

    // Six weeks of slots, Monday first: March 2025 begins on a Saturday.
    assert_eq!((page.slots.len(), page.weeks), (SLOTS, 6));
    assert!(page.slots[..5].iter().all(|slot| *slot == Slot::Blank));
    assert_eq!(cell(&page, 1).day, day(2025, 3, 1));
    assert_eq!(page.slots[5], Slot::Day(cell(&page, 1)));
    assert_eq!(page.slots[35], Slot::Day(cell(&page, 31)));
    assert!(page.slots[36..].iter().all(|slot| *slot == Slot::Blank));

    // Days are colored by what they made beside the largest of the month.
    assert_eq!(colored(&page, 10), Some((Tone::Gain, 4)));
    assert_eq!(colored(&page, 3), Some((Tone::Gain, 2)));
    assert_eq!(colored(&page, 4), Some((Tone::Loss, 1)));
    assert_eq!(colored(&page, 5), Some((Tone::Flat, 0)));
    // The rest: no trades, today, and the days to come.
    assert_eq!(cell(&page, 1).what, What::Quiet);
    assert_eq!(
        (cell(&page, 12).today, cell(&page, 12).what),
        (true, What::Quiet)
    );
    assert!(!cell(&page, 11).today);
    assert_eq!(cell(&page, 13).what, What::Ahead);
    assert_eq!(cell(&page, 31).what, What::Ahead);
    // Today's month: nothing after it, February before it, nothing to say.
    assert!(page.earlier && !page.later && page.current);
    assert_eq!(page.note, None);
    assert_eq!(page.summary.total, Some(270.0));

    // The month of the oldest trade reported: the days before it are not
    // reported (they are not days without trades), and there is no going
    // further back.
    let february = Page::of(Some(&ledger), true, month(2025, 2), today, false);
    assert_eq!(cell(&february, 1).what, What::Unreported);
    assert_eq!(cell(&february, 27).what, What::Unreported);
    assert_eq!(colored(&february, 28), Some((Tone::Loss, 4)));
    assert!(!february.earlier && february.later && !february.current);
    let note = february.note.unwrap();
    assert_eq!(
        note.text,
        "No trades are reported before Feb 28 2025: an exchange returns only an account's latest."
    );
    assert_eq!(note.jump, None);

    // A month before that: nothing of it is known, and the way is to the
    // latest month that has trades.
    let january = Page::of(Some(&ledger), true, month(2025, 1), today, false);
    assert!((1..=31).all(|number| cell(&january, number).what == What::Unreported));
    let note = january.note.unwrap();
    assert!(
        note.text
            .starts_with("No trades in January 2025. No trades are reported before")
    );
    assert_eq!(note.jump, Some(month(2025, 4)));
    assert_eq!(january.summary, Summary::NONE);

    // A month after the trades with none: the nearest before it.
    let later = day(2025, 7, 15);
    let june = Page::of(Some(&ledger), true, month(2025, 6), later, false);
    let note = june.note.clone().unwrap();
    assert_eq!(note.text, "No trades in June 2025.");
    assert_eq!(note.jump, Some(month(2025, 4)));
    assert!(june.earlier && june.later);
    assert_eq!(cell(&june, 30).what, What::Quiet);

    // Before any report: the month alone.
    let waiting = Page::of(None, false, month(2025, 3), today, false);
    assert_eq!(cell(&waiting, 3).what, What::Quiet);
    assert_eq!(cell(&waiting, 13).what, What::Ahead);
    assert_eq!(
        (waiting.summary.clone(), waiting.note.clone()),
        (Summary::NONE, None)
    );
    assert!(!waiting.earlier);

    // An account that never traded says so once every account has arrived.
    let none = Ledger::default();
    let said = |settled, several| {
        Page::of(Some(&none), settled, month(2025, 3), today, several)
            .note
            .map(|note| note.text)
    };
    assert_eq!(said(false, false), None);
    assert_eq!(
        said(true, false).as_deref(),
        Some("No trades are reported for this account.")
    );
    assert_eq!(
        said(true, true).as_deref(),
        Some("No trades are reported for these accounts.")
    );

    // Several accounts whose trades reach back differently: the days
    // between show what is reported of them, and the page says so.
    let recent = Fills(vec![fill("r", at(2025, 3, 10, 12, 0), Some(-50.0), None)]);
    let both = Ledger::of(&[&march(), &recent], 0);
    let page = Page::of(Some(&both), true, month(2025, 3), today, true);
    assert_eq!(
        page.note.unwrap().text,
        "Before Mar 10 2025 not every account's trades are reported."
    );
    assert_eq!(page.summary.best, Some((day(2025, 3, 10), 200.0)));
    let april = Page::of(Some(&both), true, month(2025, 4), later, true);
    assert_eq!(april.note, None);

    // While older trades are on their way, no month they may be of reads as
    // final or as empty, and one after them does.
    let mut filling = both;
    filling.filling = true;
    for unfinished in [month(2025, 3), month(2025, 1)] {
        let page = Page::of(Some(&filling), false, unfinished, today, true);
        assert_eq!(
            page.note.unwrap().text,
            "Older trades are still loading: Mar 10 2025 and the days before it are not complete."
        );
    }
    let april = Page::of(Some(&filling), false, month(2025, 4), later, true);
    assert_eq!(april.note, None);
}

#[test]
fn figures_are_written_short_where_there_is_no_room() {
    for (amount, written) in [
        (0.0, "0"),
        (0.004, "0"),
        (-0.004, "0"),
        (12.5, "+12.50"),
        (-0.25, "-0.25"),
        (99.99, "+99.99"),
        (100.0, "+100"),
        (-950.4, "-950"),
        (999.6, "+1.00K"),
        (1_234.0, "+1.23K"),
        (-9_996.0, "-10.0K"),
        (-45_600.0, "-45.6K"),
        (99_960.0, "+100K"),
        (120_000.0, "+120K"),
        (999_600.0, "+1.00M"),
        (-1_200_000.0, "-1.20M"),
        (2_500_000_000.0, "+2.50B"),
    ] {
        assert_eq!(short(amount), written, "{amount}");
        assert!(written.len() <= 6, "{written}");
    }
    assert_eq!(short_usd(-1_234.0), "-$1.23K");
    assert_eq!(short_usd(50.25), "+$50.25");
    assert_eq!(short_usd(0.0), "$0");
    assert_eq!(short(f64::NAN), "--");
}

#[test]
fn a_day_is_told_in_whole() {
    let on = |what| DayCell {
        day: day(2024, 2, 22),
        number: 22,
        today: false,
        what,
    };
    let traded = |pnl| What::Traded {
        pnl,
        tone: Tone::Gain,
        shade: 4,
    };
    let pnl = DayPnl {
        closed: 50.0,
        fees: -0.25,
        trades: 2,
        other_fees: 0,
    };
    assert_eq!(
        told(&on(traded(pnl))),
        "Feb 22 2024: +$50.25 from 2 trades (closed +$50.00, fees -$0.25)"
    );
    let one = DayPnl {
        closed: -3.0,
        fees: 0.5,
        trades: 1,
        other_fees: 1,
    };
    assert_eq!(
        told(&on(traded(one))),
        "Feb 22 2024: -$3.50 from 1 trade (closed -$3.00, fees $0.50; 1 fee paid in another \
         asset is not counted)"
    );
    assert_eq!(told(&on(What::Quiet)), "Feb 22 2024: no trades");
    assert_eq!(told(&on(What::Unreported)), "Feb 22 2024: not reported");
    assert_eq!(told(&on(What::Ahead)), "Feb 22 2024");
}

#[test]
fn figures_fit_their_cells_from_the_narrowest_pane_up() {
    // A character of the app's font is 0.6 of its size wide, and a title's
    // are spaced 0.8 apart.
    let wide = |characters: usize, size: f32| characters as f32 * size * 0.6;
    let title = |characters: usize| characters as f32 * (10.0 * 0.6 + 0.8);

    // A day's cell is a seventh of the pane, less its line and its padding.
    let day = |pane: f32| pane / 7.0 - 1.0 - 2.0 * Room::of(pane).padding();
    // The narrowest pane is 320 with its border: six characters of small
    // text (`+12.3K`).
    let narrowest = 318.0;
    assert_eq!(Room::of(narrowest), Room::Tight);
    assert!(day(narrowest) >= wide(6, 10.0));
    assert_eq!(Room::of(TIGHT - 1.0), Room::Tight);
    // Then six of a figure's size, and then the figure to the cent.
    assert_eq!(Room::of(TIGHT), Room::Short);
    assert!(day(TIGHT) >= wide(6, 12.0));
    assert_eq!(Room::of(ROOMY - 1.0), Room::Short);
    assert_eq!(Room::of(ROOMY), Room::Full);
    assert!(day(ROOMY) >= wide(LONGEST, 12.0));

    // A figure of the summary is a fifth of the pane: written short
    // (`+$1.23K`) under a short title in a narrow one, and to the cent
    // under its whole title (`TRADING DAYS`) in any other.
    let stat = |pane: f32, padding: f32| pane / 5.0 - 1.0 - 2.0 * padding;
    assert!(stat(narrowest, NARROW_PADDING) >= wide(7, 12.0));
    assert!(stat(narrowest, NARROW_PADDING) >= title("WORST".len()));
    assert!(stat(NARROW, PADDING) >= wide(LONGEST - 1, 12.0));
    assert!(stat(NARROW, PADDING) >= title("TRADING DAYS".len()));
}

/// Where layout put the view whose test id is `id`, when it shows.
fn placed(app: &Headless, id: &str) -> Option<Bounds<Points>> {
    let nodes = app.screen().layout_nodes().into_iter();
    nodes
        .filter(|node| node.test_id.as_deref() == Some(id))
        .map(|node| node.bounds)
        .find(|bounds| bounds.size.width.0 > 0.0 && bounds.size.height.0 > 0.0)
}

/// Where the view `pnl-calendar-<id>` is, which shows.
fn part(app: &Headless, id: &str) -> Bounds<Points> {
    placed(app, &format!("pnl-calendar-{id}")).unwrap_or_else(|| panic!("{id} does not show"))
}

/// Whether the view `pnl-calendar-<id>` shows `text`.
fn says(app: &Headless, id: &str, text: &str) -> bool {
    let selector = format!("id:pnl-calendar-{id} >> text:{text}");
    app.screen().matches(&selector).unwrap()
}

/// The month the app's clock (UTC, as the tests' is) is in.
fn this_month() -> Month {
    Month::of(day_of(unix_ms(), 0))
}

/// The stubbed Hyperliquid account's one day of trades, as its cell is
/// told.
const FEBRUARY_22: &str = "label:Feb 22 2024: +$50.25 from 2 trades (closed +$50.00, fees -$0.25)";

/// A workspace of one PnL Calendar watching the stubbed account.
#[component]
fn Watching() -> impl IntoElement {
    workspace_of(WidgetKind::PnlCalendar, Some(account(USER)))
}

#[test]
fn the_calendar_shows_the_month_an_account_traded_in() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Watching>());
    // It opens on today's month, in which the stubbed account traded
    // nothing: it says so, and where its trades are.
    app.wait_for("Feb 2024 ›").unwrap();
    assert!(app.shows(&format!("No trades in {}.", this_month().title())));
    assert!(app.shows("Days: UTC+0"));
    assert!(says(&app, "total", "—") && says(&app, "days", "0"));
    for weekday in ["MON", "SUN"] {
        assert!(app.shows(weekday), "{weekday}");
    }

    app.press("id:pnl-calendar-nearest").unwrap();
    // February 22 2024 closed $50.00 and was paid a rebate of $0.25 on its
    // two trades.
    app.wait_for(FEBRUARY_22).unwrap();
    assert!(app.screen().matches("id:pnl-calendar-day-29").unwrap());
    assert!(says(&app, "total", "+$50.25"));
    assert!(says(&app, "win-rate", "100%"));
    assert!(says(&app, "best", "+$50.25") && says(&app, "worst", "+$50.25"));
    assert!(says(&app, "days", "1"));
    assert!(app.shows(
        "No trades are reported before Feb 22 2024: an exchange returns only an account's latest."
    ));
    // The days before the oldest trade reported are not reported; those
    // after it had none.
    assert!(
        app.screen()
            .matches("label:Feb 21 2024: not reported")
            .unwrap()
    );
    assert!(
        app.screen()
            .matches("label:Feb 23 2024: no trades")
            .unwrap()
    );
    assert!(!app.screen().matches("id:pnl-calendar-nearest").unwrap());

    // Blocks that meet edge to edge: the bar's cells, the summary's five,
    // and a week's seven days, which share the width.
    let left = |at: Bounds<Points>| at.origin.x.0;
    let right = |at: Bounds<Points>| at.origin.x.0 + at.size.width.0;
    let bottom = |at: Bounds<Points>| at.origin.y.0 + at.size.height.0;
    let meet = |a: f32, b: f32| (a - b).abs() < 0.5;
    // Equal shares of a row, but for the line a block owns (the last of a
    // row has none) and the whole points each is laid on.
    let alike =
        |a: Bounds<Points>, b: Bounds<Points>| (a.size.width.0 - b.size.width.0).abs() < 2.5;
    let (bar, grid) = (part(&app, "bar"), part(&app, "grid"));
    assert_eq!(bar.size.height, px(29.0));
    let (previous, next) = (part(&app, "previous"), part(&app, "next"));
    assert_eq!((previous.size.width, next.size.width), (px(28.0), px(28.0)));
    assert!(meet(left(previous), left(bar)) && meet(right(previous), left(next)));
    assert!(meet(right(part(&app, "today")), right(bar)));
    let stats = ["total", "win-rate", "best", "worst", "days"].map(|id| part(&app, id));
    assert!(meet(left(stats[0]), left(bar)) && meet(right(stats[4]), right(bar)));
    for pair in stats.windows(2) {
        assert!(meet(right(pair[0]), left(pair[1])));
        assert!(alike(pair[0], pair[1]));
    }
    let week: Vec<_> = (0..7).map(|at| part(&app, &format!("slot-{at}"))).collect();
    assert!(meet(left(week[0]), left(grid)) && meet(right(week[6]), right(grid)));
    for pair in week.windows(2) {
        assert!(meet(right(pair[0]), left(pair[1])));
        assert!(alike(pair[0], pair[1]));
    }
    // February 2024 is five weeks, which fill the grid; the sixth row is
    // not drawn.
    assert!(placed(&app, "pnl-calendar-slot-35").is_none());
    assert!(meet(bottom(part(&app, "slot-28")) + 1.0, bottom(grid)));
    assert!(week[0].size.height.0 >= 40.0);

    // Today's month again.
    app.press("id:pnl-calendar-today").unwrap();
    app.wait_for("Feb 2024 ›").unwrap();
    assert!(says(&app, "total", "—"));

    // The trades alone are asked for.
    let requests = asked(&network);
    assert!(count(&requests, "userFills", USER) >= 1);
    assert_eq!(count(&requests, "userFills", USER), requests.len());
}

/// One watching an account that never traded.
#[component]
fn Idle() -> impl IntoElement {
    workspace_of(WidgetKind::PnlCalendar, Some(account(IDLE)))
}

#[test]
fn an_account_that_never_traded_says_so() {
    let (mut app, _network) = start(nsh_testing::windowed_root::<Idle>());
    app.wait_for("No trades are reported for this account.")
        .unwrap();
    assert!(says(&app, "total", "—") && says(&app, "win-rate", "—"));
    assert!(!app.screen().matches("id:pnl-calendar-nearest").unwrap());
    assert!(placed(&app, "pnl-calendar-grid").is_some());
}

/// One watching an account whose requests are refused.
#[component]
fn Refused() -> impl IntoElement {
    workspace_of(WidgetKind::PnlCalendar, Some(account(LIMITED)))
}

#[test]
fn trades_that_cannot_be_read_are_said_and_not_shown_as_an_empty_month() {
    let (mut app, _network) = start(nsh_testing::windowed_root::<Refused>());
    app.wait_for(
        "Could not load trades: Hyperliquid's request limit for this connection was reached; \
         requests resume within a minute",
    )
    .unwrap();
    for id in ["bar", "summary", "weekdays", "grid"] {
        assert!(
            placed(&app, &format!("pnl-calendar-{id}")).is_none(),
            "{id}"
        );
    }
    assert!(
        app.screen()
            .matches("label:Change account: Hyperliquid 0x0000…00ff")
            .unwrap()
    );
}

/// One watching an address on TxFlow, which publishes no history: its
/// days are its trades' all the same.
#[component]
fn Flowing() -> impl IntoElement {
    workspace_of(WidgetKind::PnlCalendar, Some(txflow_account(USER)))
}

#[test]
fn a_txflow_address_has_its_days_from_its_trades() {
    let (mut app, network) = start(nsh_testing::windowed_root::<Flowing>());
    app.wait_for("Mar 2024 ›").unwrap();
    app.press("id:pnl-calendar-nearest").unwrap();
    // It closed $25.50 and paid $8.436.
    app.wait_for("label:Mar 13 2024: +$17.06 from 2 trades (closed +$25.50, fees $8.44)")
        .unwrap();
    assert!(says(&app, "total", "+$17.06") && says(&app, "days", "1"));

    // The latest trades, once, and nothing else.
    assert_eq!(
        asked_txflow(&network),
        [json!({ "type": "userFills", "user": USER, "limit": 100 })]
    );
    assert!(asked(&network).is_empty() && asked_lighter(&network).is_empty());
}

/// One watching an account on Hyperliquid and an address on Lighter.
#[component]
fn Everywhere() -> impl IntoElement {
    let saved = accounts(&[on("hyperliquid", USER), on("lighterxyz", TRADER)]);
    workspace_of(WidgetKind::PnlCalendar, Some(saved))
}

#[test]
fn accounts_on_several_exchanges_are_one_calendar() {
    let (mut app, _network) = start(nsh_testing::windowed_root::<Everywhere>());
    // The latest month either traded in: Lighter's.
    app.wait_for("Mar 2025 ›").unwrap();
    app.press("id:pnl-calendar-nearest").unwrap();
    app.wait_for("Before Mar 13 2025 not every account's trades are reported.")
        .unwrap();
    assert!(says(&app, "days", "1"));
    assert!(app.screen().matches("id:pnl-calendar-day-13").unwrap());
    assert!(
        app.screen()
            .matches("id:pnl-calendar-account >> text:2 accounts")
            .unwrap()
    );

    // A month back there is nothing, and the way on is to Hyperliquid's.
    app.press("id:pnl-calendar-previous").unwrap();
    app.wait_for("Feb 2024 ›").unwrap();
    assert!(app.shows(
        "No trades in February 2025. Before Mar 13 2025 not every account's trades are reported."
    ));
    app.press("id:pnl-calendar-nearest").unwrap();
    app.wait_for(FEBRUARY_22).unwrap();
    assert!(says(&app, "total", "+$50.25"));
    // And on from there, a month at a time.
    app.press("id:pnl-calendar-next").unwrap();
    app.wait_for(
        "No trades in March 2024. Before Mar 13 2025 not every account's trades are reported.",
    )
    .unwrap();
    assert!(app.screen().matches("id:pnl-calendar-day-31").unwrap());
}
