//! One invoice's detail, as the detail view shows it: who sold, who bought, the
//! line items, the totals and the signature.
//!
//! Parsed from the JSON the portal's detail endpoint answers with, which carries
//! the same facts as the original XML (and the amount in words, which the XML
//! does not). That makes the view work offline for every invoice already read,
//! and it is the same shape `generateHtmlFromDetail` in the old app renders, so
//! an official HTML rendition can be built from this later.

use chrono::{NaiveDate, TimeDelta};
use serde_json::Value;

use super::invoice::format_vnd;

/// Vietnam is UTC+7 and the portal stamps `tdlap` as UTC midnight, so a date
/// read straight off the stamp can be a day early.
const VN_OFFSET_HOURS: i64 = 7;

#[derive(Clone)]
pub struct InvoiceDetail {
    pub number: String,
    pub symbol: String,
    /// Ngày lập, in Vietnam time.
    pub issued_on: Option<NaiveDate>,
    /// Tên loại hóa đơn, e.g. `Hóa đơn giá trị gia tăng`.
    pub form: String,
    pub payment: String,
    pub currency: String,
    pub seller: Party,
    pub buyer: Party,
    pub items: Vec<DetailItem>,
    pub tax_groups: Vec<TaxGroup>,
    /// Cộng tiền hàng trước thuế.
    pub before_tax: f64,
    pub tax: f64,
    pub total: f64,
    /// Số tiền bằng chữ, as the portal wrote it.
    pub total_words: String,
    pub signed_by: Option<String>,
    pub signed_at: Option<String>,
}

#[derive(Clone)]
pub struct Party {
    pub name: String,
    pub tax_code: String,
    pub address: String,
    /// The person, when the buyer is an individual (`nmtnmua`).
    pub person: String,
}

#[derive(Clone)]
pub struct DetailItem {
    pub stt: u32,
    pub name: String,
    pub unit: String,
    pub quantity: f64,
    pub price: f64,
    /// `ltsuat` as printed, e.g. `8%`, `KCT`.
    pub tax_rate: String,
    pub amount: f64,
    pub tax: f64,
    pub discount: f64,
    /// 1 hàng hóa, 2 khuyến mại, 3 chiết khấu, 4 ghi chú.
    pub kind: u32,
}

#[derive(Clone)]
pub struct TaxGroup {
    pub rate: String,
    pub amount: f64,
    pub tax: f64,
}

impl DetailItem {
    /// `Hàng hóa, dịch vụ` unless the line is a promotion, discount or note.
    pub fn kind_label(&self) -> &'static str {
        match self.kind {
            2 => "Khuyến mại",
            3 => "Chiết khấu",
            4 => "Ghi chú",
            _ => "Hàng hóa, dịch vụ",
        }
    }
}

impl InvoiceDetail {
    /// `None` when the body is not an invoice detail: the endpoint answers a
    /// refusal as `{message}`, and that must not be shown as a blank invoice.
    pub fn from_json(data: &str) -> Option<Self> {
        let json: Value = serde_json::from_str(data).ok()?;
        let object = json.as_object()?;
        if object.get("hdhhdvu").is_none()
            && object.get("shdon").is_none()
            && object.get("nbmst").is_none()
        {
            return None;
        }

        let items: Vec<DetailItem> = object
            .get("hdhhdvu")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .enumerate()
                    .map(|(index, row)| item(row, index))
                    .collect()
            })
            .unwrap_or_default();

        let tax_groups = object
            .get("thttltsuat")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .map(|row| TaxGroup {
                        rate: text(row.get("tsuat")),
                        amount: number(row.get("thtien")),
                        tax: number(row.get("tthue")),
                    })
                    .collect()
            })
            .unwrap_or_default();

        let before_tax = object
            .get("tgtcthue")
            .map(|value| number(Some(value)))
            .filter(|value| *value != 0.0)
            .unwrap_or_else(|| items.iter().map(|item| item.amount).sum());

        Some(Self {
            number: {
                let printed = text(object.get("shdonText"));
                if printed.is_empty() {
                    text(object.get("shdon"))
                } else {
                    printed
                }
            },
            symbol: text(object.get("khhdon")),
            issued_on: date(&text(object.get("tdlap"))),
            form: text(object.get("thdon")),
            payment: payment(&text(object.get("htttoan"))),
            currency: {
                let currency = text(object.get("dvtte"));
                if currency.is_empty() {
                    "VND".into()
                } else {
                    currency
                }
            },
            seller: Party {
                name: text(object.get("nbten")),
                tax_code: text(object.get("nbmst")),
                address: text(object.get("nbdchi")),
                person: String::new(),
            },
            buyer: Party {
                name: text(object.get("nmten")),
                tax_code: text(object.get("nmmst")),
                address: text(object.get("nmdchi")),
                person: text(object.get("nmtnmua")),
            },
            items,
            tax_groups,
            before_tax,
            tax: number(object.get("tgtthue")),
            total: number(object.get("tgtttbso")),
            total_words: text(object.get("tgtttbchu")),
            signed_by: signer(&text(object.get("nbcks"))),
            signed_at: signed_at(&text(object.get("nky"))),
        })
    }

    /// Money as the invoice prints it: whole đồng with dot thousands.
    pub fn money(amount: f64) -> String {
        format_vnd(amount.round().max(0.0) as u64)
    }

    /// The printable rendition — what the tax authority calls "bản thể hiện".
    ///
    /// A faithful *data* rendition: the parties, the lines, the figures and the
    /// signature are the invoice's, the layout is ours. Written beside the
    /// original and opened in the browser, so the app never renders it itself.
    pub fn to_html(&self) -> String {
        let mut html = String::new();
        html.push_str(
            "<!doctype html><html lang=\"vi\"><head><meta charset=\"utf-8\">\
<title>Hóa đơn ",
        );
        html.push_str(&escape(&self.symbol));
        html.push(' ');
        html.push_str(&escape(&self.number));
        html.push_str(
            "</title><style>\
body{font-family:\"Times New Roman\",Times,serif;font-size:13px;color:#111;margin:0;padding:24px}\
.sheet{max-width:800px;margin:0 auto}\
h1{font-size:17px;text-align:center;margin:0 0 2px}\
.sub{text-align:center;color:#444;margin:0 0 12px}\
.parties{display:flex;gap:24px;margin:12px 0;padding-bottom:8px;border-bottom:1px solid #bbb}\
.parties>div{flex:1}\
.label{color:#555;font-size:11px;text-transform:uppercase;letter-spacing:.04em}\
table{width:100%;border-collapse:collapse;margin:10px 0}\
th,td{border:1px solid #999;padding:4px 6px;vertical-align:top}\
th{background:#f2f2f2;font-weight:600;text-align:left}\
.r{text-align:right}.c{text-align:center}\
.totals{margin-left:auto;width:60%}.totals td{border:none;padding:2px 6px}\
.totals .k{color:#555}.totals .v{text-align:right;font-weight:600}\
.words{margin-top:8px;font-style:italic}\
.sign{margin-top:24px;color:#555;font-size:11px}\
@media print{body{padding:0}}\
</style></head><body><div class=\"sheet\">",
        );
        html.push_str(&format!("<h1>{}</h1>", escape(&self.form)));
        html.push_str(&format!(
            "<p class=\"sub\">Số {} · Ký hiệu {} · Ngày {}</p>",
            escape(&self.number),
            escape(&self.symbol),
            self.issued_on
                .map(|date| date.format("%d/%m/%Y").to_string())
                .unwrap_or_default(),
        ));

        html.push_str("<div class=\"parties\">");
        for (label, party) in [("Người bán", &self.seller), ("Người mua", &self.buyer)] {
            html.push_str("<div>");
            html.push_str(&format!("<div class=\"label\">{label}</div>"));
            html.push_str(&format!("<div><b>{}</b></div>", escape(&party.name)));
            if !party.tax_code.is_empty() {
                html.push_str(&format!("<div>MST {}</div>", escape(&party.tax_code)));
            }
            if !party.address.is_empty() {
                html.push_str(&format!("<div>{}</div>", escape(&party.address)));
            }
            if !party.person.is_empty() {
                html.push_str(&format!("<div>{}</div>", escape(&party.person)));
            }
            html.push_str("</div>");
        }
        html.push_str("</div>");

        html.push_str(
            "<table><thead><tr><th class=\"c\">STT</th><th>Tên hàng hóa, dịch vụ</th>\
<th>ĐVT</th><th class=\"r\">Số lượng</th><th class=\"r\">Đơn giá</th>\
<th class=\"r\">Thuế suất</th><th class=\"r\">Thành tiền</th></tr></thead><tbody>",
        );
        for item in &self.items {
            html.push_str(&format!(
                "<tr><td class=\"c\">{}</td><td>{}</td><td>{}</td>\
<td class=\"r\">{}</td><td class=\"r\">{}</td><td class=\"r\">{}</td>\
<td class=\"r\">{}</td></tr>",
                item.stt,
                escape(&item.name),
                escape(&item.unit),
                Self::quantity(item.quantity),
                Self::money(item.price),
                escape(&item.tax_rate),
                Self::money(item.amount),
            ));
        }
        html.push_str("</tbody></table>");

        html.push_str("<table class=\"totals\"><tbody>");
        html.push_str(&format!(
            "<tr><td class=\"k\">Cộng tiền hàng</td><td class=\"v\">{}</td></tr>",
            Self::money(self.before_tax)
        ));
        for group in &self.tax_groups {
            html.push_str(&format!(
                "<tr><td class=\"k\">Thuế GTGT {}</td><td class=\"v\">{}</td></tr>",
                escape(&group.rate),
                Self::money(group.tax)
            ));
        }
        html.push_str(&format!(
            "<tr><td class=\"k\">Tổng thanh toán</td><td class=\"v\">{}</td></tr>",
            Self::money(self.total)
        ));
        html.push_str("</tbody></table>");

        if !self.total_words.is_empty() {
            html.push_str(&format!(
                "<div class=\"words\">Bằng chữ: {}</div>",
                escape(&self.total_words)
            ));
        }
        if self.signed_by.is_some() || self.signed_at.is_some() {
            html.push_str("<div class=\"sign\">");
            if let Some(name) = &self.signed_by {
                html.push_str(&format!("<div>Ký bởi: {}</div>", escape(name)));
            }
            if let Some(at) = &self.signed_at {
                html.push_str(&format!("<div>Ký ngày: {}</div>", escape(at)));
            }
            html.push_str("</div>");
        }
        html.push_str(
            "<div class=\"sign\">Bản thể hiện tạo từ dữ liệu chi tiết đã lưu; \
bản gốc có chữ ký số là tệp XML đi kèm.</div>",
        );
        html.push_str("</div></body></html>");
        html
    }

    /// `1` for whole quantities, `1,5` otherwise — never `1.0000000001`.
    pub fn quantity(value: f64) -> String {
        if (value.fract()).abs() < f64::EPSILON {
            format!("{}", value as i64)
        } else {
            format!("{value:.2}")
                .trim_end_matches('0')
                .trim_end_matches('.')
                .replace('.', ",")
        }
    }
}

/// The names and addresses are the invoice's own text, so they are escaped
/// rather than trusted: this file is opened by a browser.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn item(row: &Value, index: usize) -> DetailItem {
    let stt = row
        .get("stt")
        .map(|value| number(Some(value)) as u32)
        .unwrap_or(0);
    DetailItem {
        stt: if stt == 0 { index as u32 + 1 } else { stt },
        name: text(row.get("ten")),
        unit: text(row.get("dvtinh")),
        quantity: number(row.get("sluong")),
        price: number(row.get("dgia")),
        tax_rate: rate(row),
        amount: number(row.get("thtien")),
        tax: number(row.get("tthue")),
        discount: number(row.get("stckhau")),
        kind: row
            .get("tchat")
            .map(|value| number(Some(value)) as u32)
            .unwrap_or(1),
    }
}

/// `ltsuat` is printed as the invoice prints it (`8%`, `KCT`); `tsuat` is the
/// same rate as a fraction, used only when the label is missing.
fn rate(row: &Value) -> String {
    let label = text(row.get("ltsuat"));
    if !label.is_empty() {
        return label;
    }
    let fraction = number(row.get("tsuat"));
    if fraction > 0.0 {
        format!("{}%", InvoiceDetail::quantity(fraction * 100.0))
    } else {
        String::new()
    }
}

fn text(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(value)) => value.trim().to_string(),
        Some(Value::Number(value)) => value.to_string(),
        _ => String::new(),
    }
}

fn number(value: Option<&Value>) -> f64 {
    match value {
        Some(Value::Number(value)) => value.as_f64().unwrap_or(0.0),
        Some(Value::String(value)) => value.replace(',', ".").trim().parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

/// `htttoan` is a printed method (`TM/CK`) on some rows and a bare code (`9`)
/// on others. A number is dropped rather than shown as if it meant something.
fn payment(value: &str) -> String {
    if value.chars().all(|c| c.is_ascii_digit()) {
        String::new()
    } else {
        value.to_string()
    }
}

/// The signature names the signer as a certificate subject
/// (`{"Subject":"... CN=CÔNG TY ..., ..."}`), so only the CN is worth showing.
fn signer(value: &str) -> Option<String> {
    if value.is_empty() {
        return None;
    }
    let Some(start) = value.find("CN=") else {
        return Some(value.to_string());
    };
    let rest = &value[start + 3..];
    let end = rest.find([',', '"']).unwrap_or(rest.len());
    let name = rest[..end].trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// The signing stamp is UTC too, and it is a date *and* a time.
fn signed_at(value: &str) -> Option<String> {
    let stamp = chrono::DateTime::parse_from_rfc3339(value).ok()?;
    Some(
        (stamp.naive_utc() + TimeDelta::hours(VN_OFFSET_HOURS))
            .format("%d/%m/%Y %H:%M")
            .to_string(),
    )
}

fn date(value: &str) -> Option<NaiveDate> {
    let stamp = chrono::DateTime::parse_from_rfc3339(value).ok()?;
    Some((stamp.naive_utc() + TimeDelta::hours(VN_OFFSET_HOURS)).date())
}

#[cfg(test)]
mod tests {
    use super::InvoiceDetail;

    /// The shape the portal answers `query/invoices/detail` with, trimmed to the
    /// fields the view reads.
    const DETAIL: &str = r#"{
        "nbmst": "0106180909",
        "nbten": "CÔNG TY TNHH TƯ VẤN THUẾ LONG VIỆT",
        "nbdchi": "Số 1, Hà Nội",
        "nmmst": "2803238388",
        "nmten": "CÔNG TY TNHH BANANA SOFTWARE",
        "nmdchi": "Số 2, Thanh Hóa",
        "nmtnmua": "Nguyễn Văn A",
        "shdon": 783,
        "shdonText": "00000783",
        "khhdon": "C26TLV",
        "tdlap": "2026-08-13T17:00:00Z",
        "thdon": "Hóa đơn giá trị gia tăng",
        "htttoan": 9,
        "dvtte": "VND",
        "tgtcthue": 1111111,
        "tgtthue": 88889,
        "tgtttbso": 1200000,
        "tgtttbchu": "Một triệu hai trăm nghìn đồng chẵn.",
        "nbcks": "{\"Subject\":\"OID.0.9.2342.19200300.100.1.1=MST:0106180909, CN=CÔNG TY TNHH TƯ VẤN THUẾ LONG VIỆT, O=ACB\"}",
        "nky": "2026-08-14T05:39:45Z",
        "hdhhdvu": [
            {"stt": 1, "ten": "Phí tư vấn", "dvtinh": "Gói", "sluong": 1,
             "dgia": 1111111, "ltsuat": "8%", "thtien": 1111111, "tthue": 88889, "tchat": 1},
            {"stt": 2, "ten": "Khuyến mại", "sluong": 1.5, "dgia": 0, "tsuat": 0.1,
             "thtien": 0, "tchat": 2}
        ],
        "thttltsuat": [{"tsuat": "8%", "thtien": 1111111, "tthue": 88889}]
    }"#;

    #[test]
    fn the_detail_carries_both_parties_the_items_and_the_totals() {
        let detail = InvoiceDetail::from_json(DETAIL).expect("an invoice detail");
        assert_eq!(
            detail.number, "00000783",
            "the printed number keeps its zeros"
        );
        assert_eq!(detail.symbol, "C26TLV");
        assert_eq!(detail.seller.tax_code, "0106180909");
        assert_eq!(detail.buyer.person, "Nguyễn Văn A");
        // 17:00Z is midnight of the next day in Vietnam.
        assert_eq!(detail.issued_on.unwrap().to_string(), "2026-08-14");
        assert_eq!(detail.items.len(), 2);
        assert_eq!(
            detail.items[1].tax_rate, "10%",
            "a fraction prints as a rate"
        );
        assert_eq!(detail.items[1].kind_label(), "Khuyến mại");
        assert_eq!(InvoiceDetail::money(detail.total), "1.200.000");
        assert_eq!(InvoiceDetail::quantity(detail.items[1].quantity), "1,5");
        assert_eq!(detail.total_words, "Một triệu hai trăm nghìn đồng chẵn.");
        // A bare payment code is dropped; the signer is the CN, not the raw DN.
        assert_eq!(detail.payment, "");
        assert_eq!(
            detail.signed_by.as_deref(),
            Some("CÔNG TY TNHH TƯ VẤN THUẾ LONG VIỆT")
        );
        assert_eq!(detail.signed_at.as_deref(), Some("14/08/2026 12:39"));
        assert_eq!(detail.tax_groups.len(), 1);
    }

    #[test]
    fn the_rendition_carries_the_figures_and_escapes_its_text() {
        let mut detail = InvoiceDetail::from_json(DETAIL).expect("an invoice detail");
        detail.buyer.name = "<script>alert(1)</script>".into();
        let html = detail.to_html();
        assert!(html.contains("C26TLV"));
        assert!(html.contains("Phí tư vấn"));
        assert!(html.contains("1.200.000"), "the total is printed");
        assert!(html.contains("Một triệu hai trăm nghìn đồng chẵn."));
        assert!(!html.contains("<script>"), "the buyer's text is escaped");
        assert!(html.contains("&lt;script&gt;"));
    }

    #[test]
    fn a_refusal_or_a_broken_body_is_not_an_invoice() {
        assert!(InvoiceDetail::from_json(r#"{"message":"Không tồn tại"}"#).is_none());
        assert!(InvoiceDetail::from_json("not json").is_none());
    }
}
