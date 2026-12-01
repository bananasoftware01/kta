//! hoadondientu captcha solver, ported from the old app's `@letieu/svgcap`.
//!
//! The captcha is an SVG with one path per glyph. A glyph's `d` attribute shape
//! (its letters, with coordinates stripped) is a key in the bundled model, and
//! sorting the glyphs by their first x coordinate reads them left to right.

use std::collections::HashMap;
use std::sync::OnceLock;

/// Glyph shape -> character. Bundled so solving needs no network and no model
/// file next to the binary.
fn model() -> &'static HashMap<String, String> {
    static MODEL: OnceLock<HashMap<String, String>> = OnceLock::new();
    MODEL.get_or_init(|| {
        serde_json::from_str(include_str!("captcha-model.json")).expect("bundled captcha model")
    })
}

/// The six characters of `svg`, or `None` when a glyph is unknown or the count
/// is wrong. Callers retry with a fresh captcha instead of guessing.
pub fn solve(svg: &str) -> Option<String> {
    let model = model();
    let mut glyphs: Vec<(f64, Option<&str>)> = Vec::new();

    for tag in path_tags(svg) {
        // Stroked paths are the noise lines drawn over the glyphs.
        if attribute(tag, "stroke").is_some_and(|value| !value.is_empty()) {
            continue;
        }
        let Some(shape) = attribute(tag, "d") else {
            continue;
        };
        let Some(x) = leading_x(shape) else {
            continue;
        };
        let pattern: String = shape
            .chars()
            .filter(|c| !(c.is_ascii_digit() || *c == '.' || c.is_whitespace()))
            .collect();
        glyphs.push((x, model.get(&pattern).map(String::as_str)));
    }

    if glyphs.len() != 6 {
        return None;
    }
    glyphs.sort_by(|a, b| a.0.total_cmp(&b.0));
    glyphs.into_iter().map(|(_, character)| character).collect()
}

/// The attribute text of every `<path ...>` element in the document.
fn path_tags(svg: &str) -> Vec<&str> {
    let mut tags = Vec::new();
    let mut rest = svg;
    while let Some(start) = rest.find("<path") {
        let after = &rest[start + "<path".len()..];
        let Some(end) = after.find('>') else {
            break;
        };
        tags.push(&after[..end]);
        rest = &after[end..];
    }
    tags
}

/// Value of `name="..."` in one element's attribute text. Attribute values may
/// contain spaces, so the value is read to the closing quote, not to a space.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=\"");
    let mut from = 0;
    while let Some(offset) = tag[from..].find(&needle) {
        let start = from + offset;
        let separated = start == 0 || tag.as_bytes()[start - 1].is_ascii_whitespace();
        let value_start = start + needle.len();
        if separated {
            let end = value_start + tag[value_start..].find('"')?;
            return Some(&tag[value_start..end]);
        }
        from = value_start;
    }
    None
}

/// The x coordinate that starts a `d` shape, e.g. `M164.04 14.35L...` -> 164.04.
fn leading_x(shape: &str) -> Option<f64> {
    let shape = shape.strip_prefix(['M', 'm']).unwrap_or(shape);
    let number: String = shape
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    number.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::solve;

    #[test]
    fn reads_a_real_hoadondientu_captcha_left_to_right() {
        // Sample from the live /api/captcha endpoint; `svgcap` solved it as 5EVFNG.
        let svg = include_str!("fixtures/captcha.svg");
        assert_eq!(solve(svg).as_deref(), Some("5EVFNG"));
    }

    #[test]
    fn refuses_a_document_with_no_glyphs() {
        assert_eq!(
            solve("<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>"),
            None
        );
    }
}
