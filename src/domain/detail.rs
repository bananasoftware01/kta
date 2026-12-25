//! One invoice's detail, as the detail view shows it: who sold, who bought, the
//! line items, the totals and the signature.
//!
//! Parsed from the JSON the portal's detail endpoint answers with, which carries
//! the same facts as the original XML (and the amount in words, which the XML
//! does not). That makes the view work offline for every invoice already read,
//! and it is the same shape `generateHtmlFromDetail` in the old app renders, so
//! an official HTML rendition can be built from this later.

use chrono::{NaiveDate, TimeDelta};
use serde_json::{Map, Value};

use super::invoice::{RelatedInvoice, format_vnd};

/// Vietnam is UTC+7 and the portal stamps `tdlap` as UTC midnight, so a date
/// read straight off the stamp can be a day early.
const VN_OFFSET_HOURS: i64 = 7;

/// Where this invoice's detail came from. The detail view says so, because the
/// same invoice can arrive from the portal or from a file the user opened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InvoiceSource {
    /// Fetched from hoadondientu.
    #[default]
    Portal,
    /// Read from an XML file the user picked.
    File,
}

impl InvoiceSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Portal => "Cổng thuế",
            Self::File => "Tệp XML",
        }
    }
}

#[derive(Clone)]
pub struct InvoiceDetail {
    pub number: String,
    /// Which door this record came in through: the portal, or a file.
    pub source: InvoiceSource,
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
    /// The rest of what the old app's spreadsheet read off the same JSON, kept so
    /// an export of this invoice matches the one the old app wrote.
    pub export: DetailExport,
}

/// The invoice facts only the export needs.
///
/// Money is `Option` because the old app wrote the invoice's own figure and left
/// the cell empty when the invoice carried none — a zero would be a claim the
/// invoice does not make.
#[derive(Clone, Default)]
pub struct DetailExport {
    /// `tgia`.
    pub exchange_rate: f64,
    /// `tgtcthue`, `tgtthue`, `tgtttbso` as stored: the export writes the
    /// invoice's own figures, not sums it worked out for itself.
    pub before_tax: Option<f64>,
    pub tax: Option<f64>,
    pub total: Option<f64>,
    /// `tgtphi`.
    pub fee: Option<f64>,
    /// `ttcktmai`, the invoice's own discount total (not the sum of its lines).
    pub discount_total: Option<f64>,
    /// `ttxly` as the old app printed it (`Đã cấp mã hóa đơn`).
    pub check_result: String,
    /// `nmcmnd`: the buyer's ID when the buyer is not a company.
    pub buyer_ident: String,
    /// The seller's name and both addresses exactly as stored, spaces and all:
    /// the export is the invoice's own text, not a tidied version of it.
    pub seller_name: String,
    pub seller_address: String,
    pub buyer_address: String,
    /// `dvtte` as stored, empty when the invoice has none.
    pub currency: String,
    pub branch_name: String,
    pub branch_address: String,
    pub branch_tax_code: String,
    /// The invoice this one replaces or adjusts.
    pub related: RelatedInvoice,
    /// `thtttoan`, else the payment method name for `htttoan`.
    pub payment: String,
    /// `SoPhuongTien` from the invoice's extra fields.
    pub license_plate: String,
    /// Root `ttkhac` as one line, with the amount fields dropped.
    pub other: String,
    /// Explicit lookup URL found on the record, when it carries one.
    pub lookup_url: String,
    /// Lookup code from explicit fields / `mhdon`, like the old app's
    /// `Mã tra cứu` column.
    pub lookup_code: String,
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
    /// `mhhdvu`.
    pub code: String,
    pub unit: String,
    pub quantity: f64,
    /// The line printed no `sluong`: the export leaves the cell empty rather
    /// than claiming a quantity of zero.
    pub quantity_absent: bool,
    pub price: f64,
    /// `ltsuat` as printed, e.g. `8%`, `KCT`.
    pub tax_rate: String,
    /// `tsuat`: the same rate as a fraction, which some lines carry instead.
    pub rate: f64,
    pub amount: f64,
    pub tax: f64,
    pub discount: f64,
    /// 1 hàng hóa, 2 khuyến mại, 3 chiết khấu, 4 ghi chú, 5 hàng hoá đặc trưng,
    /// 99 tổng tiền phí; 0 when the line does not say.
    pub kind: u32,
    /// `ttkhac` on one line (`SortOrder: 1, UnitPrice: 1111111`).
    pub other: String,
    /// `tthhdtrung` on one line (vehicle, transport, e-commerce details).
    pub kind_of_goods: String,
    /// The `GChu` note from `ttkhac`, printed after the name.
    pub note: String,
}

#[derive(Clone)]
pub struct TaxGroup {
    pub rate: String,
    pub amount: f64,
    pub tax: f64,
}

impl DetailItem {
    /// `Tính chất`, as the old app printed it; empty when the line does not say.
    pub fn kind_label(&self) -> &'static str {
        match self.kind {
            1 => "Hàng hóa, dịch vụ",
            2 => "Khuyến mại",
            3 => "Chiết khấu thương mại",
            4 => "Ghi chú, diễn giải",
            5 => "Hàng hoá đặc trưng",
            99 => "Tổng tiền phí",
            _ => "",
        }
    }

    /// The rate as the invoice prints it, derived from `tsuat` when the line has
    /// no printed rate.
    pub fn tax_label(&self) -> String {
        if !self.tax_rate.is_empty() {
            return self.tax_rate.clone();
        }
        let rate = self.rate();
        if rate > 0.0 {
            format!("{}%", (rate * 100.0).round())
        } else {
            String::new()
        }
    }

    /// The rate as a fraction (`0.08`), 0 when the line has none.
    pub fn rate(&self) -> f64 {
        if self.rate > 0.0 {
            self.rate
        } else {
            parse_tax_rate(&self.tax_rate)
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

        let raw_items: Vec<TaxRaw> = object
            .get("hdhhdvu")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .enumerate()
                    .map(|(index, row)| item(row, index))
                    .collect()
            })
            .unwrap_or_default();

        let tax_groups: Vec<TaxGroup> = object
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

        let mut items: Vec<DetailItem> = raw_items.iter().map(|row| row.item.clone()).collect();
        apply_item_taxes(
            &mut items,
            &raw_items,
            &tax_groups,
            optional_number(object.get("tgtthue")),
            number(object.get("tgtcthue")),
        );

        let before_tax = object
            .get("tgtcthue")
            .map(|value| number(Some(value)))
            .filter(|value| *value != 0.0)
            .unwrap_or_else(|| items.iter().map(|item| item.amount).sum());

        Some(Self {
            source: if text(object.get("source")).eq_ignore_ascii_case("file") {
                InvoiceSource::File
            } else {
                InvoiceSource::Portal
            },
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
                name: buyer_name(object),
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
            export: DetailExport {
                exchange_rate: number(object.get("tgia")),
                before_tax: optional_number(object.get("tgtcthue")),
                tax: optional_number(object.get("tgtthue")),
                total: optional_number(object.get("tgtttbso")),
                fee: optional_number(object.get("tgtphi")),
                discount_total: optional_number(object.get("ttcktmai")),
                check_result: check_result(&text(object.get("ttxly"))),
                buyer_ident: text(object.get("nmcmnd")),
                seller_name: raw(object.get("nbten")),
                seller_address: raw(object.get("nbdchi")),
                buyer_address: raw(object.get("nmdchi")),
                currency: text(object.get("dvtte")),
                branch_name: branch(object).0,
                branch_address: branch(object).1,
                branch_tax_code: branch(object).2,
                related: RelatedInvoice::from_object(object),
                payment: payment_method(object),
                license_plate: license_plate(object),
                other: other_info(object.get("ttkhac")),
                lookup_url: lookup_url(object),
                lookup_code: lookup_code(object),
            },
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
        // The paper's own colours, not the app's: this is what prints, and it
        // mirrors the rendition the GDT template draws (the hddt project's
        // `xml-to-html.ts`): white sheet, black ink, a gold rule, Times New Roman.
        html.push_str(
            "</title><style>\
body{font-family:\"Times New Roman\",Times,serif;font-size:13px;color:#111;margin:0;padding:24px;background:#f4f1ee}\
.sheet{max-width:794px;margin:0 auto;background:#fff;border:2px solid #915715;padding:24px}\
h1{font-size:17px;text-align:center;margin:0 0 2px;text-transform:uppercase}\
.sub{text-align:center;color:#111;margin:0 0 12px}\
.parties{display:flex;gap:24px;margin:12px 0;padding-bottom:8px;border-bottom:1px solid #bbb}\
.parties>div{flex:1}\
.label{font-weight:600;font-size:13px}\
table{width:100%;border-collapse:collapse;margin:10px 0}\
th,td{border:1px solid #333;padding:4px 6px;vertical-align:top}\
th{font-weight:600;text-align:center}\
.r{text-align:right}.c{text-align:center}\
.totals{margin-left:auto;width:60%}.totals td{border:none;padding:2px 6px}\
.totals .k{color:#111}.totals .v{text-align:right}\
.words{margin-top:8px;font-style:italic}\
.sign{margin-top:24px;color:#111;font-size:11px}\
@media print{body{padding:0;background:#fff}.sheet{border:2px solid #915715}}\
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
                escape(&item.tax_label()),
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

/// One line before its tax is worked out: the portal leaves `tthue` empty and
/// the old app computed it from the rate, then balanced the result against the
/// invoice's own tax summary.
struct TaxRaw {
    item: DetailItem,
    /// `tthue` as stored; `None` when the line has none.
    given: Option<f64>,
    /// `tsuat` as a fraction, 0 when the line has none.
    rate: f64,
    /// The tax taken from `ttkhac` (`Tiền thuế`, `VATAmount`, ...).
    from_other: Option<f64>,
}

fn item(row: &Value, index: usize) -> TaxRaw {
    let stt = row
        .get("stt")
        .map(|value| number(Some(value)) as u32)
        .unwrap_or(0);
    let note = row
        .get("ttkhac")
        .and_then(Value::as_array)
        .and_then(|rows| {
            rows.iter()
                .find(|row| text(row.get("ttruong")) == "GChu")
                .map(|row| text(row.get("dlieu")))
        })
        .unwrap_or_default();
    TaxRaw {
        item: DetailItem {
            stt: if stt == 0 { index as u32 + 1 } else { stt },
            name: text(row.get("ten")),
            code: text(row.get("mhhdvu")),
            unit: text(row.get("dvtinh")),
            quantity: number(row.get("sluong")),
            quantity_absent: optional_number(row.get("sluong")).is_none(),
            price: number(row.get("dgia")),
            tax_rate: text(row.get("ltsuat")),
            rate: number(row.get("tsuat")),
            amount: number(row.get("thtien")),
            tax: 0.0,
            discount: number(row.get("stckhau")),
            kind: row
                .get("tchat")
                .map(|value| number(Some(value)) as u32)
                .unwrap_or(0),
            other: other_info(row.get("ttkhac")),
            kind_of_goods: transport_info(row.get("tthhdtrung")),
            note,
        },
        given: optional_number(row.get("tthue")),
        rate: number(row.get("tsuat")),
        from_other: row
            .get("ttkhac")
            .and_then(Value::as_array)
            .and_then(|rows| {
                rows.iter()
                    .find(|row| {
                        [
                            "Tiền thuế",
                            "VATAmount",
                            "TThue",
                            "TongTien_Thue",
                            "Tiền thuế dòng (Tiền thuế GTGT)",
                        ]
                        .contains(&text(row.get("ttruong")).as_str())
                    })
                    .and_then(|row| optional_number(row.get("dlieu")))
            }),
    }
}

/// The tax each line carries: the invoice's own figure when it has one, else the
/// rate applied to the line, then moved by a đồng or two so the lines add up to
/// the invoice's tax summary.
fn apply_item_taxes(
    items: &mut [DetailItem],
    raw: &[TaxRaw],
    groups: &[TaxGroup],
    // The invoice's own tax; `None` when it states none, and then the lines are
    // left as they are.
    invoice_tax: Option<f64>,
    invoice_before_tax: f64,
) {
    for (item, raw) in items.iter_mut().zip(raw) {
        if let Some(given) = raw.given {
            item.tax = given;
            continue;
        }
        let mut rate = if raw.rate > 0.0 {
            raw.rate
        } else {
            parse_tax_rate(&item.tax_rate)
        };
        let mut calculated_khac = false;
        if rate <= 0.0 && is_other_rate(&item.tax_rate) {
            let khac = khac_rate(&item.tax_rate, groups).unwrap_or_else(|| match invoice_tax {
                Some(tax) if invoice_before_tax > 0.0 => tax / invoice_before_tax,
                _ => 0.0,
            });
            if khac > 0.0 {
                rate = khac;
                calculated_khac = true;
            };
        }
        let from_other = raw.from_other.unwrap_or(0.0);
        let product = item.amount * rate;
        item.tax = if from_other != 0.0 {
            from_other
        } else if calculated_khac {
            product.round()
        } else {
            product.floor()
        };
    }

    // Balancing only makes sense when both sides describe the same set of rates.
    let nonzero_tax_groups: Vec<&TaxGroup> =
        groups.iter().filter(|group| group.tax != 0.0).collect();
    let item_groups: Vec<(String, Vec<usize>)> = group_indexes(items);
    let nonzero_item_groups: Vec<&(String, Vec<usize>)> = item_groups
        .iter()
        .filter(|(_, rows)| {
            rows.iter().any(|index| raw[*index].rate > 0.0)
                || rows
                    .iter()
                    .map(|index| items[*index].tax)
                    .sum::<f64>()
                    .abs()
                    > 0.0
        })
        .collect();
    let overlaps = |left: &str, right: &str| {
        left == right || (left.starts_with("KHAC") && right.starts_with("KHAC"))
    };
    let tax_groups_covered = !nonzero_tax_groups.is_empty()
        && nonzero_tax_groups.iter().all(|group| {
            let key = rate_key(&group.rate);
            item_groups
                .iter()
                .any(|(item_key, _)| overlaps(&key, item_key))
        });
    let item_groups_covered = !nonzero_item_groups.is_empty()
        && nonzero_item_groups.iter().all(|(item_key, _)| {
            nonzero_tax_groups
                .iter()
                .any(|group| overlaps(&rate_key(&group.rate), item_key))
        });

    let mut balanced = false;
    if tax_groups_covered && item_groups_covered {
        for group in groups {
            let key = rate_key(&group.rate);
            let rows = item_groups
                .iter()
                .find(|(item_key, _)| overlaps(&key, item_key))
                .map(|(_, rows)| rows);
            let Some(rows) = rows else { continue };
            if rows.is_empty() {
                continue;
            }
            balanced = true;
            let total: f64 = rows.iter().map(|index| items[*index].tax).sum();
            if total != group.tax {
                let last = rows[rows.len() - 1];
                items[last].tax += group.tax - total;
            }
        }
    }

    // Nothing matched the summary, so the invoice's own total wins on the last line.
    if let (false, Some(invoice_tax), false) = (balanced, invoice_tax, items.is_empty()) {
        let total: f64 = items.iter().map(|item| item.tax).sum();
        if total != invoice_tax {
            let last = items.len() - 1;
            items[last].tax += invoice_tax - total;
        }
    }
}

fn group_indexes(items: &[DetailItem]) -> Vec<(String, Vec<usize>)> {
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for (index, item) in items.iter().enumerate() {
        let key = rate_key(&item.tax_rate);
        match groups.iter_mut().find(|(other, _)| *other == key) {
            Some((_, rows)) => rows.push(index),
            None => groups.push((key, vec![index])),
        }
    }
    groups
}

/// `KHAC`, `KHAC: 5%` — a rate the invoice itself does not print.
fn is_other_rate(label: &str) -> bool {
    let key = rate_key(label);
    !key.is_empty() && (key == "KHAC" || key.starts_with("KHAC:"))
}

/// The rate implied by the invoice's own tax summary for an unprintable label.
fn khac_rate(label: &str, groups: &[TaxGroup]) -> Option<f64> {
    let key = rate_key(label);
    let group = groups.iter().find(|group| {
        let other = rate_key(&group.rate);
        other == key || (key.starts_with("KHAC") && other.starts_with("KHAC"))
    })?;
    (group.amount > 0.0).then(|| group.tax / group.amount)
}

/// `8%` and `8 %` are the same rate when grouping and matching.
fn rate_key(rate: &str) -> String {
    rate.trim()
        .to_uppercase()
        .chars()
        .filter(|character| character.is_alphanumeric() || "%.:-".contains(*character))
        .collect()
}

/// `TSuat`/`LTSuat` as a fraction: `8%` → `0.08`, `KCT` → `0`.
pub fn parse_tax_rate(text: &str) -> f64 {
    let lower = text.trim().to_lowercase();
    if ["kct", "kknt", "ktt", "khong"].contains(&lower.as_str())
        || lower.contains("không chịu thuế")
        || lower.contains("không tính thuế")
        || lower.contains("không kê khai")
    {
        return 0.0;
    }
    let characters: Vec<char> = lower.chars().collect();
    let mut index = 0;
    while index < characters.len() {
        if !characters[index].is_ascii_digit() {
            index += 1;
            continue;
        }
        let start = index;
        while index < characters.len() && characters[index].is_ascii_digit() {
            index += 1;
        }
        let mut number: String = characters[start..index].iter().collect();
        if index + 1 < characters.len()
            && (characters[index] == '.' || characters[index] == ',')
            && characters[index + 1].is_ascii_digit()
        {
            index += 1;
            let fraction = index;
            while index < characters.len() && characters[index].is_ascii_digit() {
                index += 1;
            }
            number.push('.');
            number.extend(characters[fraction..index].iter());
        }
        let value: f64 = number.parse().unwrap_or(0.0);
        if characters[index.min(characters.len() - 1)] == '%' {
            return value / 100.0;
        }
        return if value > 1.0 { value / 100.0 } else { value };
    }
    0.0
}

/// The buyer's name: `nmten`, else the individual (`nmtnmua`), else whatever the
/// invoice's own extra fields call them.
fn buyer_name(object: &Map<String, Value>) -> String {
    let named = text(object.get("nmten"));
    if !named.is_empty() {
        return named;
    }
    let person = text(object.get("nmtnmua"));
    if !person.is_empty() {
        return person;
    }
    let fields = ["nmttkhac", "ttkhac"];
    for field in fields {
        let found = object
            .get(field)
            .and_then(Value::as_array)
            .and_then(|rows| {
                rows.iter()
                    .find(|row| {
                        [
                            "hotennguoimua",
                            "tennmhang",
                            "hvtnmhang",
                            "nguoimuahang",
                            "buyername",
                            "customername",
                            "tenkhachhang",
                            "tenkh",
                        ]
                        .contains(&text(row.get("ttruong")).to_lowercase().as_str())
                    })
                    .map(|row| text(row.get("dlieu")))
            });
        if let Some(name) = found.filter(|name| !name.is_empty()) {
            return name;
        }
    }
    String::new()
}

/// `ttxly` as the old app printed it: the portal's codes are not readable.
fn check_result(value: &str) -> String {
    match value {
        "0" => "Tổng cục Thuế đã nhận",
        "1" => "Đang tiến hành kiểm tra điều kiện cấp mã",
        "2" => "CQT từ chối hóa đơn theo từng lần phát sinh",
        "3" => "Hóa đơn đủ điều kiện cấp mã",
        "4" => "Hóa đơn không đủ điều kiện cấp mã",
        "5" => "Đã cấp mã hóa đơn",
        "6" => "Tổng cục thuế đã nhận không mã",
        "7" => "Đã kiểm tra định kỳ HĐĐT không có mã",
        "8" => "Tổng cục thuế đã nhận hóa đơn có mã khởi tạo từ máy tính tiền",
        other => other,
    }
    .to_string()
}

/// `Tên chi nhánh`, `Địa chỉ chi nhánh`, `MST chi nhánh` as the invoice's own
/// extra fields name them.
fn branch(object: &Map<String, Value>) -> (String, String, String) {
    let mut pairs: Vec<(String, String)> = Vec::new();
    for field in ["nbttkhac", "ttkhac", "cttkhac", "nmttkhac", "ttttkhac"] {
        for row in object
            .get(field)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let key = text(row.get("ttruong"));
            if !key.is_empty() {
                pairs.push((branch_key(&key), text(row.get("dlieu"))));
            }
        }
    }

    let pick = |names: &[&str]| {
        pairs
            .iter()
            .find(|(key, value)| !value.is_empty() && names.contains(&key.as_str()))
            .map(|(_, value)| value.clone())
            .unwrap_or_default()
    };
    let mut name = pick(&[
        "tencn",
        "tenchinhanh",
        "tendvcn",
        "donvibanhang",
        "tenchinhanhnguoiban",
    ]);
    let mut address = pick(&[
        "diachicn",
        "diachichinhanh",
        "dchicn",
        "diachichinhanhnguoiban",
    ]);
    let mut tax_code = pick(&["mstcn", "mstchinhanh", "masothuecn", "masothuechinhanh"]);

    if address.is_empty() && !name.is_empty() {
        address = pick(&["diachi"]);
    }
    if tax_code.is_empty() {
        let candidate = pick(&["masothue"]);
        if is_branch_tax_code(&candidate) {
            tax_code = candidate;
        }
    }
    if name.is_empty() {
        let unit = pick(&["tdvi"]);
        if unit.to_lowercase().contains("chi nhánh") || unit.to_lowercase().contains("cn") {
            name = unit;
        }
    }
    let seller_tax_code = text(object.get("nbmst"));
    let seller_name = text(object.get("nbten"));
    if tax_code.is_empty()
        && is_branch_tax_code(&seller_tax_code)
        && (!name.is_empty() || seller_name.to_lowercase().contains("chi nhánh"))
    {
        tax_code = seller_tax_code;
    }
    if name.is_empty() && seller_name.to_lowercase().contains("chi nhánh") {
        name = seller_name.clone();
        if address.is_empty() {
            address = text(object.get("nbdchi"));
        }
    }
    (name, address, tax_code)
}

fn branch_key(key: &str) -> String {
    key.to_lowercase()
        .chars()
        .filter(|character| character.is_alphanumeric())
        .collect()
}

fn is_branch_tax_code(value: &str) -> bool {
    let digits: String = value
        .chars()
        .filter(|character| character.is_ascii_digit())
        .collect();
    let shape: String = value
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    digits.len() == 13 && (shape.contains('-') || shape.len() == 13)
}

/// `ttkhac` on one line, skipping the fields that only repeat the amounts.
fn other_info(value: Option<&Value>) -> String {
    let Some(rows) = value.and_then(Value::as_array) else {
        return value.map(|value| raw(Some(value))).unwrap_or_default();
    };
    let mut parts: Vec<String> = Vec::new();
    for row in rows {
        let field = raw(row.get("ttruong"));
        let content = raw(row.get("dlieu"));
        if field.is_empty() || content.is_empty() {
            continue;
        }
        let lower = field.to_lowercase();
        if ["vat", "amount", "thuế", "tổng"]
            .iter()
            .any(|word| lower.contains(word))
        {
            continue;
        }
        parts.push(format!("{field}: {content}"));
    }
    parts.join(", ")
}

/// `thtttoan`, else the payment method name for the portal's `htttoan` code.
fn payment_method(object: &Map<String, Value>) -> String {
    let printed = text(object.get("thtttoan"));
    if !printed.is_empty() {
        return printed;
    }
    let code = text(object.get("htttoan"));
    match code.as_str() {
        "1" => "Tiền mặt".to_string(),
        "2" => "Chuyển khoản".to_string(),
        "3" => "Tiền mặt/Chuyển khoản".to_string(),
        "9" => "TM/CK/Thẻ".to_string(),
        other => other.to_string(),
    }
}

/// `SoPhuongTien` from the invoice's extra fields, when the record has one.
fn license_plate(object: &Map<String, Value>) -> String {
    for field in ["nbttkhac", "ttkhac", "nmttkhac", "ttttkhac"] {
        for row in object
            .get(field)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if text(row.get("ttruong")) == "SoPhuongTien" {
                let value = text(row.get("dlieu"));
                if !value.is_empty() {
                    return value;
                }
            }
        }
    }
    String::new()
}

/// An explicit lookup URL carried by the record (`lookupUrl`,
/// `providerLookupUrl`, `providerInfo.lookup`, or an `mhdon` that is a URL).
fn lookup_url(object: &Map<String, Value>) -> String {
    for field in ["lookupUrl", "lookup_url", "providerLookupUrl", "provider_lookup_url"] {
        let value = text(object.get(field));
        if !value.is_empty() {
            return value;
        }
    }
    for field in ["providerInfo", "provider_info"] {
        if let Some(info) = object.get(field)
            && let Some(value) = info.get("lookup")
            && !text(Some(value)).is_empty()
        {
            return text(Some(value));
        }
    }
    let mhdon = text(object.get("mhdon"));
    if mhdon.to_lowercase().starts_with("http://") || mhdon.to_lowercase().starts_with("https://") {
        return mhdon;
    }
    String::new()
}

fn valid_lookup_code(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return false;
    }
    if matches!(
        trimmed.to_lowercase().as_str(),
        "null" | "undefined" | "[]" | "{}" | "\"\"" | "none" | "n/a"
    ) {
        return false;
    }
    !trimmed.to_lowercase().starts_with("http://")
        && !trimmed.to_lowercase().starts_with("https://")
}

fn clean_lookup_code(value: &str) -> String {
    let trimmed = value.trim().trim_matches('"').trim_matches('\'').trim();
    let lower = trimmed.to_lowercase();
    for prefix in [
        "mã tra cứu",
        "mã số bí mật",
        "ma tra cuu",
        "ma_tra_cuu",
        "ma_tracuu",
        "matracuu",
        "ma_so_bi_mat",
        "masobimat",
        "fkey",
        "searchkey",
    ] {
        if lower.starts_with(prefix) {
            let rest = trimmed.get(prefix.len()..).unwrap_or("");
            return rest
                .trim_start_matches(|c: char| c == ':' || c == '=' || c.is_whitespace())
                .trim()
                .to_string();
        }
    }
    trimmed.to_string()
}

fn normalized_key(value: &str) -> String {
    value
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect()
}

/// The old app's `Mã tra cứu`: explicit fields first, then the prioritized
/// extra-field keys, then the standard GDT `mhdon`.
fn lookup_code(object: &Map<String, Value>) -> String {
    for field in ["lookupCode", "lookup_code", "providerLookupInfo", "provider_lookup_info"] {
        let value = text(object.get(field));
        if valid_lookup_code(&value) {
            let code = clean_lookup_code(&value);
            if !code.is_empty() {
                return code;
            }
        }
    }

    let priority = [
        "matracuu",
        "matracuuhdon",
        "tracuu",
        "mtcuu",
        "fkey",
        "searchkey",
        "hilosearchkey",
        "manhanhdon",
        "sobaomat",
        "sbmat",
        "mabaomat",
        "masobimat",
        "invoicecode",
        "transactionid",
        "invoiceguid",
        "guid",
        "key",
    ];
    let mut items: Vec<(String, String)> = Vec::new();
    for field in ["cttkhac", "ttkhac", "ttttkhac", "nmttkhac"] {
        for row in object
            .get(field)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let key = text(row.get("ttruong"));
            let value = text(row.get("dlieu"));
            if !key.is_empty() && !value.is_empty() {
                items.push((normalized_key(&key), value));
            }
        }
    }
    for wanted in priority {
        if let Some((_, value)) = items
            .iter()
            .find(|(key, value)| key == wanted && valid_lookup_code(value))
        {
            let code = clean_lookup_code(value);
            if !code.is_empty() {
                return code;
            }
        }
    }
    if let Some((_, value)) = items
        .iter()
        .find(|(key, value)| key.contains("tracuu") && valid_lookup_code(value))
    {
        let code = clean_lookup_code(value);
        if !code.is_empty() {
            return code;
        }
    }
    let mhdon = text(object.get("mhdon"));
    if valid_lookup_code(&mhdon) {
        return clean_lookup_code(&mhdon);
    }
    String::new()
}

/// `tthhdtrung` on one line: what kind of transport the invoice is for, then the
/// plate/frame/engine numbers.
fn transport_info(value: Option<&Value>) -> String {
    let Some(rows) = value.and_then(Value::as_array) else {
        return value.map(|value| raw(Some(value))).unwrap_or_default();
    };
    let mut lines: Vec<String> = Vec::new();
    for row in rows {
        let kind = raw(row.get("lhhdtrung"));
        if !kind.is_empty() {
            let label = match kind.as_str() {
                "1" => "Xe ô tô, mô tô".to_string(),
                "2" => "Dịch vụ vận chuyển".to_string(),
                "3" => "Dịch vụ vận chuyển trên nền tảng số, TMĐT".to_string(),
                _ => kind.clone(),
            };
            if !lines.contains(&label) {
                lines.push(label);
            }
        }
        let field = raw(row.get("ttruong"));
        let content = raw(row.get("dlieu"));
        if !field.is_empty() && !content.is_empty() {
            let label = match field.as_str() {
                "BKSPTVChuyen" => "BKS phương tiện vận chuyển".to_string(),
                "SKhung" => "Số khung".to_string(),
                "SMay" => "Số máy".to_string(),
                _ => field,
            };
            lines.push(format!("{label} : {content}"));
        } else if !content.is_empty() {
            lines.push(content);
        }
    }
    lines.join("\n")
}

/// A number the invoice prints, zero-padded to the eight digits it allows.
pub fn printed_number(value: &str) -> String {
    value
        .parse::<u64>()
        .map(|number| format!("{number:08}"))
        .unwrap_or_else(|_| value.to_string())
}

fn text(value: Option<&Value>) -> String {
    raw(value).trim().to_string()
}

/// The value as stored, without tidying it.
fn raw(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(value)) => value.clone(),
        Some(Value::Number(value)) => value.to_string(),
        _ => String::new(),
    }
}

fn optional_number(value: Option<&Value>) -> Option<f64> {
    match value {
        Some(Value::Number(value)) => value.as_f64(),
        Some(Value::String(value)) => value.replace(',', ".").trim().parse().ok(),
        _ => None,
    }
}

fn number(value: Option<&Value>) -> f64 {
    optional_number(value).unwrap_or(0.0)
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
            detail.items[1].tax_label(),
            "10%",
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
