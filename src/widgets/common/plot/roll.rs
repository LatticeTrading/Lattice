//! Where what a plot draws is cut, and how a pan moves it ([`Roll`]).
//!
//! The bars side by side at the plot's zoom are a roll much longer than
//! the plot, which looks at it through its area. The roll is cut into
//! stretches, each drawn once and placed by a pan: its tiles, a shader
//! view each ([`Roll::tiles`]), and narrower pieces for the canvases a
//! widget lays over them ([`Roll::pieces`]). What a stretch holds is
//! counted from the roll's start and never from the plot's edge, so it is
//! the same wherever the plot looks, and only a bar of its own, a zoom,
//! the prices, the plot's size or the theme draws it again. Every layer on
//! the roll is placed by one number ([`Roll::shift`]), so what is drawn on
//! the bars moves with them.
//!
//! - Distances are whole device pixels: the plot's left edge is rounded to
//!   one, so a moved stretch stays as sharp as it was drawn. What places
//!   anything else on the plot takes the same rounding
//!   ([`Roll::rounding`]), so the crosshair stays on its bar.
//! - Older bars put before the series' first, or its oldest dropped,
//!   change every bar's number and move nothing: the start goes with them.
//! - A zoom, another size or a look elsewhere altogether starts another
//!   roll under stretches that stay where they are on the plot. The
//!   renderer shows a tile's new picture a frame or two after its place
//!   changed, so a tile that moved then would show its old bars in the
//!   wrong place meanwhile.
//! - The same delay would leave a tile blank as it comes in at the plot's
//!   edge: the next one that way is drawn before it shows ([`AHEAD`]).

/// A tile's widest, in points.
const TILE_WIDTH: f64 = 480.0;
/// A piece's width, in pixels: narrow, so that a bar that changes draws
/// little beside itself, and as wide as the textures NSH shows a canvas
/// with on the desktops, so that drawing them all costs no more of those
/// than one canvas over the plot.
const PIECE_WIDTH: i64 = 256;
/// How much of a tile's width before it shows it is drawn, on the side
/// the plot last moved toward.
const AHEAD: f64 = 0.25;

/// What the plot shows through: its size and its place on the series.
#[derive(Clone, Copy, Debug)]
pub(super) struct Look {
    /// The slot at its left edge, and the slots across it.
    pub left: f64,
    pub slots: f64,
    /// Its width in points, and the device pixels a point has.
    pub width: f64,
    pub pixels: f64,
    /// The bars in the series, and how many of them came in after the
    /// newest since the plot last looked.
    pub bars: usize,
    pub added: u64,
}

/// The roll a plot looks at, in device pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Roll {
    /// The pixels a point has, and those a slot is wide.
    pixels: f64,
    slot: f64,
    /// Where the roll starts, from the series' first slot.
    start: f64,
    /// How far from its start the plot's left edge is.
    offset: i64,
    /// The plot's width, and a tile's.
    width: i64,
    tile: i64,
    /// Which way the plot last moved: to newer bars (1), older ones (-1),
    /// or not yet (0).
    heading: i64,
    /// The bars in the series then.
    bars: usize,
}

/// A stretch of a roll: its number among its kind, and the pixels from the
/// roll's start it goes from and to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stretch {
    pub number: i64,
    from: i64,
    to: i64,
}

impl Roll {
    /// The roll under a plot that looks at it for the first time: it starts
    /// at the plot's left edge.
    pub fn new(look: &Look) -> Self {
        let pixels = if look.pixels.is_finite() && look.pixels > 0.0 {
            look.pixels
        } else {
            1.0
        };
        let width = (look.width * pixels).round().max(1.0);
        let slot = look.width * pixels / look.slots;
        Self {
            pixels,
            slot,
            start: look.left * slot,
            offset: 0,
            width: width as i64,
            tile: (width / (look.width / TILE_WIDTH).ceil().max(1.0)).ceil() as i64,
            heading: 0,
            bars: look.bars,
        }
    }

    /// The roll under the plot as it looks now: this one, moved, while the
    /// plot shows some of what it showed at the same zoom, else another
    /// one under the same stretches.
    pub fn followed(&self, look: &Look) -> Self {
        let next = Self::new(look);
        // The bars that came in before the oldest (dropped ones less).
        let before = look.bars as f64 - (self.bars as f64 + look.added as f64);
        let start = self.start + before * self.slot;
        let offset = (next.start - start).round() as i64;
        let moved = offset.saturating_sub(self.offset);
        let same = (next.pixels, next.slot, next.width) == (self.pixels, self.slot, self.width);
        if same && moved.saturating_abs() < self.width {
            return Self {
                start,
                offset,
                heading: if moved == 0 {
                    self.heading
                } else {
                    moved.signum()
                },
                ..next
            };
        }
        Self {
            start: next.start - self.offset as f64,
            offset: self.offset,
            ..next
        }
    }

    /// Whether `other` is at the same zoom.
    pub fn is_zoomed_as(&self, other: &Self) -> bool {
        (self.pixels, self.slot) == (other.pixels, other.slot)
    }

    /// The tiles under the plot, and the next one the way it last moved
    /// once it is near.
    pub fn tiles(&self) -> impl Iterator<Item = Stretch> + use<> {
        let near = (self.tile as f64 * AHEAD) as i64;
        let (before, after) = match self.heading {
            1 => (0, near),
            -1 => (near, 0),
            _ => (0, 0),
        };
        self.cut(self.tile, before, after)
    }

    /// The pieces under the plot.
    pub fn pieces(&self) -> impl Iterator<Item = Stretch> + use<> {
        self.cut(PIECE_WIDTH, 0, 0)
    }

    /// The stretches `wide` pixels wide under the plot and what is `before`
    /// and `after` it.
    fn cut(&self, wide: i64, before: i64, after: i64) -> impl Iterator<Item = Stretch> + use<> {
        let first = (self.offset - before).div_euclid(wide);
        let last = (self.offset + self.width - 1 + after).div_euclid(wide);
        (first..=last).map(move |number| Stretch {
            number,
            from: number * wide,
            to: (number + 1) * wide,
        })
    }

    /// The plot's own stretch of it, whatever the cuts.
    #[cfg(test)]
    pub fn whole(&self) -> Stretch {
        Stretch {
            number: 0,
            from: self.offset,
            to: self.offset + self.width,
        }
    }

    /// Where places on the plot are counted from: the edge of a tile near
    /// the plot, since a place counted from the roll's start would outgrow
    /// a layout's precision.
    fn base(&self) -> i64 {
        self.offset.div_euclid(self.tile) * self.tile
    }

    /// Where the layers on the roll are, in points from the plot's left
    /// edge: what a pan changes.
    pub fn shift(&self) -> f32 {
        ((self.base() - self.offset) as f64 / self.pixels) as f32
    }

    /// Where `stretch` is in such a layer and how wide it is, in points.
    pub fn place(&self, stretch: &Stretch) -> (f32, f32) {
        let points = |pixels: i64| (pixels as f64 / self.pixels) as f32;
        (
            points(stretch.from - self.base()),
            points(stretch.to - stretch.from),
        )
    }

    /// The slots at `stretch`'s left and right edges.
    pub fn slots(&self, stretch: &Stretch) -> (f64, f64) {
        let slot = |pixel: i64| (self.start + pixel as f64) / self.slot;
        (slot(stretch.from), slot(stretch.to))
    }

    /// How wide `slots` slots are, in points.
    pub fn points(&self, slots: usize) -> f64 {
        slots as f64 * self.slot / self.pixels
    }

    /// Where `slot` is on `stretch`, in points from its left edge.
    pub fn x_on(&self, stretch: &Stretch, slot: f64) -> f64 {
        (slot * self.slot - self.start - stretch.from as f64) / self.pixels
    }

    /// How far left of where the slots put it the plot draws everything, in
    /// points: under half a pixel, its left edge being on a whole one.
    pub fn rounding(&self, left: f64) -> f64 {
        (self.offset as f64 - (left * self.slot - self.start)) / self.pixels
    }

    /// What places a slot on a stretch, whichever way the plot looks.
    pub fn scale(&self) -> (f64, f64, f64) {
        (self.pixels, self.slot, self.start)
    }
}
