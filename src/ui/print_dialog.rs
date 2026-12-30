//! The bulk-print dialog: which rendition of each invoice goes to the printer.

use gpui_kit::base::v_flex;
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::{ActiveTheme as _, WindowExt as _};
use gpui_kit::prelude::*;
use gpui_kit::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrintKind {
    /// The official tax-authority rendition rendered locally.
    Tax,
    /// The seller's original PDF on disk.
    Original,
    /// The seller's PDF when it exists, otherwise the tax rendition.
    OriginalThenTax,
}

impl PrintKind {
    pub const ALL: [Self; 3] = [Self::Tax, Self::Original, Self::OriginalThenTax];

    pub fn label(self) -> &'static str {
        match self {
            Self::Tax => "Bản thuế",
            Self::Original => "Bản gốc",
            Self::OriginalThenTax => "Bản gốc, bản thuế nếu thiếu",
        }
    }
}

pub struct PrintForm {
    kind: PrintKind,
}

impl PrintForm {
    pub fn new(kind: PrintKind) -> Self {
        Self { kind }
    }

    pub fn kind(&self) -> PrintKind {
        self.kind
    }
}

impl Render for PrintForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let selected = PrintKind::ALL
            .iter()
            .position(|kind| *kind == self.kind);
        let radios = PrintKind::ALL
            .iter()
            .enumerate()
            .map(|(index, kind)| {
                Radio::new(("print-kind", index))
                    .label(kind.label())
                    .checked(*kind == self.kind)
            })
            .collect::<Vec<_>>();
        v_flex()
            .w_full()
            .gap_2()
            .child(
                RadioGroup::vertical("bulk-print-kind")
                    .selected_index(selected)
                    .children(radios)
                    .on_change(cx.listener(|this, index: &usize, _, cx| {
                        if let Some(kind) = PrintKind::ALL.get(*index) {
                            this.kind = *kind;
                            cx.notify();
                        }
                    })),
            )
            .child(
                div()
                    .pt_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(
                        "Các hóa đơn thiếu bản cần in sẽ được bỏ qua và báo lại sau khi in.",
                    ),
            )
    }
}

pub fn open_print_dialog(
    initial: PrintKind,
    window: &mut Window,
    cx: &mut App,
    on_confirm: impl Fn(PrintKind, &mut Window, &mut App) + 'static,
) {
    let form = cx.new(|_| PrintForm::new(initial));
    let on_confirm = std::rc::Rc::new(on_confirm);
    window.open_alert_dialog(cx, move |alert, _, _| {
        let form_for_body = form.clone();
        let form_for_ok = form.clone();
        let on_confirm = on_confirm.clone();
        alert
            .title("In hàng loạt")
            .description("Chọn loại bản cần in cho các hóa đơn trong kỳ.")
            .ok_text("In…")
            .cancel_text("Hủy")
            .show_cancel(true)
            .width(px(460.))
            .content(move |content, _, _| content.child(form_for_body.clone()))
            .on_ok(move |_, window, cx| {
                on_confirm(form_for_ok.read(cx).kind(), window, cx);
                true
            })
    });
}

#[cfg(test)]
mod tests {
    use super::{PrintForm, PrintKind};
    use gpui_kit::{AppContext as _, Context, Entity, IntoElement, Render, TestAppContext, Window};

    struct Host(Entity<PrintForm>);

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.0.clone()
        }
    }

    #[gpui_kit::test]
    fn the_dialog_keeps_the_selected_print_kind(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let window = cx.add_window(|_, cx| Host(cx.new(|_| PrintForm::new(PrintKind::Tax))));
        window
            .update(cx, |host, _, cx| {
                assert_eq!(host.0.read(cx).kind(), PrintKind::Tax);
            })
            .unwrap();
        assert_eq!(PrintKind::OriginalThenTax.label(), "Bản gốc, bản thuế nếu thiếu");
    }
}
