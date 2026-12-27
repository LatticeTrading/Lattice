//! The Futures Curve's view, a column of full-width blocks:
//!
//! - what is to be said, as strips hidden while there is nothing to say:
//!   what did not come, and the contracts whose day of expiry is not known;
//! - the plot ([`XyPlot`]): days to expiry across, by their square root so
//!   the near ones are apart, and the basis a year up. An exchange has a
//!   color, and what settles in the coin is dashed. Over it the coin's badge,
//!   which opens the picker ([`super::picker`]);
//! - a strip: each line's stroke and name, with what the coin's perpetual
//!   pays there in funding a year;
//! - the table ([`Shown`]): a row a contract, its exchange's logo before its
//!   name.
//!
//! A press on a dot or on a row sends the contract to the widget's link
//! color.

use std::rc::Rc;

use nsh_core::prelude::*;

use super::{
    curve::{Contract, Curve, Line},
    picker,
    session::{CurveSession, LOADING},
    settings::{Column, CurveSettings},
};
use crate::{
    format,
    shell::clock::{self, ClockPrefs},
    theme::{self, Role},
    ui,
    widgets::{
        TabContext,
        common::{
            LogoStyle, Shared,
            access::{Voice, strip_when, warning},
            bound_exchange_logo,
            choice::Choice,
            figures::{NONE, Sign},
            foot_strip,
            plot::HEADER_ORIGIN,
            search_picker::picker_badge,
            table::{self, Extra, RowPress, Shown, Tone, change, none},
            xy_plot::{
                self, Aim, Axis, Dot, Ends, Figure, Gaps, Hit, HitPress, Layer, Readout, Scale,
                XyLook, XyPlot,
            },
        },
    },
};

/// What its test ids start with.
const ID: &str = "futures-curve";
/// How much of the room under the strips the plot takes.
const PLOT: f32 = 0.55;
/// The room the plot leaves for the badge over it.
const HEAD: f32 = 22.0;
const WIDTH: f32 = 1.5;
const DOT: f64 = 3.5;
/// How opaque what nothing is traded of is.
const FAINT: f32 = 0.35;
/// A line's stroke in the strip.
const STROKE: f32 = 14.0;
/// How a row draws its exchange's logo.
const LOGO: LogoStyle = LogoStyle {
    size: 12.0,
    color: theme::TEXT,
    initials_size: 6.0,
    boxed: true,
};
/// Why a line has no funding beside it.
const UNKNOWN: &str = "The coin has no perpetual of this margin type here, or the server does not \
                       say what it pays a year";

/// The exchanges' colors, in the order the capabilities list them.
const INKS: [Role; 5] = [
    theme::ACCENT,
    theme::WARNING,
    theme::POSITIVE,
    theme::TEXT,
    theme::NEGATIVE,
];

fn ink_of(line: &Line) -> Role {
    INKS[line.venue % INKS.len()]
}

/// `Mar 26 2027`, the UTC day whatever clock is set: a contract's is the
/// same for everybody.
fn day_text(expiry: f64) -> String {
    clock::format_date((expiry / 1000.0).floor() as i64, ClockPrefs::default())
}

/// Days left: whole ones, to a tenth in the last ten.
fn days_text(days: f64) -> String {
    if days < 10.0 {
        format!("{days:.1}")
    } else {
        format!("{days:.0}")
    }
}

/// What `row`'s cell of `column` reads.
pub(super) fn cell_of(row: &Contract, column: Column) -> (String, Tone) {
    let (said, tone) = match column {
        Column::Contract => (row.name.clone(), Tone::Plain),
        Column::Expiry => (day_text(row.expiry), Tone::Plain),
        Column::Days => (days_text(row.days), Tone::Plain),
        Column::Basis => change(row.basis),
        Column::Annualised => change(row.annualised),
        Column::Volume => row
            .volume
            .map_or_else(none, |volume| (format::compact_usd(volume), Tone::Plain)),
    };
    let tone = if row.untraded() {
        Tone::Faint
    } else if row.stale && tone == Tone::Plain {
        Tone::Muted
    } else {
        tone
    };
    (said, tone)
}

/// The curve as it is drawn, and which contract each item is.
pub(super) struct Drawn {
    pub figure: Figure,
    /// By the figure's layer and item, places among the contracts.
    places: Vec<Vec<usize>>,
}

impl Drawn {
    /// `curve`'s lines, of the contracts with `least` days left or more. A
    /// contract with no basis leaves a gap in its line.
    pub fn of(curve: &Curve, least: u16) -> Self {
        let mut layers = Vec::new();
        let mut places = Vec::new();
        for (at, line) in curve.lines.iter().enumerate() {
            let on: Vec<(usize, &Contract)> = curve
                .contracts
                .iter()
                .enumerate()
                .filter(|(_, contract)| contract.line == at && contract.days >= f64::from(least))
                .collect();
            let ink = ink_of(line);
            layers.push(Layer::Line(xy_plot::Line {
                points: on
                    .iter()
                    .map(|(_, contract)| (contract.days, contract.annualised))
                    .collect(),
                ink: ink.opacity(0.7),
                width: WIDTH,
                dashed: line.series.inverse(),
                gaps: Gaps::Left,
            }));
            places.push(on.iter().map(|(place, _)| *place).collect());

            let known: Vec<(usize, &Contract, f64)> = on
                .into_iter()
                .filter_map(|(place, contract)| Some((place, contract, contract.annualised?)))
                .collect();
            layers.push(Layer::Dots(
                known
                    .iter()
                    .map(|(_, contract, annualised)| Dot {
                        x: contract.days,
                        y: *annualised,
                        radius: DOT,
                        ink: if contract.untraded() {
                            ink.opacity(FAINT)
                        } else {
                            ink
                        },
                        // The strip under the plot names the lines: many end
                        // on one day, where names would cover them.
                        name: None,
                        tail: Vec::new(),
                    })
                    .collect(),
            ));
            places.push(known.iter().map(|(place, ..)| *place).collect());
        }
        let axis = |name, scale, written| Axis {
            name,
            scale,
            ends: Ends::Fit,
            written,
        };
        Self {
            figure: Figure {
                across: axis("Days", Scale::Sqrt, days_axis),
                up: axis("Basis/yr", Scale::Linear, format::signed_percent),
                layers,
                markers: Vec::new(),
                corners: None,
                grid: true,
            },
            places,
        }
    }

    /// The contract `hit` is.
    pub fn contract<'a>(&self, curve: &'a Curve, hit: &Hit) -> Option<&'a Contract> {
        let place = *self.places.get(hit.layer)?.get(hit.item)?;
        curve.contracts.get(place)
    }
}

/// A place on the axis across: whole days.
fn days_axis(days: f64) -> String {
    format!("{days:.0}")
}

/// What the box beside a contract's dot says.
fn read(contract: &Contract) -> Readout {
    let figures = Column::ALL
        .iter()
        .filter(|column| **column != Column::Contract);
    let row = |column: &Column| {
        let said = cell_of(contract, *column).0;
        (column.label().to_owned(), said, theme::TEXT_MUTED)
    };
    Readout {
        title: contract.title(),
        rows: figures.map(row).collect(),
    }
}

/// What the plot is to assistive tech.
fn said(curve: &Curve, asset: &str) -> String {
    let lines: Vec<String> = curve.lines.iter().map(|line| line.series.name()).collect();
    if lines.is_empty() {
        format!("{asset} futures curve")
    } else {
        format!("{asset} futures curve: {}", lines.join(", "))
    }
}

/// The Futures Curve of `session`, as its tab's settings say.
pub(super) fn curve_view(session: &Rc<CurveSession>, tab: &TabContext<CurveSettings>) -> View {
    let (curve, trouble) = (session.curve, session.trouble);
    let undated = move || {
        curve.with(|curve| {
            let names = &curve.0.undated;
            (!names.is_empty()).then(|| {
                format!(
                    "Left out, as the server does not say their day of expiry yet: {}.",
                    names.join(", ")
                )
            })
        })
    };
    let rows = view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .child(rows(session, tab));
    let blocks = view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .child(plot(session, tab))
        .child(funding(session))
        .child(rows);
    table::frame(ID)
        .child(warning(move || trouble.get()).test_id(&format!("{ID}-warning")))
        .child(strip_when(undated, Voice::Plain).test_id(&format!("{ID}-undated")))
        .child(blocks)
}

/// The plot, with the coin's badge over it.
fn plot(session: &Rc<CurveSession>, tab: &TabContext<CurveSettings>) -> View {
    let (saved, curve, status) = (tab.settings, session.curve, session.status);
    let least = computed(move || saved.with(CurveSettings::min_days));
    let drawn = computed(move || curve.with(|curve| Shared::new(Drawn::of(&curve.0, least.get()))));
    let figure = computed(move || drawn.with(|drawn| Shared::new(drawn.0.figure.clone())));
    let contract = move |hit: &Hit| {
        curve.with(|curve| drawn.with(|drawn| drawn.0.contract(&curve.0, hit).cloned()))
    };
    let (finds, sends) = (session.clone(), session.clone());
    let (link, send) = (tab.clone(), tab.clone());
    let shown = XyPlot::new(figure).view(XyLook {
        id: ID,
        head: HEAD,
        label: Box::new(move || {
            curve.with(|curve| saved.with(|settings| said(&curve.0, settings.asset())))
        }),
        status,
        aim: Aim::Nearest,
        read: Box::new(move |hit| {
            contract(hit).map_or_else(Readout::default, |contract| read(&contract))
        }),
        press: Some(HitPress {
            offered: Box::new(move |hit| {
                let found = || contract(hit).and_then(|contract| finds.market(&contract));
                link.link_color().is_some() && found().is_some()
            }),
            press: Box::new(move |hit| {
                let market = untracked(|| sends.market(&contract(hit)?));
                if let Some(market) = market {
                    send.link_market(&market);
                }
            }),
        }),
        zoom: false,
        edges: None,
    });
    let badge = {
        let (session, tab) = (session.clone(), tab.clone());
        picker_badge(
            tab.shown,
            &format!("{ID}-coin"),
            "Coin",
            "Change coin",
            session.picking,
            computed(move || saved.with(|settings| settings.asset().to_owned())),
            move |anchor| picker::panel(&session, &tab, anchor),
        )
    };
    let (left, top) = HEADER_ORIGIN;
    view()
        .h(relative(PLOT))
        .w_full()
        .flex_none()
        .relative()
        .flex_col()
        .child(shown)
        .child(
            view()
                .absolute()
                .left(px(left))
                .top(px(top))
                .flex_row()
                .child(badge),
        )
}

/// The strip under the plot: each line, and what the coin's perpetual pays a
/// year on the same exchange and margin type. It scrolls sideways in a pane
/// too narrow for it.
fn funding(session: &Rc<CurveSession>) -> View {
    let curve = session.curve;
    let lines = computed(move || curve.with(|curve| curve.0.lines.clone()));
    let cells = dynamic(move || {
        lines
            .get()
            .into_iter()
            .map(|line| {
                let (said, sign) = match line.funding {
                    Some(funding) => (format::signed_percent(funding), Sign::of_percent(funding)),
                    None => (NONE.to_owned(), Sign::Flat),
                };
                // Its stroke: whole, or in two dashes.
                let dashes = if line.series.inverse() { 2 } else { 1 };
                let stroke = view()
                    .w(px(STROKE))
                    .flex_none()
                    .flex_row()
                    .gap(px(4.0))
                    .children((0..dashes).map(|_| view().flex_1().h(px(2.0)).bg(ink_of(&line))));
                let cell = view();
                let cell = match line.funding {
                    Some(_) => cell,
                    None => cell.tooltip(ui::hint(|| UNKNOWN.to_owned())),
                };
                cell.h_full()
                    .flex_none()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(10.0))
                    .border_l_1()
                    .border_color(theme::BORDER)
                    .child(stroke)
                    .child(text(line.series.name()).number_of_lines(1))
                    .child(
                        text(said)
                            .number_of_lines(1)
                            .tabular_nums()
                            .text_color(move || sign.color()),
                    )
            })
            .collect::<Vec<_>>()
    });
    let row = view()
        .h_full()
        .flex_row()
        .child(
            view()
                .h_full()
                .flex_none()
                .flex()
                .items_center()
                .px(px(10.0))
                .text_color(theme::TEXT_FAINT)
                .tooltip(ui::hint(|| {
                    "What the same coin's perpetual pays in funding a year, on the same exchange \
                     and margin type: its rate now, simple, not compounded"
                        .to_owned()
                }))
                .child(text("Perp funding/yr").number_of_lines(1)),
        )
        .child(cells);
    foot_strip(
        view()
            .size_full()
            .child(scroll().horizontal().size_full().child(row)),
    )
    .border_b_1()
    .test_id(&format!("{ID}-funding"))
    .style_when(move || lines.with(Vec::is_empty), |s| s.hidden())
}

/// The table of the contracts.
fn rows(session: &Rc<CurveSession>, tab: &TabContext<CurveSettings>) -> View {
    let (saved, table) = (tab.settings, session.table);
    let asset = computed(move || saved.with(|settings| settings.asset().to_owned()));
    let (finds, sends) = (session.clone(), session.clone());
    let (link, send) = (tab.clone(), tab.clone());
    let logo = move |at: Position| {
        let exchange = computed(move || {
            table.with(|table| Some(table.0.row(at.index())?.row.exchange.clone()))
        });
        let (logo, initials) = bound_exchange_logo(move || exchange.get(), LOGO);
        view().flex_none().pl(px(8.0)).child(logo).child(initials)
    };
    Shown {
        id: ID,
        label: "Contracts",
        scrollbar: "Scroll contracts",
        table,
        standing: session.standing,
        says: [LOADING, "", "No contracts."],
        press: Some(RowPress {
            chosen: None,
            offered: Box::new(move |row| {
                link.link_color().is_some() && finds.market(row).is_some()
            }),
            press: Box::new(move |row| {
                if let Some(market) = untracked(|| sends.market(row)) {
                    send.link_market(&market);
                }
            }),
        }),
    }
    .view(
        tab,
        // Another coin starts at the top, as another order does.
        move || asset.with(|_| ()),
        |listed, column| cell_of(listed.row, column),
        move |column, at| {
            if column == Column::Contract {
                // The logo says the exchange, and the tooltip its name.
                Extra::LeadSays(logo(at), Box::new(Contract::title))
            } else {
                Extra::None
            }
        },
    )
}
