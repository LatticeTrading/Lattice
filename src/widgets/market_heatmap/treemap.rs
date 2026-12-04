//! The treemap's layout: a rectangle cut into one tile per weight, each
//! tile's area in proportion to its weight and as near a square as the
//! others allow (the squarified treemap of Bruls, Huizing and van Wijk).
//!
//! The largest weights are placed first. Tiles go in rows along the shorter
//! side of the room left: a row takes the next weight while that makes its
//! worst tile squarer, and is then cut off the room. Nothing here knows
//! what a tile shows.
//!
//! A tile is kept by its edges, not its size, and the edge two neighbours
//! share is one number: [`Rect::snapped`] rounds each edge to a whole point,
//! so snapped tiles still meet without a gap or an overlap and still fill
//! the rectangle.

/// A rectangle in points, by its edges.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Rect {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
}

impl Rect {
    /// A rectangle `width` by `height` at the origin.
    pub fn sized(width: f64, height: f64) -> Self {
        Self {
            left: 0.0,
            top: 0.0,
            right: width,
            bottom: height,
        }
    }

    pub fn width(&self) -> f64 {
        (self.right - self.left).max(0.0)
    }

    pub fn height(&self) -> f64 {
        (self.bottom - self.top).max(0.0)
    }

    pub fn area(&self) -> f64 {
        self.width() * self.height()
    }

    /// Its edges on whole points: what is drawn, so no seam falls between
    /// two pixels.
    pub fn snapped(&self) -> Self {
        Self {
            left: self.left.round(),
            top: self.top.round(),
            right: self.right.round(),
            bottom: self.bottom.round(),
        }
    }
}

/// A tile per weight, in `weights`' order, that together fill `within`:
/// each one's area is its weight's share of the whole. A weight that is no
/// positive number gets an empty tile (all zero), and so does every weight
/// when `within` has no room.
pub(super) fn squarify(weights: &[f64], within: Rect) -> Vec<Rect> {
    let mut placed = vec![Rect::default(); weights.len()];
    // The largest first; equal weights keep their order.
    let mut order: Vec<usize> = (0..weights.len())
        .filter(|&at| weights[at].is_finite() && weights[at] > 0.0)
        .collect();
    order.sort_by(|&a, &b| weights[b].total_cmp(&weights[a]));
    let total: f64 = order.iter().map(|&at| weights[at]).sum();
    let room = within.area();
    if order.is_empty() || !total.is_finite() || !(room.is_finite() && room > 0.0) {
        return placed;
    }
    let areas: Vec<f64> = order.iter().map(|&at| weights[at] / total * room).collect();

    let mut free = within;
    let mut from = 0;
    while from < areas.len() {
        let side = free.width().min(free.height());
        // The row grows while its worst tile gets no less square. Areas
        // fall, so a row's largest is its first and its smallest its last.
        let (mut to, mut sum) = (from + 1, areas[from]);
        while to < areas.len() {
            let grown = sum + areas[to];
            if worst(areas[from], areas[to], grown, side)
                > worst(areas[from], areas[to - 1], sum, side)
            {
                break;
            }
            (to, sum) = (to + 1, grown);
        }
        let row = Row {
            areas: &areas[from..to],
            tiles: &order[from..to],
            sum,
            last: to == areas.len(),
        };
        free = row.cut(free, &mut placed);
        from = to;
    }
    placed
}

/// The least square a tile of a row is: the largest of its tiles' aspect
/// ratios, for a row along a side `side` long whose areas add up to `sum`,
/// the largest `most` and the smallest `least`.
fn worst(most: f64, least: f64, sum: f64, side: f64) -> f64 {
    let (side, sum) = (side * side, sum * sum);
    (side * most / sum).max(sum / (side * least))
}

/// One row of tiles: their areas, which tiles they are, and what the areas
/// add up to.
struct Row<'a> {
    areas: &'a [f64],
    tiles: &'a [usize],
    sum: f64,
    /// No tile comes after it: it takes all the room left.
    last: bool,
}

impl Row<'_> {
    /// Lays the row along the shorter side of `free`, at its left or its
    /// top, and gives back the room left beside it.
    fn cut(&self, free: Rect, placed: &mut [Rect]) -> Rect {
        // In a room wider than high the row is a column at its left.
        let upright = free.width() >= free.height();
        let (length, room) = if upright {
            (free.height(), free.width())
        } else {
            (free.width(), free.height())
        };
        // Its tiles' other side: the last row's is what is left, so the
        // tiles end on the rectangle's edge whatever was rounded on the way.
        let thickness = if self.last || length <= 0.0 {
            room
        } else {
            (self.sum / length).min(room)
        };
        let (start, across) = if upright {
            (free.top, free.left)
        } else {
            (free.left, free.top)
        };
        let far = across + thickness;
        // A tile ends where the next begins: one number, made once.
        let (mut edge, mut run) = (start, 0.0);
        for (at, (&area, &tile)) in self.areas.iter().zip(self.tiles).enumerate() {
            run += area;
            let next = if at + 1 == self.areas.len() {
                start + length
            } else {
                start + length * (run / self.sum)
            };
            placed[tile] = if upright {
                Rect {
                    left: across,
                    top: edge,
                    right: far,
                    bottom: next,
                }
            } else {
                Rect {
                    left: edge,
                    top: across,
                    right: next,
                    bottom: far,
                }
            };
            edge = next;
        }
        if upright {
            Rect { left: far, ..free }
        } else {
            Rect { top: far, ..free }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Rect, squarify};

    /// Asserts two numbers are equal to a part in a billion of `scale`.
    fn close(left: f64, right: f64, scale: f64) {
        assert!(
            (left - right).abs() <= scale * 1e-9,
            "{left} is not {right}"
        );
    }

    /// The area two tiles share.
    fn overlap(tile: &Rect, other: &Rect) -> f64 {
        let width = tile.right.min(other.right) - tile.left.max(other.left);
        let height = tile.bottom.min(other.bottom) - tile.top.max(other.top);
        width.max(0.0) * height.max(0.0)
    }

    /// Weights of very different sizes, in no order.
    fn uneven(count: usize) -> Vec<f64> {
        (0..count)
            .map(|at| 1.0 + ((at * 7919) % 97) as f64 * (1.0 + (at % 5) as f64 * 40.0))
            .collect()
    }

    /// The rectangles and weight sets every property is checked on.
    fn cases() -> Vec<(Vec<f64>, Rect)> {
        let offset = Rect {
            left: 12.5,
            top: -3.25,
            right: 652.0,
            bottom: 411.75,
        };
        vec![
            (
                vec![6.0, 6.0, 4.0, 3.0, 2.0, 2.0, 1.0],
                Rect::sized(6.0, 4.0),
            ),
            (vec![1.0], Rect::sized(320.0, 200.0)),
            (vec![5.0; 30], Rect::sized(601.0, 401.0)),
            (uneven(50), Rect::sized(1280.0, 720.0)),
            (uneven(50), Rect::sized(320.0, 900.0)),
            (uneven(17), offset),
            // One weight dwarfs the rest, as one market does an exchange.
            (
                vec![0.001, 1e9, 3.0, 250_000.0, 0.5, 42.0],
                Rect::sized(800.0, 300.0),
            ),
        ]
    }

    #[test]
    fn tiles_fill_the_rectangle() {
        for (weights, within) in cases() {
            let tiles = squarify(&weights, within);
            assert_eq!(tiles.len(), weights.len());
            let covered: f64 = tiles.iter().map(Rect::area).sum();
            close(covered, within.area(), within.area());
            for tile in &tiles {
                assert!(
                    tile.left >= within.left
                        && tile.top >= within.top
                        && tile.right <= within.right
                        && tile.bottom <= within.bottom,
                    "{tile:?} leaves {within:?}"
                );
                assert!(tile.right >= tile.left && tile.bottom >= tile.top);
            }
        }
    }

    #[test]
    fn tiles_do_not_overlap() {
        for (weights, within) in cases() {
            let tiles = squarify(&weights, within);
            for (at, tile) in tiles.iter().enumerate() {
                for other in &tiles[at + 1..] {
                    let shared = overlap(tile, other);
                    assert!(
                        shared <= within.area() * 1e-9,
                        "{tile:?} and {other:?} share {shared}"
                    );
                }
            }
        }
    }

    #[test]
    fn areas_are_in_proportion_to_the_weights() {
        for (weights, within) in cases() {
            let tiles = squarify(&weights, within);
            let total: f64 = weights.iter().sum();
            for (tile, weight) in tiles.iter().zip(&weights) {
                close(tile.area(), weight / total * within.area(), within.area());
            }
        }
    }

    #[test]
    fn rows_are_cut_as_the_squarified_treemap_cuts_them() {
        // The worked example of the paper that describes it: 6, 6, 4, 3, 2,
        // 2 and 1 in a rectangle 6 by 4.
        let tiles = squarify(&[6.0, 6.0, 4.0, 3.0, 2.0, 2.0, 1.0], Rect::sized(6.0, 4.0));
        let expected = [
            // Two sixes, one over the other, at the left.
            [0.0, 0.0, 3.0, 2.0],
            [0.0, 2.0, 3.0, 4.0],
            // The four and the three side by side over the rest.
            [3.0, 0.0, 3.0 + 12.0 / 7.0, 7.0 / 3.0],
            [3.0 + 12.0 / 7.0, 0.0, 6.0, 7.0 / 3.0],
            // Then each two, and the one, a column of its own.
            [3.0, 7.0 / 3.0, 4.2, 4.0],
            [4.2, 7.0 / 3.0, 5.4, 4.0],
            [5.4, 7.0 / 3.0, 6.0, 4.0],
        ];
        for (tile, edges) in tiles.iter().zip(expected) {
            for (edge, wanted) in [tile.left, tile.top, tile.right, tile.bottom]
                .into_iter()
                .zip(edges)
            {
                close(edge, wanted, 6.0);
            }
        }
    }

    #[test]
    fn tiles_keep_the_order_of_their_weights() {
        let weights = [1.0, 8.0, 2.0, 4.0];
        let tiles = squarify(&weights, Rect::sized(300.0, 200.0));
        // The largest weight has the largest tile, wherever it was given.
        let largest = tiles
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.area().total_cmp(&b.1.area()))
            .map(|(at, _)| at);
        assert_eq!(largest, Some(1));
        // And the largest is placed first: at the rectangle's corner.
        assert_eq!((tiles[1].left, tiles[1].top), (0.0, 0.0));
    }

    #[test]
    fn snapped_tiles_still_fill_the_rectangle_without_overlapping() {
        for (weights, within) in cases() {
            let within = within.snapped();
            let tiles: Vec<Rect> = squarify(&weights, within)
                .iter()
                .map(Rect::snapped)
                .collect();
            for tile in &tiles {
                for edge in [tile.left, tile.top, tile.right, tile.bottom] {
                    assert_eq!(edge, edge.round());
                }
            }
            // Whole points, so the sums are exact.
            let covered: f64 = tiles.iter().map(Rect::area).sum();
            assert_eq!(covered, within.area());
            for (at, tile) in tiles.iter().enumerate() {
                for other in &tiles[at + 1..] {
                    assert_eq!(overlap(tile, other), 0.0, "{tile:?} and {other:?}");
                }
            }
        }
    }

    #[test]
    fn what_cannot_be_sized_gets_no_tile() {
        // No weights, no tiles.
        assert!(squarify(&[], Rect::sized(100.0, 100.0)).is_empty());
        // No room, no tiles to speak of.
        for within in [
            Rect::sized(0.0, 100.0),
            Rect::sized(100.0, 0.0),
            Rect::sized(-5.0, 100.0),
            Rect::sized(f64::NAN, 100.0),
        ] {
            let tiles = squarify(&[1.0, 2.0], within);
            assert_eq!(tiles, [Rect::default(); 2]);
        }
        // A weight that is no positive number has an empty tile, and the
        // others share the rectangle between them.
        let within = Rect::sized(200.0, 100.0);
        let weights = [3.0, 0.0, -2.0, f64::NAN, 1.0, f64::INFINITY];
        let tiles = squarify(&weights, within);
        for at in [1, 2, 3, 5] {
            assert_eq!(tiles[at], Rect::default());
        }
        close(tiles[0].area(), 15_000.0, 20_000.0);
        close(tiles[4].area(), 5_000.0, 20_000.0);
        // Nothing to size at all.
        assert_eq!(squarify(&[0.0, f64::NAN], within), [Rect::default(); 2]);
    }
}
