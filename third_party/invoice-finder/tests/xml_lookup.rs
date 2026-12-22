use invoice_finder::{
    extract_pdf_from_zip, lookup_info, lookup_info_from_xml, provider_status, Invoice,
    ProviderStatus,
};
use std::io::Write;

const SAMPLE_XML: &str = include_str!("fixtures/sample.xml");

fn direct_link_xml(url: &str) -> String {
    format!(
        r#"<HDon>
  <DLHDon Id="Id-12345">
    <TTChung>
      <KHMSHDon>1</KHMSHDon>
      <KHHDon>1C25TAA</KHHDon>
      <SHDon>00000042</SHDon>
      <NLap>2025-09-22</NLap>
      <MSTTCGP>0100107370</MSTTCGP>
      <TTKhac>
        <TTin><TTruong>MaTraCuu</TTruong><KDLieu>String</KDLieu><DLieu>ABC123</DLieu></TTin>
      </TTKhac>
    </TTChung>
    <NDHDon>
      <NBan>
        <Ten>Công ty X</Ten>
        <MST>0100107370</MST>
        <DChi>Hà Nội</DChi>
      </NBan>
      <NMua>
        <Ten>Người mua</Ten>
        <MST>0109744141</MST>
        <DChi>HCM</DChi>
      </NMua>
      <DSHHDVu>
        <HHDVu>
          <STT>1</STT>
          <MHHDVu>SP01</MHHDVu>
          <THHDVu>Sản phẩm A</THHDVu>
          <DVTinh>cái</DVTinh>
          <SLuong>2</SLuong>
          <DGia>50</DGia>
          <TSuat>8%</TSuat>
          <ThTien>100</ThTien>
          <TThue>8</TThue>
        </HHDVu>
      </DSHHDVu>
      <TToan>
        <TgTCThue>100</TgTCThue>
        <TgTThue>8</TgTThue>
        <TgTTTBSo>108</TgTTTBSo>
        <TgTTTBChu>Một trăm lẻ tám đồng</TgTTTBChu>
        <CTTKhac>
          <TTin><TTruong>downloadpdf</TTruong><KDLieu>String</KDLieu><DLieu>{url}</DLieu></TTin>
        </CTTKhac>
      </TToan>
    </NDHDon>
  </DLHDon>
</HDon>"#
    )
}

#[test]
fn parses_sample_gdt_xml_and_lookup() {
    let invoice = Invoice::from_xml(SAMPLE_XML).expect("parse sample xml");
    assert_eq!(invoice.khmshdon, "1");
    assert_eq!(invoice.khhdon, "K25TEK");
    assert_eq!(invoice.shdon, "5082");
    assert_eq!(invoice.msttcgp, "0100684378");
    assert_eq!(invoice.nbmst, "0102671977");
    assert_eq!(invoice.nbten, "Công ty cổ phần Vinhomes");
    assert_eq!(invoice.nmmst, "0109744141");
    assert_eq!(invoice.tgtttbso, Some(3791700.0));
    assert!(!invoice.items.is_empty());
    assert_eq!(
        invoice.items[0].ten,
        "Phí cho thuê DTTM từ 01.08.2025 đến 30.09.2025 (PT2.TV-137) (Miễn tiền thuê theo Chương trình khuyến mại)"
    );
    assert_eq!(invoice.dlhdon_id.as_deref(), Some("DuLieuKy"));

    let info = lookup_info(&invoice);
    assert_eq!(info.provider.expect("provider").mst, "0100684378");
    assert_eq!(
        info.lookup_url.as_deref(),
        Some("https://portal-hst.vnpt-invoice.com.vn")
    );
    assert_eq!(info.lookup_code.as_deref(), Some("eERacUw%bA==d%do"));
    assert!(info.download_supported);

    let info_from_xml = lookup_info_from_xml(SAMPLE_XML).expect("lookup from xml");
    assert_eq!(
        info_from_xml.lookup_code.as_deref(),
        Some("eERacUw%bA==d%do")
    );
}

#[test]
fn detects_direct_download_link_from_xml() {
    let xml = direct_link_xml("https://example.com/dl/file.pdf?token=a+b");
    let invoice = Invoice::from_xml(&xml).expect("parse xml");
    assert!(matches!(
        provider_status(&invoice),
        ProviderStatus::Supported {
            name: "Direct link"
        }
    ));
    let info = lookup_info(&invoice);
    assert!(info.download_supported);
    assert_eq!(
        info.direct_download_url.as_deref(),
        Some("https://example.com/dl/file.pdf?token=a%2Bb")
    );
    assert_eq!(info.lookup_url.as_deref(), Some("https://example.com/"));
    assert_eq!(info.lookup_code.as_deref(), Some("ABC123"));
}

#[test]
fn deserializes_gdt_style_json_with_loose_numbers() {
    let json = r#"{
        "id": "inv-1",
        "khmshdon": 1,
        "khhdon": "1C25TAA",
        "shdon": 42,
        "nbmst": "0100107370",
        "tgtttbso": "108.5",
        "providerLookupInfo": "Mã tra cứu: XYZ-999",
        "hdhhdvu": [{"stt": 1, "ten": "Sản phẩm A", "sluong": 2, "dgiat": 10}]
    }"#;
    let invoice = Invoice::from_json_str(json).expect("parse json");
    assert_eq!(invoice.id, "inv-1");
    assert_eq!(invoice.shdon, "42");
    assert_eq!(invoice.tgtttbso, Some(108.5));
    assert_eq!(invoice.items.len(), 1);
    assert_eq!(invoice.items[0].ten, "Sản phẩm A");
    let info = lookup_info(&invoice);
    assert_eq!(info.lookup_code.as_deref(), Some("XYZ-999"));
}

#[test]
fn extracts_pdf_from_zip_archive() {
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        writer.start_file("invoice.xml", opts).unwrap();
        writer.write_all(b"<HDon/>").unwrap();
        writer.start_file("invoice_hdcd.pdf", opts).unwrap();
        writer.write_all(b"%PDF-1.4 secondary").unwrap();
        writer.start_file("invoice.pdf", opts).unwrap();
        writer.write_all(b"%PDF-1.4 primary").unwrap();
        writer.finish().unwrap();
    }
    let bytes = cursor.into_inner();
    let pdf = extract_pdf_from_zip(&bytes).expect("pdf from zip");
    assert!(pdf.starts_with(b"%PDF-1.4 primary"));
}

fn provider_name(invoice: &Invoice) -> Option<&'static str> {
    match provider_status(invoice) {
        ProviderStatus::Supported { name } => Some(name),
        _ => None,
    }
}

#[test]
fn detects_captcha_providers_and_lookup_codes() {
    let easy = Invoice::from_json_str(
        r#"{"msttcgp":"0105987432","nbmst":"0100107370","ttkhac":[{"ttruong":"Fkey","dlieu":"EASY123"}]}"#,
    )
    .unwrap();
    assert_eq!(provider_name(&easy), Some("Easy invoice"));
    assert_eq!(lookup_info(&easy).lookup_code.as_deref(), Some("EASY123"));

    let vnpt = Invoice::from_json_str(
        r#"{"msttcgp":"0100684378","nbmst":"0102671977","khhdon":"K25TEK","shdon":"5082","khmshdon":"1","mhdon":"KEY-VNPT"}"#,
    )
    .unwrap();
    assert_eq!(provider_name(&vnpt), Some("VNPT"));
    assert_eq!(lookup_info(&vnpt).lookup_code.as_deref(), Some("KEY-VNPT"));

    let minvoice = Invoice::from_json_str(
        r#"{"msttcgp":"0106026495","nbmst":"0102671977","cttkhac":[{"ttruong":"Số bảo mật","dlieu":"SBM-1"}]}"#,
    )
    .unwrap();
    assert_eq!(provider_name(&minvoice), Some("M-INVOICE"));
    assert_eq!(lookup_info(&minvoice).lookup_code.as_deref(), Some("SBM-1"));

    let pvoil = Invoice::from_json_str(
        r#"{"msttcgp":"0305795054","nbmst":"0102671977","ttkhac":[{"ttruong":"Fkey","dlieu":"PV-1"}]}"#,
    )
    .unwrap();
    assert_eq!(provider_name(&pvoil), Some("PVOIL"));
    assert_eq!(lookup_info(&pvoil).lookup_code.as_deref(), Some("PV-1"));

    let xinvoice = Invoice::from_json_str(
        r#"{"msttcgp":"0316794479","nbmst":"0102671977","ttkhac":[{"ttruong":"Mã số bí mật","dlieu":"XI-1"}]}"#,
    )
    .unwrap();
    assert_eq!(provider_name(&xinvoice), Some("XInvoice"));
    assert_eq!(lookup_info(&xinvoice).lookup_code.as_deref(), Some("XI-1"));

    let vinvoice = Invoice::from_json_str(
        r#"{"msttcgp":"0100109106","nbmst":"0102671977","ttkhac":[{"ttruong":"Mã số bí mật","dlieu":"VTL-1"}]}"#,
    )
    .unwrap();
    assert_eq!(provider_name(&vinvoice), Some("Vinvoice - Viettel"));
    assert_eq!(lookup_info(&vinvoice).lookup_code.as_deref(), Some("VTL-1"));

    let haravan = Invoice::from_json_str(
        r#"{"msttcgp":"0312662961","nbmst":"0312662961","ttkhac":[{"ttruong":"Fkey","dlieu":"HV-1"}]}"#,
    )
    .unwrap();
    assert_eq!(provider_name(&haravan), Some("Haravan"));

    let hilo = Invoice::from_json_str(
        r#"{"msttcgp":"0106713804","nbmst":"0102671977","ttkhac":[{"ttruong":"Hilo-SearchKey","dlieu":"HL-1"}]}"#,
    )
    .unwrap();
    assert_eq!(provider_name(&hilo), Some("Hilo (eInvoice)"));
}

#[test]
fn detects_additional_legacy_providers() {
    let fast = Invoice::from_json_str(
        r#"{"msttcgp":"0100727825","nbmst":"0107625879","ttkhac":[{"ttruong":"KeySearch","dlieu":"KEY123"}]}"#,
    )
    .unwrap();
    assert_eq!(provider_name(&fast), Some("Fast V2"));

    let vinhoadon = Invoice::from_json_str(
        r#"{"msttcgp":"0401486901","nbmst":"0108274380","ttkhac":[{"ttruong":"QuanLy_SoBaoMat","dlieu":"2KRJQP4D8E1N"}]}"#,
    )
    .unwrap();
    assert_eq!(provider_name(&vinhoadon), Some("Vin-hoadon"));
    assert_eq!(
        lookup_info(&vinhoadon).lookup_code.as_deref(),
        Some("2KRJQP4D8E1N")
    );

    let megabiz = Invoice::from_json_str(
        r#"{"msttcgp":"0105844836","nbmst":"0500579353","ttkhac":[{"ttruong":"SearchKey","dlieu":"dg1D244549822040773771"}]}"#,
    )
    .unwrap();
    assert_eq!(provider_name(&megabiz), Some("Vinvoice - Megabiz"));

    let smartsign = Invoice::from_json_str(
        r#"{"msttcgp":"0309612872","nbmst":"0109030281","cttkhac":[{"ttruong":"Matracuu","dlieu":"26P312705995P"}]}"#,
    )
    .unwrap();
    assert_eq!(provider_name(&smartsign), Some("smartsign provider"));
    assert_eq!(
        lookup_info(&smartsign).lookup_code.as_deref(),
        Some("26P312705995P")
    );
}

#[test]
fn parses_mccqt_and_detects_vininvoice() {
    let xml = r#"<HDon><DLHDon Id="_4861037"><TTChung>
        <KHHDon>C26TGP</KHHDon><SHDon>00000354</SHDon><NLap>2026-11-05</NLap>
        <MSTTCGP>0109282176</MSTTCGP></TTChung>
        <NDHDon><NBan><Ten>Công ty X</Ten><MST>3603419491</MST></NBan>
        <TToan><TgTTTBSo>408154140</TgTTTBSo></TToan></NDHDon>
        </DLHDon><MCCQT Id="Id-1">0056BF97EF401640969CC7D962400DBBB6</MCCQT></HDon>"#;
    let invoice = Invoice::from_xml(xml).expect("parse xml");
    assert_eq!(invoice.mccqt, "0056BF97EF401640969CC7D962400DBBB6");
    assert_eq!(provider_name(&invoice), Some("VinInvoice"));
    let info = lookup_info(&invoice);
    assert_eq!(
        info.lookup_code.as_deref(),
        Some("0056BF97EF401640969CC7D962400DBBB6")
    );
    assert_eq!(
        info.lookup_url.as_deref(),
        Some("https://tracuu.vininvoice.vn/#/")
    );
    assert!(info.download_supported);
}

#[test]
fn detects_petrolimex_vnpt_invoice_with_fkey() {
    let invoice = Invoice::from_json_str(
        r#"{"msttcgp":"0100684378","nbmst":"2600108866-053","nbten":"CHI NHÁNH PETROLIMEX VĨNH PHÚC - CÔNG TY TNHH MTV PETROLIMEX PHÚ THỌ","khhdon":"K26TCH","shdon":"850280","provider":"VNPT","cttkhac":[{"ttruong":"Fkey","kdlieu":"string","dlieu":"KBLECM43B*"}]}"#,
    )
    .unwrap();
    assert_eq!(provider_name(&invoice), Some("Petrolimex"));
    let info = lookup_info(&invoice);
    assert_eq!(info.lookup_code.as_deref(), Some("KBLECM43B*"));
    assert_eq!(
        info.lookup_url.as_deref(),
        Some("https://hoadon.petrolimex.com.vn/")
    );
    assert!(info.download_supported);
}

#[test]
fn detects_vnpt_from_seller_mapping_when_provider_mst_missing() {
    let xml = r#"<HDon><DLHDon Id="DuLieuKy"><TTChung>
        <KHMSHDon>1</KHMSHDon><KHHDon>C26MTA</KHHDon><SHDon>4073</SHDon>
        <NLap>2026-06-15</NLap></TTChung>
        <NDHDon><NBan><Ten>LOTTE VIỆT NAM - CHI NHÁNH TÂY HỒ</Ten>
        <MST>0304741634-015</MST></NBan></NDHDon>
        </DLHDon><MCCQT>M1-26-Z0DHQ-02700004073</MCCQT></HDon>"#;
    let invoice = Invoice::from_xml(xml).expect("parse xml");
    assert_eq!(provider_name(&invoice), Some("VNPT"));
    let info = lookup_info(&invoice);
    assert_eq!(info.download_provider.as_deref(), Some("VNPT"));
    assert!(info.download_supported);
}

#[test]
fn detects_tuanchau_vinh_hy_invoice() {
    let xml = r#"<HDon><DLHDon Id="031528898420180300017364"><TTChung>
        <KHHDon>C26TPN</KHHDon><SHDon>8012</SHDon><MSTTCGP>0314743623</MSTTCGP>
        </TTChung><NDHDon><NBan><Ten>CÔNG TY TNHH HÓA CHẤT PHÚC NGUYÊN</Ten>
        <MST>0315288984</MST></NBan></NDHDon></DLHDon></HDon>"#;
    let invoice = Invoice::from_xml(xml).expect("parse xml");
    assert_eq!(provider_name(&invoice), Some("Tuần Châu"));
    let info = lookup_info(&invoice);
    assert_eq!(info.download_provider.as_deref(), Some("Tuần Châu"));
    assert_eq!(info.lookup_code.as_deref(), Some("031528898420180300017364"));
    assert_eq!(
        info.lookup_url.as_deref(),
        Some("https://ehoadondientu.com/Tracuu.aspx")
    );
    assert!(info.download_supported);
}
