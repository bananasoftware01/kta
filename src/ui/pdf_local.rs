//! Local HTML -> PDF for the batch tax-invoice export.
//!
//! The system WebView (WKWebView on macOS, WebView2 on Windows) already knows
//! how to lay out the official GDT rendition, so the desktop app renders the
//! pages itself instead of uploading invoice HTML to a print service.

use gpui_kit::{Bounds, Window, point, px, size};

use crate::ui::webview::EmbeddedWebView;

/// A4 at the 96 CSS pixels per inch the official template is written for.
const PAGE_WIDTH: f64 = 794.0;
const PAGE_HEIGHT: f64 = 1123.0;
/// A4 in PDF points (72 per inch).
#[cfg(target_os = "macos")]
const A4_WIDTH: f64 = 595.28;
#[cfg(target_os = "macos")]
const A4_HEIGHT: f64 = 841.89;

pub struct LocalPdfRenderer {
    view: EmbeddedWebView,
}

impl LocalPdfRenderer {
    /// Creates the hidden A4 view on the UI thread.
    pub fn new(window: &Window) -> Option<Self> {
        let bounds = Bounds {
            origin: point(px(0.), px(0.)),
            size: size(px(PAGE_WIDTH as f32), px(PAGE_HEIGHT as f32)),
        };
        Some(Self {
            view: EmbeddedWebView::pdf_renderer(window, bounds)?,
        })
    }

    /// Renders one invoice page to PDF bytes.
    pub async fn render(&mut self, html: &str) -> Result<Vec<u8>, String> {
        self.view.load_html_wait(html).await?;
        #[cfg(target_os = "macos")]
        {
            let height_json = self
                .view
                .eval_json(
                    "Math.ceil(Math.max(document.documentElement.scrollHeight, document.body.scrollHeight, 0))",
                )
                .await?;
            let value: serde_json::Value = serde_json::from_str(&height_json)
                .map_err(|_| format!("Không đọc được chiều cao trang: {height_json}"))?;
            let height = value
                .as_f64()
                .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
                .ok_or_else(|| format!("Không đọc được chiều cao trang: {height_json}"))?;
            render_pages_macos(&self.view, height).await
        }
        #[cfg(target_os = "windows")]
        {
            render_pdf_windows(&self.view).await
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let _ = html;
            Err("Chưa hỗ trợ xuất PDF cục bộ trên hệ điều hành này".into())
        }
    }

    /// Loads a finished PDF into the hidden view and opens the system print panel.
    pub async fn print_file(&mut self, path: &std::path::Path) -> Result<(), String> {
        self.view.load_file_wait(path).await?;
        if !self.view.print() {
            return Err("Không mở được hộp thoại in".into());
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
async fn render_pages_macos(
    view: &EmbeddedWebView,
    height: f64,
) -> Result<Vec<u8>, String> {
    use wry::WebViewExtMacOS as _;

    let webview = view.raw().webview();
    let pages = ((height.max(1.0) / PAGE_HEIGHT).ceil() as usize).max(1);
    let mut slices = Vec::with_capacity(pages);
    for page in 0..pages {
        slices.push(pdf_slice(&webview, page as f64 * PAGE_HEIGHT).await?);
    }
    merge_pages(slices)
}

#[cfg(target_os = "macos")]
async fn pdf_slice(
    webview: &objc2_web_kit::WKWebView,
    top: f64,
) -> Result<Vec<u8>, String> {
    use objc2::MainThreadMarker;
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use objc2_foundation::{NSData, NSError};
    use objc2_web_kit::WKPDFConfiguration;

    let mtm = MainThreadMarker::new()
        .ok_or_else(|| "Không dựng được PDF ngoài luồng giao diện".to_string())?;
    let (tx, rx) = futures::channel::oneshot::channel();
    unsafe {
        let config = WKPDFConfiguration::new(mtm);
        config.setRect(CGRect::new(
            CGPoint::new(0.0, top),
            CGSize::new(PAGE_WIDTH, PAGE_HEIGHT),
        ));
        let tx = std::cell::RefCell::new(Some(tx));
        let handler = block2::RcBlock::new(
            move |data: *mut NSData, error: *mut NSError| {
                let result = if !error.is_null() {
                    Err((*error).localizedDescription().to_string())
                } else if data.is_null() {
                    Err("WebView không trả về dữ liệu PDF".to_string())
                } else {
                    Ok((*data).to_vec())
                };
                if let Some(tx) = tx.borrow_mut().take() {
                    let _ = tx.send(result);
                }
            },
        );
        webview
            .createPDFWithConfiguration_completionHandler(Some(&config), &handler);
    }
    rx.await
        .map_err(|_| "WebView đóng trước khi tạo PDF".to_string())?
}

#[cfg(target_os = "macos")]
fn merge_pages(slices: Vec<Vec<u8>>) -> Result<Vec<u8>, String> {
    merge_pdf_docs(
        slices,
        Some((A4_WIDTH / PAGE_WIDTH, A4_HEIGHT / PAGE_HEIGHT, A4_WIDTH, A4_HEIGHT)),
    )
}

/// Combines PDFs into one print job, preserving each document's pages and size.
pub fn merge_pdfs(docs: &[Vec<u8>]) -> Result<Vec<u8>, String> {
    merge_pdf_docs(docs.to_vec(), None)
}

/// Copies every page of every document into a fresh PDF. When `a4` is set,
/// each page is scaled from the WebView's CSS-pixel slice to A4 points.
fn merge_pdf_docs(
    docs: Vec<Vec<u8>>,
    a4: Option<(f64, f64, f64, f64)>,
) -> Result<Vec<u8>, String> {
    use lopdf::{Dictionary, Document, Object, ObjectId};
    use std::collections::HashMap;

    if docs.is_empty() {
        return Err("Không có tệp PDF nào để ghép".to_string());
    }
    let mut merged = Document::with_version("1.5");
    let pages_id = merged.new_object_id();
    let catalog_id = merged.new_object_id();
    let mut kids = Vec::new();

    for bytes in docs {
        let doc = Document::load_mem(&bytes)
            .map_err(|error| format!("Không đọc được tệp PDF: {error}"))?;
        if doc.is_encrypted() {
            return Err("Không ghép được PDF có bảo vệ mật khẩu".to_string());
        }
        let old_pages: Vec<ObjectId> = doc.get_pages().values().copied().collect();
        if old_pages.is_empty() {
            return Err("Tệp PDF không có trang nào".to_string());
        }
        let map: HashMap<ObjectId, ObjectId> = doc
            .objects
            .keys()
            .map(|&old| (old, merged.new_object_id()))
            .collect();
        for (old, object) in &doc.objects {
            merged
                .objects
                .insert(map[old], remap_object(object, &map));
        }
        for old_page in old_pages {
            let new_page = map[&old_page];
            let inherited: Vec<(&'static [u8], Object)> = [b"MediaBox".as_slice(), b"Resources", b"CropBox", b"Rotate"]
                .into_iter()
                .filter_map(|key| {
                    inherited_page_value(&doc, old_page, key)
                        .map(|value| (key, remap_object(value, &map)))
                })
                .collect();
            let scaled_content = if let Some((sx, sy, width, height)) = a4 {
                let content = doc
                    .get_page_content(old_page)
                    .map_err(|error| format!("Không đọc được nội dung trang PDF: {error}"))?;
                for id in doc.get_page_contents(old_page) {
                    if let Some(new_id) = map.get(&id) {
                        merged.objects.remove(new_id);
                    }
                }
                let mut scaled = format!("q {sx:.6} 0 0 {sy:.6} 0 0 cm\n").into_bytes();
                scaled.extend_from_slice(&content);
                scaled.extend_from_slice(b"\nQ\n");
                let content_id = merged.add_object(lopdf::Stream::new(Dictionary::new(), scaled));
                let mut page = merged
                    .get_object_mut(new_page)
                    .and_then(Object::as_dict_mut)
                    .map_err(|error| format!("Trang PDF không hợp lệ: {error}"))?
                    .clone();
                page.set("Contents", content_id);
                page.set(
                    "MediaBox",
                    vec![
                        0.into(),
                        0.into(),
                        Object::Real(width as f32),
                        Object::Real(height as f32),
                    ],
                );
                page.remove(b"CropBox");
                page.remove(b"BleedBox");
                page.remove(b"TrimBox");
                page.remove(b"ArtBox");
                merged
                    .objects
                    .insert(new_page, Object::Dictionary(page));
                Some(())
            } else {
                None
            };
            let _ = scaled_content;
            {
                let page = merged
                    .get_object_mut(new_page)
                    .and_then(Object::as_dict_mut)
                    .map_err(|error| format!("Trang PDF không hợp lệ: {error}"))?;
                page.set("Parent", pages_id);
                for (key, value) in inherited {
                    if !page.has(key) {
                        page.set(key.to_vec(), value);
                    }
                }
            }
            kids.push(Object::Reference(new_page));
        }
    }

    let count = kids.len() as i64;
    let mut pages = Dictionary::new();
    pages.set("Type", "Pages");
    pages.set("Kids", kids);
    pages.set("Count", count);
    merged.objects.insert(pages_id, Object::Dictionary(pages));
    let mut catalog = Dictionary::new();
    catalog.set("Type", "Catalog");
    catalog.set("Pages", pages_id);
    merged.objects.insert(catalog_id, Object::Dictionary(catalog));
    merged.trailer.set("Root", catalog_id);
    let mut out = Vec::new();
    merged
        .save_to(&mut out)
        .map_err(|error| format!("Không ghép được tệp PDF: {error}"))?;
    Ok(out)
}

fn inherited_page_value<'a>(
    doc: &'a lopdf::Document,
    page_id: lopdf::ObjectId,
    key: &[u8],
) -> Option<&'a lopdf::Object> {
    let mut current = page_id;
    for _ in 0..64 {
        let page = doc.get_dictionary(current).ok()?;
        if let Ok(value) = page.get(key) {
            return Some(value);
        }
        current = page.get(b"Parent").ok()?.as_reference().ok()?;
    }
    None
}

fn remap_object(object: &lopdf::Object, map: &std::collections::HashMap<lopdf::ObjectId, lopdf::ObjectId>) -> lopdf::Object {
    use lopdf::{Dictionary, Object};
    match object {
        Object::Reference(id) => Object::Reference(*map.get(id).unwrap_or(id)),
        Object::Array(items) => {
            Object::Array(items.iter().map(|item| remap_object(item, map)).collect())
        }
        Object::Dictionary(dict) => {
            let mut out = Dictionary::new();
            for (key, value) in dict.iter() {
                out.set(key.clone(), remap_object(value, map));
            }
            Object::Dictionary(out)
        }
        Object::Stream(stream) => {
            let mut dict = Dictionary::new();
            for (key, value) in stream.dict.iter() {
                dict.set(key.clone(), remap_object(value, map));
            }
            Object::Stream(lopdf::Stream {
                dict,
                content: stream.content.clone(),
                allows_compression: stream.allows_compression,
                start_position: stream.start_position,
            })
        }
        other => other.clone(),
    }
}

#[cfg(target_os = "windows")]
async fn render_pdf_windows(view: &EmbeddedWebView) -> Result<Vec<u8>, String> {
    use std::time::{SystemTime, UNIX_EPOCH};
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_7, ICoreWebView2Environment6, ICoreWebView2PrintSettings,
    };
    use webview2_com::PrintToPdfCompletedHandler;
    use windows_core::{HSTRING, Interface as _};
    use wry::WebViewExtWindows as _;

    let raw = view.raw();
    let webview = raw.webview();
    let printable = webview
        .cast::<ICoreWebView2_7>()
        .map_err(|error| format!("WebView2 chưa hỗ trợ in PDF: {error}"))?;
    let settings = raw
        .environment()
        .cast::<ICoreWebView2Environment6>()
        .ok()
        .and_then(|environment| unsafe { environment.CreatePrintSettings().ok() });
    if let Some(settings) = &settings {
        unsafe {
            let _ = settings.SetPageWidth(8.27);
            let _ = settings.SetPageHeight(11.69);
            let _ = settings.SetMarginTop(0.0);
            let _ = settings.SetMarginBottom(0.0);
            let _ = settings.SetMarginLeft(0.0);
            let _ = settings.SetMarginRight(0.0);
            let _ = settings.SetScaleFactor(1.0);
            let _ = settings.SetShouldPrintBackgrounds(true);
            let _ = settings.SetShouldPrintHeaderAndFooter(false);
        }
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!("kta-tax-{}-{nanos}.pdf", std::process::id()));
    let path_h = HSTRING::from(path.to_string_lossy().as_ref());
    let (tx, rx) = futures::channel::oneshot::channel();
    let handler = PrintToPdfCompletedHandler::create(Box::new(move |error, success| {
        let result = match error {
            Ok(()) if success => Ok(()),
            Ok(()) => Err("Máy in PDF không ghi được tệp".to_string()),
            Err(error) => Err(format!("Không in được PDF: {error}")),
        };
        let _ = tx.send(result);
        Ok(())
    }));
    unsafe {
        printable
            .PrintToPdf(
                &path_h,
                settings
                    .as_ref()
                    .map(|settings| settings as &ICoreWebView2PrintSettings),
                &handler,
            )
            .map_err(|error| format!("Không bắt đầu được in PDF: {error}"))?;
    }
    rx.await
        .map_err(|_| "WebView2 đóng trước khi in PDF".to_string())??;
    let bytes =
        std::fs::read(&path).map_err(|error| format!("Không đọc được tệp PDF vừa tạo: {error}"))?;
    let _ = std::fs::remove_file(&path);
    Ok(bytes)
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::merge_pages;
    use lopdf::{Dictionary, Document, Object, Stream};

    fn one_page() -> Vec<u8> {
        let mut doc = Document::with_version("1.4");
        let pages_id = doc.new_object_id();
        let catalog_id = doc.new_object_id();
        let content_id = doc.add_object(Stream::new(Dictionary::new(), b"0 0 10 10 re f".to_vec()));
        let mut page = Dictionary::new();
        page.set("Type", "Page");
        page.set("Parent", pages_id);
        page.set("Contents", content_id);
        page.set(
            "MediaBox",
            vec![0.into(), 0.into(), Object::Real(794.0), Object::Real(1123.0)],
        );
        let page_id = doc.add_object(Object::Dictionary(page));
        let mut pages = Dictionary::new();
        pages.set("Type", "Pages");
        pages.set("Kids", vec![Object::Reference(page_id)]);
        pages.set("Count", 1);
        doc.objects.insert(pages_id, Object::Dictionary(pages));
        let mut catalog = Dictionary::new();
        catalog.set("Type", "Catalog");
        catalog.set("Pages", pages_id);
        doc.objects.insert(catalog_id, Object::Dictionary(catalog));
        doc.trailer.set("Root", catalog_id);
        let mut bytes = Vec::new();
        doc.save_to(&mut bytes).unwrap();
        bytes
    }

    #[test]
    fn merged_slices_become_a4_pages() {
        let pdf = merge_pages(vec![one_page(), one_page()]).expect("merge");
        let doc = Document::load_mem(&pdf).expect("load");
        assert_eq!(doc.get_pages().len(), 2);
        for page_id in doc.get_pages().values() {
            let page = doc.get_dictionary(*page_id).expect("page");
            let media = page.get(b"MediaBox").expect("media box").as_array().expect("array");
            assert_eq!(media[2].as_float().unwrap(), super::A4_WIDTH as f32);
            assert_eq!(media[3].as_float().unwrap(), super::A4_HEIGHT as f32);
        }
    }
}
