//! What the widgets that show Bitcoin's network share (the Bitcoin Fees,
//! the Bitcoin Mempool, the Bitcoin Hashrate and the Bitcoin Mining
//! Pools, all on mempool.space's data through Ferris,
//! [`crate::data::ferris::bitcoin`]):
//!
//! - how a watched request stands and what is said of it ([`Standing`]),
//!   and a watch that follows a widget's settings ([`following`]);
//! - how its figures are written: a fee rate with its fractions
//!   ([`fee_rate`]), satoshis ([`sats`]), virtual bytes ([`vsize`]), a
//!   hashrate ([`hashrate`]), anything else in a short form ([`short`]);
//! - the series a plot draws of points over time ([`bars_of`]) and when it
//!   starts over on the whole of it ([`Refit`]);
//! - the blocks their views are made of: the warning strip, a plot with
//!   its badges and figures, a grid of figures' cells, a badge that opens
//!   a menu of choices, a settings row of the same choices, and the strip
//!   with when the data is from and the credit, which opens mempool.space.
//!
//! Their tests share a stubbed Ferris ([`testing`]).

#[cfg(test)]
pub(crate) mod testing;

use std::{cell::RefCell, rc::Rc};

use nsh_base::SelectItem;
use nsh_core::{
    Checked, LineHeight,
    overlay::{Align, Placement},
    prelude::*,
};

use crate::{
    data::{
        SessionScope,
        ferris::{
            Candle, Credit,
            bitcoin::{BLOCK_VSIZE, Period, SATS_PER_BTC, SOURCE, SOURCE_URL},
        },
        net::{ApiError, QueryState, Watch},
    },
    format,
    shell::clock::{self, ClockPrefs},
    theme, ui,
    widgets::common::{
        accounts::menu_badge,
        plot::{self, Plot, PlotLook, Viewport, plot_view},
        source_credit,
    },
};

/// What a figure with nothing to show reads.
pub(crate) const NONE: &str = "—";
/// How far apart a plot's badges are.
const GAP: f32 = 6.0;
/// A figure's line under a plot's header, and its text's size.
pub(crate) const LINE: f32 = 15.0;
const FIGURE_SIZE: f32 = 11.0;
/// A menu's narrowest, and a row's height (the Chart's timeframe menu's).
const MENU_WIDTH: f32 = 96.0;
const MENU_ROW: f32 = 26.0;
/// The strip under a widget: 28 and its line.
const STRIP_HEIGHT: f32 = 29.0;
/// A figure's cell in a grid of them: 44 and its line.
pub(crate) const CELL_HEIGHT: f32 = 45.0;

/// The state of a watched request, once there is a watch.
pub(crate) type State<T> = Option<ReadSignal<QueryState<T>>>;

/// Watches what `wanted` names, under the session: another is watched
/// before the last one is let go, so what they share stays cached, and the
/// watch lives as long as the widget is in the workspace. Gives the state
/// of the one watched now.
pub(crate) fn following<K, T>(
    scope: SessionScope,
    wanted: Memo<K>,
    watch: impl Fn(&K) -> Watch<T> + 'static,
) -> Signal<State<T>>
where
    K: Clone + PartialEq + 'static,
    T: 'static,
{
    let feed = signal(None::<ReadSignal<QueryState<T>>>);
    let held: RefCell<Option<Watch<T>>> = RefCell::new(None);
    effect(move || {
        let wanted = wanted.get();
        untracked(|| {
            let next = scope.run(|| watch(&wanted));
            feed.set(Some(next.state()));
            *held.borrow_mut() = Some(next);
        });
    });
    feed
}

/// What `state` last got, whatever came after (tracked).
pub(crate) fn data_of<T: 'static>(state: State<T>) -> Option<Rc<T>> {
    state.and_then(|state| state.with(|state| state.data.clone()))
}

/// How a watched request stands: what a widget says of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Standing {
    /// Asked for, not answered yet.
    Loading,
    /// As Ferris last got it from mempool.space.
    Ready,
    /// Ferris's last good copy: mempool.space did not answer it.
    Stale,
    /// Shown as it last came: the latest request failed, with this.
    Behind(String),
    /// Nothing to show: the request failed, with this.
    Failed(String),
}

impl Standing {
    /// How a request that got `data` (what it says of itself) and whose
    /// latest try failed with `error` stands.
    pub fn of(data: Option<&Credit>, error: Option<&ApiError>) -> Self {
        match (data, error) {
            (None, None) => Self::Loading,
            (None, Some(error)) => Self::Failed(error.message.clone()),
            (Some(_), Some(error)) => Self::Behind(error.message.clone()),
            (Some(credit), None) if credit.stale => Self::Stale,
            (Some(_), None) => Self::Ready,
        }
    }

    /// How `state` stands (tracked); `credit` reads what its data says of
    /// itself.
    pub fn read<T: 'static>(state: State<T>, credit: fn(&T) -> &Credit) -> Self {
        match state {
            Some(state) => state
                .with(|state| Self::of(state.data.as_deref().map(credit), state.error.as_ref())),
            None => Self::Loading,
        }
    }

    /// What a widget says in its middle with nothing to show, one of
    /// `[loading, unavailable, empty]`; nothing once it shows something.
    pub fn said(&self, shown: bool, says: [&'static str; 3]) -> &'static str {
        let [loading, unavailable, empty] = says;
        match self {
            _ if shown => "",
            Self::Loading => loading,
            Self::Failed(_) => unavailable,
            Self::Ready | Self::Stale | Self::Behind(_) => empty,
        }
    }

    /// What the strip over a widget warns of about `what` (`fee rates`);
    /// nothing while all is well.
    pub fn warning(&self, what: &str) -> Option<String> {
        match self {
            Self::Loading | Self::Ready => None,
            Self::Stale => Some(format!(
                "{SOURCE} is not answering: showing the last {what} Lattice's backend has."
            )),
            Self::Behind(error) => Some(format!(
                "Could not refresh the {what} ({error}): showing what last came."
            )),
            Self::Failed(error) => Some(format!("Could not load the {what}: {error}")),
        }
    }
}

/// The warnings of several requests in one; nothing while all are well.
/// The ones Ferris serves its last copy of are said together (`the last
/// fee rates and mempool`), the rest each on its own.
pub(crate) fn warnings(parts: &[(&Standing, &str)]) -> Option<String> {
    let stale: Vec<&str> = parts
        .iter()
        .filter(|(standing, _)| **standing == Standing::Stale)
        .map(|(_, what)| *what)
        .collect();
    let together = (!stale.is_empty())
        .then(|| Standing::Stale.warning(&stale.join(" and ")))
        .flatten();
    let said: Vec<String> = together
        .into_iter()
        .chain(
            parts
                .iter()
                .filter(|(standing, _)| **standing != Standing::Stale)
                .filter_map(|(standing, what)| standing.warning(what)),
        )
        .collect();
    (!said.is_empty()).then(|| said.join(" "))
}

/// Which way a change reads: what colors it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sign {
    Up,
    Down,
    Flat,
}

impl Sign {
    /// The sign `written` shows: a figure that rounds to nothing has none.
    pub fn of(written: &str) -> Self {
        match written.as_bytes().first() {
            Some(b'+') => Self::Up,
            Some(b'-') => Self::Down,
            _ => Self::Flat,
        }
    }

    /// Its color: green up, red down.
    pub fn color(self) -> AdaptiveColor {
        match self {
            Self::Up => theme::POSITIVE.get(),
            Self::Down => theme::NEGATIVE.get(),
            Self::Flat => theme::TEXT_MUTED.get(),
        }
    }
}

/// A figure without the zeros its decimals end in (`0.500` reads `0.5`).
fn trimmed(figure: String) -> String {
    if figure.contains('.') {
        figure
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    } else {
        figure
    }
}

/// A fee rate in sat/vB, without its unit. Rates run well under 1 in a
/// quiet mempool, so the smaller it is the more decimals it keeps: three
/// below 1 (`0.235`), two below 10 (`4.88`), one below 100 (`51.5`), none
/// above; trailing zeros are left out (`1`, `0.5`).
pub(crate) fn fee_rate(rate: f64) -> String {
    if !rate.is_finite() {
        return NONE.to_owned();
    }
    if rate > 0.0 && rate < 0.0005 {
        return "<0.001".to_owned();
    }
    let places = match rate.abs() {
        size if size >= 100.0 => 0,
        size if size >= 10.0 => 1,
        size if size >= 1.0 => 2,
        _ => 3,
    };
    trimmed(format::grouped(rate, places))
}

/// [`fee_rate`] with its unit: `0.235 sat/vB`.
pub(crate) fn fee_rate_unit(rate: f64) -> String {
    format!("{} sat/vB", fee_rate(rate))
}

/// A whole count with its thousands grouped: `102,949`.
pub(crate) fn count(value: f64) -> String {
    format::grouped(value, 0)
}

/// Whether `size` reaches `step` once rounded to `places` decimals, as it
/// is written: `9.9996` reaches 10 at three.
fn reaches(size: f64, step: f64, places: i32) -> bool {
    let scale = 10f64.powi(places);
    (size * scale).round() >= step * scale
}

/// An amount of satoshis: as they are while they round to below a million
/// (`791,090 sats`), in bitcoin from there (`0.0593 BTC`, `3.144 BTC`,
/// `452.39 BTC`), to the places of what it rounds to (`0.99996 BTC` reads
/// `1.000 BTC`).
pub(crate) fn sats(amount: f64) -> String {
    if !amount.is_finite() {
        return NONE.to_owned();
    }
    if !reaches(amount.abs(), 1_000_000.0, 0) {
        return match count(amount) {
            one if one == "1" => "1 sat".to_owned(),
            many => format!("{many} sats"),
        };
    }
    let btc = amount / SATS_PER_BTC;
    let places = match btc.abs() {
        size if reaches(size, 100.0, 3) => 2,
        size if reaches(size, 1.0, 4) => 3,
        _ => 4,
    };
    format!("{} BTC", format::grouped(btc, places))
}

/// Four figures of `scaled`, to the places of what it rounds to: `921.8`,
/// `39.10`, `1.234`, and `10.00` of `9.9996`. One that rounds to a
/// thousand or more, past the largest unit there is, reads whole (`1000`).
fn four(scaled: f64) -> String {
    let places = match scaled.abs() {
        size if reaches(size, 1000.0, 1) => 0,
        size if reaches(size, 100.0, 2) => 1,
        size if reaches(size, 10.0, 3) => 2,
        _ => 3,
    };
    format!("{scaled:.places$}")
}

/// `value` in the largest of `units` (sizes with their names, largest
/// first, each a thousand of the next) it reaches, four figures of it.
/// Below the smallest it is written as `base` says: its formatter, the
/// places that writes the hundreds to, and its name.
fn in_units(value: f64, units: &[(f64, &str)], base: (fn(f64) -> String, i32, &str)) -> String {
    let (below, below_places, below_name) = base;
    let size = value.abs();
    // A unit is reached by what the one below writes as a thousand once
    // rounded (four's one place at the hundreds): `999.96 kvB` is
    // `1.000 MvB`.
    let reached = units.iter().enumerate().find_map(|(at, &(unit, name))| {
        let (smaller, places) = units
            .get(at + 1)
            .map_or((1.0, below_places), |&(smaller, _)| (smaller, 1));
        reaches(size / smaller, 1000.0, places).then_some((unit, name))
    });
    match reached {
        Some((unit, name)) => format!("{}{name}", four(value / unit)),
        None => format!("{}{below_name}", below(value)),
    }
}

/// A virtual size: `39.10 MvB`, `997.9 kvB`, `141 vB`.
pub(crate) fn vsize(vbytes: f64) -> String {
    if !vbytes.is_finite() {
        return NONE.to_owned();
    }
    in_units(vbytes, &[(1e6, " MvB"), (1e3, " kvB")], (count, 0, " vB"))
}

/// How many blocks `vbytes` of transactions fill, the last one counted
/// whole: `40 blocks`, `1 block`.
pub(crate) fn blocks_deep(vbytes: f64) -> String {
    match (vbytes / BLOCK_VSIZE).ceil().max(0.0) {
        1.0 => "1 block".to_owned(),
        many => format!("{} blocks", count(many)),
    }
}

/// A hashrate, from hashes a second: `921.8 EH/s`.
pub(crate) fn hashrate(hashes: f64) -> String {
    if !hashes.is_finite() {
        return NONE.to_owned();
    }
    const UNITS: [(f64, &str); 7] = [
        (1e21, " ZH/s"),
        (1e18, " EH/s"),
        (1e15, " PH/s"),
        (1e12, " TH/s"),
        (1e9, " GH/s"),
        (1e6, " MH/s"),
        (1e3, " kH/s"),
    ];
    in_units(hashes, &UNITS, (count, 0, " H/s"))
}

/// Any figure in a short form, four figures of it, as a plot's axis
/// writes one whatever it measures: `134.7T` (a difficulty), `921.8E` (a
/// hashrate, in hashes a second), `39.65M` (virtual bytes), `104.6K`,
/// `567.0`.
pub(crate) fn short(value: f64) -> String {
    if !value.is_finite() {
        return NONE.to_owned();
    }
    const UNITS: [(f64, &str); 7] = [
        (1e21, "Z"),
        (1e18, "E"),
        (1e15, "P"),
        (1e12, "T"),
        (1e9, "B"),
        (1e6, "M"),
        (1e3, "K"),
    ];
    in_units(value, &UNITS, (four, 1, ""))
}

/// A stretch of time in its two largest units: `6d 8h`, `3h 12m`,
/// `10m 18s`, `42s`.
pub(crate) fn span(ms: f64) -> String {
    if !ms.is_finite() || ms < 0.0 {
        return NONE.to_owned();
    }
    let secs = (ms / 1000.0).round() as u64;
    let (days, hours, minutes, seconds) =
        (secs / 86_400, secs / 3600 % 24, secs / 60 % 60, secs % 60);
    match (days, hours, minutes) {
        (0, 0, 0) => format!("{seconds}s"),
        (0, 0, _) => format!("{minutes}m {seconds}s"),
        (0, _, _) => format!("{hours}h {minutes}m"),
        _ => format!("{days}d {hours}h"),
    }
}

/// When Ferris got a reply from mempool.space, on the clock `prefs` set:
/// `as of Dec 20 09:32`; nothing for a reply that does not say.
pub(crate) fn as_of(credit: &Credit, prefs: ClockPrefs) -> Option<String> {
    let fetched = credit.fetched_at_ms?;
    let at = clock::format_day_time((fetched / 1000.0).floor() as i64, prefs);
    Some(format!("as of {at}"))
}

/// The series a plot draws of `points` (a time in Unix milliseconds and a
/// value, oldest first): a bar of one value a point, whole seconds apart
/// at least (of two in one second the later stays).
pub(crate) fn bars_of(points: impl IntoIterator<Item = (f64, f64)>) -> Vec<Candle> {
    let mut bars: Vec<Candle> = Vec::new();
    for (time_ms, value) in points {
        if !time_ms.is_finite() || !value.is_finite() {
            continue;
        }
        let bar = Candle {
            time: (time_ms / 1000.0).floor(),
            open: value,
            high: value,
            low: value,
            close: value,
            volume: None,
        };
        match bars.last_mut() {
            Some(last) if last.time >= bar.time => {
                *last = Candle {
                    time: last.time,
                    ..bar
                };
            }
            _ => bars.push(bar),
        }
    }
    bars
}

/// How far `bars` moved from their first to their last, as a fraction;
/// nothing for fewer than two, or for a series that began at nothing.
pub(crate) fn moved(bars: &[Candle]) -> Option<f64> {
    match (bars.first(), bars.last()) {
        (Some(first), Some(last)) if bars.len() > 1 && first.close > 0.0 => {
            Some((last.close - first.close) / first.close)
        }
        _ => None,
    }
}

/// When a plot starts over on the whole of its series: another series
/// (`K` names it) does; the same one grown is followed until the user
/// looks elsewhere.
pub(crate) struct Refit<K>(RefCell<Option<(K, usize, u64)>>);

impl<K> Default for Refit<K> {
    fn default() -> Self {
        Self(RefCell::new(None))
    }
}

impl<K: PartialEq> Refit<K> {
    /// Fits `plot` to the `points` of `series` when it should start over.
    pub fn fit(&self, plot: &Plot, series: K, points: usize) {
        let refit = match &*self.0.borrow() {
            None => true,
            Some((last, had, moves)) => {
                *last != series || (*had != points && *moves == plot.moves())
            }
        };
        if refit {
            *self.0.borrow_mut() = Some((series, points, plot.moves()));
            plot.viewport.set(Viewport::showing(points.max(2) as f64));
        }
    }
}

/// A strip over a widget warning of `content`, with a line under it: the
/// warning color, on a tint of it, behind a thick left edge. Hidden while
/// there is nothing to say. Its test id is `<id>-warning`.
pub(crate) fn warning(id: &str, content: impl Fn() -> Option<String> + 'static) -> View {
    let content = computed(content);
    view()
        .flex_none()
        .w_full()
        .px(px(10.0))
        .py(px(5.0))
        .border_b_1()
        .border_color(theme::BORDER)
        .border_l(px(3.0))
        .border_l_color(theme::WARNING)
        .bg(theme::WARNING.opacity(0.1))
        .text_size(px(11.0))
        .text_color(theme::WARNING)
        .role(AccessibilityRole::Alert)
        .test_id(&format!("{id}-warning"))
        .style_when(move || content.with(Option::is_none), |s| s.hidden())
        .child(
            text(move || content.get().unwrap_or_default()).line_height(LineHeight::Multiple(1.5)),
        )
}

/// A title in the widgets' small capitals.
pub(crate) fn heading(name: &'static str) -> Text {
    text(name)
        .min_w(px(0.0))
        .truncate()
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .letter_spacing(px(0.8))
        .uppercase()
        .text_color(theme::TEXT_FAINT)
}

/// A figure's cell in a grid of them ([`stat_grid`]): its title with
/// `note` at the far edge, over what it reads in `color`; `hint` is its
/// tooltip. Its test id is `id`, its figure's `<id>-value`.
pub(crate) fn stat(
    id: &str,
    title: &'static str,
    note: impl Fn() -> String + 'static,
    read: impl Fn() -> String + Clone + 'static,
    color: impl Fn() -> AdaptiveColor + 'static,
    hint: impl Fn() -> String + 'static,
) -> View {
    let head = view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(heading(title))
        .child(
            text(note)
                .flex_none()
                .number_of_lines(1)
                .tabular_nums()
                .text_size(px(10.0))
                .text_color(theme::TEXT_FAINT),
        );
    let spoken = read.clone();
    view()
        .test_id(id)
        .overflow_hidden()
        .flex_col()
        .justify_center()
        .gap(px(3.0))
        .px(px(10.0))
        .role(AccessibilityRole::Text)
        .label(move || format!("{title}: {}", spoken()))
        .tooltip(ui::hint(hint))
        .child(head)
        .child(
            view()
                .test_id(&format!("{id}-value"))
                .min_w(px(0.0))
                .flex_row()
                .child(
                    text(read)
                        .min_w(px(0.0))
                        .truncate()
                        .tabular_nums()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(color),
                ),
        )
}

/// A grid of cells `columns` across, each [`CELL_HEIGHT`] high with a
/// line over it and, unless it ends its row, one at its right; the last
/// row is filled out with empty ones. Made again when `columns` changes
/// (`cells` makes them). Its test id is `id`.
pub(crate) fn stat_grid(
    id: String,
    columns: Memo<usize>,
    cells: impl Fn() -> Vec<View> + 'static,
) -> AnyElement {
    dynamic(move || {
        let mut cells = cells();
        let columns = columns.get().clamp(1, cells.len().max(1));
        let whole = cells.len().div_ceil(columns) * columns;
        cells.resize_with(whole, view);
        let cells: Vec<View> = cells
            .into_iter()
            .enumerate()
            .map(|(at, cell)| {
                let cell = cell
                    .h(px(CELL_HEIGHT))
                    .min_w(px(0.0))
                    .border_t_1()
                    .border_color(theme::BORDER);
                if (at + 1) % columns == 0 {
                    cell
                } else {
                    cell.border_r_1()
                }
            })
            .collect();
        view()
            .test_id(&id)
            .w_full()
            .flex_none()
            .grid()
            .grid_cols(columns as u16)
            .children(cells)
    })
}

/// One of the things a badge's menu or a settings row offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Choice {
    /// What settings save for it, and what its test id ends in.
    pub id: &'static str,
    /// What the controls call it.
    pub label: &'static str,
}

impl Choice {
    /// The choices `periods` are, in their order.
    pub fn periods(periods: &[Period]) -> Vec<Self> {
        periods
            .iter()
            .map(|period| Self {
                id: period.id(),
                label: period.label(),
            })
            .collect()
    }
}

/// What a settings record saves for a period: its id.
pub(crate) fn save_period<S: serde::Serializer>(
    period: &Option<Period>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    match period {
        Some(period) => serializer.serialize_str(period.id()),
        None => serializer.serialize_none(),
    }
}

/// The period a settings record names under `period`, while it is one of
/// `offered`.
pub(crate) fn saved_period(record: &serde_json::Value, offered: &[Period]) -> Option<Period> {
    record
        .get("period")
        .and_then(serde_json::Value::as_str)
        .and_then(Period::from_id)
        .filter(|period| offered.contains(period))
}

/// What `choices` call the one whose id is `id`.
fn label_of(choices: &[Choice], id: &str) -> &'static str {
    choices
        .iter()
        .find(|choice| choice.id == id)
        .map_or("", |choice| choice.label)
}

/// A badge in a plot's header that says which of `choices` is `chosen`
/// (by its id) and opens the menu of them; a press on one calls `pick`
/// with its id. `name` is what the badge and its menu are named
/// (`Period`); its test id is `id`, the menu's `<id>-menu` and a row's
/// `<id>-<choice id>`.
pub(crate) fn choice_badge(
    id: String,
    name: &'static str,
    choices: Vec<Choice>,
    chosen: impl Fn() -> &'static str + Copy + 'static,
    pick: impl Fn(&'static str) + 'static,
) -> View {
    let open = signal(false);
    let anchor = element_ref();
    let pick: Rc<dyn Fn(&'static str)> = Rc::new(pick);
    let menu = {
        let (id, choices) = (id.clone(), choices.clone());
        dynamic(move || {
            open.get()
                .then(|| choice_menu(&id, name, &choices, chosen, pick.clone(), &anchor, open))
        })
    };
    let shown = {
        let choices = choices.clone();
        move || label_of(&choices, chosen())
    };
    menu_badge(open)
        .element_ref(&anchor)
        .label({
            let shown = shown.clone();
            move || format!("{name} {}", shown())
        })
        .test_id(&id)
        .tooltip(ui::hint(move || name.to_owned()))
        .child(
            text(move || shown().to_owned())
                .number_of_lines(1)
                .tabular_nums(),
        )
        .child(menu)
}

/// The menu of `choices` below `anchor` (its badge), which `open` says is
/// open: in an overlay, so it takes its presses wherever it hangs.
fn choice_menu(
    id: &str,
    name: &'static str,
    choices: &[Choice],
    chosen: impl Fn() -> &'static str + Copy + 'static,
    pick: Rc<dyn Fn(&'static str)>,
    anchor: &ElementRef,
    open: Signal<bool>,
) -> Overlay {
    let rows: Vec<View> = choices
        .iter()
        .map(|choice| choice_row(id, *choice, chosen, pick.clone(), open))
        .collect();
    overlay()
        .anchor(anchor)
        .placement(Placement::Bottom)
        .align(Align::Start)
        .offset(px(2.0))
        .on_press_outside(move |_: &Point<Points>| open.set(false))
        .on_cancel(move || open.set(false))
        .child(
            view()
                .test_id(&format!("{id}-menu"))
                .min_w(px(MENU_WIDTH))
                .flex_col()
                .py(px(4.0))
                .bg(theme::PANEL)
                .border_1()
                .border_color(theme::BORDER)
                .text_size(px(11.0))
                .text_color(theme::TEXT)
                .role(AccessibilityRole::Menu)
                .label(name)
                .children(rows),
        )
}

/// One choice of a menu, in the accent while it is the chosen one. A
/// press picks it and closes the menu.
fn choice_row(
    id: &str,
    choice: Choice,
    chosen: impl Fn() -> &'static str + Copy + 'static,
    pick: Rc<dyn Fn(&'static str)>,
    open: Signal<bool>,
) -> View {
    let is_chosen = move || chosen() == choice.id;
    view()
        .h(px(MENU_ROW))
        .w_full()
        .flex_row()
        .items_center()
        .px(px(10.0))
        .role(AccessibilityRole::Menuitem)
        .label(choice.label)
        .accessibility_state(move || AccessibilityState {
            checked: Some(if is_chosen() {
                Checked::True
            } else {
                Checked::False
            }),
            ..Default::default()
        })
        .test_id(&format!("{id}-{}", choice.id))
        .hover(|s| s.bg(theme::SURFACE))
        .active(|s| s.bg(theme::BORDER))
        .style_when(is_chosen, |s| s.text_color(theme::ACCENT))
        .on_press(move || {
            open.set(false);
            if untracked(chosen) != choice.id {
                pick(choice.id);
            }
        })
        .child(text(choice.label).number_of_lines(1).tabular_nums())
}

/// A settings panel's row of `choices`: `name` at its left edge, and a
/// compact select of them at its right, which calls `pick` with the id of
/// the one picked.
pub(crate) fn choice_setting(
    name: &'static str,
    choices: Vec<Choice>,
    chosen: impl Fn() -> &'static str + Copy + 'static,
    pick: impl Fn(&'static str) + 'static,
) -> View {
    let (listed, named, known) = (choices.clone(), choices.clone(), choices);
    let select = ui::compact_dropdown(
        move || {
            listed
                .iter()
                .map(|choice| SelectItem::new(choice.id, choice.label))
                .collect()
        },
        move || SharedString::from(chosen()),
        move || label_of(&named, chosen()).to_owned(),
        move |id| {
            if let Some(choice) = known.iter().find(|choice| choice.id == id) {
                pick(choice.id);
            }
        },
        name,
    );
    ui::label_edge_row(name).child(select)
}

/// One figure under a plot's header: its name in faint text, then what it
/// reads in `color`.
pub(crate) fn figure(
    name: impl Fn() -> String + 'static,
    read: impl Fn() -> String + 'static,
    color: impl Fn() -> AdaptiveColor + 'static,
) -> View {
    view()
        .h(px(LINE))
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(
            text(name)
                .flex_none()
                .number_of_lines(1)
                .text_color(theme::TEXT_FAINT),
        )
        .child(
            text(read)
                .flex_none()
                .number_of_lines(1)
                .tabular_nums()
                .font_weight(FontWeight::MEDIUM)
                .text_color(color),
        )
}

/// A widget's plot: the shared one ([`plot_view`]) as `look` says, with
/// `figures` a line each under its header and, laid over its view (after
/// it, so over its surfaces: a press on a badge is its own), `badges` in
/// its top left corner. The header's test id is `<id>-header`.
pub(crate) fn plot_block(
    plot: &Rc<Plot>,
    look: PlotLook,
    badges: Vec<View>,
    figures: Vec<View>,
) -> View {
    let id = look.id;
    let (under_left, under_top) = plot::UNDER_HEADER;
    let over = view().absolute().size_full().child(
        view()
            .absolute()
            .left(px(under_left))
            .top(px(under_top))
            .flex_col()
            .text_size(px(FIGURE_SIZE))
            .children(figures),
    );
    // The header stays inside the plot's area in a pane too narrow for it.
    let size = plot.size;
    let (area_left, _) = plot::AREA_ORIGIN;
    let (left, top) = plot::HEADER_ORIGIN;
    let header = view()
        .test_id(&format!("{id}-header"))
        .absolute()
        .left(px(left))
        .top(px(top))
        .max_w(move || px((size.get().0 - (left - area_left)).max(0.0)))
        .flex_row()
        .items_center()
        .gap(px(GAP))
        .overflow_hidden()
        .children(badges);
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .relative()
        .flex_col()
        .child(plot_view(plot, look, over))
        .child(header)
}

/// The strip under a widget: what `says`, which takes what room there is
/// (its test id is `<id>-summary`), then mempool.space's credit
/// (`<id>-credit`), which opens `page`.
pub(crate) fn strip(
    id: &str,
    says: impl Fn() -> String + 'static,
    page: impl Fn() -> Option<String> + 'static,
) -> View {
    view()
        .h(px(STRIP_HEIGHT))
        .w_full()
        .flex_none()
        .flex_row()
        .border_t_1()
        .border_color(theme::BORDER)
        .bg(theme::SURFACE)
        .text_size(px(11.0))
        .text_color(theme::TEXT_MUTED)
        .child(
            view()
                .h_full()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .px(px(10.0))
                .test_id(&format!("{id}-summary"))
                .child(text(says).min_w(px(0.0)).truncate().tabular_nums()),
        )
        .child(
            source_credit(SOURCE, move || {
                page().unwrap_or_else(|| SOURCE_URL.to_owned())
            })
            .test_id(&format!("{id}-credit")),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fee_rates_keep_their_fractions() {
        for (rate, written) in [
            (0.1, "0.1"),
            (0.235, "0.235"),
            (0.2364, "0.236"),
            (0.5, "0.5"),
            (1.0, "1"),
            (1.2017, "1.2"),
            (4.8837, "4.88"),
            (51.4695, "51.5"),
            (222.0, "222"),
            (1234.6, "1,235"),
            (0.0, "0"),
            (0.0002, "<0.001"),
        ] {
            assert_eq!(fee_rate(rate), written, "{rate}");
        }
        assert_eq!(fee_rate(f64::NAN), NONE);
        assert_eq!(fee_rate_unit(0.235), "0.235 sat/vB");
    }

    #[test]
    fn a_figure_takes_the_unit_and_places_of_what_it_rounds_to() {
        for (value, written) in [
            // Each step of a unit, just short of it and rounding up to it.
            (9.9994, "9.999"),
            (9.9996, "10.00"),
            (99.994, "99.99"),
            (99.996, "100.0"),
            (999.94, "999.9"),
            (999.96, "1.000K"),
            (9_999.6, "10.00K"),
            (99_996.0, "100.0K"),
            (999_940.0, "999.9K"),
            (999_960.0, "1.000M"),
            (-999_960.0, "-1.000M"),
        ] {
            assert_eq!(short(value), written, "{value}");
        }
        assert_eq!(vsize(999.4), "999 vB");
        assert_eq!(vsize(999.6), "1.000 kvB");
        assert_eq!(vsize(999_960.0), "1.000 MvB");
        assert_eq!(hashrate(999.6), "1.000 kH/s");
        assert_eq!(hashrate(9.9994e20), "999.9 EH/s");
        assert_eq!(hashrate(9.9996e20), "1.000 ZH/s");
        // Past the largest unit, a figure grows whole.
        assert_eq!(hashrate(9.9996e23), "1000 ZH/s");

        assert_eq!(sats(999_999.4), "999,999 sats");
        assert_eq!(sats(999_999.6), "0.0100 BTC");
        assert_eq!(sats(99_999_600.0), "1.000 BTC");
        assert_eq!(sats(9_999_999_960.0), "100.00 BTC");
    }

    #[test]
    fn amounts_read_in_their_units() {
        assert_eq!(sats(1.0), "1 sat");
        assert_eq!(sats(791_090.0), "791,090 sats");
        assert_eq!(sats(5_929_574.0), "0.0593 BTC");
        assert_eq!(sats(314_358_286.0), "3.144 BTC");
        assert_eq!(sats(45_238_579_687.0), "452.39 BTC");

        assert_eq!(vsize(141.0), "141 vB");
        assert_eq!(vsize(997_877.75), "997.9 kvB");
        assert_eq!(vsize(39_103_561.0), "39.10 MvB");
        assert_eq!(blocks_deep(39_103_561.0), "40 blocks");
        assert_eq!(blocks_deep(997_877.75), "1 block");
        assert_eq!(blocks_deep(0.0), "0 blocks");

        assert_eq!(hashrate(9.218_451_765_141_103e20), "921.8 EH/s");
        assert_eq!(hashrate(1.2e21), "1.200 ZH/s");
        assert_eq!(hashrate(2.133e20), "213.3 EH/s");
        assert_eq!(hashrate(950.0), "950 H/s");

        assert_eq!(short(134_676_186_573_113.9), "134.7T");
        assert_eq!(short(9.218e20), "921.8E");
        assert_eq!(short(39_651_989.0), "39.65M");
        assert_eq!(short(104_640.0), "104.6K");
        assert_eq!(short(567.0), "567.0");
        assert_eq!(short(0.0), "0.000");
        assert_eq!(short(f64::INFINITY), NONE);

        assert_eq!(span(618_326.0), "10m 18s");
        assert_eq!(span(547_218_510.0), "6d 8h");
        assert_eq!(span(11_520_000.0), "3h 12m");
        assert_eq!(span(42_000.0), "42s");
        assert_eq!(span(-1.0), NONE);
    }

    #[test]
    fn a_request_stands_as_its_data_and_its_error_say() {
        let failure = ApiError::network("offline");
        let fresh = Credit::default();
        let stale = Credit {
            stale: true,
            ..Credit::default()
        };
        assert_eq!(Standing::of(None, None), Standing::Loading);
        assert_eq!(Standing::of(Some(&fresh), None), Standing::Ready);
        assert_eq!(Standing::of(Some(&stale), None), Standing::Stale);
        assert_eq!(
            Standing::of(Some(&fresh), Some(&failure)),
            Standing::Behind("offline".to_owned())
        );
        assert_eq!(
            Standing::of(None, Some(&failure)),
            Standing::Failed("offline".to_owned())
        );

        let says = ["loading", "unavailable", "empty"];
        assert_eq!(Standing::Loading.said(false, says), "loading");
        assert_eq!(
            Standing::Failed(String::new()).said(false, says),
            "unavailable"
        );
        assert_eq!(Standing::Ready.said(false, says), "empty");
        assert_eq!(Standing::Stale.said(true, says), "");

        // Only what is wrong warns, and a stale copy names the source.
        assert!(Standing::Ready.warning("fee rates").is_none());
        assert!(Standing::Loading.warning("fee rates").is_none());
        assert_eq!(
            Standing::Stale.warning("fee rates").unwrap(),
            "mempool.space is not answering: showing the last fee rates Lattice's backend has."
        );
        let behind = Standing::Behind("offline".to_owned());
        assert!(
            behind
                .warning("mempool")
                .is_some_and(|warning| warning.contains("offline"))
        );
        assert_eq!(
            warnings(&[
                (&Standing::Ready, "fee rates"),
                (&Standing::Loading, "mempool")
            ]),
            None
        );
        let both = warnings(&[(&Standing::Stale, "fee rates"), (&behind, "mempool")]).unwrap();
        assert!(both.contains("fee rates") && both.contains("refresh the mempool"));
        assert_eq!(
            warnings(&[
                (&Standing::Stale, "fee rates"),
                (&Standing::Stale, "mempool")
            ])
            .unwrap(),
            "mempool.space is not answering: showing the last fee rates and mempool Lattice's \
             backend has."
        );

        let utc = ClockPrefs::default();
        let dated = Credit {
            fetched_at_ms: Some(1_797_759_126_700.0),
            ..Credit::default()
        };
        assert_eq!(as_of(&dated, utc).unwrap(), "as of Dec 20 09:32");
        assert_eq!(as_of(&fresh, utc), None);
    }

    #[test]
    fn a_series_is_a_bar_a_point_and_reads_how_far_it_moved() {
        let bars = bars_of([
            (1_000.0, 10.0),
            (1_400.0, 11.0),
            (2_000.0, f64::NAN),
            (3_500.0, 15.0),
        ]);
        // Whole seconds; of two in one second the later stays.
        let read: Vec<(f64, f64)> = bars.iter().map(|bar| (bar.time, bar.close)).collect();
        assert_eq!(read, [(1.0, 11.0), (3.0, 15.0)]);
        assert!(
            bars.iter()
                .all(|bar| bar.open == bar.close && bar.high == bar.low)
        );
        assert_eq!(moved(&bars), Some((15.0 - 11.0) / 11.0));
        assert_eq!(moved(&bars[..1]), None);
        assert_eq!(moved(&bars_of([(0.0, 0.0), (1_000.0, 5.0)])), None);
        assert_eq!(moved(&[]), None);

        assert_eq!(Sign::of("+1.25%"), Sign::Up);
        assert_eq!(Sign::of("-0.27%"), Sign::Down);
        assert_eq!(Sign::of("0.00%"), Sign::Flat);
        assert_eq!(Sign::of(NONE), Sign::Flat);
    }
}
