//! The brick that says what a color of a plot stands for: a cell of a row,
//! filled with the color and flush with the row's edges, so that bricks of
//! rows under each other are one block. No colored square floats in a row.

use nsh_core::prelude::*;

use crate::theme::{self, Role};

/// How wide it is: a square in a strip's row of one line.
const WIDTH: f32 = 28.0;

/// The brick of `color`, for a row that has no padding on its side and does
/// not center its children across: it is as high as the row, however many
/// lines that has, and ends in the 1pt line between cells.
pub(crate) fn brick(color: Role) -> View {
    view()
        .w(px(WIDTH))
        .flex_none()
        .self_stretch()
        .bg(color)
        .border_r_1()
        .border_color(theme::BORDER)
}
