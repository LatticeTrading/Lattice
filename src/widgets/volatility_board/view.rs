//! The Volatility Board's view, a column of full-width blocks:
//!
//! - its bar: the select of the chain and that of the view;
//! - what is wrong, as a warning strip, hidden while nothing is;
//! - the view picked. The term structure: the plot ([`XyPlot`]) with the
//!   badge of what it plots, over the table of the expiries ([`Fitted`]),
//!   three of whose titles pick that too. The smile: the plot with the badges
//!   of its expiries and its axis, over a strip that names its lines. The
//!   history: the shared plot of DVOL ([`plot_block`]) with what the coin did
//!   painted over it, the badge of its range, and under that a line each for
//!   the two and their difference, now or under the pointer;
//! - its strip: the chain, its index price and when Ferris got it, then the
//!   venue's credit; Deribit's for the history.

use std::rc::Rc;

use nsh_base::SelectItem;
use nsh_core::{element::color, prelude::*};

use super::{
    curves::{
        Smile, expiry_name, or_none, points_text, price, range_text, read_expiry, smiling, term,
        vol_text,
    },
    session::BoardSession,
    settings::{ACROSS, BoardSettings, MEASURE, MOST, Measure, RANGE, Shows},
};
use crate::{
    data::ferris::options::{OptionExpiry, OptionsChain, OptionsVenue},
    shell::clock::{self, Clock, ClockPrefs},
    theme::{self, Role},
    ui::{self, Side},
    widgets::{
        TabContext,
        common::{
            Pen, Shared,
            access::warning,
            choice::{Choice, choice_badge},
            credit_strip, foot_strip,
            options::{bar_select, coin_select, days_left, expiry_day},
            plot::{self, HEADER_ORIGIN, LINE, PlotLook, Times, plot_block},
            request,
            search_picker::picker_badge,
            source_credit, strip_cell,
            table::{
                self,
                fitted::{Columns, Fitted, breadth, every},
            },
            xy_plot::{Aim, Figure, Hit, Readout, XyLook, XyPlot},
        },
    },
};

/// What its test ids start with.
const ID: &str = "volatility-board";
/// How much of the room the term structure's plot takes.
const PLOT: f32 = 0.55;
/// The room a plot leaves for the badges over it, and how far apart they
/// are.
const HEAD: f32 = 22.0;
const GAP: f32 = 6.0;
/// The table's rows and titles, each with the line under it.
const ROW_HEIGHT: f32 = 30.0;
const TITLE_HEIGHT: f32 = 29.0;
const PADDING: f32 = 10.0;
const SIZE: f32 = 11.0;
/// The columns: each at least as wide as its widest cell, sharing the room
/// left over.
const TEMPLATE: &str = "minmax(max-content,10fr) minmax(max-content,5fr) \
                        minmax(max-content,9fr) minmax(max-content,8fr) \
                        minmax(max-content,7fr) minmax(max-content,7fr) \
                        minmax(max-content,14fr)";
/// The expiries' panel: its width, and its list's tallest before it scrolls.
const PANEL_WIDTH: Points = px(260.0);
const LIST_HEIGHT: f32 = 300.0;
/// A line's stroke in the smile's strip.
const STROKE: f32 = 14.0;
/// The history's lines: DVOL, in the color the plot draws its own line in,
/// what the coin did, and how wide that is.
const DVOL: Role = theme::WARNING;
const REALIZED: Role = theme::ACCENT;
const WIDTH: f32 = 1.5;
/// How many lines of figures the history has under its badge.
const FIGURES: usize = 3;
/// What is said of nothing to draw in a chain that came.
const NO_VOLATILITY: &str = "No expiry has a volatility.";
const LOOKS: &str = "DVOL is what Deribit's options price for the next 30 days. Realised is what \
                     the coin did: the yearly volatility of its last 30 closed days. One looks \
                     ahead, the other back";

/// The Volatility Board of `session`, as its tab's settings say.
pub(super) fn board_view(session: &Rc<BoardSession>, tab: &TabContext<BoardSettings>) -> View {
    let (saved, shows, trouble) = (tab.settings, session.shows, session.trouble);
    let coin = {
        let tab = tab.clone();
        coin_select(session.feed, session.pick, move |pick| {
            tab.save(&saved.get_untracked().with_pick(pick));
        })
    };
    let view_select = {
        let tab = tab.clone();
        bar_select(
            "View",
            1.1,
            move || shows.get().label().to_owned(),
            || {
                let item = |shows: &Shows| SelectItem::new(shows.id(), shows.label());
                Shows::ALL.iter().map(item).collect()
            },
            move || shows.get().id().to_owned(),
            move |id| {
                if let Some(picked) = Shows::ALL.iter().find(|shows| shows.id() == id) {
                    tab.save(&saved.get_untracked().with_shows(*picked));
                }
            },
        )
    };
    let shown = {
        let (session, tab) = (session.clone(), tab.clone());
        dynamic(move || {
            Some(match shows.get() {
                Shows::Term => term_view(&session, &tab),
                Shows::Smile => smile_view(&session, &tab),
                Shows::History => history_view(&session, &tab),
            })
        })
    };
    table::frame(ID)
        .child(table::bar().child(coin).child(view_select))
        .child(warning(move || trouble.get()).test_id(&format!("{ID}-warning")))
        .child(shown)
        .child(strip(session))
}

/// A column of blocks that takes the room between the strips.
fn blocks() -> View {
    view().flex_1().min_h(px(0.0)).min_w(px(0.0)).flex_col()
}

/// `plot` with `badges` in its top left corner.
fn badged(plot: View, badges: Vec<View>) -> View {
    let (left, top) = HEADER_ORIGIN;
    view().relative().flex_col().child(plot).child(
        view()
            .absolute()
            .left(px(left))
            .top(px(top))
            .flex_row()
            .gap(px(GAP))
            .children(badges),
    )
}

/// What a plot of the chain says while it has nothing to draw.
fn status(session: &BoardSession) -> Memo<SharedString> {
    let feed = session.feed;
    computed(move || {
        feed.said()
            .unwrap_or_else(|| NO_VOLATILITY.to_owned())
            .into()
    })
}

/// A column of the expiries' table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Column {
    Expiry,
    Days,
    Forward,
    Atm,
    RiskReversal,
    Butterfly,
    Range,
}

impl Column {
    const ALL: [Self; 7] = [
        Self::Expiry,
        Self::Days,
        Self::Forward,
        Self::Atm,
        Self::RiskReversal,
        Self::Butterfly,
        Self::Range,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Expiry => "Expiry",
            Self::Days => "Days",
            Self::Forward => "Forward",
            Self::Atm => "ATM",
            Self::RiskReversal => "RR",
            Self::Butterfly => "BF",
            Self::Range => "1SD range",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Expiry => "The day its options expire, UTC",
            Self::Days => "Days left",
            Self::Forward => "What the options price the coin at on that day",
            Self::Atm => "The yearly volatility of an option at the forward. A press plots it",
            Self::RiskReversal => {
                "25-delta risk reversal: the volatility of the call less that of the put, in \
                 points. Below zero, puts cost more. A press plots it, which is the skew"
            }
            Self::Butterfly => {
                "25-delta butterfly: how far the call's and the put's volatility are over the \
                 one at the money on average, in points. A press plots it"
            }
            Self::Range => {
                "One standard deviation down and up from the forward by then: where the options \
                 see the coin about two times in three"
            }
        }
    }

    /// What a press on its title plots.
    fn plots(self) -> Option<Measure> {
        match self {
            Self::Atm => Some(Measure::Atm),
            Self::RiskReversal => Some(Measure::RiskReversal),
            Self::Butterfly => Some(Measure::Butterfly),
            Self::Expiry | Self::Days | Self::Forward | Self::Range => None,
        }
    }

    fn figure(self, row: &OptionExpiry) -> String {
        match self {
            Self::Expiry => expiry_day(row.expiry_ms),
            Self::Days => days_left(row.days),
            Self::Forward => or_none(row.forward, price),
            Self::Range => range_text(row.range),
            Self::Atm | Self::RiskReversal | Self::Butterfly => {
                let measure = self.plots().unwrap_or_default();
                or_none(measure.of(row), measure.written())
            }
        }
    }
}

/// The term structure: its plot over its table.
fn term_view(session: &Rc<BoardSession>, tab: &TabContext<BoardSettings>) -> View {
    let (saved, chain) = (tab.settings, session.feed.chain);
    let measure = computed(move || saved.with(BoardSettings::measure));
    let expiries = computed(move || {
        chain.with(|chain| {
            let chain = chain.as_ref();
            Shared::new(chain.map_or_else(Vec::new, |chain| chain.0.expiries.clone()))
        })
    });
    let figure =
        computed(move || expiries.with(|expiries| Shared::new(term(&expiries.0, measure.get()))));
    let read = move |hit: &Hit| {
        expiries.with(|expiries| {
            let mut all = expiries.0.iter();
            // Both layers have its days across.
            all.find(|expiry| expiry.days == hit.x)
                .map_or_else(Readout::default, read_expiry)
        })
    };
    let plot = XyPlot::new(figure).view(XyLook {
        id: ID,
        head: HEAD,
        label: Box::new(move || format!("{} by expiry", measure.get().label())),
        status: status(session),
        aim: Aim::Nearest,
        read: Box::new(read),
        press: None,
        zoom: false,
        edges: None,
    });
    let badge = choice_badge(tab, &format!("{ID}-measure"), &MEASURE, signal(false));
    let plot = badged(plot, vec![badge])
        .h(relative(PLOT))
        .w_full()
        .flex_none();
    let table = blocks()
        .border_t_1()
        .border_color(theme::BORDER)
        .text_size(px(SIZE))
        .child(expiries_table(tab, expiries, measure));
    blocks().child(plot).child(table)
}

/// The table of the expiries, the next one first.
fn expiries_table(
    tab: &TabContext<BoardSettings>,
    rows: Memo<Shared<Vec<OptionExpiry>>>,
    measure: Memo<Measure>,
) -> View {
    let tab = tab.clone();
    let columns = Columns {
        columns: every(&Column::ALL),
        moved: None,
        rows,
        key: |row: &OptionExpiry| format!("{}", row.expiry_ms).into(),
        template: Rc::new(|| TEMPLATE.to_owned()),
        title: Rc::new(move |column| title(&tab, column, measure)),
        cell: Rc::new(|column, row| {
            boxed(ROW_HEIGHT, column).child(
                text(move || row.with(|row| column.figure(row)))
                    .number_of_lines(1)
                    .tabular_nums()
                    .select_text(),
            )
        }),
        breadth: |column, row| Some(breadth(&column.figure(row), SIZE)),
    };
    Fitted {
        id: format!("{ID}-table"),
        label: "Expiries",
        scrollbar: "Scroll expiries",
        columns,
        row_id: None,
        row_height: ROW_HEIGHT,
        title_height: TITLE_HEIGHT,
        // The plot over it says why there is none.
        empty: view(),
        above: None,
        below: None,
        untitled: true,
    }
    .view()
    .selectable(true)
}

/// What every cell is: as high as its row, with a line under it and, unless
/// it is the last of its row, one at its right.
fn boxed(height: f32, column: Column) -> View {
    let cell = view()
        .h(px(height))
        .flex()
        .items_center()
        .px(px(PADDING))
        .border_b_1()
        .border_color(theme::BORDER);
    let cell = if column == Column::Range {
        cell
    } else {
        cell.border_r_1()
    };
    if column == Column::Expiry {
        cell.font_weight(FontWeight::MEDIUM)
    } else {
        cell.justify_end()
    }
}

/// The title of `column`; a button for one the plot can show, lit while it
/// does.
fn title(tab: &TabContext<BoardSettings>, column: Column, measure: Memo<Measure>) -> View {
    let cell = boxed(TITLE_HEIGHT, column)
        .bg(theme::SURFACE)
        .text_color(theme::TEXT_FAINT)
        .tooltip(ui::hint(move || column.hint().to_owned()))
        .test_id(&format!(
            "{ID}-title-{}",
            column.title().to_lowercase().replace(' ', "-")
        ))
        .child(
            text(column.title())
                .number_of_lines(1)
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .letter_spacing(px(0.4)),
        );
    let Some(plots) = column.plots() else {
        return cell;
    };
    let (tab, saved) = (tab.clone(), tab.settings);
    let plotted = move || measure.get() == plots;
    cell.role(AccessibilityRole::Button)
        .label(format!("Plot {}", plots.label()))
        .accessibility_state(move || AccessibilityState {
            selected: plotted(),
            ..Default::default()
        })
        .hover(|s| s.bg(theme::PANEL))
        .active(|s| s.bg(theme::BORDER))
        .style_when(plotted, |s| s.text_color(theme::ACCENT))
        .on_press(move || tab.save(&saved.get_untracked().with_measure(plots)))
}

/// The smile: its plot over the strip that names its lines.
fn smile_view(session: &Rc<BoardSession>, tab: &TabContext<BoardSettings>) -> View {
    let (saved, chain) = (tab.settings, session.feed.chain);
    let across = computed(move || saved.with(BoardSettings::across));
    let smile = computed(move || {
        chain.with(|chain| {
            let chain = &chain.as_ref()?.0;
            let across = across.get();
            saved.with(|settings| {
                let expiries = smiling(chain, settings.expiries());
                Some(Shared::new(Smile::of(chain, &expiries, across)))
            })
        })
    });
    let figure = computed(move || {
        smile.with(|smile| {
            Shared::new(match smile {
                Some(smile) => smile.0.figure.clone(),
                None => Figure {
                    layers: Vec::new(),
                    ..term(&[], Measure::Atm)
                },
            })
        })
    });
    let plot = XyPlot::new(figure);
    // Another axis, or another coin, is not where the last was zoomed.
    let place = computed(move || {
        let coin = chain.with(|chain| chain.as_ref().map(|chain| chain.0.underlying.clone()));
        (across.get(), coin)
    });
    effect(move || {
        place.with(|_| ());
        untracked(|| plot.fit());
    });
    let read = move |hit: &Hit| {
        chain.with(|chain| {
            smile.with(|smile| match (chain, smile) {
                (Some(chain), Some(smile)) => smile.0.read(&chain.0, hit.layer, hit.item),
                _ => Readout::default(),
            })
        })
    };
    let shown = plot.view(XyLook {
        id: ID,
        head: HEAD,
        label: Box::new(move || format!("Volatility by {}", across.get().label().to_lowercase())),
        status: status(session),
        aim: Aim::Nearest,
        read: Box::new(read),
        press: None,
        zoom: true,
        edges: None,
    });
    let badges = vec![
        expiries_badge(session, tab),
        choice_badge(tab, &format!("{ID}-axis"), &ACROSS, signal(false)),
    ];
    let lines = dynamic(move || {
        smile.with(|smile| {
            let curves = smile.as_ref().map_or(&[][..], |smile| &smile.0.curves);
            curves
                .iter()
                .map(|curve| {
                    let ink = curve.ink;
                    view()
                        .h_full()
                        .flex_none()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .px(px(10.0))
                        .border_r_1()
                        .border_color(theme::BORDER)
                        .child(view().w(px(STROKE)).h(px(2.0)).flex_none().bg(ink))
                        .child(text(curve.name.clone()).number_of_lines(1))
                        .child(
                            text(or_none(curve.atm, vol_text))
                                .number_of_lines(1)
                                .tabular_nums()
                                .text_color(theme::TEXT),
                        )
                })
                .collect::<Vec<_>>()
        })
    });
    let names = foot_strip(
        view().size_full().child(
            scroll()
                .horizontal()
                .size_full()
                .child(view().h_full().flex_row().child(lines)),
        ),
    )
    .test_id(&format!("{ID}-lines"))
    .tooltip(ui::hint(|| {
        "Each expiry with its volatility at the money. A strike's is that of the option out of \
         the money there; options with less than 1 delta are left out"
            .to_owned()
    }))
    .style_when(move || smile.with(Option::is_none), |s| s.hidden());
    blocks()
        .child(badged(shown, badges).flex_1().min_h(px(0.0)).w_full())
        .child(names)
}

/// The badge that says how many expiries the smile has and opens the list of
/// them all, a checked row each. The last one stays, and a full smile takes
/// no more.
fn expiries_badge(session: &Rc<BoardSession>, tab: &TabContext<BoardSettings>) -> View {
    let (saved, chain) = (tab.settings, session.feed.chain);
    let shown = computed(move || {
        chain.with(|chain| {
            let Some(chain) = chain else {
                return Vec::new();
            };
            let shown = saved.with(|settings| smiling(&chain.0, settings.expiries()));
            // Whole milliseconds since 1970.
            #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let at = |expiry: &&OptionExpiry| expiry.expiry_ms as u64;
            shown.iter().map(at).collect::<Vec<u64>>()
        })
    });
    let name = computed(move || match shown.with(Vec::len) {
        1 => "1 expiry".to_owned(),
        count => format!("{count} expiries"),
    });
    let open = signal(false);
    let tab = tab.clone();
    picker_badge(
        tab.shown,
        &format!("{ID}-expiries"),
        "Expiries",
        "Change expiries",
        open,
        name,
        move |anchor| {
            let tab = tab.clone();
            let rows = dynamic(move || {
                let listed = chain.with(|chain| {
                    let chain = chain.as_ref();
                    chain.map_or_else(Vec::new, |chain| rows_of(&chain.0))
                });
                listed
                    .into_iter()
                    .map(|(at, name)| {
                        let tab = tab.clone();
                        let on = move || shown.with(|shown| shown.contains(&at));
                        ui::check_row(
                            name,
                            on,
                            move || {
                                shown.with(|shown| {
                                    if shown.contains(&at) {
                                        shown.len() == 1
                                    } else {
                                        shown.len() >= MOST
                                    }
                                })
                            },
                            move || {
                                let mut next = shown.get_untracked();
                                match next.iter().position(|shown| *shown == at) {
                                    Some(place) => {
                                        next.remove(place);
                                    }
                                    None => next.push(at),
                                }
                                tab.save(&saved.get_untracked().with_expiries(Some(next)));
                            },
                        )
                        .test_id(&format!("{ID}-expiry-{at}"))
                    })
                    .collect::<Vec<_>>()
            });
            ui::settings_panel(
                anchor,
                Side::Left,
                PANEL_WIDTH,
                "Expiries, up to 6",
                move || open.set(false),
                scroll()
                    .w_full()
                    .max_h(px(LIST_HEIGHT))
                    .child(view().w_full().flex_col().py(px(4.0)).child(rows)),
            )
        },
    )
}

/// Every expiry of `chain`: when it is, and what its row reads.
fn rows_of(chain: &OptionsChain) -> Vec<(u64, String)> {
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let row = |expiry: &OptionExpiry| (expiry.expiry_ms as u64, expiry_name(expiry));
    chain.expiries.iter().map(row).collect()
}

/// The history: DVOL's plot with what the coin did over it.
fn history_view(session: &Rc<BoardSession>, tab: &TabContext<BoardSettings>) -> View {
    let plotted = &session.plotted;
    let (status, readout) = (plotted.status, plotted.readout);
    let (scene, pointer) = (plotted.plot.scene, plotted.plot.pointer);
    let look = PlotLook {
        id: ID,
        grid: computed(|| true),
        // The figures say what is under the pointer.
        bar_prices: computed(|| false),
        status: computed(move || status.get().into()),
        pointer: None,
        legend: computed(|| FIGURES as f32 * LINE),
        times: computed(|| Times::Date),
        values: vol_text,
    };
    let painted = computed(move || {
        let ink = color(REALIZED.get());
        scene.with(|scene| {
            let scene = &scene.0;
            let mut pen = Pen(Painter::new());
            pen.save();
            pen.clip(0.0, 0.0, f64::from(scene.width), f64::from(scene.height));
            readout.with(|lines| {
                plot::stroke(&mut pen, scene, scene.prices, &lines.realized.0, ink, WIDTH);
            });
            pen.restore();
            Shared::new(pen.0)
        })
    });
    let realized = plot::area().child(
        canvas(move || painted.with(|painted| painted.0.as_ref().clone()))
            .absolute()
            .size_full()
            .test_id(&format!("{ID}-realized")),
    );
    // The day under the pointer, else the newest: whether it is the
    // pointer's, when it was, and the two volatilities.
    let day = computed(move || {
        let hovered = pointer
            .get()
            .and_then(|(x, _)| scene.with(|scene| scene.0.bar_near(x)));
        readout.with(|lines| {
            let at = hovered.or(lines.dvol.0.len().checked_sub(1))?;
            let bar = lines.dvol.0.get(at)?;
            let realized = lines.realized.0.get(at).copied().flatten();
            Some((hovered.is_some(), bar.time, bar.close, realized))
        })
    });
    let named = move || match day.get() {
        Some((true, time, ..)) => {
            // Its day is UTC's, whatever clock is set.
            #[expect(clippy::cast_possible_truncation)]
            let day = clock::format_date(time as i64, ClockPrefs::default());
            format!("DVOL · {day}")
        }
        _ => "DVOL".to_owned(),
    };
    let hinted = |figure: View| figure.tooltip(ui::hint(|| LOOKS.to_owned()));
    let figures = vec![
        hinted(plot::figure(
            named,
            move || or_none(day.get().map(|(_, _, dvol, _)| dvol), vol_text),
            || DVOL.get(),
        ))
        .test_id(&format!("{ID}-dvol")),
        hinted(plot::figure(
            "Realised 30D",
            move || or_none(day.get().and_then(|(.., realized)| realized), vol_text),
            || REALIZED.get(),
        ))
        .test_id(&format!("{ID}-realised")),
        hinted(plot::figure(
            "Difference",
            move || {
                let apart = day
                    .get()
                    .and_then(|(_, _, dvol, realized)| Some(dvol - realized?));
                or_none(apart, points_text)
            },
            || theme::TEXT.get(),
        ))
        .test_id(&format!("{ID}-difference")),
    ];
    let range = choice_badge(tab, &format!("{ID}-range"), &RANGE, signal(false));
    plot_block(&plotted.plot, look, vec![realized], vec![range], figures)
}

/// The strip: what shows and when it is from, then whose it is.
fn strip(session: &Rc<BoardSession>) -> View {
    let (feed, history, shows) = (session.feed, session.history, session.shows);
    let pick = session.pick;
    let clock = use_context::<Clock>();
    let past = move || shows.get() == Shows::History;
    let says = move || {
        let prefs = clock.map(Clock::get).unwrap_or_default();
        if past() {
            let from = history.with(|history| request::as_of(&history.as_ref()?.0.credit, prefs));
            let from = from.map_or_else(String::new, |from| format!(" · {from}"));
            let coin = pick.with(|pick| pick.underlying().to_owned());
            return format!("{coin} volatility by day{from}");
        }
        feed.chain.with(|chain| {
            let Some(chain) = chain else {
                return String::new();
            };
            let chain = &chain.0;
            let mut parts = vec![format!("{} {}", chain.venue.name(), chain.coin)];
            parts.extend(
                chain
                    .index_price
                    .map(|index| format!("index {}", price(index))),
            );
            parts.extend(request::as_of(&chain.credit, prefs));
            parts.join(" · ")
        })
    };
    let venue = computed(move || {
        if past() {
            return OptionsVenue::Deribit;
        }
        feed.chain
            .with(|chain| chain.as_ref().map(|chain| chain.0.venue))
            .unwrap_or_default()
    });
    let credit = dynamic(move || {
        let venue = venue.get();
        let page = move || {
            let of_chain = || {
                feed.chain
                    .with_untracked(|chain| Some(chain.as_ref()?.0.credit.source_url.clone()))
            };
            let of_past =
                || history.with_untracked(|past| Some(past.as_ref()?.0.credit.source_url.clone()));
            let page = if untracked(past) {
                of_past()
            } else {
                of_chain()
            };
            page.unwrap_or_else(|| venue.home().to_owned())
        };
        Some(source_credit(venue.name(), page).test_id(&format!("{ID}-credit")))
    });
    let said = strip_cell(text(says).tabular_nums()).test_id(&format!("{ID}-summary"));
    credit_strip(said, view().h_full().flex_none().child(credit))
}
