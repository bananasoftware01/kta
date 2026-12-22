//! A real web view, attached inside a GPUI window.
//!
//! The app never renders HTML or PDF itself: the system's own engine does
//! (WKWebView on macOS, WebView2 on Windows), placed as a child view of the GPUI
//! window. That is what makes the official invoice rendition and a seller's PDF
//! viewable here instead of in a browser — and it is the only way to get the real
//! HTML layout without porting it.
//!
//! The child view is not part of GPUI's scene, so it must be told where to sit:
//! [`EmbeddedWebView::set_bounds`] is called from the panel's prepaint with the
//! rectangle the panel just laid out, and [`EmbeddedWebView::set_visible`] when the
//! tab is shown or hidden. Both are cheap and idempotent.
//!
//! shortcut: the web view floats above the GPUI scene, so anything the app draws
//! over its rectangle — a menu, a tooltip — is hidden behind it. The panel hides it
//! while a popup is open (`hide_while_overlays`); a full fix would need the view to
//! be clipped by the scene, which the platform does not offer.

use std::path::Path;

use gpui_kit::{Bounds, Pixels, Window};
use wry::dpi::{LogicalPosition, LogicalSize};
use wry::{Rect, WebView, WebViewBuilder};

/// One child web view living in a GPUI window.
pub struct EmbeddedWebView {
    view: WebView,
}

/// Converts a GPUI theme colour into the `(r, g, b, a)` tuple `wry` takes.
pub fn rgba(color: gpui_kit::Hsla) -> (u8, u8, u8, u8) {
    let rgba = color.to_rgb();
    (
        (rgba.r * 255.0).round() as u8,
        (rgba.g * 255.0).round() as u8,
        (rgba.b * 255.0).round() as u8,
        (rgba.a * 255.0).round() as u8,
    )
}

impl EmbeddedWebView {
    /// A view showing an HTML document, at `bounds` (logical pixels, window
    /// coordinates), with the app's surface behind it so no white/grey rectangle
    /// appears around the page.
    pub fn html(
        window: &Window,
        html: &str,
        bounds: Bounds<Pixels>,
        background: (u8, u8, u8, u8),
    ) -> Option<Self> {
        Self::build(window, bounds, background, |builder| {
            builder.with_html(html.to_string())
        })
    }

    /// A view showing a file — a PDF the seller supplied, say. The system's own
    /// viewer handles it, pages and all; its surrounding page area takes the app
    /// background instead of the platform's grey.
    pub fn file(
        window: &Window,
        path: &Path,
        bounds: Bounds<Pixels>,
        background: (u8, u8, u8, u8),
    ) -> Option<Self> {
        let url = file_url(path)?;
        Self::build(window, bounds, background, |builder| builder.with_url(url))
    }

    fn build(
        window: &Window,
        bounds: Bounds<Pixels>,
        background: (u8, u8, u8, u8),
        fill: impl FnOnce(WebViewBuilder<'_>) -> WebViewBuilder<'_>,
    ) -> Option<Self> {
        // A test window has no native view to attach to, and a real one would
        // make the suite depend on a browser engine: the panels fall back to their
        // placeholder, which is what they do on any platform that refuses.
        if cfg!(test) {
            return None;
        }
        let builder = fill(
            WebViewBuilder::new()
                .with_bounds(rect(bounds))
                .with_background_color(background)
                .with_devtools(cfg!(debug_assertions)),
        );
        // wry's default browser args disable WebView2 features including
        // `msPdfOOUI` — the built-in PDF viewer. Navigating such a view to a
        // PDF (the original-document tab) then has no viewer to hand the file
        // to. Keep the other two defaults, leave the PDF viewer enabled.
        #[cfg(target_os = "windows")]
        let builder = {
            use wry::WebViewBuilderExtWindows as _;
            builder.with_additional_browser_args(
                "--disable-features=msWebOOUI,msSmartScreenProtection",
            )
        };
        // `build_as_child` may panic on a handle it cannot use; a web view is
        // an enhancement with a placeholder behind it, never a reason to
        // take the whole app down.
        let view = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            builder.build_as_child(window)
        }))
        .ok()?
        .ok()?;
        // Until the panel's prepaint says where it really goes, it must not sit
        // on top of the window's other content.
        let _ = view.set_visible(false);
        Some(Self { view })
    }

    pub fn set_bounds(&self, bounds: Bounds<Pixels>) {
        let _ = self.view.set_bounds(rect(bounds));
    }

    pub fn set_visible(&self, visible: bool) {
        let _ = self.view.set_visible(visible);
    }

    /// Prints the document through the system's print panel — the same dialog
    /// ⌘P opens in a browser, without the browser. `wry` maps this to
    /// `printOperationWithPrintInfo:` on macOS and to `window.print()` in
    /// WebView2 on Windows, so it is the platform's own print UI either way.
    /// `false` only when the view itself refuses, so the caller can fall back.
    pub fn print(&self) -> bool {
        self.view.print().is_ok()
    }

    pub fn load_html(&self, html: &str) {
        let _ = self.view.load_html(html);
    }

    pub fn load_file(&self, path: &Path) {
        if let Some(url) = file_url(path) {
            let _ = self.view.load_url(&url);
        }
    }
}

/// A path as a URL the engine accepts: percent-encoded, so a folder called
/// `Khách A/hoá đơn.pdf` still loads.
fn file_url(path: &Path) -> Option<String> {
    url::Url::from_file_path(path)
        .ok()
        .map(|url| url.to_string())
}

/// GPUI measures in logical pixels, `wry` takes the same units.
fn rect(bounds: Bounds<Pixels>) -> Rect {
    Rect {
        position: LogicalPosition::new(
            bounds.origin.x.as_f32() as f64,
            bounds.origin.y.as_f32() as f64,
        )
        .into(),
        size: LogicalSize::new(
            bounds.size.width.as_f32() as f64,
            bounds.size.height.as_f32() as f64,
        )
        .into(),
    }
}
