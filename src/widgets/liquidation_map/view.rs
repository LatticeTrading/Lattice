//! The Liquidation Map's view, a column of full-width blocks:
//!
//! - its bar: the coin mapped, which opens the picker of those there are
//!   ([`Picker`]), and how far from the price the map reaches;
//! - what is wrong, as a strip hidden while nothing is: a request that
//!   failed, or positions that are old;
//! - the plot ([`XyPlot`]): the price across, the mark in the middle, a bar
//!   a step for each exchange, stacked, and a line a side that adds them up
//!   from the mark outward. The lines have a scale of their own, so what
//!   each comes to is over the plot, with what lies past the map's end. The pointer reads a step: its prices, what each
//!   exchange has there and the largest wallets in it;
//! - what a pinned move sets off, a line an exchange ([`chain`]), while one
//!   is pinned: a press on the plot pins the move through the step under it;
//! - its strip: what part of the open interest is on the map, an exchange
//!   each in the color of its bars, or why it has none. The tooltip accounts
//!   for every dollar followed.

use std::rc::Rc;

use nsh_core::{LineHeight, prelude::*};

use super::{
    cascade::{Cascade, End},
    session::{self, Asset, MapSession, Part, Pinned, Shown, Stands},
    settings::{COUNTED, LiquidationMapSettings, POOLED, RANGE},
    tally::{Map, Mine, Pin, Place, Side, Stack},
};
use crate::{
    data::{ferris::Venue, portfolio::Direction},
    exchanges, format,
    shell::clock::{self, Clock, ClockPrefs},
    theme::{self, Role},
    ui,
    widgets::{
        TabContext,
        common::{
            Shared,
            access::warning,
            accounts::WalletNames,
            choice::{Choice as _, choice_select},
            figures::NONE,
            plot::{AREA_ORIGIN, RIGHT},
            search_picker::Picker,
            strip_cell, table,
            xy_plot::{
                Aim, Axis, Bars, Ends, Figure, Gaps, Hit, HitPress, Layer, Line, Marker, Readout,
                Scale, XyLook, XyPlot,
            },
        },
    },
};

/// What its test ids start with.
pub(super) const ID: &str = "liquidation-map";
/// The range select's width in the bar: `Range ±20%` and its padding.
const SELECT_WIDTH: f32 = 104.0;
/// The color of each exchange's bars, by its place among [`COUNTED`]: its
/// own, whichever others show.
const INKS: [Role; COUNTED.len()] = [theme::LINK_BLUE, theme::LINK_ORANGE, theme::LINK_GREEN];
/// What the running total is drawn in, and how wide.
const RUNNING: Role = theme::TEXT_MUTED;
const RUNNING_WIDTH: f32 = 1.5;
/// The room over the plot for what each side is: two lines of small text.
const HEAD: f32 = 28.0;
const HEAD_LINE: f32 = 13.0;
/// How much of a bar's color is left where a pinned move doesn't take it out.
const LEFT: f32 = 0.3;
/// The strip: a line an exchange, or all of them on one where the pane is
/// wide enough for this much each.
const STRIP_LINE: f32 = 28.0;
const STRIP_CELL: f32 = 300.0;
/// The square that says which bars are an exchange's.
const SWATCH: f32 = 8.0;
/// How far down it is beside the first of several lines of text.
const SWATCH_DOWN: f32 = 4.0;
/// What is said of the markets builders run on an exchange.
const UNTRACKED: &str = "Builder markets aren't tracked";
/// The longest a wallet's name is in the box beside the pointer.
const NAME_LENGTH: usize = 20;

fn ink(exchange: &str) -> Role {
    let at = COUNTED.iter().position(|venue| *venue == exchange);
    at.map_or(theme::TEXT_FAINT, |at| INKS[at])
}

/// What a side's positions are called.
fn side_name(direction: Direction) -> &'static str {
    match direction {
        Direction::Long => "Longs",
        Direction::Short => "Shorts",
    }
}

const SIDES: [Direction; 2] = [Direction::Long, Direction::Short];

/// What the plot draws of `map`, which is nothing while it has no bars: with
/// a move pinned, what that takes out filled and the rest faint.
pub(super) fn figure(map: &Map, pinned: Option<&Pinned>) -> Figure {
    let mut figure = Figure {
        across: Axis {
            name: "",
            scale: Scale::Linear,
            ends: Ends::Fit,
            written: format::price_text,
        },
        up: Axis {
            name: "",
            scale: Scale::Linear,
            ends: Ends::Fit,
            written: format::compact_usd,
        },
        layers: Vec::new(),
        markers: Vec::new(),
        corners: None,
        grid: true,
    };
    let Some(mark) = map.mark() else {
        return figure;
    };
    let reach = map.range.reach();
    figure.across.ends = Ends::Fixed(mark * (1.0 - reach), mark * (1.0 + reach));

    // From the left: the furthest long first, then the shorts outward.
    let steps = 0..map.range.steps();
    let place = |direction| move |step| Place { direction, step };
    let longs: Vec<Place> = steps.clone().rev().map(place(Direction::Long)).collect();
    let shorts: Vec<Place> = steps.map(place(Direction::Short)).collect();
    let middle = |place: &Place| {
        let (near, far) = map.between(*place);
        mark * (1.0 + (near + far) / 2.0)
    };
    let mut stacked = Vec::new();
    for stack in &map.stacks {
        let bars = |held: &dyn Fn(&Place) -> f64, ink| Bars {
            points: longs
                .iter()
                .chain(&shorts)
                .map(|place| (middle(place), Some(held(place))))
                .collect(),
            ink,
        };
        let all = |place: &Place| stack.side(place.direction).steps[place.step].value;
        let ink = ink(stack.exchange);
        let Some(pinned) = pinned else {
            stacked.push(bars(&all, ink));
            continue;
        };
        let direction = pinned.pin.direction;
        let count = pinned.of(stack.exchange).map_or(0, |effect| effect.taken);
        let taken = stack.side(direction).taken(count, stack.mark);
        let out = |place: &Place| {
            if place.direction == direction {
                taken[place.step]
            } else {
                0.0
            }
        };
        stacked.push(bars(&out, ink));
        let stays = |place: &Place| (all(place) - out(place)).max(0.0);
        stacked.push(bars(&stays, ink.opacity(LEFT)));
    }
    figure.layers.push(Layer::Stack(stacked));

    let tallest = longs
        .iter()
        .chain(&shorts)
        .map(|place| map.height(*place))
        .fold(0.0, f64::max);
    let last = map.range.steps() - 1;
    let most = SIDES
        .map(|direction| map.running(place(direction)(last)))
        .into_iter()
        .fold(0.0, f64::max);
    if most > 0.0 {
        // Both sides on one scale, on which the larger total is as high as
        // the tallest bar.
        let scale = tallest / most;
        for side in [&longs, &shorts] {
            let line = side
                .iter()
                .map(|place| (middle(place), Some(map.running(*place) * scale)));
            figure.layers.push(Layer::Line(Line {
                points: line.collect(),
                ink: RUNNING,
                width: RUNNING_WIDTH,
                dashed: false,
                gaps: Gaps::Left,
            }));
        }
    } else {
        // Bars that are all nothing have no height to fit.
        figure.up.ends = Ends::Fixed(0.0, 1e6);
    }

    figure.markers.push(Marker {
        x: mark,
        label: format!("Mark {}", format::price_text(mark)),
        ink: theme::TEXT,
    });
    figure.markers.extend(map.mine.iter().filter_map(|mine| {
        Some(Marker {
            x: map.moved(mine.price, mine.mark)?,
            label: own(mine, map),
            ink: theme::ACCENT,
        })
    }));
    if let Some(Pinned { pin, .. }) = pinned {
        let price = mark * (1.0 + pin.moved);
        figure.markers.push(Marker {
            x: price,
            label: format!("Pinned {}", format::price_text(price)),
            ink: theme::ACCENT,
        });
    }
    figure
}

/// What `made` says of a move of `moved` on an exchange, as a chain from who
/// is forced out to where it ends: `To 48310.0 (-2%): $18.00M of longs forced
/// out → selling reaches 48150.0 → $2.000M more → stops at 48140.0`.
pub(super) fn chain(pin: Pin, made: &Cascade) -> String {
    let price = format::price_text;
    // Within a group of prices it is an estimate.
    let about = if made.estimated { "about " } else { "" };
    let (whom, does) = match pin.direction {
        Direction::Long => ("longs", "selling"),
        Direction::Short => ("shorts", "buying"),
    };
    let sign = if pin.moved > 0.0 { "+" } else { "" };
    // To the thousandth of a percent: a step is a tenth of one at least.
    let percent = format::quantity((pin.moved * 1e5).round() / 1e3);
    let to = format!("To {} ({sign}{percent}%):", price(made.pin));
    let Some((first, more)) = made.rounds.split_first() else {
        return format!("{to} no followed {whom} forced out");
    };
    let mut said = vec![format!(
        "{to} {} of {whom} forced out",
        format::compact_usd(first.value)
    )];
    if !more.is_empty() {
        if let Some(reached) = first.reached {
            said.push(format!("{does} reaches {about}{}", price(reached)));
        }
        let value = more.iter().map(|round| round.value).sum();
        let rounds = match more.len() {
            1 => String::new(),
            count => format!(" in {count} rounds"),
        };
        said.push(format!("{} more{rounds}", format::compact_usd(value)));
    }
    let last = made.rounds.last().and_then(|round| round.reached);
    said.push(match made.end {
        End::Stops => format!("stops at {about}{}", price(last.unwrap_or(made.pin))),
        End::BookEnds(at) => format!("book ends at {}; further effect unknown", price(at)),
        End::ShortOfPin(at) => format!("book ends at {}", price(at)),
        End::Waiting => "reading the order book…".to_owned(),
        End::NoBook => "no order book to fill it against".to_owned(),
        End::Pool => "closed against its pool, no price effect".to_owned(),
    });
    said.join(" → ")
}

/// What a cascade rests on, for its tooltip.
fn assumed(exchange: &str, made: &Cascade) -> String {
    if POOLED.contains(&exchange) {
        return format!(
            "{} has no order book: its positions are held against a pool, which takes those that \
             are liquidated. So closing them moves no price there, and forces nobody else out.\n\
             Wallets that aren't followed are left out, so the total may be higher.",
            exchanges::display_name(exchange)
        );
    }
    let mut said = vec![
        "Worked out from the positions followed here and the order book as it is now.".to_owned(),
        "Wallets that aren't followed are left out, so the total may be higher. No new orders \
         arrive and each position is closed whole, so the price effect may be lower."
            .to_owned(),
    ];
    if made.estimated {
        said.push(
            "Past the exchange's finest levels the book comes grouped by price: where the price \
             gets to within a group is an estimate."
                .to_owned(),
        );
    }
    if matches!(made.end, End::BookEnds(_) | End::ShortOfPin(_)) {
        said.push(
            "The book has no more levels to read: nothing is said of what lies past its end."
                .to_owned(),
        );
    }
    said.extend(Venue::of(exchange).liquidates.map(str::to_owned));
    said.join("\n")
}

/// `name` cut to what the box has room for.
fn cut(name: String) -> String {
    if name.chars().count() <= NAME_LENGTH {
        return name;
    }
    let kept: String = name.chars().take(NAME_LENGTH - 1).collect();
    format!("{kept}…")
}

/// What the box says of the step `place` is: its prices, what each exchange
/// has there, what it comes to from the mark on, and the largest wallets, by
/// the name `named` has for an address or their own.
pub(super) fn read(
    map: &Map,
    place: Place,
    named: impl Fn(&str) -> Option<String>,
) -> Option<Readout> {
    let mark = map.mark()?;
    let (near, far) = map.between(place);
    let price = |away: f64| format::price_text(mark * (1.0 + away));
    let percent = format::signed_percent;
    let mut rows = vec![(
        "Price".to_owned(),
        format!("{} to {}", price(near), price(far)),
        theme::TEXT_MUTED,
    )];
    let mut wallets = Vec::new();
    for stack in &map.stacks {
        let step = &stack.side(place.direction).steps[place.step];
        let ink = ink(stack.exchange);
        let held = if step.wallets == 0 {
            "none followed".to_owned()
        } else {
            let s = if step.wallets == 1 { "" } else { "s" };
            let value = format::compact_usd(step.value);
            format!("{value}, {} wallet{s}", step.wallets)
        };
        rows.push((
            exchanges::display_name(stack.exchange).to_owned(),
            held,
            ink,
        ));
        wallets.extend(step.largest.iter().map(|wallet| (wallet, ink)));
    }
    rows.push((
        "Running total".to_owned(),
        format::compact_usd(map.running(place)),
        RUNNING,
    ));
    wallets.sort_by(|(a, _), (b, _)| b.value.total_cmp(&a.value));
    let largest = wallets.into_iter().take(3).map(|(wallet, ink)| {
        let own = wallet.address.as_deref().and_then(&named);
        let name = own.unwrap_or_else(|| wallet.called.clone());
        (cut(name), format::compact_usd(wallet.value), ink)
    });
    rows.extend(largest);
    Some(Readout {
        title: format!(
            "{} liquidated, {} to {}",
            side_name(place.direction),
            percent(near),
            percent(far)
        ),
        rows,
    })
}

/// A share as the strip writes it: whole percents, and a dash for one that
/// is not known.
fn share(share: Option<f64>) -> String {
    match share.map(|share| share * 100.0) {
        None => NONE.to_owned(),
        Some(percent) if percent > 0.0 && percent < 0.5 => "under 1%".to_owned(),
        Some(percent) => format!("{}%", format::grouped(percent, 0)),
    }
}

/// What the strip says of an exchange: how much of its open interest is on
/// the map, or why it has no bars.
pub(super) fn standing(part: &Part, stack: Option<&Stack>) -> String {
    let name = exchanges::display_name(part.exchange);
    match (&part.stands, stack) {
        (Stands::Mapped, Some(stack)) => {
            let covered = &stack.coverage;
            if part.filling {
                let long = share(covered.long);
                return format!("{name}: Reading positions, {long} of longs so far");
            }
            let (long, short) = (share(covered.mapped_long), share(covered.mapped_short));
            if long == short && long != NONE {
                return format!("{name}: {long} of longs and shorts");
            }
            format!("{name}: {long} of longs, {short} of shorts")
        }
        (Stands::Loading | Stands::Mapped, _) => format!("{name}: Loading…"),
        (Stands::Failed(_), _) => format!("{name}: Could not load its positions"),
        (Stands::Uncounted, _) => format!("{name}: Lattice's server has not counted it"),
        // It may be a builder's market there, which its own are not.
        (Stands::Unlisted, _) if Venue::of(part.exchange).hosts_builders => {
            format!("{name} has no such market of its own")
        }
        (Stands::Unlisted, _) => format!("{name} doesn't list this market"),
        (Stands::Builders, _) => format!("{name}: {UNTRACKED}"),
    }
}

/// Where every dollar followed on `side` is: `Longs: $64.10M followed: …`.
fn accounted(name: &str, side: &Side, map: &Map) -> String {
    let reach = format::grouped(map.range.reach() * 100.0, 0);
    let parts = [
        (side.mapped(), format!("within {reach}%")),
        (side.beyond, "further away".to_owned()),
        (side.without, "without a liquidation price".to_owned()),
        (side.unread, "whose price was not read".to_owned()),
        (side.rest, "in small positions".to_owned()),
    ];
    let said: Vec<String> = parts
        .into_iter()
        .filter(|(value, _)| *value > 0.0)
        .map(|(value, what)| format!("{} {what}", format::compact_usd(value)))
        .collect();
    let total = format::compact_usd(side.total());
    if said.is_empty() {
        format!("{name}: none followed.")
    } else {
        format!("{name}: {total} followed: {}.", said.join(", "))
    }
}

/// The whole of what the strip says of an exchange, for its tooltip.
pub(super) fn detail(part: &Part, map: &Map) -> String {
    let stack = stack_of(map, part);
    let mut said = vec![standing(part, stack)];
    if let Stands::Failed(why) = &part.stands {
        said.push(why.clone());
    }
    if part.stands == Stands::Unlisted && Venue::of(part.exchange).hosts_builders {
        said.push(format!("{UNTRACKED}."));
    }
    if let Some(stack) = stack {
        let covered = &stack.coverage;
        let all = [covered.mapped_long, covered.mapped_short].map(share) == ["100%", "100%"];
        let rest = if all { "" } else { " The rest is not known." };
        said.push(format!(
            "How much of one side's open interest is held by wallets followed here, with a known \
             liquidation price.{rest}"
        ));
        if stack.coverage.mapped_long.is_none() || stack.coverage.mapped_short.is_none() {
            said.push("A dash: the market's open interest is not known.".to_owned());
        }
        said.push(accounted("Longs", &stack.long, map));
        said.push(accounted("Shorts", &stack.short, map));
        if stack.cross {
            said.push(
                "A cross-margin liquidation price moves with the wallet's other positions."
                    .to_owned(),
            );
        }
        let mine = map.mine.iter().filter(|m| m.exchange == stack.exchange);
        said.extend(mine.map(|mine| format!("{}.", own(mine, map))));
    }
    said.join("\n")
}

fn stack_of<'a>(map: &'a Map, part: &Part) -> Option<&'a Stack> {
    let mut stacks = map.stacks.iter();
    stacks.find(|stack| stack.exchange == part.exchange)
}

/// What a side comes to on the map, which is where its line ends:
/// `Longs $64.10M`.
pub(super) fn within(map: &Map, direction: Direction) -> String {
    let step = map.range.steps() - 1;
    let total = format::compact_usd(map.running(Place { direction, step }));
    format!("{} {total}", side_name(direction))
}

/// What lies past the map's end on a side: `$1.284B past -20%`.
pub(super) fn beyond(map: &Map, direction: Direction) -> String {
    let past: f64 = map.stacks.iter().map(|s| s.side(direction).beyond).sum();
    let reach = format::grouped(map.range.reach() * 100.0, 0);
    let sign = match direction {
        Direction::Long => '-',
        Direction::Short => '+',
    };
    format!("{} past {sign}{reach}%", format::compact_usd(past))
}

/// What the strip over the plot warns of: exchanges whose positions could
/// not be asked again, and those whose newest are old.
pub(super) fn warnings(shown: &Shown, prefs: ClockPrefs) -> Option<String> {
    let several = shown.parts.len() > 1;
    let mut said = Vec::new();
    for part in &shown.parts {
        let name = exchanges::display_name(part.exchange);
        if let Stands::Failed(why) = &part.stands {
            said.push(format!("Could not load {name}'s positions: {why}."));
        }
        if let Some(why) = &part.behind {
            said.push(format!(
                "Could not refresh {name}'s positions ({why}): showing them as they last came."
            ));
        }
        let old = part.old.map(|read| match read {
            Some(ms) => {
                let at = clock::format_day_time((ms / 1000.0).floor() as i64, prefs);
                format!("Positions as of {at}")
            }
            None => "Positions are not being read".to_owned(),
        });
        said.extend(old.map(|old| {
            if several {
                format!("{name}: {old}.")
            } else {
                format!("{old}.")
            }
        }));
    }
    (!said.is_empty()).then(|| said.join(" "))
}

/// What the plot says in its middle with nothing to draw.
pub(super) fn status(shown: &Shown) -> String {
    let waits = |part: &Part| matches!(part.stands, Stands::Loading | Stands::Mapped);
    if shown.parts.iter().any(waits) {
        return "Loading positions…".to_owned();
    }
    let said = shown.parts.iter().map(|part| standing(part, None));
    said.collect::<Vec<_>>().join("\n")
}

/// Where one of the wallet's own positions is liquidated: `Your long 45210.0`,
/// with its exchange where the map shows several.
fn own(mine: &Mine, map: &Map) -> String {
    let on = if map.stacks.len() > 1 {
        format!(" on {}", exchanges::display_name(mine.exchange))
    } else {
        String::new()
    };
    let way = mine.direction.label().to_lowercase();
    format!("Your {way}{on} {}", format::price_text(mine.price))
}

/// What the map is to assistive tech.
fn spoken(shown: &Shown, asset: &str) -> String {
    let map = &shown.map;
    let mut said = SIDES.map(|direction| within(map, direction)).to_vec();
    said.extend(map.mine.iter().map(|mine| own(mine, map)));
    format!(
        "{asset} liquidations by price, {}: {}",
        map.range.label(),
        said.join(", ")
    )
}

/// The Liquidation Map of `session`, as its tab's settings say.
pub(super) fn map_view(session: &Rc<MapSession>, tab: &TabContext<LiquidationMapSettings>) -> View {
    let picking = session.picking;
    // A tab that is not shown has no picker open.
    let is_shown = tab.shown;
    effect(move || {
        if !is_shown.get() && picking.get_untracked() {
            picking.set(false);
        }
    });
    // Escape goes on after it, so what else it closes closes with it.
    let holds = {
        let pinned = session.pinned;
        computed(move || is_shown.get() && pinned.with(Option::is_some))
    };
    let pins = session.clone();
    effect(move || {
        if holds.get() {
            let passed = KeyOptions {
                pass_through: true,
                ..KeyOptions::default()
            };
            let pins = pins.clone();
            on_key_with("escape", passed, move |_| pins.unpin());
        }
    });
    let clock = use_context::<Clock>();
    let trouble = {
        let session = session.clone();
        move || {
            let prefs = clock.map(Clock::get).unwrap_or_default();
            session
                .trouble()
                .or_else(|| session.shown.with(|shown| warnings(&shown.0, prefs)))
        }
    };
    table::frame(ID)
        .child(
            table::bar()
                .child(asset_cell(session, tab))
                .child(choice_select(tab, &RANGE, SELECT_WIDTH)),
        )
        .child(warning(trouble).test_id(&format!("{ID}-warning")))
        .child(plot(session, tab))
        .child(effects(session))
        .child(strip(session))
}

/// The coin mapped, which opens the picker of the others.
fn asset_cell(session: &Rc<MapSession>, tab: &TabContext<LiquidationMapSettings>) -> View {
    let (saved, picking) = (tab.settings, session.picking);
    let asset = computed(move || saved.with(|settings| settings.asset().to_owned()));
    let anchor = element_ref();
    let panel = {
        let (session, tab) = (session.clone(), tab.clone());
        dynamic(move || picking.get().then(|| picker(&session, &tab, &anchor)))
    };
    view()
        .element_ref(&anchor)
        .h_full()
        .flex_1()
        .min_w(px(0.0))
        .flex_row()
        .items_center()
        .gap(px(7.0))
        .px(px(10.0))
        .role(AccessibilityRole::Button)
        .label(move || format!("Change asset: {}", asset.get()))
        .accessibility_state(move || AccessibilityState {
            expanded: Some(picking.get()),
            has_popup: true,
            ..Default::default()
        })
        .test_id(&format!("{ID}-asset"))
        .hover(|s| s.bg(theme::PANEL))
        .active(|s| s.bg(theme::BORDER))
        .on_press(move || picking.set(true))
        .child(
            text(move || asset.get())
                .min_w(px(0.0))
                .truncate()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(text("▾").flex_none().text_color(theme::TEXT_FAINT))
        .child(panel)
}

/// The picker of the coins the exchanges shown have positions in.
fn picker(
    session: &Rc<MapSession>,
    tab: &TabContext<LiquidationMapSettings>,
    anchor: &ElementRef,
) -> Overlay {
    let (saved, assets, typed) = (tab.settings, session.assets, session.typed);
    let choices: Memo<Vec<Asset>> =
        computed(move || assets.with(|assets| typed.with(|typed| session::found(assets, typed))));
    let picker = Picker {
        id: ID,
        title: "Asset",
        placeholder: "Search assets…",
        label: "Search assets",
        open: session.picking,
        text: typed,
        current: computed(move || saved.with(|settings| settings.asset().to_owned())),
        choices,
    };
    let held = session.clone();
    let said = move || {
        if !choices.with(Vec::is_empty) {
            return None;
        }
        Some(if held.has_census() {
            "No asset found.".to_owned()
        } else {
            held.trouble().unwrap_or_else(|| "Loading…".to_owned())
        })
    };
    let tab = tab.clone();
    picker.panel(anchor, said, move |coin: &String| {
        tab.save(&saved.get_untracked().with_asset(coin));
    })
}

/// The plot, with what each side is over it.
fn plot(session: &Rc<MapSession>, tab: &TabContext<LiquidationMapSettings>) -> View {
    let (saved, shown) = (tab.settings, session.shown);
    let pinned = session.pinned;
    let drawn = computed(move || {
        shown.with(|shown| pinned.with(|pinned| Shared::new(figure(&shown.0.map, pinned.as_ref()))))
    });
    let names = WalletNames::get();
    let pins = session.clone();
    let trouble = {
        let session = session.clone();
        computed(move || (!session.has_census()).then(|| session.trouble()).flatten())
    };
    let look = XyLook {
        id: ID,
        head: HEAD,
        label: Box::new(move || {
            saved.with(|settings| shown.with(|shown| spoken(&shown.0, settings.asset())))
        }),
        // The strip over it says what is wrong with the census.
        status: computed(move || match trouble.get() {
            Some(_) => "No positions to show.".into(),
            None => shown.with(|shown| status(&shown.0)).into(),
        }),
        aim: Aim::Across,
        read: Box::new(move |hit: &Hit| {
            shown
                .with(|shown| {
                    let place = shown.0.map.at(hit.x)?;
                    read(&shown.0.map, place, |address| names.name_of(address))
                })
                .unwrap_or_default()
        }),
        press: Some(HitPress {
            offered: Box::new(|_| true),
            press: Box::new(move |hit| {
                let pin = shown.with_untracked(|shown| {
                    let map = &shown.0.map;
                    Some(map.pin(map.at(hit.x)?))
                });
                if let Some(pin) = pin {
                    pins.press(pin);
                }
            }),
        }),
        zoom: false,
        edges: None,
    };
    let empty = move || shown.with(|shown| shown.0.map.stacks.is_empty());
    let head = view()
        .absolute()
        .left(px(AREA_ORIGIN.0))
        .right(px(RIGHT))
        .top(px(AREA_ORIGIN.1 / 2.0))
        .flex_row()
        .justify_between()
        .text_size(px(10.0))
        .style_when(empty, |s| s.hidden())
        .children(SIDES.map(|direction| {
            let line = |said: Text, ink: Role| {
                let said = match direction {
                    Direction::Long => said.text_left(),
                    Direction::Short => said.text_right(),
                };
                said.h(px(HEAD_LINE)).number_of_lines(1).text_color(ink)
            };
            view()
                .flex_1()
                .min_w(px(0.0))
                .flex_col()
                .child(line(
                    text(move || shown.with(|shown| within(&shown.0.map, direction)))
                        .tabular_nums(),
                    theme::TEXT,
                ))
                .child(line(
                    text(move || shown.with(|shown| beyond(&shown.0.map, direction)))
                        .tabular_nums(),
                    theme::TEXT_MUTED,
                ))
        }));
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .relative()
        .flex_col()
        .child(XyPlot::new(drawn).view(look))
        .child(head)
}

/// What the pinned move sets off, a line an exchange, as many lines of text
/// as it takes; hidden while nothing is pinned. Escape lets go of the pin.
fn effects(session: &Rc<MapSession>) -> View {
    let pinned = session.pinned;
    let exchanges = computed(move || {
        pinned.with(|pinned| {
            let effects = pinned.iter().flat_map(|pinned| &pinned.effects);
            effects.map(|(exchange, _)| *exchange).collect::<Vec<_>>()
        })
    });
    view().w_full().flex_none().flex_col().child(each(
        move || exchanges.get(),
        |exchange: &&'static str| *exchange,
        move |exchange, _| set_off(pinned, exchange.get_untracked()),
    ))
}

/// The line of what the pinned move sets off on `exchange`.
fn set_off(pinned: Memo<Option<Pinned>>, exchange: &'static str) -> View {
    let of = move |said: &dyn Fn(Pin, &Cascade) -> String| {
        pinned.with(|pinned| {
            let made = pinned.as_ref();
            let made = made.and_then(|pinned| Some((pinned.pin, pinned.of(exchange)?)));
            made.map_or_else(String::new, |(pin, made)| said(pin, made))
        })
    };
    let says = move || of(&chain);
    view()
        .w_full()
        .flex_none()
        .flex_row()
        .items_start()
        .px(px(10.0))
        .py(px(5.0))
        .gap(px(10.0))
        .border_t_1()
        .border_color(theme::BORDER)
        .bg(theme::SURFACE)
        .text_size(px(11.0))
        .text_color(theme::TEXT)
        .role(AccessibilityRole::Text)
        .label(move || format!("{}: {}", exchanges::display_name(exchange), says()))
        .test_id(&format!("{ID}-effect-{exchange}"))
        .tooltip(ui::hint(move || of(&|_, made| assumed(exchange, made))))
        .child(
            view()
                .size(px(SWATCH))
                .flex_none()
                .mt(px(SWATCH_DOWN))
                .bg(ink(exchange)),
        )
        .child(
            text(says)
                .flex_1()
                .min_w(px(0.0))
                .tabular_nums()
                .line_height(LineHeight::Multiple(1.5)),
        )
}

/// The strip under the plot: a cell an exchange, side by side where they
/// have the room, else one under the other. Hidden where there is no census
/// to say anything of.
fn strip(session: &Rc<MapSession>) -> View {
    let shown = session.shown;
    let exchanges = computed(move || {
        shown.with(|shown| {
            let parts = shown.0.parts.iter();
            parts.map(|part| part.exchange).collect::<Vec<_>>()
        })
    });
    let absent = {
        let session = session.clone();
        move || !session.has_census() && session.trouble().is_some()
    };
    let width = signal(0.0_f32);
    let beside = computed(move || width.get() >= STRIP_CELL * exchanges.with(Vec::len) as f32);
    let cells = dynamic(move || {
        let beside = beside.get();
        let cells = exchanges.with(|exchanges| {
            let cell = |(at, exchange): (usize, &&'static str)| {
                let cell = covered(shown, exchange);
                let cell = if beside {
                    cell.flex_1().min_w(px(0.0))
                } else {
                    cell.flex_none().w_full()
                };
                match (at, beside) {
                    (0, _) => cell,
                    (_, true) => cell.border_l_1().border_color(theme::BORDER),
                    (_, false) => cell.border_t_1().border_color(theme::BORDER),
                }
            };
            exchanges.iter().enumerate().map(cell).collect::<Vec<_>>()
        });
        let strip = view().w_full();
        let strip = if beside {
            strip.flex_row()
        } else {
            strip.flex_col()
        };
        Some(strip.children(cells))
    });
    view()
        .w_full()
        .flex_none()
        .border_t_1()
        .border_color(theme::BORDER)
        .bg(theme::SURFACE)
        .text_size(px(11.0))
        .text_color(theme::TEXT_MUTED)
        .style_when(absent, |s| s.hidden())
        .on_layout(move |bounds: &Bounds<Points>| {
            let measured = bounds.size.width.0;
            if width.get_untracked() != measured {
                width.set(measured);
            }
        })
        .child(cells)
}

/// The cell of `exchange`: the color of its bars, and how much of its open
/// interest they are.
fn covered(shown: Memo<Shared<Shown>>, exchange: &'static str) -> View {
    let of = move |said: fn(&Part, &Map) -> String| {
        shown.with(|shown| {
            let mut parts = shown.0.parts.iter();
            let part = parts.find(|part| part.exchange == exchange);
            part.map_or_else(String::new, |part| said(part, &shown.0.map))
        })
    };
    let says = move || of(|part, map| standing(part, stack_of(map, part)));
    view()
        .h(px(STRIP_LINE))
        .flex_row()
        .items_center()
        .pl(px(10.0))
        .child(view().size(px(SWATCH)).flex_none().bg(ink(exchange)))
        .child(strip_cell(text(says).tabular_nums()))
        .role(AccessibilityRole::Text)
        .label(says)
        .test_id(&format!("{ID}-covered-{exchange}"))
        .tooltip(ui::hint(move || of(detail)))
}
