pub mod company_dialog;
pub mod data_view;
pub mod detail_items_table;
pub mod detail_panel;
pub mod document_table;
pub mod explorer;
pub mod export_dialog;
pub mod invoice_table;
pub mod official;
pub mod progress;
pub mod reveal;
pub mod root;
pub mod side_panel;
pub mod status_bar;
pub mod sync_log;
pub mod tab_menu;
pub mod theme;
pub mod webview;

use gpui_kit::component::Theme;
use gpui_kit::component::tag::Tag;
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::domain::InvoiceStatus;

/// The one status chip the app draws, so the invoice table and the detail
/// header can never disagree about what a status looks like or which theme
/// token colours it: a soft tint of the theme's own `success` / `warning` /
/// `danger` with the token itself as the text colour, no border, so it sits
/// quietly in a dense grid and follows a theme switch.
pub fn status_tag(status: InvoiceStatus, theme: &Theme) -> Tag {
    let color = status_color(status, theme);
    Tag::custom(color.opacity(0.14), color, color.opacity(0.28))
        .rounded_full()
        .child(status.short())
}

/// An invoice that is still in force takes `success`, a replaced or adjusted
/// one `warning`, a cancelled one `danger` — the theme's tokens, never a
/// hard-coded colour.
pub fn status_color(status: InvoiceStatus, theme: &Theme) -> Hsla {
    match status {
        InvoiceStatus::New | InvoiceStatus::Replacement | InvoiceStatus::Adjustment => {
            theme.success
        }
        InvoiceStatus::Replaced | InvoiceStatus::Adjusted => theme.warning,
        InvoiceStatus::Cancelled => theme.danger,
    }
}

#[cfg(test)]
mod tests {
    use super::status_color;
    use crate::domain::InvoiceStatus;
    use gpui_kit::component::ActiveTheme as _;
    use gpui_kit::{TestAppContext, init};

    #[gpui_kit::test]
    fn a_status_chip_takes_the_theme_token_that_says_what_it_means(cx: &mut TestAppContext) {
        cx.update(|cx| {
            init(cx);
            let theme = cx.theme();
            for in_force in [
                InvoiceStatus::New,
                InvoiceStatus::Replacement,
                InvoiceStatus::Adjustment,
            ] {
                assert_eq!(status_color(in_force, theme), theme.success, "{in_force}");
            }
            for changed in [InvoiceStatus::Replaced, InvoiceStatus::Adjusted] {
                assert_eq!(status_color(changed, theme), theme.warning, "{changed}");
            }
            assert_eq!(status_color(InvoiceStatus::Cancelled, theme), theme.danger);
        });
    }
}
