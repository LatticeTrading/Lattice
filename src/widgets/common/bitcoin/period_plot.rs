//! The plot of one measure of Bitcoin's network over a period, which the
//! Bitcoin Mempool and the Bitcoin Mining both are: a period and a
//! measure, each picked by a badge over the plot and a row of the settings
//! panel; under the badges the latest figure and how far it moved over the
//! period; under the plot the strip, with when the data is from and
//! mempool.space's credit.
//!
//! A widget states what is its own:
//!
//! - its measures ([`PeriodMeasure`]): what Ferris has of a period, which
//!   request each measure is read from and how it is watched, what each
//!   plots of it, how a figure of it is written, and what the plot says
//!   with nothing to draw;
//! - its settings ([`PeriodSettings`]), which hold the period, the measure
//!   and the grid ([`Picked`]) beside what else the widget saves, and say
//!   which periods it offers and what it plots until told otherwise.
//!
//! The rest is here: the session ([`PeriodPlot`]: the watch, which follows
//! the period and the measure's request, how it stands, and the plot of the
//! measure), the plot's
//! block of the view ([`block`]), the strip ([`strip`]) and the settings
//! panel ([`panel`], with a row for a switch of the widget's own:
//! [`switch_row`]).

use std::rc::Rc;

use nsh_core::prelude::*;
use serde::Serialize;
use serde_json::Value;

use super::short;
use crate::{
    data::{
        SessionScope,
        ferris::{Candle, Credit, Ferris, bitcoin::Period},
        net::Watch,
    },
    format,
    shell::clock::{Clock, ClockPrefs},
    theme,
    ui::{self, Side},
    widgets::{
        TabContext,
        common::{
            Shared,
            choice::{self, Choice, Offer, choice_badge, choice_row, save},
            figures::{NONE, Sign},
            plot::{self, LINE, Mode, PlotLook, Series, SeriesPlot, Times},
            request::{self, Standing},
        },
        host::KindSettings,
    },
};

/// How many figures' lines are under the plot's header.
const FIGURES: usize = 2;
/// The widgets' settings panels' width.
const PANEL_WIDTH: Points = px(340.0);

/// One of the measures a widget plots of what Ferris has of a period.
pub(crate) trait PeriodMeasure: Choice {
    /// What Ferris has of a period: the reply a measure is read from.
    type History: 'static;
    /// What names the request a measure is read from. Measures of one
    /// request share its reply, and only the plotted one's is asked for;
    /// `()` where every measure is in one reply.
    type Request: Copy + PartialEq + 'static;

    /// Whether how far it moved is colored, green up and red down: more of
    /// it is a gain.
    const GAINS: bool;

    /// The request it is read from.
    fn request(self) -> Self::Request;

    /// What the plot says in its middle while it has no point: asked for,
    /// not answered; not answered at all; and answered with none.
    fn says(self) -> [&'static str; 3];

    /// Whether it is a share, in percent: how far one moved is said in
    /// points, not in percent of it.
    fn is_share(self) -> bool {
        false
    }

    /// Watches what `request` gives of `period`: one request, shared with
    /// every widget plotting the same of it.
    fn watch(ferris: &Ferris, request: Self::Request, period: Period) -> Watch<Self::History>;

    /// Where `history` is from, and whether it is Ferris's last copy.
    fn credit(history: &Self::History) -> &Credit;

    /// What it plots of `history`, oldest first; nothing of another
    /// request's.
    fn bars(self, history: &Self::History) -> Vec<Candle>;

    /// A figure of it, with its unit.
    fn written(self, value: f64) -> String;
}

/// What a widget's settings hold of its plot, saved as:
///
/// - `period`: the stretch of time plotted, by its id;
/// - `measure`: what is plotted, by its id;
/// - `showGrid`: the plot's grid, on while left out.
///
/// Each is left out while it holds the widget's default.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Picked<M: Choice> {
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    period: Option<Period>,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    measure: Option<M>,
    /// `Some(false)` hides the grid; `None` shows it.
    #[serde(rename = "showGrid", skip_serializing_if = "Option::is_none")]
    show_grid: Option<bool>,
}

impl<M: Choice> Default for Picked<M> {
    fn default() -> Self {
        Self {
            period: None,
            measure: None,
            show_grid: None,
        }
    }
}

/// The settings of a widget that plots a measure over a period: where its
/// [`Picked`] is, which is what the shared session, view and panel read
/// and save. A widget's settings hold one with `#[serde(flatten)]` beside
/// their own members.
pub(crate) trait PeriodSettings: KindSettings {
    /// What it plots.
    type Measure: PeriodMeasure;

    /// What its test ids start with (`bitcoin-mempool`), and its view's
    /// test id.
    const TEST_ID: &'static str;
    /// The periods it offers, in the order the controls list them: the
    /// ones its history takes.
    const PERIODS: &'static [Period];
    /// The period and the measure plotted until told otherwise.
    const DEFAULT_PERIOD: Period;
    const DEFAULT_MEASURE: Self::Measure;

    /// Its choices as the controls pick them.
    const PERIOD: Offer<Self, Period> = Offer {
        name: "Period",
        choices: Self::PERIODS,
        read: Self::period,
        write: Self::with_period,
    };
    const MEASURE: Offer<Self, Self::Measure> = Offer {
        name: "Measure",
        choices: <Self::Measure as Choice>::ALL,
        read: Self::measure,
        write: Self::with_measure,
    };

    fn picked(&self) -> &Picked<Self::Measure>;

    /// These settings holding `picked`.
    #[must_use]
    fn with_picked(self, picked: Picked<Self::Measure>) -> Self;

    /// The stretch of time plotted.
    fn period(&self) -> Period {
        self.picked().period.unwrap_or(Self::DEFAULT_PERIOD)
    }

    /// These settings plotting `period`; one it does not offer is the
    /// default.
    #[must_use]
    fn with_period(self, period: Period) -> Self {
        let period = choice::kept(period, Self::DEFAULT_PERIOD)
            .filter(|period| Self::PERIODS.contains(period));
        let picked = Picked {
            period,
            ..*self.picked()
        };
        self.with_picked(picked)
    }

    /// What is plotted.
    fn measure(&self) -> Self::Measure {
        self.picked().measure.unwrap_or(Self::DEFAULT_MEASURE)
    }

    #[must_use]
    fn with_measure(self, measure: Self::Measure) -> Self {
        let picked = Picked {
            measure: choice::kept(measure, Self::DEFAULT_MEASURE),
            ..*self.picked()
        };
        self.with_picked(picked)
    }

    /// Whether the plot draws its grid.
    fn grid(&self) -> bool {
        self.picked().show_grid.unwrap_or(true)
    }

    #[must_use]
    fn with_grid(self, shown: bool) -> Self {
        let picked = Picked {
            show_grid: (!shown).then_some(false),
            ..*self.picked()
        };
        self.with_picked(picked)
    }

    /// These settings with the period, the measure and the grid `record`
    /// saves, read leniently: a choice it does not know is the default, a
    /// switch that is not a boolean is on.
    #[must_use]
    fn with_saved(self, record: &Value) -> Self {
        let grid = record.get("showGrid").and_then(Value::as_bool);
        self.with_period(choice::read(record, "period", Self::DEFAULT_PERIOD))
            .with_measure(choice::read(record, "measure", Self::DEFAULT_MEASURE))
            .with_grid(grid.unwrap_or(true))
    }
}

/// What the widget says of the period plotted, under its header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Readout {
    /// The latest figure plotted, with its unit (`39.65 MvB`).
    pub value: String,
    /// How far it moved over the period (`-20.38%`, a share `-0.38 pts`).
    pub change: String,
    /// What colors [`Self::change`], by what shows of it; nothing for a
    /// measure more of which is no gain.
    pub sign: Sign,
    /// How many points are plotted.
    pub points: usize,
}

impl Readout {
    /// The readout of `bars`, the series plotted of `measure`; dashes with
    /// nothing plotted, and no change from a period that began at nothing,
    /// unless it is of a share.
    pub fn of<M: PeriodMeasure>(measure: M, bars: &[Candle]) -> Self {
        let (moved, write): (_, fn(f64) -> String) = if measure.is_share() {
            let points = match bars {
                [first, .., last] => Some((last.close - first.close) / 100.0),
                _ => None,
            };
            (points, format::signed_points)
        } else {
            (plot::moved(bars), format::signed_percent)
        };
        Self {
            value: bars
                .last()
                .map_or_else(|| NONE.to_owned(), |bar| measure.written(bar.close)),
            change: moved.map_or_else(|| NONE.to_owned(), write),
            sign: moved
                .filter(|_| M::GAINS)
                .map_or(Sign::Flat, Sign::of_percent),
            points: bars.len(),
        }
    }
}

/// The session part of a widget that plots a measure over a period: its
/// history's watch, and its plot.
pub(crate) struct PeriodPlot<M: PeriodMeasure> {
    /// The history of the period as it last came, whatever came after.
    pub history: Memo<Option<Shared<M::History>>>,
    /// How its request stands.
    pub standing: Memo<Standing>,
    /// Its plot of the measure over the period, with the latest figure and
    /// how far it moved.
    pub plotted: SeriesPlot<Readout>,
}

impl<M: PeriodMeasure> PeriodPlot<M> {
    /// A plot following `settings`, the session's copy of the tab's. The
    /// watch follows the period and the request the measure is read from:
    /// another one is watched before the last one is let go, and a measure
    /// of the same request asks nothing. The series is made again for a
    /// new reply, another period or another measure.
    pub fn new<S>(scope: SessionScope, ferris: Ferris, settings: Signal<S>) -> Self
    where
        S: PeriodSettings<Measure = M>,
    {
        let period = computed(move || settings.with(S::period));
        let measure = computed(move || settings.with(S::measure));
        let asked = computed(move || (measure.get().request(), period.get()));
        let feed = request::follow(scope, asked, move |(request, period)| {
            M::watch(&ferris, *request, *period)
        });
        // The reply itself, not its request's state: asking for it again
        // changes nothing that is plotted.
        let history = computed(move || request::data_of(feed.get()).map(Shared));
        let standing =
            computed(move || Standing::read(feed.get(), |history| M::credit(history).stale));
        let [loading, ..] = measure.get_untracked().says();
        let initial = Readout::of(S::DEFAULT_MEASURE, &[]);
        let plotted = SeriesPlot::new(scope, Mode::Line, initial, loading, move || {
            let measure = measure.get();
            let bars = history.with(|history| {
                history
                    .as_ref()
                    .map_or_else(Vec::new, |history| measure.bars(&history.0))
            });
            Some(Series {
                key: (period.get(), measure),
                mode: Mode::Line,
                baseline: None,
                room: None,
                readout: Readout::of(measure, &bars),
                status: standing.with(|standing| standing.said(!bars.is_empty(), measure.says())),
                bars: Rc::new(bars),
            })
        });
        Self {
            history,
            standing,
            plotted,
        }
    }
}

/// The plot of `session`, as the settings of `tab` say: the shared plot
/// with a badge each for the period and the measure, which open their
/// menus, and under them the latest figure and how far it moved over the
/// period. `times` says how the plot names the times of a period's points.
pub(crate) fn block<S: PeriodSettings>(
    session: &PeriodPlot<S::Measure>,
    tab: &TabContext<S>,
    times: fn(Period) -> Times,
) -> View {
    let (id, saved) = (S::TEST_ID, tab.settings);
    let (status, readout) = (session.plotted.status, session.plotted.readout);
    let period = computed(move || saved.with(S::period));
    let measure = computed(move || saved.with(S::measure));
    let look = PlotLook {
        id,
        grid: computed(move || saved.with(S::grid)),
        // A point is one value, which the crosshair's tag on the axis
        // names.
        bar_prices: computed(|| false),
        status: computed(move || status.get().into()),
        pointer: None,
        legend: computed(|| FIGURES as f32 * LINE),
        times: computed(move || times(period.get())),
        // Whatever the measure: its unit is in the figure under the header.
        values: short,
    };
    let badges = vec![
        choice_badge(tab, &format!("{id}-period"), &S::PERIOD, signal(false)),
        choice_badge(tab, &format!("{id}-measure"), &S::MEASURE, signal(false)),
    ];
    let latest = plot::figure(
        move || measure.get().label().to_owned(),
        move || readout.with(|readout| readout.value.clone()),
        || theme::TEXT.get(),
    )
    .test_id(&format!("{id}-value"));
    let moved = plot::figure(
        move || period.get().label().to_owned(),
        move || readout.with(|readout| readout.change.clone()),
        move || readout.with(|readout| readout.sign).color(),
    )
    .test_id(&format!("{id}-change"));
    plot::plot_block(
        &session.plotted.plot,
        look,
        Vec::new(),
        badges,
        vec![latest, moved],
    )
}

/// The strip under such a widget, whose test ids start with `id`: what
/// `says` of the history as it last came, on the clock the user set
/// (nothing before the first reply), then mempool.space's credit, which
/// opens the history's own page there.
pub(crate) fn strip<M: PeriodMeasure>(
    id: &str,
    session: &PeriodPlot<M>,
    says: impl Fn(&M::History, ClockPrefs) -> String + 'static,
) -> View {
    let history = session.history;
    let clock = use_context::<Clock>();
    let says = move || {
        let prefs = clock.map(Clock::get).unwrap_or_default();
        history.with(|history| {
            history
                .as_ref()
                .map_or_else(String::new, |history| says(&history.0, prefs))
        })
    };
    let page = move || {
        history.with_untracked(|history| {
            history
                .as_ref()
                .map(|history| M::credit(&history.0).source_url.clone())
        })
    };
    super::strip(id, says, page)
}

/// The settings panel of such a widget's tab, below the pane's gear,
/// titled `<title> settings`: a compact select each for the period and the
/// measure, the widget's own `rows`, then the grid's switch. Every change
/// is saved in the tab record at once.
pub(crate) fn panel<S: PeriodSettings>(
    tab: &TabContext<S>,
    title: &str,
    rows: Vec<View>,
) -> Overlay {
    let body = view()
        .test_id(&format!("{}-settings", S::TEST_ID))
        .flex_col()
        .py(px(4.0))
        .child(choice_row(tab, &S::PERIOD))
        .child(choice_row(tab, &S::MEASURE))
        .children(rows)
        .child(switch_row(tab, "Show Grid", S::grid, S::with_grid));
    let close = {
        let tab = tab.clone();
        move || tab.close_settings()
    };
    ui::settings_panel(
        tab.settings_anchor(),
        Side::Right,
        PANEL_WIDTH,
        &format!("{title} settings"),
        close,
        body,
    )
}

/// A settings panel's row of a switch: `name` at its left edge and, at its
/// right, the square checkbox, which shows what `read` says of the
/// settings of `tab` and saves them the other way.
pub(crate) fn switch_row<S: KindSettings>(
    tab: &TabContext<S>,
    name: &'static str,
    read: fn(&S) -> bool,
    write: fn(S, bool) -> S,
) -> View {
    let (tab, saved) = (tab.clone(), tab.settings);
    let check = ui::check_box(
        name,
        move || saved.with(read),
        move || {
            let settings = saved.get_untracked();
            let shown = read(&settings);
            tab.save(&write(settings, !shown));
        },
    );
    ui::label_edge_row(name).child(check)
}
