//! Scratch harness (not part of the app): export the same invoice rows the old
//! app's harness reads, so the two workbooks can be compared cell by cell.
//!
//! cargo run --example export_compare [company-id]

use std::fs;

use kta::application::{ExcelExport, ExportSheet};
use kta::domain::{Company, DateRange, Invoice, InvoiceDetail, InvoiceSide, InvoiceStatus};
use kta::infrastructure::ExcelExporter;

fn main() {
    let input: serde_json::Value =
        serde_json::from_str(&fs::read_to_string("/tmp/kta-compare/input.json").unwrap()).unwrap();
    let company = {
        let mut company = Company::new(
            input["company_id"].as_str().unwrap_or_default(),
            input["company_name"].as_str().unwrap_or_default(),
        );
        company.settings.tax_code = input["company_tax_code"]
            .as_str()
            .unwrap_or_default()
            .into();
        company
    };

    for (side, data) in input["sides"].as_object().unwrap() {
        let side_value = if side == "Sold" {
            InvoiceSide::Sold
        } else {
            InvoiceSide::Purchase
        };
        let invoices: Vec<(Invoice, Option<InvoiceDetail>)> = data["invoices"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                let kta = &row["kta"];
                let text = |key: &str| kta[key].as_str().unwrap_or_default().to_string();
                let invoice = Invoice {
                    id: text("id"),
                    company_id: company.id.clone(),
                    side: side_value,
                    number: text("number"),
                    symbol: text("symbol"),
                    symbol_template: text("symbol_template"),
                    seller_tax_code: text("seller_tax_code"),
                    issued_on: chrono::NaiveDate::parse_from_str(&text("issued_on"), "%Y-%m-%d")
                        .unwrap(),
                    partner_name: text("partner_name"),
                    partner_tax_code: text("partner_tax_code"),
                    related: Default::default(),
                    status: InvoiceStatus::parse(&text("status")).unwrap(),
                    total_vnd: kta["total_vnd"].as_u64().unwrap_or_default(),
                    detail_loaded: !kta["detail"].is_null(),
                    file_path: None,
                };
                let detail = kta["detail"].as_str().and_then(InvoiceDetail::from_json);
                (invoice, detail)
            })
            .collect();

        let day = |key: &str| {
            chrono::NaiveDate::parse_from_str(data[key].as_str().unwrap(), "%Y-%m-%d").unwrap()
        };
        let range = DateRange::new(day("from"), day("to"));
        let bytes = ExcelExporter
            .workbook(&invoices, range, &ExportSheet::ALL, &company)
            .expect("workbook");
        let file = format!("/tmp/kta-compare/new-{side}.xlsx");
        fs::write(&file, bytes).unwrap();
        println!("wrote {file} ({} invoices)", invoices.len());
    }
}
