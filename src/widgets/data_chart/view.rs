//! The Data Chart's view, a column of full-width blocks:
//!
//! - what is wrong, as a warning strip, hidden while nothing is;
//! - the plot, which is the shared one ([`plot_block`]): the line that has the
//!   axis on the right is its own, the others are painted over it
//!   ([`paint`]), those on the left against scales whose values are written
//!   inside the plot's left edge, in the color of the first line on each
//!   ([`left_values`]). In its top left corner are the badges: the market
//!   (while a line is of it), the range, and the `+` that adds a line; under
//!   them a row a line ([`legend_row`]): its name, its value under the pointer
//!   or its newest, how far it moved on the chart, and why there is none or
//!   that it is old;
//! - a strip, while a series is charted: what the first one is made of, then
//!   each source, which a press opens where it has a page.

use std::rc::Rc;

use nsh_core::{element::color, prelude::*};

use super::{
    ID,
    chart::{Chart, Trouble},
    picker,
    session::{DataChartSession, Shown, SourceCell, ink, short_name},
    settings::{DataChartSettings, MOST, RANGE},
};
use crate::{
    data::ferris::{Requirement, series::SeriesStep},
    shell::clock::{self, Clock},
    theme, ui,
    widgets::{
        TabContext,
        common::{
            MarketPicker, Pen, Shared, access,
            accounts::menu_badge,
            choice::choice_badge,
            credit_strip, opens_page,
            plot::{
                self, AREA_ORIGIN, GRID_ROWS, LINE, PlotLook, Prices, Scene, Times, UNDER_HEADER,
                plot_block,
            },
            search_picker::picker_badge,
            source_cell, strip_cell, width_of,
        },
    },
};

/// A value there is none of, or not yet.
const NONE: &str = "--";
/// How wide a line is, in points.
const WIDTH: f32 = 1.5;
/// How opaque the ground under a row and a value on the left is.
const GROUND: f32 = 0.75;
/// A value on the left: its text's size, its box's height, and how far apart
/// two scales are.
const VALUE_SIZE: f32 = 10.0;
const VALUE_HEIGHT: f32 = 14.0;
const VALUE_GAP: f64 = 8.0;
/// The widest a source's cell is: a longer credit is cut, and whole in its
/// tooltip.
const SOURCE_WIDTH: Points = px(200.0);

/// The Data Chart of `session`, as its tab's settings say.
pub(super) fn chart_view(
    session: &Rc<DataChartSession>,
    tab: &TabContext<DataChartSettings>,
) -> View {
    let trouble = session.trouble;
    let picking = signal(false);
    view()
        .test_id(ID)
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .overflow_hidden()
        .bg(theme::BACKGROUND)
        .text_color(theme::TEXT)
        .child(access::warning(move || trouble.get()).test_id(&format!("{ID}-warning")))
        .child(plot(session, tab, picking))
        .child(strip(session))
        .child(market_picker(tab, picking))
}

/// The plot, with its badges and the lines' rows under them.
fn plot(
    session: &Rc<DataChartSession>,
    tab: &TabContext<DataChartSettings>,
    picking: Signal<bool>,
) -> View {
    let (saved, shown, status) = (tab.settings, session.shown, session.status);
    let look = PlotLook {
        id: ID,
        grid: computed(move || saved.with(DataChartSettings::grid)),
        // The rows say each line's value under the pointer.
        bar_prices: computed(|| false),
        status: computed(move || status.get().into()),
        pointer: None,
        legend: computed(move || saved.with(|settings| settings.lines().len()) as f32 * LINE),
        times: computed(move || match shown.with(|shown| shown.0.chart.step) {
            SeriesStep::Hour => Times::DayTime,
            // A time of day says nothing of a day.
            _ => Times::Date,
        }),
        values: crate::format::price_text,
    };
    let range = choice_badge(tab, &format!("{ID}-range"), &RANGE, signal(false));
    let add = {
        let (session, tab) = (session.clone(), tab.clone());
        let search = session.search.open;
        picker_badge(
            tab.shown,
            &format!("{ID}-add"),
            "Add a line",
            "Add a line",
            search,
            computed(|| "+".to_owned()),
            move |anchor| picker::panel(&session, &tab, anchor),
        )
        .style_when(
            move || saved.with(|settings| settings.lines().len()) >= MOST,
            |s| s.hidden(),
        )
    };
    let badges = vec![market_badge(tab, picking), range, add];
    plot_block(
        &session.plot,
        look,
        vec![lines(session), left_values(session)],
        badges,
        vec![legend(session, tab)],
    )
}

/// The badge that names the market and opens the market picker; hidden while
/// no line is of it.
fn market_badge(tab: &TabContext<DataChartSettings>, picking: Signal<bool>) -> View {
    let saved = tab.settings;
    let name = computed(move || saved.with(|settings| short_name(&settings.market())));
    menu_badge(picking)
        .label(move || format!("Change market: {}", name.get()))
        .test_id(&format!("{ID}-market"))
        .tooltip(ui::hint(|| "Market".to_owned()))
        .style_when(
            move || !saved.with(DataChartSettings::uses_market),
            |s| s.hidden(),
        )
        .child(text(move || name.get()).number_of_lines(1))
}

/// The market picker, while `picking` says it is open: of the markets with
/// candles, which the price is made of.
fn market_picker(
    tab: &TabContext<DataChartSettings>,
    picking: Signal<bool>,
) -> impl IntoElement + use<> {
    let (tab, shown) = (tab.clone(), tab.shown);
    // A tab that is not shown has no picker open.
    effect(move || {
        if !shown.get() && picking.get_untracked() {
            picking.set(false);
        }
    });
    dynamic(move || {
        picking.get().then(|| {
            let (tab, saved) = (tab.clone(), tab.settings);
            MarketPicker::new(move |market| {
                tab.save(&saved.get_untracked().with_market(Some(market)));
            })
            .requires(Requirement::candles())
            .current(Some(saved.with_untracked(DataChartSettings::market)))
            .view(move || picking.set(false))
        })
    })
}

/// `shown`'s lines but the plot's own, painted in order on the plot showing
/// `scene`, each in its color.
fn paint(scene: &Scene, shown: &Shown) -> Painter {
    let mut pen = Pen(Painter::new());
    pen.save();
    pen.clip(0.0, 0.0, f64::from(scene.width), f64::from(scene.height));
    for (at, line) in shown.chart.lines.iter().enumerate() {
        if let Some(scale) = shown.chart.scale_of(at, scene.prices, &shown.left) {
            plot::stroke(
                &mut pen,
                scene,
                scale,
                &line.drawn,
                color(ink(at).get()),
                WIDTH,
            );
        }
    }
    pen.restore();
    pen.0
}

/// The canvas of the lines over the plot's own: painted again when the plot
/// moves, a line changes or the theme does.
fn lines(session: &Rc<DataChartSession>) -> View {
    let (scene, shown) = (session.plot.scene, session.shown);
    let painted = computed(move || {
        let shown = shown.get();
        scene.with(|scene| Shared::new(paint(&scene.0, &shown.0)))
    });
    plot::area().child(
        canvas(move || painted.with(|painted| painted.0.as_ref().clone()))
            .absolute()
            .size_full()
            .test_id(&format!("{ID}-lines")),
    )
}

/// One value on the left: which line's color it has, where it starts and its
/// middle, in points on the plot.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct LeftValue {
    pub line: usize,
    pub left: f32,
    pub middle: f32,
    pub text: String,
}

/// The values of `chart`'s scales on the left, `left`, on a plot `height`
/// points tall: one on each of the grid's rows under `from` points, the scales
/// beside each other.
pub(super) fn values_of(chart: &Chart, left: &[Prices], height: f32, from: f32) -> Vec<LeftValue> {
    let mut values: Vec<LeftValue> = Vec::new();
    let mut start = 0.0_f64;
    for (scale, prices) in left.iter().enumerate() {
        let on_it = chart.lines.iter().position(|line| {
            line.is_drawn() && line.side == super::settings::Side::Left && line.scale == scale
        });
        let Some(line) = on_it else {
            continue;
        };
        let write = crate::widgets::common::units::written(chart.lines[line].unit);
        let mut widest = 0.0_f64;
        // Not at the plot's edges, where a value would be cut.
        for row in 1..GRID_ROWS {
            let down = row as f32 / GRID_ROWS as f32;
            let middle = height * down;
            if middle - VALUE_HEIGHT / 2.0 < from {
                continue;
            }
            let text = write(prices.price_at(f64::from(down)));
            widest = widest.max(width_of(&text, f64::from(VALUE_SIZE)));
            values.push(LeftValue {
                line,
                left: start as f32,
                middle,
                text,
            });
        }
        start += widest + VALUE_GAP;
    }
    values
}

/// The values of the scales on the left, inside the plot's left edge and under
/// the lines' rows.
fn left_values(session: &Rc<DataChartSession>) -> View {
    let (scene, shown) = (session.plot.scene, session.shown);
    let values = computed(move || {
        let height = scene.with(|scene| scene.0.height);
        shown.with(|shown| {
            let rows = shown.0.chart.lines.len() as f32;
            let from = UNDER_HEADER.1 - AREA_ORIGIN.1 + rows * LINE;
            values_of(&shown.0.chart, &shown.0.left, height, from)
        })
    });
    let value = move |at: usize| {
        let of = move || values.with(|values| values.get(at).cloned());
        view()
            .absolute()
            .left(move || px(of().map_or(0.0, |value| value.left)))
            .top(move || px(of().map_or(0.0, |value| value.middle) - VALUE_HEIGHT / 2.0))
            .h(px(VALUE_HEIGHT))
            .px(px(2.0))
            .flex()
            .items_center()
            .bg(theme::BACKGROUND.opacity(GROUND))
            .text_size(px(VALUE_SIZE))
            .text_color(move || ink(of().map_or(0, |value| value.line)).get())
            .child(
                text(move || of().map_or_else(String::new, |value| value.text))
                    .number_of_lines(1)
                    .tabular_nums(),
            )
    };
    plot::area().test_id(&format!("{ID}-left")).child(each(
        move || (0..values.with(Vec::len)).collect::<Vec<_>>(),
        |at: &usize| *at,
        move |at, _| value(at.get_untracked()),
    ))
}

/// The lines' rows, kept to the plot's area.
fn legend(session: &Rc<DataChartSession>, tab: &TabContext<DataChartSettings>) -> View {
    let (saved, size) = (tab.settings, session.plot.size);
    let count = computed(move || saved.with(|settings| settings.lines().len()));
    let session = session.clone();
    view()
        .flex_col()
        .items_start()
        .max_w(move || px((size.get().0 - (UNDER_HEADER.0 - AREA_ORIGIN.0)).max(0.0)))
        .child(each(
            move || (0..count.get()).collect::<Vec<_>>(),
            |at: &usize| *at,
            move |at, _| legend_row(&session, at.get_untracked(), count),
        ))
}

/// What a row says of its line.
#[derive(Clone, Debug, Default, PartialEq)]
struct Row {
    name: String,
    value: String,
    /// How far it moved on the chart, which way.
    moved: Option<(String, crate::widgets::common::figures::Sign)>,
    /// Why there is no line, or when its last point is of, when that is old.
    note: String,
}

/// The row of line `at` of `count`.
fn legend_row(session: &Rc<DataChartSession>, at: usize, count: Memo<usize>) -> View {
    let (scene, shown, pointer) = (session.plot.scene, session.shown, session.plot.pointer);
    let across = computed(move || pointer.get().map(|(x, _)| x));
    let clock = use_context::<Clock>();
    let row = computed(move || {
        let x = across.get();
        let prefs = clock.map(Clock::get).unwrap_or_default();
        shown.with(|shown| {
            let chart = &shown.0.chart;
            let Some(line) = chart.lines.get(at) else {
                return Row::default();
            };
            let write = crate::widgets::common::units::written(line.unit);
            let value = match &line.trouble {
                Some(_) => line.latest.map(|point| point.value),
                None => scene.with(|scene| chart.read(at, &scene.0, x)),
            };
            let old = line
                .latest
                .filter(|_| line.old)
                .map(|point| clock::format_date((point.time_ms / 1_000.0).floor() as i64, prefs));
            Row {
                name: line.name.clone(),
                value: value.map_or_else(|| NONE.to_owned(), write),
                moved: line.moved.clone(),
                note: match &line.trouble {
                    Some(Trouble::None(why)) => why.clone(),
                    Some(Trouble::Failed) => "Could not load".to_owned(),
                    Some(Trouble::Loading) => String::new(),
                    None => old.unwrap_or_default(),
                },
            }
        })
    });
    let several = move || count.get() > 1;
    let tone = move || {
        if several() {
            ink(at).get()
        } else {
            theme::TEXT.get()
        }
    };
    view()
        .h(px(LINE))
        .max_w(relative(1.0))
        // The lines go under it, not through it.
        .bg(theme::BACKGROUND.opacity(GROUND))
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .test_id(&format!("{ID}-line-{at}"))
        .child(
            view()
                .w(px(10.0))
                .h(px(2.0))
                .flex_none()
                .bg(tone)
                .style_when(move || !several(), |s| s.hidden()),
        )
        .child(
            text(move || row.with(|row| row.name.clone()))
                .flex_shrink(1.0)
                .min_w(px(0.0))
                .truncate()
                .text_color(theme::TEXT_MUTED),
        )
        .child(
            text(move || row.with(|row| row.value.clone()))
                .flex_none()
                .number_of_lines(1)
                .tabular_nums()
                .font_weight(FontWeight::MEDIUM)
                .text_color(tone),
        )
        .child(
            text(move || {
                row.with(|row| {
                    row.moved
                        .as_ref()
                        .map_or_else(String::new, |(by, _)| by.clone())
                })
            })
            .flex_none()
            .number_of_lines(1)
            .tabular_nums()
            .text_color(move || {
                let sign = row.with(|row| row.moved.as_ref().map(|(_, sign)| *sign));
                sign.map_or_else(|| theme::TEXT_MUTED.get(), |sign| sign.color())
            })
            .style_when(move || row.with(|row| row.moved.is_none()), |s| s.hidden()),
        )
        .child(
            text(move || row.with(|row| row.note.clone()))
                .flex_shrink(1.0)
                .min_w(px(0.0))
                .truncate()
                .text_color(theme::TEXT_FAINT)
                .style_when(move || row.with(|row| row.note.is_empty()), |s| s.hidden()),
        )
}

/// The strip under the plot: what the first series is made of, which takes
/// what room there is, then the sources. None while no series is charted.
fn strip(session: &Rc<DataChartSession>) -> View {
    let (makeup, sources) = (session.makeup, session.sources);
    let line = move || {
        makeup.with(|makeup| {
            let makeup = makeup.as_ref();
            makeup.map_or_else(String::new, |makeup| makeup.line.clone())
        })
    };
    let detail = move || {
        makeup.with(|makeup| {
            let makeup = makeup.as_ref();
            makeup.map_or_else(String::new, |makeup| makeup.detail.clone())
        })
    };
    // They share what a narrow pane has with the makeup.
    let credits = view()
        .h_full()
        .flex_shrink(1.0)
        .min_w(px(0.0))
        .max_w(relative(0.65))
        .flex_row()
        .child(each(
            move || sources.get(),
            |cell: &SourceCell| (cell.credit.clone(), cell.shown.clone()),
            |cell, _| source(cell.get_untracked()),
        ));
    credit_strip(
        strip_cell(text(line))
            .tooltip(ui::hint(detail))
            .test_id(&format!("{ID}-makeup")),
        credits.test_id(&format!("{ID}-credits")),
    )
    .style_when(move || makeup.with(Option::is_none), |s| s.hidden())
}

/// A source's cell, the words it asks for in its tooltip; a press opens its page, where
/// it has one that is known.
fn source(cell: SourceCell) -> View {
    let SourceCell {
        name,
        credit,
        shown,
        page,
    } = cell;
    let named = source_cell(shown)
        .flex_shrink(1.0)
        .min_w(px(0.0))
        .max_w(SOURCE_WIDTH);
    match page {
        Some(page) => opens_page(named, name, move || page.clone()).tooltip(ui::hint(move || {
            format!("{credit}. Opens its page in the browser.")
        })),
        None => named.tooltip(ui::hint(move || credit.clone())),
    }
}
