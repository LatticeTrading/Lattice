//! The color of a figure on a heat scale, as the widgets whose cells are
//! colored by one share it (the Market Heatmap's tiles, the Funding
//! Heatmap's cells): the `positive` role above nothing and the `negative`
//! one below it, more of it the further along the scale ([`fill`]), and the
//! scale itself for their strips ([`scale`]).

use nsh_core::prelude::*;

use crate::theme;

/// How much of its color a cell is filled with: from the least a figure that
/// shows gets, to a full one's. Text stays readable on the most, on a dark
/// background and a light one.
const MIN_TINT: f32 = 0.14;
const MAX_TINT: f32 = 0.62;
/// How much more while the pointer is over it.
const LIFT: f32 = 0.18;
/// A block of the scale, which is as high as the strip.
const BLOCK: f32 = 16.0;
/// The figures the scale shows, as parts of a full one.
const SCALE: [f64; 6] = [-1.0, -0.4, -0.1, 0.1, 0.4, 1.0];

/// How strongly a figure `part` of the way to a full one (either way) colors
/// its cell, from 0 to 1. It rises fastest near nothing, where most figures
/// are (a square root), so one percent is told from three.
fn strength(part: f64) -> f64 {
    if part.is_finite() {
        part.abs().min(1.0).sqrt()
    } else {
        0.0
    }
}

/// What a cell whose figure is `part` of a full one is filled with, `lifted`
/// while the pointer is over it. Nothing either way is `surface`: a figure,
/// and no color.
pub(crate) fn fill(part: f64, lifted: bool) -> AdaptiveColor {
    let role = if part > 0.0 {
        theme::POSITIVE
    } else if part < 0.0 {
        theme::NEGATIVE
    } else if lifted {
        return theme::PANEL.get();
    } else {
        return theme::SURFACE.get();
    };
    let tint = MIN_TINT + (MAX_TINT - MIN_TINT) * strength(part) as f32;
    let lift = if lifted { LIFT } else { 0.0 };
    role.opacity(tint + lift).get()
}

/// The scale as a cell of a strip: its blocks, one run as high as the strip,
/// between what its two `ends` stand for, which `label` says in a sentence.
pub(crate) fn scale(ends: [String; 2], label: String) -> View {
    let end = |said: String| text(said).flex_none().text_size(px(10.0)).tabular_nums();
    let [low, high] = ends;
    let blocks = SCALE.map(|part| {
        view()
            .w(px(BLOCK))
            .h_full()
            .flex_none()
            .bg(move || fill(part, false))
    });
    view()
        .h_full()
        .flex_none()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(10.0))
        .border_l_1()
        .border_color(theme::BORDER)
        .text_color(theme::TEXT_FAINT)
        .role(AccessibilityRole::Image)
        .label(label)
        .child(end(low))
        // On what the cells are on, so a block is a cell's color.
        .child(
            view()
                .h_full()
                .flex_none()
                .flex_row()
                .border_l_1()
                .border_r_1()
                .border_color(theme::BORDER)
                .bg(theme::BACKGROUND)
                .children(blocks),
        )
        .child(end(high))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_color_is_full_at_a_full_figure_and_rises_fastest_near_nothing() {
        assert_eq!(strength(1.0), 1.0);
        assert_eq!(strength(-3.0), 1.0);
        assert_eq!(strength(0.0), 0.0);
        assert_eq!(strength(f64::NAN), 0.0);
        assert!(strength(0.1) > 0.3 && strength(0.1) < strength(0.3));
    }
}
