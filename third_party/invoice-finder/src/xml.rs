use crate::error::{Error, Result};
use crate::model::{ExtraField, Invoice, InvoiceItem};
use roxmltree::{Document, Node};

fn tag_is(node: Node<'_, '_>, name: &str) -> bool {
    node.is_element() && node.tag_name().name().eq_ignore_ascii_case(name)
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|c| tag_is(*c, name))
}

fn descendant<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.descendants().find(|n| tag_is(*n, name))
}

fn element_text(node: Node<'_, '_>) -> String {
    let mut out = String::new();
    for n in node.descendants() {
        if n.is_text() {
            if let Some(t) = n.text() {
                out.push_str(t);
            }
        }
    }
    out.trim().to_string()
}

fn child_text(node: Node<'_, '_>, name: &str) -> Option<String> {
    child(node, name).map(element_text)
}

fn child_or_desc_text(node: Node<'_, '_>, name: &str) -> String {
    child_text(node, name)
        .or_else(|| descendant(node, name).map(element_text))
        .unwrap_or_default()
}

fn non_empty_option(value: String) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

fn parse_number(value: &str) -> Option<f64> {
    let normalized = value.trim().replace(',', ".");
    if normalized.is_empty() {
        None
    } else {
        normalized.parse::<f64>().ok()
    }
}

fn extra_field(node: Node<'_, '_>) -> Option<ExtraField> {
    let ttruong = child_text(node, "TTruong").unwrap_or_default();
    let kdlieu = child_text(node, "KDLieu").unwrap_or_default();
    let dlieu = child_text(node, "DLieu").unwrap_or_default();
    if ttruong.is_empty() && dlieu.is_empty() {
        None
    } else {
        Some(ExtraField {
            ttruong: ttruong.trim().to_string(),
            kdlieu: kdlieu.trim().to_string(),
            dlieu: dlieu.trim().to_string(),
        })
    }
}

fn collect_direct_ttin(node: Node<'_, '_>, containers: &[&str]) -> Vec<ExtraField> {
    let mut out = Vec::new();
    for c in node.children().filter(|c| c.is_element()) {
        let name = c.tag_name().name();
        if containers.iter().any(|x| name.eq_ignore_ascii_case(x)) {
            for tin in c.children().filter(|n| tag_is(*n, "TTin")) {
                if let Some(field) = extra_field(tin) {
                    out.push(field);
                }
            }
        }
    }
    out
}

fn collect_cttkhac_ttin(node: Node<'_, '_>) -> Vec<ExtraField> {
    let mut out = Vec::new();
    for n in node.descendants() {
        if tag_is(n, "CTTKhac") {
            for tin in n.children().filter(|c| tag_is(*c, "TTin")) {
                if let Some(field) = extra_field(tin) {
                    out.push(field);
                }
            }
        }
    }
    out
}

fn collect_any_ttkhac_ttin(node: Node<'_, '_>) -> Vec<ExtraField> {
    let mut out = Vec::new();
    for n in node.descendants() {
        if tag_is(n, "TTKhac") {
            for tin in n.children().filter(|c| tag_is(*c, "TTin")) {
                if let Some(field) = extra_field(tin) {
                    out.push(field);
                }
            }
        }
    }
    out
}

fn merge_ttkhac(fields: Vec<ExtraField>) -> Vec<ExtraField> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for field in fields {
        let key = field.ttruong.trim().to_lowercase();
        if key.is_empty() || seen.insert(key) {
            out.push(field);
        }
    }
    out
}

/// Parse a GDT e-invoice XML string into an [`Invoice`].
pub fn parse_invoice_xml(xml: &str) -> Result<Invoice> {
    let xml = xml.trim_start_matches('\u{feff}').trim();
    if xml.is_empty() {
        return Err(Error::Xml("empty XML content".to_string()));
    }
    let doc = Document::parse(xml).map_err(|e| Error::Xml(e.to_string()))?;
    let root = doc.root_element();
    if !root
        .descendants()
        .any(|n| tag_is(n, "DLHDon") || tag_is(n, "TTChung") || tag_is(n, "HDon"))
    {
        return Err(Error::Xml(
            "XML does not look like a GDT invoice (missing HDon/DLHDon/TTChung)".to_string(),
        ));
    }

    let dlhdon = descendant(root, "DLHDon").unwrap_or(root);
    let tt_chung = descendant(dlhdon, "TTChung")
        .or_else(|| descendant(root, "TTChung"))
        .unwrap_or(dlhdon);
    let ndhdon = descendant(dlhdon, "NDHDon");
    let nban = ndhdon
        .and_then(|n| descendant(n, "NBan"))
        .or_else(|| descendant(root, "NBan"));
    let nmua = ndhdon
        .and_then(|n| descendant(n, "NMua"))
        .or_else(|| descendant(root, "NMua"));
    let ttoan = ndhdon
        .and_then(|n| descendant(n, "TToan"))
        .or_else(|| descendant(root, "TToan"));

    let mut items = Vec::new();
    for node in root.descendants().filter(|n| tag_is(*n, "HHDVu")) {
        let item = InvoiceItem {
            stt: child_text(node, "STT").unwrap_or_default(),
            mhhdvu: child_text(node, "MHHDVu").unwrap_or_default(),
            ten: child_text(node, "THHDVu").unwrap_or_default(),
            dvtinh: child_text(node, "DVTinh").unwrap_or_default(),
            sluong: child_text(node, "SLuong").unwrap_or_default(),
            dgia: child_text(node, "DGia").unwrap_or_default(),
            ltsuat: child_text(node, "TSuat").unwrap_or_default(),
            tsuat: child_text(node, "TSuat").unwrap_or_default(),
            thtien: child_text(node, "ThTien").unwrap_or_default(),
            tthue: child_text(node, "TThue").unwrap_or_default(),
            stckhau: child_text(node, "STCKhau").unwrap_or_default(),
            tchat: child_text(node, "TChat")
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "1".to_string()),
        };
        if item.ten.is_empty() && parse_number(&item.thtien).unwrap_or(0.0) == 0.0 {
            continue;
        }
        items.push(item);
    }

    // Extra fields, mirroring hddt lib/download/xml-to-json.ts.
    let mut doc_ttin = collect_direct_ttin(tt_chung, &["TTKhac"]);
    if dlhdon != root {
        doc_ttin.extend(collect_direct_ttin(dlhdon, &["TTKhac"]));
    }
    doc_ttin.extend(collect_direct_ttin(root, &["TTKhac"]));

    let nb_ttin = nban
        .map(|n| collect_direct_ttin(n, &["TTKhac", "NBTTKhac"]))
        .unwrap_or_default();
    let nm_ttin = nmua
        .map(|n| collect_direct_ttin(n, &["TTKhac", "NMTTKhac"]))
        .unwrap_or_default();
    let tt_toan_ttin = ttoan
        .map(|n| collect_direct_ttin(n, &["TTTTKhac", "TTKhac"]))
        .unwrap_or_default();
    let ctt_ttin = collect_cttkhac_ttin(root);

    let base_list = if !doc_ttin.is_empty() {
        let mut all = doc_ttin;
        all.extend(nb_ttin.clone());
        all
    } else if !nb_ttin.is_empty() {
        nb_ttin.clone()
    } else {
        collect_any_ttkhac_ttin(root)
    };
    let ttkhac = merge_ttkhac(base_list);

    let tdlap = child_or_desc_text(tt_chung, "NLap");
    let khmshdon = {
        let v = child_or_desc_text(tt_chung, "KHMSHDon");
        if v.is_empty() {
            "1".to_string()
        } else {
            v
        }
    };
    let dvtte = {
        let v = child_or_desc_text(tt_chung, "DVTTe");
        if v.is_empty() {
            "VND".to_string()
        } else {
            v
        }
    };

    let get = |name: &str| -> String {
        nban.map(|n| child_or_desc_text(n, name))
            .unwrap_or_default()
    };
    let get_buyer = |name: &str| -> String {
        nmua.map(|n| child_or_desc_text(n, name))
            .unwrap_or_default()
    };

    let nmtnmua = {
        let direct = get_buyer("HVTNMHang");
        if !direct.is_empty() {
            direct
        } else {
            let alt = get_buyer("HVTNMua");
            if !alt.is_empty() {
                alt
            } else {
                child_text(nmua.unwrap_or(root), "Ten").unwrap_or_default()
            }
        }
    };

    let invoice = Invoice {
        id: String::new(),
        khmshdon,
        khhdon: child_or_desc_text(tt_chung, "KHHDon"),
        shdon: child_or_desc_text(tt_chung, "SHDon"),
        tdlap,
        thdon: child_or_desc_text(tt_chung, "THDon"),
        dvtte,
        htttoan: child_or_desc_text(tt_chung, "HTTToan"),
        msttcgp: {
            let v = child_or_desc_text(tt_chung, "MSTTCGP");
            if v.is_empty() {
                child_or_desc_text(tt_chung, "TVanDNKNTT")
            } else {
                v
            }
        },
        tvandnkntt: {
            let v = child_or_desc_text(tt_chung, "TVanDNKNTT");
            if v.is_empty() {
                child_or_desc_text(tt_chung, "MSTTCGP")
            } else {
                v
            }
        },
        tentvandnkntt: child_or_desc_text(tt_chung, "TenTVanDNKNTT"),
        mhdon: {
            // Standard GDT XML does not carry mhdon; keep empty. Providers fall back to extras.
            String::new()
        },
        nbmst: get("MST"),
        nbten: get("Ten"),
        nbdchi: get("DChi"),
        nbsdthoai: child_or_desc_text(nban.unwrap_or(root), "SDThoai"),
        nbdctdtu: get("DCTDTu"),
        nbstknhang: {
            let v = get("STKNHang");
            if v.is_empty() {
                get("STK")
            } else {
                v
            }
        },
        nbtnhang: {
            let v = get("TNHang");
            if v.is_empty() {
                get("NHang")
            } else {
                v
            }
        },
        nmmst: get_buyer("MST"),
        nmten: get_buyer("Ten"),
        nmdchi: get_buyer("DChi"),
        nmsdthoai: {
            let v = get_buyer("SDThoai");
            if v.is_empty() {
                get_buyer("SDT")
            } else {
                v
            }
        },
        nmdctdtu: get_buyer("DCTDTu"),
        nmtnmua,
        tgtcthue: ttoan.and_then(|n| parse_number(&child_or_desc_text(n, "TgTCThue"))),
        tgtthue: ttoan.and_then(|n| parse_number(&child_or_desc_text(n, "TgTThue"))),
        tgtttbso: ttoan.and_then(|n| parse_number(&child_or_desc_text(n, "TgTTTBSo"))),
        tgtttbchu: ttoan
            .map(|n| child_or_desc_text(n, "TgTTTBChu"))
            .unwrap_or_default(),
        items,
        ttkhac,
        cttkhac: ctt_ttin,
        ttttkhac: tt_toan_ttin,
        nmttkhac: nm_ttin,
        nbttkhac: nb_ttin,
        nbcks: String::new(),
        provider: String::new(),
        provider_lookup_info: String::new(),
        provider_lookup_url: String::new(),
        lookup_code: String::new(),
        mccqt: child_or_desc_text(root, "MCCQT"),
        query_type: String::new(),
        gchu: child_or_desc_text(ttoan.unwrap_or(root), "GChu"),
        gchdgoc: String::new(),
        jwt: None,
        dlhdon_id: dlhdon
            .attribute("Id")
            .and_then(|s| non_empty_option(s.trim().to_string())),
        xml: Some(xml.to_string()),
    };

    Ok(invoice)
}

/// Extract an XML invoice from either raw XML bytes or a GDT `export-xml` ZIP archive.
pub fn extract_xml_from_bytes(bytes: &[u8]) -> Result<String> {
    if bytes.starts_with(b"PK") {
        let reader = std::io::Cursor::new(bytes);
        let mut archive = zip::ZipArchive::new(reader)
            .map_err(|e| Error::Zip(format!("cannot open GDT XML archive: {e}")))?;
        let mut fallback: Option<String> = None;
        for i in 0..archive.len() {
            let mut file = archive
                .by_index(i)
                .map_err(|e| Error::Zip(format!("cannot read archive entry: {e}")))?;
            if file.is_dir() {
                continue;
            }
            let name = file.name().to_lowercase();
            if name.ends_with(".xml") {
                let mut text = String::new();
                use std::io::Read;
                file.read_to_string(&mut text).map_err(Error::Io)?;
                if name == "invoice.xml" || name.ends_with("/invoice.xml") {
                    return Ok(text);
                }
                if fallback.is_none() {
                    fallback = Some(text);
                }
            }
        }
        if let Some(text) = fallback {
            return Ok(text);
        }
        return Err(Error::Xml("no XML file found in GDT archive".to_string()));
    }

    let text = String::from_utf8_lossy(bytes).to_string();
    if text.contains("<HDon") || text.contains("<DLHDon") || text.contains("<?xml") {
        Ok(text)
    } else {
        Err(Error::Xml(
            "response is neither a ZIP archive nor XML invoice".to_string(),
        ))
    }
}

/// Parse invoice XML from either raw XML bytes or a GDT `export-xml` ZIP archive.
pub fn parse_invoice_xml_bytes(bytes: &[u8]) -> Result<Invoice> {
    let xml = extract_xml_from_bytes(bytes)?;
    parse_invoice_xml(&xml)
}
