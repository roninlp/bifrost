//! Tiny shared building blocks: brand mark, dots, hairlines.

use rune::{Color, El, el, icon};
use rune_kit::Kit;

use crate::icons as ic;
use crate::theme;

/// The ember Bifrost bridge mark (no tile, no gradient).
pub fn brand_mark(size: f32, k: &Kit) -> El {
    icon(&ic::LOGO, size).color(theme::brand(k.dark))
}

/// A plain filled status dot.
pub fn dot(color: Color, size: f32) -> El {
    el().size(size, size).radius(size * 0.5).fill(color)
}

/// Full-width 1px hairline in the weak border tone.
pub fn hairline(k: &Kit) -> El {
    el().w_full().h(1.0).fill(k.c.border_weak)
}

/// Vertical 1px hairline.
pub fn vsep(k: &Kit, height: f32) -> El {
    el().w(1.0).h(height).fill(k.c.border_weak)
}
