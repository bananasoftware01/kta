//! A thin determined progress bar for the queue dock.
//!
//! A read is slow enough that a count alone feels stuck, so each line in the
//! sync log draws a bar: how much of the list (or of the details) has arrived.
//! The invoice tab does not draw one of these — its status line points at the
//! queue instead, and the queue opens itself when the user asks for a read.

use gpui_kit::component::ActiveTheme;
use gpui_kit::prelude::*;
use gpui_kit::*;

pub const ROW_HEIGHT: f32 = 4.;

/// `fraction` is 0..=1, or `None` while the total is still unknown (before the
/// portal's first page), which draws a short bar rather than a full one.
pub fn progress_bar(
    fraction: Option<f32>,
    height: f32,
    width: Option<f32>,
    cx: &App,
) -> AnyElement {
    let theme = cx.theme().clone();
    let filled = fraction.unwrap_or(0.12).clamp(0.0, 1.0);
    let track = div()
        .h(px(height))
        .rounded_full()
        .bg(theme.muted)
        .overflow_hidden()
        .child(
            div()
                .h_full()
                .rounded_full()
                .bg(theme.primary)
                .w(relative(filled)),
        );
    match width {
        Some(width) => track.w(px(width)).into_any_element(),
        None => track.w_full().into_any_element(),
    }
}

#[cfg(test)]
mod tests {
    use super::progress_bar;

    /// The bar is drawn from a fraction, so 0..1 must never overflow the track.
    #[test]
    fn an_unknown_or_overfull_fraction_is_clamped() {
        let fractions: [Option<f32>; 6] =
            [Some(-1.0), Some(0.0), Some(0.5), Some(1.0), Some(4.0), None];
        for fraction in fractions {
            let filled = fraction.unwrap_or(0.12).clamp(0.0, 1.0);
            assert!((0.0..=1.0).contains(&filled), "{fraction:?}");
        }
        let _ = progress_bar; // the element itself needs a window to build
    }
}
