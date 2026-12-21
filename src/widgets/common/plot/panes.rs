//! The panes under a plot's area: strips stacked beneath it, over the time
//! axis, in which a widget draws what has a scale of its own (an
//! oscillator, what traded in each bar, later a series that does not come
//! from the bars at all). A pane shares the plot's slots, so panning,
//! zooming and the crosshair's line down the hovered bar are one across
//! the area and every pane; only its values are its own.
//!
//! - Where they are ([`layout`], [`Strip`]): the widget says how much of
//!   the plot's height each takes (its share, [`share`]), and the area
//!   keeps the rest, never less than two fifths of it. The divider at a
//!   pane's top is dragged to change its share, which the widget hears and
//!   saves.
//! - What each shows ([`Pane`], [`Scale`]): the widget gives every frame's
//!   scene the range of values each pane shows, fitted to what it draws
//!   there as it sees fit, and how they are written. The plot's view names
//!   them on the axis right of the pane ([`Pane::labels`]) and under the
//!   crosshair ([`Pane::said`]); the widget draws on them
//!   ([`Pane::y_of`]) in a layer of its own, as it does over the bars.
//!
//! A pane is drawn by its widget: the plot knows nothing of what is in
//! it. A plot without panes is as it was before they were.

use super::viewport::Prices;

/// The share of the plot's height a pane takes until its divider is
/// dragged.
pub(crate) const DEFAULT_SHARE: f32 = 0.2;
/// The least and the most one pane takes, and the most they all take
/// together: the area keeps the rest.
const LEAST_SHARE: f32 = 0.08;
const MOST_SHARE: f32 = 0.6;
/// A label's box height on a pane's axis (the price axis'), and the most
/// labels a pane has.
const LABEL: f32 = 14.0;
pub(super) const MARKS: usize = 3;

/// `wanted` as a share a pane takes: within the least and the most, to a
/// thousandth, and the default for what is no number.
pub(crate) fn share(wanted: f32) -> f32 {
    if !wanted.is_finite() {
        return DEFAULT_SHARE;
    }
    (wanted.clamp(LEAST_SHARE, MOST_SHARE) * 1_000.0).round() / 1_000.0
}

/// Where a pane is: how far its top is under the plot's area's top, and
/// how tall it is, in points.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Strip {
    pub top: f32,
    pub height: f32,
}

/// How `room` points of height are divided between a plot's area and
/// panes taking `shares` of it: the area's height, and each pane's strip
/// under it, top to bottom. Panes are whole points tall, and where they
/// would take more than the most together each gives up the same part of
/// its own.
pub(super) fn layout(room: f32, shares: &[f32]) -> (f32, Vec<Strip>) {
    let wanted: f32 = shares.iter().map(|wanted| share(*wanted)).sum();
    let kept = if wanted > MOST_SHARE {
        MOST_SHARE / wanted
    } else {
        1.0
    };
    let heights = shares
        .iter()
        .map(|wanted| (share(*wanted) * kept * room).round());
    let area = (room - heights.clone().sum::<f32>()).max(1.0);
    let mut top = area;
    let strips = heights.map(|height| {
        let strip = Strip { top, height };
        top += height;
        strip
    });
    (area, strips.collect())
}

/// The share pane `at` of `shares` takes to be drawn `height` of `room`
/// points tall ([`layout`]), the others keeping theirs: what dragging its
/// divider asks. Where they would take more than the most together each
/// gives up the same part of its own, this one too, so it takes more than
/// `height`'s part of the room; a height no share draws takes the least or
/// the most.
pub(super) fn share_drawing(room: f32, shares: &[f32], at: usize, height: f32) -> f32 {
    let others: f32 = shares
        .iter()
        .enumerate()
        .filter(|(pane, _)| *pane != at)
        .map(|(_, wanted)| share(*wanted))
        .sum();
    let drawn = height / room;
    share(if drawn + others <= MOST_SHARE {
        drawn
    } else if drawn < MOST_SHARE {
        // `wanted` such that `wanted * MOST / (wanted + others)` is `drawn`.
        drawn * others / (MOST_SHARE - drawn)
    } else {
        MOST_SHARE
    })
}

/// The values a pane shows, top to bottom, and how its axis names them.
#[derive(Clone, Debug)]
pub(crate) struct Scale {
    /// The range from the pane's bottom to its top.
    pub values: Prices,
    /// The values its axis names, where it has ones worth naming (an
    /// oscillator's bounds); with none, the ones a quarter, a half and
    /// three quarters of the way down it.
    pub marks: &'static [f64],
    /// How a value is written, on the axis and under the crosshair.
    pub text: fn(f64) -> String,
}

/// One pane of a scene: where it is, and what it shows. One with nothing
/// in it has no scale.
#[derive(Clone, Debug)]
pub(crate) struct Pane {
    /// How far its top is under the plot's area's top, and its height, in
    /// points.
    pub top: f32,
    pub height: f32,
    pub scale: Option<Scale>,
}

impl Pane {
    /// The range it shows, where it has one the pane can be drawn on.
    pub fn values(&self) -> Option<Prices> {
        let scale = self.scale.as_ref()?;
        scale.values.is_valid().then_some(scale.values)
    }

    /// Where `value` is, in points down from the plot's area's top; none
    /// in a pane with no scale.
    pub fn y_of(&self, value: f64) -> Option<f64> {
        let down = self.values()?.fraction(value);
        Some(f64::from(self.top) + down * f64::from(self.height))
    }

    /// Whether `y` points down from the plot's area's top is in it.
    pub fn holds(&self, y: f32) -> bool {
        y >= self.top && y <= self.top + self.height
    }

    /// The value `y` points down from the plot's area's top, as its scale
    /// writes it: what the crosshair says there. None in a pane with no
    /// scale.
    pub fn said(&self, y: f32) -> Option<String> {
        let values = self.values()?;
        let down = f64::from((y - self.top) / self.height.max(1.0));
        Some((self.scale.as_ref()?.text)(values.price_at(down)))
    }

    /// Its axis' labels, top to bottom: how far down the pane each one's
    /// middle is, in points, and what it says. One that would not be
    /// whole inside the pane, or would touch the one above it (the
    /// plot's lowest price, which is on the pane's top edge, for the
    /// first), is left out.
    pub fn labels(&self) -> Vec<(f32, String)> {
        let (Some(values), Some(scale)) = (self.values(), &self.scale) else {
            return Vec::new();
        };
        let fitted = [0.25, 0.5, 0.75].map(|down| values.price_at(down));
        let named: &[f64] = if scale.marks.is_empty() {
            &fitted
        } else {
            scale.marks
        };
        let mut spots: Vec<(f32, f64)> = named
            .iter()
            .map(|&value| {
                (
                    (values.fraction(value) * f64::from(self.height)) as f32,
                    value,
                )
            })
            .filter(|(down, _)| *down >= LABEL && *down <= self.height - LABEL / 2.0)
            .collect();
        spots.sort_by(|left, right| left.0.total_cmp(&right.0));
        let mut labels: Vec<(f32, String)> = Vec::with_capacity(MARKS);
        for (down, value) in spots {
            let free = labels.last().is_none_or(|above| down - above.0 >= LABEL);
            if free && labels.len() < MARKS {
                labels.push((down, (scale.text)(value)));
            }
        }
        labels
    }
}
