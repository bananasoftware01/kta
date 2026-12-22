//! The official GDT invoice rendition, drawn by the generator the hddt web
//! project uses.
//!
//! `official/rendition.js` is that project's `lib/xml-to-html.ts` compiled to a
//! page script (provenance and the regeneration command are at the top of the
//! file). Running it inside the viewer's web view means the sheet is the tax
//! authority's own template — the gold double rule, `main-page`, Times New Roman,
//! the `Mẫu số/Ký hiệu` block — not a lookalike drawn by this app.
//!
//! The generator reads the portal's detail JSON, which is what the app already
//! stores per invoice, so no second parser is involved.

/// The generator itself, as a page script.
const RENDITION_JS: &str = include_str!("official/rendition.js");

/// One whole page: the generator, then the invoice it should draw.
///
/// `detail_json` is the stored detail JSON. It is embedded as a JSON *string*
/// (double-encoded) so a quote or a newline in an address cannot end the script;
/// the page parses it back and hands it to the generator.
///
/// `issued_on` is the invoice's **Vietnam** date, and it is written back into
/// `tdlap` before the generator sees it: the template's `formatDate` reads the
/// first ten characters of the stamp (`^\d{4}-\d{2}-\d{2}`), and the portal's
/// stamp is UTC — so `2026-08-13T17:00:00Z` (the 14th in Vietnam) would print as
/// the 13th. Anchored at noon, the string's date and any date arithmetic agree.
pub fn page(detail_json: &str, issued_on: Option<chrono::NaiveDate>) -> String {
    page_with_background(detail_json, issued_on, "#f4f1ee")
}

/// The same page with the app's current background behind the invoice sheet.
pub fn page_with_background(
    detail_json: &str,
    issued_on: Option<chrono::NaiveDate>,
    background: &str,
) -> String {
    let dated = match issued_on {
        Some(date) => with_date(detail_json, date),
        None => detail_json.to_string(),
    };
    let payload = serde_json::to_string(&dated).unwrap_or_else(|_| "\"{}\"".to_string());
    let script = SCRIPT
        .replace("__PAYLOAD__", &payload)
        .replace("__BG__", background);
    let mut html = String::with_capacity(RENDITION_JS.len() + script.len() + 200);
    html.push_str(
        "<!doctype html><meta charset=\"utf-8\"><title>Hóa đơn</title><style>html,body{margin:0;padding:0;background:",
    );
    html.push_str(background);
    html.push_str("}</style><script>");
    html.push_str(&inline_script(RENDITION_JS));
    html.push_str("</script><script>");
    html.push_str(&inline_script(&script));
    html.push_str("</script>");
    html
}

/// The invoice's JSON with `tdlap` restated as the Vietnam date, at noon UTC.
fn with_date(detail_json: &str, issued_on: chrono::NaiveDate) -> String {
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(detail_json) else {
        return detail_json.to_string();
    };
    if let Some(object) = value.as_object_mut() {
        object.insert(
            "tdlap".into(),
            serde_json::Value::String(format!("{}T12:00:00Z", issued_on.format("%Y-%m-%d"))),
        );
    }
    value.to_string()
}

/// A script body safe to put inside a `<script>` element.
///
/// The official template carries `<script src="details.js"></script>` inside its
/// CSS string, and an unescaped `</script>` in the page would end our tag right
/// there: the rest of the generator would be rendered as text and
/// `generateHtmlFromDetail` would never be defined. `\/` is just `/` inside a
/// JavaScript string, so the generator sees exactly the same source.
fn inline_script(js: &str) -> String {
    js.replace("</script", "<\\/script")
}

/// What runs after the generator: build the sheet and replace the page with it.
/// A failure says so in the page instead of leaving a blank rectangle.
const SCRIPT: &str = r#"(function () {
  try {
    var detail = JSON.parse(__PAYLOAD__);
    var html = generateHtmlFromDetail(detail);
    // The template's signature box is a fixed 260px but does not wrap the
    // certificate subject, so a long `nbcks` runs out past its green border.
    html = html.replace('</head>',
      '<style>.sign-box{box-sizing:border-box;overflow-wrap:anywhere;word-break:break-word}' +
      'html,body{background:__BG__ !important}.bg-container{background-color:__BG__ !important}' +
      '</style></head>');
    document.open();
    document.write(html);
    document.close();
  } catch (error) {
    document.open();
    document.write(
      '<pre style="font:13px/1.5 monospace;padding:16px;color:#900;white-space:pre-wrap">' +
        'Không dựng được bản thể hiện hóa đơn:\n' + String(error) +
      '</pre>'
    );
    document.close();
  }
})();"#;

#[cfg(test)]
mod tests {
    use super::page;

    /// The page is the official template, and the invoice travels through it
    /// intact — quotes and all.
    #[test]
    fn the_page_carries_the_official_generator_and_the_invoice() {
        let detail = r#"{"shdon":"00000783","nbten":"CÔNG TY \"A\"","hdhhdvu":[]}"#;
        let html = page(detail, None);
        assert!(html.contains("main-page"), "the official template's root");
        assert!(
            html.contains("border: 3px double rgba(145, 87, 21, 0.69)"),
            "the gold rule of the GDT sheet"
        );
        assert!(html.contains("Times New Roman"));
        assert!(html.contains("generateHtmlFromDetail"));
        assert!(
            html.contains("overflow-wrap:anywhere"),
            "the sign box must wrap a long certificate subject"
        );
        // The payload is double-encoded, so the quote in the name cannot break it.
        assert!(
            html.contains(r#"\"CÔNG TY \\\"A\\\"\""#),
            "{}",
            &html[html.len() - 400..]
        );
    }

    /// The template contains `</script>`; if it were inlined raw, the browser
    /// would end our tag there and the generator would never run.
    #[test]
    fn a_script_inside_the_generator_cannot_end_the_page_s_script() {
        let html = page("{}", None);
        assert_eq!(
            html.matches("</script>").count(),
            2,
            "only the two closing tags the page itself writes"
        );
        assert!(
            html.contains(r"<\/script>"),
            "the template's own tag is escaped"
        );
    }

    /// The portal's stamp is UTC; the sheet must print the Vietnam date, which is
    /// what the table and the detail view show.
    #[test]
    fn the_sheet_gets_the_vietnam_date_not_the_utc_day() {
        let json = r#"{"shdon":"00000783","tdlap":"2026-08-13T17:00:00Z"}"#;
        let html = page(
            json,
            Some(chrono::NaiveDate::from_ymd_opt(2026, 8, 14).unwrap()),
        );
        assert!(
            html.contains(r#"\"tdlap\":\"2026-08-14T12:00:00Z\""#),
            "{html:.0}"
        );
        assert!(!html.contains("2026-08-13T17:00:00Z"));
    }

    #[test]
    fn an_empty_detail_still_makes_a_page() {
        let html = page("", None);
        assert!(html.contains("generateHtmlFromDetail"));
    }
}
