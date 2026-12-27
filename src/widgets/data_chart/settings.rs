//! The Data Chart's settings, saved in its tab's record:
//!
//! - `market`: the market whose price is charted and whose coin the lines
//!   that follow it are of; Bybit's BTC/USDT perpetual while left out;
//! - `lines`: the lines, one to [`MOST`] of them, the first one leading: its
//!   `id` ([`PRICE`], a series' id, or a series' pattern: `asset.*.revenue`,
//!   the market's coin's), and only where they were changed the side its
//!   values are read on (`axis`: `"left"`, `"right"`) and the days it is
//!   averaged over (`smooth`: `"7d"`, `"30d"`). The price and the supply of
//!   stablecoins while left out;
//! - `range`, `scale`, `style`, `showGrid`: the stretch plotted (a year), its
//!   values or how far they moved (values), a line or its area (a line), the
//!   grid (on);
//! - `linkColor`: the color whose picks become the market (blue).
//!
//! Each is left out of the saved form while it holds its default and read
//! leniently: what it does not know is the default.
//!
//! A tab saved by the widget before this one, the Protocol TVL, is read as the
//! chart of that protocol's TVL alone ([`of_protocol_tvl`]).

use serde::Serialize;
use serde_json::{Value, json};

use crate::{
    data::ferris::MarketSelection,
    link::{LinkColor, WidgetLink},
    widgets::common::{
        choice::{self, Choice, Offer, save},
        plot::{Range, Style},
    },
};

/// The line that is the market's price.
pub(super) const PRICE: &str = "price";
/// The lines charted at most.
pub(super) const MOST: usize = 4;
/// The lines charted until told otherwise.
const DEFAULT_LINES: [&str; 2] = [PRICE, "stablecoins.supply"];
/// The longest id kept.
const LONGEST_ID: usize = 160;

/// Which side of the plot a line's values are read on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Right,
    Left,
}

impl Side {
    pub fn other(self) -> Self {
        match self {
            Self::Right => Self::Left,
            Self::Left => Self::Right,
        }
    }
}

impl Choice for Side {
    const ALL: &'static [Self] = &[Self::Right, Self::Left];

    fn id(self) -> &'static str {
        match self {
            Self::Right => "right",
            Self::Left => "left",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Right => "Right",
            Self::Left => "Left",
        }
    }
}

/// How many days a line is averaged over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Smooth {
    #[default]
    Raw,
    Week,
    Month,
}

impl Smooth {
    /// The days averaged; none for the values as they are.
    pub fn days(self) -> Option<f64> {
        match self {
            Self::Raw => None,
            Self::Week => Some(7.0),
            Self::Month => Some(30.0),
        }
    }
}

impl Choice for Smooth {
    const ALL: &'static [Self] = &[Self::Raw, Self::Week, Self::Month];

    fn id(self) -> &'static str {
        match self {
            Self::Raw => "raw",
            Self::Week => "7d",
            Self::Month => "30d",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Raw => "Raw",
            Self::Week => "7D",
            Self::Month => "30D",
        }
    }
}

/// What the plot draws of its lines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Scale {
    #[default]
    Values,
    /// How far each moved since the range began, all on one axis.
    Change,
}

impl Choice for Scale {
    const ALL: &'static [Self] = &[Self::Values, Self::Change];

    fn id(self) -> &'static str {
        match self {
            Self::Values => "values",
            Self::Change => "change",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Values => "Values",
            Self::Change => "% change",
        }
    }
}

/// One line of the chart.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct ChartLine {
    pub id: String,
    /// The side it was moved to; none for the one its unit gives it.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    pub axis: Option<Side>,
    #[serde(
        rename = "smooth",
        skip_serializing_if = "Option::is_none",
        serialize_with = "save"
    )]
    smoothed: Option<Smooth>,
}

impl ChartLine {
    /// The line `id` names, as it comes; none for an id that names nothing.
    pub fn new(id: &str) -> Option<Self> {
        let id = id.trim().to_lowercase();
        let named = !id.is_empty() && id.chars().count() <= LONGEST_ID;
        named.then_some(Self {
            id,
            axis: None,
            smoothed: None,
        })
    }

    fn read(value: &Value) -> Option<Self> {
        let line = Self::new(value.get("id")?.as_str()?)?;
        let axis = value.get("axis").and_then(Value::as_str);
        Some(Self {
            axis: axis.and_then(Side::from_id),
            smoothed: choice::kept(
                choice::read(value, "smooth", Smooth::Raw),
                Smooth::default(),
            ),
            ..line
        })
    }

    pub fn is_price(&self) -> bool {
        self.id == PRICE
    }

    /// Whether it is of whatever coin the market is.
    pub fn follows(&self) -> bool {
        self.id.contains('*')
    }

    pub fn smooth(&self) -> Smooth {
        self.smoothed.unwrap_or_default()
    }
}

fn default_lines() -> Vec<ChartLine> {
    DEFAULT_LINES
        .into_iter()
        .filter_map(ChartLine::new)
        .collect()
}

/// One Data Chart's settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub(crate) struct DataChartSettings {
    /// `None` is the default market. Boxed: a selection is several times the
    /// size of the rest.
    #[serde(skip_serializing_if = "Option::is_none")]
    market: Option<Box<MarketSelection>>,
    /// `None` is the default lines.
    #[serde(skip_serializing_if = "Option::is_none")]
    lines: Option<Vec<ChartLine>>,
    /// `None` is a year.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    range: Option<Range>,
    /// `None` is the values.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    scale: Option<Scale>,
    /// `None` is a line.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "save")]
    style: Option<Style>,
    /// `Some(false)` hides the grid; `None` shows it.
    #[serde(rename = "showGrid", skip_serializing_if = "Option::is_none")]
    show_grid: Option<bool>,
    #[serde(flatten)]
    link: WidgetLink,
}

impl From<Value> for DataChartSettings {
    fn from(value: Value) -> Self {
        let Some(members) = value.as_object() else {
            return Self::default();
        };
        let lines = members.get("lines").and_then(Value::as_array);
        let lines = lines.map(|lines| lines.iter().filter_map(ChartLine::read).collect());
        let shown = members.get("showGrid").and_then(Value::as_bool);
        Self {
            link: WidgetLink::read(members),
            ..Self::default()
        }
        .with_market(members.get("market").and_then(MarketSelection::from_value))
        .with_lines(lines.unwrap_or_default())
        .with_range(choice::read(&value, "range", Range::DEFAULT))
        .with_scale(choice::read(&value, "scale", Scale::default()))
        .with_style(choice::read(&value, "style", Style::DEFAULT))
        .with_grid(shown.unwrap_or(true))
    }
}

/// The settings a tab of the Protocol TVL saved, as the same chart: the
/// protocol's TVL alone, linked to nothing, over the same range in the same
/// style.
pub(crate) fn of_protocol_tvl(saved: &Value) -> Value {
    let slug = saved.get("protocol").and_then(Value::as_str);
    let slug = slug.map(|slug| slug.trim().to_lowercase());
    let slug = slug.filter(|slug| !slug.is_empty());
    let slug = slug.as_deref().unwrap_or("hyperliquid");
    let mut settings = json!({
        "lines": [{ "id": format!("protocol.{slug}.tvl") }],
        "linkColor": "",
    });
    for member in ["range", "style", "showGrid"] {
        if let Some(value) = saved.get(member) {
            settings[member] = value.clone();
        }
    }
    settings
}

/// The settings' choices as the controls pick them.
pub(super) const RANGE: Offer<DataChartSettings, Range> = Offer {
    name: "Range",
    choices: Range::ALL,
    read: DataChartSettings::range,
    write: DataChartSettings::with_range,
};
pub(super) const SCALE: Offer<DataChartSettings, Scale> = Offer {
    name: "Scale",
    choices: Scale::ALL,
    read: DataChartSettings::scale,
    write: DataChartSettings::with_scale,
};
pub(super) const STYLE: Offer<DataChartSettings, Style> = Offer {
    name: "Style",
    choices: Style::ALL,
    read: DataChartSettings::style,
    write: DataChartSettings::with_style,
};

impl DataChartSettings {
    pub fn market(&self) -> MarketSelection {
        self.market
            .as_deref()
            .cloned()
            .unwrap_or_else(MarketSelection::bybit_btc_usdt)
    }

    /// These settings of `market` (`None`: the default one). The lines stay.
    #[must_use]
    pub fn with_market(mut self, market: Option<MarketSelection>) -> Self {
        self.market = market
            .filter(|market| *market != MarketSelection::bybit_btc_usdt())
            .map(Box::new);
        self
    }

    /// Whether a line is of the market: its price, or its coin's.
    pub fn uses_market(&self) -> bool {
        let of_it = |line: &ChartLine| line.is_price() || line.follows();
        self.lines
            .as_ref()
            .is_none_or(|lines| lines.iter().any(of_it))
    }

    /// The lines, one to [`MOST`], each once.
    pub fn lines(&self) -> Vec<ChartLine> {
        self.lines.clone().unwrap_or_else(default_lines)
    }

    /// These settings with `lines`, held to [`Self::lines`]' bounds; none are
    /// the default ones.
    #[must_use]
    fn with_lines(mut self, lines: Vec<ChartLine>) -> Self {
        let mut kept: Vec<ChartLine> = Vec::with_capacity(MOST);
        for line in lines {
            if kept.len() < MOST && kept.iter().all(|other| other.id != line.id) {
                kept.push(line);
            }
        }
        self.lines = (!kept.is_empty() && kept != default_lines()).then_some(kept);
        self
    }

    /// These settings with the line `id` names charted last; as they are when
    /// it is charted already, or there is no room.
    #[must_use]
    pub fn adding(self, id: &str) -> Self {
        let mut lines = self.lines();
        lines.extend(ChartLine::new(id));
        self.with_lines(lines)
    }

    /// These settings without the line `id` names; the last one stays.
    #[must_use]
    pub fn without(self, id: &str) -> Self {
        let mut lines = self.lines();
        lines.retain(|line| line.id != id);
        if lines.is_empty() {
            return self;
        }
        self.with_lines(lines)
    }

    /// These settings with the line `id` names a place further up.
    #[must_use]
    pub fn raising(self, id: &str) -> Self {
        let mut lines = self.lines();
        if let Some(at) = lines.iter().position(|line| line.id == id)
            && at > 0
        {
            lines.swap(at - 1, at);
        }
        self.with_lines(lines)
    }

    /// These settings with the line `id` names changed by `change`.
    fn changing(self, id: &str, change: impl FnOnce(&mut ChartLine)) -> Self {
        let mut lines = self.lines();
        if let Some(line) = lines.iter_mut().find(|line| line.id == id) {
            change(line);
        }
        self.with_lines(lines)
    }

    /// These settings with the values of the line `id` names read on `axis`
    /// (`None`: on the side its unit gives it).
    #[must_use]
    pub fn with_axis(self, id: &str, axis: Option<Side>) -> Self {
        self.changing(id, |line| line.axis = axis)
    }

    #[must_use]
    pub fn with_smooth(self, id: &str, smooth: Smooth) -> Self {
        self.changing(id, |line| {
            line.smoothed = choice::kept(smooth, Smooth::default());
        })
    }

    /// The stretch plotted.
    pub fn range(&self) -> Range {
        self.range.unwrap_or(Range::DEFAULT)
    }

    #[must_use]
    pub fn with_range(mut self, range: Range) -> Self {
        self.range = choice::kept(range, Range::DEFAULT);
        self
    }

    pub fn scale(&self) -> Scale {
        self.scale.unwrap_or_default()
    }

    #[must_use]
    pub fn with_scale(mut self, scale: Scale) -> Self {
        self.scale = choice::kept(scale, Scale::default());
        self
    }

    pub fn style(&self) -> Style {
        self.style.unwrap_or(Style::DEFAULT)
    }

    #[must_use]
    pub fn with_style(mut self, style: Style) -> Self {
        self.style = choice::kept(style, Style::DEFAULT);
        self
    }

    /// Whether the plot draws its grid.
    pub fn grid(&self) -> bool {
        self.show_grid.unwrap_or(true)
    }

    #[must_use]
    pub fn with_grid(mut self, shown: bool) -> Self {
        self.show_grid = (!shown).then_some(false);
        self
    }

    /// The link color whose picks become its market, if any.
    pub fn link(&self) -> Option<LinkColor> {
        self.link.color
    }

    pub fn with_link(mut self, color: Option<LinkColor>) -> Self {
        self.link.color = color;
        self
    }

    /// These settings of `market`, which their link color was sent.
    pub fn with_linked_market(self, market: MarketSelection) -> Self {
        self.with_market(Some(market))
    }
}
