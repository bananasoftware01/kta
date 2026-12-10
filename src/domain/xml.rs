//! Reading an invoice XML the user opens by hand.
//!
//! The file is the same document the portal exports (`HDon/DLHDon/TTChung` and
//! `NDHDon`), so the app can take an invoice from a file exactly as it takes one
//! from hoadondientu — without the network. The parser turns it into the JSON
//! shape `InvoiceDetail::from_json` already reads, which is what keeps one stored
//! format for both sources: the detail view, the export and the cache in
//! `invoice_details` never need to know where an invoice came from.
//!
//! Deliberately tolerant: tag names are matched case-insensitively and without
//! their namespace, both the outer `HDon` and a bare `DLHDon` are accepted, and
//! a missing optional field is empty rather than an error. What cannot be guessed
//! (number, symbol, issue date, seller) is refused with the tag name, because a
//! half-read invoice would be worse than a rejected file.

use chrono::{NaiveDate, TimeDelta};
use quick_xml::Reader;
use quick_xml::events::Event;
use serde_json::{Map, Value, json};

/// Vietnam is UTC+7, and the detail reader expects the portal's UTC stamp.
const VN_OFFSET_HOURS: i64 = 7;

/// What one XML file says, before any of it is stored.
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedInvoice {
    pub seller_tax_code: String,
    /// Empty for a retail sale, which is normal.
    pub buyer_tax_code: String,
    pub seller_name: String,
    pub buyer_name: String,
    pub symbol: String,
    /// Mẫu số (khmshdon), `1` when the file does not say.
    pub symbol_template: String,
    pub number: String,
    pub issued_on: NaiveDate,
    /// Tổng thanh toán, in whole đồng.
    pub total_vnd: u64,
    /// The portal's detail JSON, built from the XML — the one shape the detail
    /// view and the export read.
    pub detail_json: String,
}

/// One element of the file: its local name, its text, and what is inside it.
struct Node {
    name: String,
    text: String,
    children: Vec<Node>,
}

impl Node {
    /// The first child with one of `names`, ignoring case and namespace.
    fn child(&self, names: &[&str]) -> Option<&Node> {
        self.children
            .iter()
            .find(|child| names.contains(&child.name.as_str()))
    }

    fn children_named(&self, name: &str) -> Vec<&Node> {
        self.children
            .iter()
            .filter(|child| child.name == name)
            .collect()
    }

    /// The text of the first child with one of `names`, trimmed.
    fn text_of(&self, names: &[&str]) -> String {
        self.child(names)
            .map(|child| child.text.clone())
            .unwrap_or_default()
    }
}

/// Reads one invoice XML. The error is a sentence for the user, naming what the
/// file is missing.
pub fn parse_invoice_xml(bytes: &[u8]) -> Result<ParsedInvoice, String> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_start_matches('\u{feff}');
    let root = parse_tree(text).map_err(|error| format!("Không đọc được XML: {error}"))?;

    // Both the wrapped (`HDon > DLHDon > TTChung`) and the bare form are real.
    let header = find(&root, "ttchung").ok_or("Tệp thiếu phần TTChung của hóa đơn")?;
    let body = find(&root, "ndhdon");

    let number = header.text_of(&["shdon"]);
    if number.is_empty() {
        return Err("Tệp thiếu số hóa đơn (SHDon)".into());
    }
    let symbol = header.text_of(&["khhdon"]);
    if symbol.is_empty() {
        return Err("Tệp thiếu ký hiệu hóa đơn (KHHDon)".into());
    }
    let issued_on = issue_date(&header.text_of(&["nlap"]))
        .ok_or("Tệp thiếu ngày lập hóa đơn (NLap) hoặc ngày không đọc được")?;

    // The parties sit in TTChung; some exports repeat them inside NDHDon.
    let seller = header
        .child(&["nban"])
        .or_else(|| body.and_then(|body| body.child(&["nban"])));
    let buyer = header
        .child(&["nmua"])
        .or_else(|| body.and_then(|body| body.child(&["nmua"])));
    let seller_tax_code = seller
        .map(|node| node.text_of(&["mst"]))
        .unwrap_or_default();
    if seller_tax_code.is_empty() {
        return Err("Tệp thiếu mã số thuế người bán (NBan/MST)".into());
    }
    let buyer_tax_code = buyer.map(|node| node.text_of(&["mst"])).unwrap_or_default();
    let seller_name = seller
        .map(|node| node.text_of(&["ten"]))
        .unwrap_or_default();
    let buyer_name = buyer
        .map(|node| {
            let name = node.text_of(&["ten"]);
            if name.is_empty() {
                node.text_of(&["hvtnmhang"])
            } else {
                name
            }
        })
        .unwrap_or_default();

    let totals = body.and_then(|body| find(body, "ttoan"));
    let total = totals
        .map(|node| amount(&node.text_of(&["tgtttbso"])))
        .unwrap_or(0.0);

    let mut object = Map::new();
    set(&mut object, "shdon", number.clone());
    set(&mut object, "khhdon", symbol.clone());
    set(&mut object, "khmshdon", header.text_of(&["khmshdon"]));
    set(&mut object, "thdon", header.text_of(&["thdon"]));
    set(&mut object, "htttoan", header.text_of(&["htttoan"]));
    set(&mut object, "dvtte", header.text_of(&["dvtte"]));
    set(&mut object, "tgia", header.text_of(&["tgia"]));
    set(&mut object, "nbmst", seller_tax_code.clone());
    set(&mut object, "nbten", seller_name.clone());
    if let Some(seller) = seller {
        set(&mut object, "nbdchi", seller.text_of(&["dchi"]));
    }
    set(&mut object, "nmmst", buyer_tax_code.clone());
    set(&mut object, "nmten", buyer_name.clone());
    if let Some(buyer) = buyer {
        set(&mut object, "nmdchi", buyer.text_of(&["dchi"]));
        set(&mut object, "nmtnmua", buyer.text_of(&["hvtnmhang"]));
    }
    // The reader shifts a UTC stamp to Vietnam time, so the file's own local
    // date is handed over as the UTC instant it came from.
    object.insert("tdlap".into(), Value::String(utc_stamp(issued_on)));
    if let Some(totals) = totals {
        set(&mut object, "tgtcthue", totals.text_of(&["tgtcthue"]));
        set(&mut object, "tgtthue", totals.text_of(&["tgtthue"]));
        set(&mut object, "tgtttbso", totals.text_of(&["tgtttbso"]));
        set(&mut object, "tgtttbchu", totals.text_of(&["tgtttbchu"]));
        set(&mut object, "tgtphi", totals.text_of(&["tgtphi"]));
        set(&mut object, "ttcktmai", totals.text_of(&["ttcktmai"]));
        object.insert("thttltsuat".into(), Value::Array(tax_groups(totals)));
    }
    if let Some(body) = body {
        object.insert("hdhhdvu".into(), Value::Array(items(body)));
    }
    // The one key the portal never sends: this record came from a file.
    object.insert("source".into(), Value::String("file".into()));
    set(&mut object, "nbcks", root.text_of(&["nbky"]));
    set(&mut object, "nky", root.text_of(&["nky"]));

    Ok(ParsedInvoice {
        seller_tax_code,
        buyer_tax_code,
        seller_name,
        buyer_name,
        symbol,
        symbol_template: {
            let template = header.text_of(&["khmshdon"]);
            if template.is_empty() {
                "1".into()
            } else {
                template
            }
        },
        number,
        issued_on,
        total_vnd: total.round().max(0.0) as u64,
        detail_json: Value::Object(object).to_string(),
    })
}

/// Writes one string field, skipping the empty ones so the reader falls back the
/// way it does for the portal's own answers.
fn set(map: &mut Map<String, Value>, key: &str, value: String) {
    if !value.is_empty() {
        map.insert(key.to_string(), Value::String(value));
    }
}

/// The line items, in the portal's key names.
fn items(body: &Node) -> Vec<Value> {
    let Some(list) = find(body, "dshhdvu") else {
        return Vec::new();
    };
    list.children_named("hhdvu")
        .iter()
        .map(|item| {
            let mut row = Map::new();
            set(&mut row, "stt", item.text_of(&["stt"]));
            set(&mut row, "ten", item.text_of(&["thhdvu", "ten"]));
            set(&mut row, "mhhdvu", item.text_of(&["mhhdvu"]));
            set(&mut row, "dvtinh", item.text_of(&["dvtinh"]));
            set(&mut row, "sluong", item.text_of(&["sluong"]));
            set(&mut row, "dgia", item.text_of(&["dgia"]));
            // `TSUat` is the printed rate (`8`, `8%`, `KCT`); the reader parses
            // either, so it is handed over as `ltsuat` and as a number when it is
            // one.
            let rate = item.text_of(&["tsuat"]);
            set(&mut row, "ltsuat", rate.clone());
            if let Ok(value) = rate.replace(',', ".").parse::<f64>() {
                row.insert("tsuat".into(), json!(value));
            }
            set(&mut row, "thtien", item.text_of(&["thtien"]));
            set(&mut row, "tthue", item.text_of(&["tthue"]));
            set(&mut row, "stckhau", item.text_of(&["tchietkhau"]));
            set(&mut row, "tchat", item.text_of(&["tchat"]));
            row.insert("ttkhac".into(), Value::Array(extra_info(item, "ttkhac")));
            row.insert(
                "tthhdtrung".into(),
                Value::Array(extra_info(item, "tthhdtrung")),
            );
            Value::Object(row)
        })
        .collect()
}

/// The tax groups under `TToan/THTTLTSuat`.
fn tax_groups(totals: &Node) -> Vec<Value> {
    let Some(list) = find(totals, "thttltsuat") else {
        return Vec::new();
    };
    list.children_named("ltsuat")
        .iter()
        .map(|group| {
            json!({
                "tsuat": group.text_of(&["tsuat"]),
                "thtien": group.text_of(&["thtien"]),
                "tthue": group.text_of(&["tthue"]),
            })
        })
        .collect()
}

/// `TTKhac`/`TTHHDTrung` as the `{ttruong, dlieu}` rows the reader expects.
fn extra_info(item: &Node, name: &str) -> Vec<Value> {
    let Some(block) = item.child(&[name]) else {
        return Vec::new();
    };
    block
        .children_named("ttin")
        .iter()
        .filter_map(|row| {
            let key = row.text_of(&["ttruong"]);
            if key.is_empty() {
                return None;
            }
            Some(json!({ "ttruong": key, "dlieu": row.text_of(&["dlieu"]) }))
        })
        .collect()
}

/// `2026-08-14`, or the same with a time, read as a Vietnam-local date.
fn issue_date(value: &str) -> Option<NaiveDate> {
    let value = value.trim();
    let day = value.get(..10)?;
    NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()
}

/// The UTC instant that is `issued_on` in Vietnam, in the portal's stamp shape.
fn utc_stamp(issued_on: NaiveDate) -> String {
    let midnight = issued_on.and_hms_opt(0, 0, 0).unwrap_or_default();
    (midnight - TimeDelta::hours(VN_OFFSET_HOURS))
        .format("%Y-%m-%dT%H:%M:%SZ")
        .to_string()
}

fn amount(value: &str) -> f64 {
    value
        .trim()
        .replace(['.', ' ', ','], "")
        .parse::<f64>()
        .unwrap_or_else(|_| value.trim().replace(',', ".").parse().unwrap_or(0.0))
}

/// The first node named `name` anywhere under `node`.
fn find<'a>(node: &'a Node, name: &str) -> Option<&'a Node> {
    if node.name == name {
        return Some(node);
    }
    node.children.iter().find_map(|child| find(child, name))
}

/// Builds the element tree. Text is unescaped, CDATA kept as it is, and the
/// declaration, comments and processing instructions dropped.
fn parse_tree(text: &str) -> Result<Node, String> {
    let mut reader = Reader::from_str(text);
    reader.config_mut().trim_text(true);
    let mut root = Node {
        name: String::new(),
        text: String::new(),
        children: Vec::new(),
    };
    let mut stack: Vec<Node> = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(start)) => stack.push(Node {
                name: local_name(start.name().as_ref()),
                text: String::new(),
                children: Vec::new(),
            }),
            Ok(Event::Empty(start)) => {
                let node = Node {
                    name: local_name(start.name().as_ref()),
                    text: String::new(),
                    children: Vec::new(),
                };
                match stack.last_mut() {
                    Some(parent) => parent.children.push(node),
                    None => root.children.push(node),
                }
            }
            Ok(Event::Text(value)) => {
                if let Some(current) = stack.last_mut() {
                    current
                        .text
                        .push_str(&value.xml10_content().map_err(|error| error.to_string())?);
                }
            }
            Ok(Event::CData(value)) => {
                if let Some(current) = stack.last_mut() {
                    current
                        .text
                        .push_str(&String::from_utf8_lossy(value.as_ref()));
                }
            }
            Ok(Event::End(_)) => {
                let Some(node) = stack.pop() else {
                    continue;
                };
                match stack.last_mut() {
                    Some(parent) => parent.children.push(node),
                    None => root.children.push(node),
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(error) => return Err(format!("{error}")),
        }
    }
    let first = root
        .children
        .into_iter()
        .next()
        .ok_or("Tệp không có phần tử gốc")?;
    Ok(first)
}

/// `ns:HDon` and `HDon` are the same element; matching ignores case too, because
/// the portal is not consistent about it.
fn local_name(name: &[u8]) -> String {
    let name = String::from_utf8_lossy(name);
    let name = name.rsplit(':').next().unwrap_or(&name);
    name.trim().to_lowercase()
}

/// One invoice, trimmed to the elements the parser reads. Shared by the tests
/// of the importer, which needs a file to import.
#[cfg(test)]
pub(crate) const SAMPLE_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<HDon>
  <DLHDon Id="abc">
    <TTChung>
      <PBan>2.0.0</PBan>
      <THDon>Hóa đơn giá trị gia tăng</THDon>
      <KHMSHDon>1</KHMSHDon>
      <KHHDon>C25TAA</KHHDon>
      <SHDon>00000783</SHDon>
      <NLap>2026-08-14</NLap>
      <NBan>
        <Ten>CÔNG TY BÁN</Ten>
        <MST>0101248141</MST>
        <DChi>Số 1, Hà Nội</DChi>
      </NBan>
      <NMua>
        <Ten>CÔNG TY MUA</Ten>
        <MST>0304043037</MST>
        <DChi>Số 2, Hải Phòng</DChi>
      </NMua>
      <DVTTe>VND</DVTTe>
      <TGia>1</TGia>
      <HTTToan>TM/CK</HTTToan>
    </TTChung>
    <NDHDon>
      <DSHHDVu>
        <HHDVu>
          <TChat>1</TChat>
          <STT>1</STT>
          <THHDVu>Tư vấn thuế</THHDVu>
          <MHHDVu>DV01</MHHDVu>
          <DVTinh>lần</DVTinh>
          <SLuong>2</SLuong>
          <DGia>500000</DGia>
          <TSUat>10</TSUat>
          <ThTien>1000000</ThTien>
          <TThue>100000</TThue>
        </HHDVu>
      </DSHHDVu>
      <TToan>
        <TgTCThue>1000000</TgTCThue>
        <TgTThue>100000</TgTThue>
        <TgTTTBSo>1100000</TgTTTBSo>
        <TgTTTBChu>Một triệu một trăm nghìn đồng</TgTTTBChu>
        <THTTLTSuat>
          <LTSuat>
            <TSuat>10%</TSuat>
            <ThTien>1000000</ThTien>
            <TThue>100000</TThue>
          </LTSuat>
        </THTTLTSuat>
      </TToan>
    </NDHDon>
  </DLHDon>
  <NBKy>CÔNG TY BÁN</NBKy>
  <NKy>2026-08-14T10:00:00</NKy>
</HDon>"#;

#[cfg(test)]
mod tests {
    use super::{SAMPLE_XML as XML, parse_invoice_xml};

    #[test]
    fn one_invoice_xml_reads_into_the_shape_the_detail_view_uses() {
        let parsed = parse_invoice_xml(XML.as_bytes()).expect("parsed");

        assert_eq!(parsed.number, "00000783");
        assert_eq!(parsed.symbol, "C25TAA");
        assert_eq!(parsed.symbol_template, "1");
        assert_eq!(parsed.seller_tax_code, "0101248141");
        assert_eq!(parsed.buyer_tax_code, "0304043037");
        assert_eq!(parsed.seller_name, "CÔNG TY BÁN");
        assert_eq!(parsed.buyer_name, "CÔNG TY MUA");
        // The file's own local date, not the day before it.
        assert_eq!(
            parsed.issued_on,
            chrono::NaiveDate::from_ymd_opt(2026, 8, 14).unwrap()
        );
        assert_eq!(parsed.total_vnd, 1_100_000);

        // The stored JSON is the portal's shape, so the existing reader is the
        // only parser the detail view needs.
        let detail = crate::domain::InvoiceDetail::from_json(&parsed.detail_json)
            .expect("the detail reader understands what the xml parser writes");
        assert_eq!(detail.number, "00000783");
        assert_eq!(detail.seller.tax_code, "0101248141");
        assert_eq!(detail.buyer.name, "CÔNG TY MUA");
        assert_eq!(detail.items.len(), 1);
        assert_eq!(detail.items[0].name, "Tư vấn thuế");
        assert_eq!(detail.items[0].tax_label(), "10");
        assert_eq!(detail.items[0].amount, 1_000_000.0);
        assert_eq!(detail.items[0].tax, 100_000.0);
        assert_eq!(detail.tax_groups.len(), 1);
        assert_eq!(detail.total, 1_100_000.0);
        assert_eq!(detail.total_words, "Một triệu một trăm nghìn đồng");
        assert_eq!(detail.issued_on, Some(parsed.issued_on));
        assert_eq!(detail.source, crate::domain::InvoiceSource::File);
    }

    #[test]
    fn a_file_without_an_invoice_says_what_is_missing() {
        let bare = br#"<HDon><DLHDon><TTChung><SHDon>1</SHDon></TTChung></DLHDon></HDon>"#;
        let error = parse_invoice_xml(bare).expect_err("refused");
        assert!(error.contains("KHHDon"), "{error}");

        let not_xml = b"khong phai xml";
        assert!(parse_invoice_xml(not_xml).is_err());
    }

    #[test]
    fn the_bare_dlhdon_form_and_a_namespace_still_parse() {
        let bare = XML
            .replace("<HDon>", r#"<HDon xmlns="http://example.gov.vn">"#)
            .replace("<DLHDon Id=\"abc\">", "<DLHDon>");
        let parsed = parse_invoice_xml(bare.as_bytes()).expect("parsed");
        assert_eq!(parsed.number, "00000783");
    }
}
