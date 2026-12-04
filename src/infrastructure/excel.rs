//! Excel export: one workbook, four sheets, straight from the store.
//!
//! The sheets mirror the old app's, minus what kta cannot know (branches,
//! related invoices, validity checks):
//!
//! - `Hoa don Chi tiet SP` — one row per invoice line, the invoice written on
//!   its first line only.
//! - `Tong Hop HD` — one row per invoice, with its first line as the note.
//! - `DS san pham` — one row per line, invoice identity repeated.
//! - `Bảng kê VAT` — one row per invoice and tax rate.
//!
//! `rows()` returns plain cells so the shape of each sheet is testable without
//! reading a spreadsheet back.

use rust_xlsxwriter::{Format, FormatAlign, FormatBorder, Workbook, XlsxError};

use crate::application::{ExcelExport, ExportSheet, RepositoryError, RepositoryResult};
use crate::domain::{DateRange, Invoice, InvoiceDetail, InvoiceSide};

/// The port implementation the composition root hands to the UI.
pub struct ExcelExporter;

impl ExcelExport for ExcelExporter {
    fn workbook(
        &self,
        invoices: &[(Invoice, Option<InvoiceDetail>)],
        range: DateRange,
        sheets: &[ExportSheet],
    ) -> RepositoryResult<Vec<u8>> {
        build(invoices, range, sheets)
            .map_err(|error| RepositoryError(format!("Không tạo được tệp Excel: {error}")))
    }
}

/// One cell before it becomes a spreadsheet cell.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Empty,
    Text(String),
    /// Whole đồng, written as a number so Excel can sum it.
    Money(f64),
    /// Quantities, rates and counters.
    Number(f64),
}

/// One sheet, ready to be written.
pub struct Table {
    /// The sheet tab's name.
    pub name: &'static str,
    title: &'static str,
    header: &'static [&'static str],
    rows: Vec<Vec<Cell>>,
    /// Columns that hold money: formatted, and summed in the total row.
    money: &'static [usize],
    /// Columns that read better centred (codes, dates, counters).
    centered: &'static [usize],
}

// ---------------------------------------------------------------- detail sheet

const DETAIL_TITLE: &str = "DANH SÁCH CHI TIẾT HÓA ĐƠN (kèm sản phẩm)";
const DETAIL_HEADER: [&str; 30] = [
    "STT",
    "MẪU SỐ",
    "KÝ HIỆU HÓA ĐƠN",
    "SỐ HÓA ĐƠN",
    "NGÀY LẬP",
    "MST NGƯỜI BÁN",
    "TÊN NGƯỜI BÁN",
    "ĐỊA CHỈ NGƯỜI BÁN",
    "MST NGƯỜI MUA",
    "TÊN NGƯỜI MUA",
    "ĐỊA CHỈ NGƯỜI MUA",
    "TỔNG TIỀN CHƯA THUẾ",
    "TỔNG TIỀN THUẾ",
    "TỔNG TIỀN CHIẾT KHẤU THƯƠNG MẠI",
    "TỔNG TIỀN PHÍ",
    "TỔNG TIỀN THANH TOÁN",
    "ĐƠN VỊ TIỀN TỆ",
    "TỶ GIÁ",
    "TRẠNG THÁI HÓA ĐƠN",
    "KẾT QUẢ KIỂM TRA HÓA ĐƠN",
    "HÓA ĐƠN LIÊN QUAN",
    "TÍNH CHẤT",
    "MÃ HÀNG",
    "TÊN HÀNG HÓA, DỊCH VỤ",
    "ĐƠN VỊ TÍNH",
    "SỐ LƯỢNG",
    "ĐƠN GIÁ",
    "THUẾ SUẤT",
    "THÀNH TIỀN",
    "TIỀN THUẾ",
];
const DETAIL_MONEY: [usize; 6] = [11, 12, 13, 15, 28, 29];
const DETAIL_CENTERED: [usize; 6] = [1, 2, 3, 4, 17, 18];

/// The detail sheet's rows: the invoice on its first line, the item on every
/// line. An invoice with no stored lines still gets one row, so it is never
/// silently missing from the export.
pub fn detail_rows(invoices: &[(Invoice, Option<InvoiceDetail>)]) -> Vec<Vec<Cell>> {
    let mut rows = Vec::new();
    for (index, (invoice, detail)) in invoices.iter().enumerate() {
        let empty = Vec::new();
        let items = detail
            .as_ref()
            .map(|detail| &detail.items)
            .unwrap_or(&empty);
        let lines = items.len().max(1);

        for line in 0..lines {
            let mut row = vec![Cell::Empty; DETAIL_HEADER.len()];
            if line == 0 {
                let parties = parties(invoice, detail.as_ref());
                row[0] = Cell::Number((index + 1) as f64);
                row[1] = Cell::Text(invoice.symbol_template.clone());
                row[2] = Cell::Text(invoice.symbol.clone());
                row[3] = Cell::Text(invoice.number.clone());
                row[4] = Cell::Text(invoice.issued_on.format("%d/%m/%Y").to_string());
                row[5] = Cell::Text(parties.seller_tax_code);
                row[6] = Cell::Text(parties.seller_name);
                row[7] = Cell::Text(parties.seller_address);
                row[8] = Cell::Text(parties.buyer_tax_code);
                row[9] = Cell::Text(parties.buyer_name);
                row[10] = Cell::Text(parties.buyer_address);
                row[11] = detail
                    .as_ref()
                    .map(|detail| Cell::Money(detail.before_tax))
                    .unwrap_or(Cell::Empty);
                row[12] = detail
                    .as_ref()
                    .map(|detail| Cell::Money(detail.tax))
                    .unwrap_or(Cell::Empty);
                row[13] = detail
                    .as_ref()
                    .map(|detail| Cell::Money(discount(detail)))
                    .unwrap_or(Cell::Empty);
                row[15] = detail
                    .as_ref()
                    .map(|detail| Cell::Money(detail.total))
                    .unwrap_or(Cell::Money(invoice.total_vnd as f64));
                row[16] = Cell::Text(currency(detail.as_ref()));
                row[17] = Cell::Number(1.);
                row[18] = Cell::Text(invoice.status.to_string());
            }

            if let Some(item) = items.get(line) {
                row[21] = Cell::Text(item.kind_label().to_string());
                row[23] = Cell::Text(item.name.clone());
                row[24] = Cell::Text(item.unit.clone());
                row[25] = Cell::Number(item.quantity);
                row[26] = Cell::Money(item.price);
                row[27] = Cell::Text(item.tax_rate.clone());
                row[28] = Cell::Money(item.amount);
                row[29] = Cell::Money(item.tax);
            }
            rows.push(row);
        }
    }
    rows
}

// --------------------------------------------------------------- summary sheet

const SUMMARY_TITLE: &str = "TỔNG HỢP HÓA ĐƠN";
const SUMMARY_HEADER: [&str; 14] = [
    "NGÀY HÓA ĐƠN - SỐ HÓA ĐƠN - MST",
    "SỐ HÓA ĐƠN",
    "NGÀY HÓA ĐƠN",
    "MST ĐỐI TÁC",
    "TÊN ĐỐI TÁC",
    "GIÁ TRỊ CHƯA CÓ THUẾ",
    "CHIẾT KHẤU",
    "TỔNG TIỀN PHÍ",
    "THUẾ GTGT",
    "TỔNG THANH TOÁN",
    "ĐƠN VỊ TIỀN TỆ",
    "TỶ GIÁ",
    "TRẠNG THÁI HÓA ĐƠN",
    "DIỄN GIẢI",
];
const SUMMARY_MONEY: [usize; 5] = [5, 6, 7, 8, 9];
const SUMMARY_CENTERED: [usize; 4] = [1, 2, 11, 12];

/// One row per invoice; the first line of the invoice is the note, which is
/// what the old app's `DIỄN GIẢI` column held.
pub fn summary_rows(invoices: &[(Invoice, Option<InvoiceDetail>)]) -> Vec<Vec<Cell>> {
    invoices
        .iter()
        .map(|(invoice, detail)| {
            let parties = parties(invoice, detail.as_ref());
            let date = invoice.issued_on.format("%d/%m/%Y").to_string();
            let note = detail
                .as_ref()
                .and_then(|detail| detail.items.first())
                .map(|item| item.name.clone())
                .unwrap_or_default();

            vec![
                Cell::Text(format!(
                    "{date}-{}-{}",
                    invoice.number, parties.counterparty_tax_code
                )),
                Cell::Text(invoice.number.clone()),
                Cell::Text(date),
                Cell::Text(parties.counterparty_tax_code),
                Cell::Text(parties.counterparty_name),
                detail
                    .as_ref()
                    .map(|detail| Cell::Money(detail.before_tax))
                    .unwrap_or(Cell::Empty),
                detail
                    .as_ref()
                    .map(|detail| Cell::Money(discount(detail)))
                    .unwrap_or(Cell::Empty),
                Cell::Empty,
                detail
                    .as_ref()
                    .map(|detail| Cell::Money(detail.tax))
                    .unwrap_or(Cell::Empty),
                detail
                    .as_ref()
                    .map(|detail| Cell::Money(detail.total))
                    .unwrap_or(Cell::Money(invoice.total_vnd as f64)),
                Cell::Text(currency(detail.as_ref())),
                Cell::Number(1.),
                Cell::Text(invoice.status.to_string()),
                Cell::Text(note),
            ]
        })
        .collect()
}

// --------------------------------------------------------------- products sheet

const PRODUCT_TITLE: &str = "DANH SÁCH SẢN PHẨM";
const PRODUCT_HEADER: [&str; 25] = [
    "STT",
    "MẪU SỐ",
    "KÝ HIỆU HÓA ĐƠN",
    "SỐ HÓA ĐƠN",
    "NGÀY LẬP",
    "MST NGƯỜI BÁN",
    "TÊN NGƯỜI BÁN",
    "ĐỊA CHỈ NGƯỜI BÁN",
    "MST NGƯỜI MUA",
    "TÊN NGƯỜI MUA",
    "ĐỊA CHỈ NGƯỜI MUA",
    "ĐƠN VỊ TIỀN TỆ",
    "TỶ GIÁ",
    "TRẠNG THÁI HÓA ĐƠN",
    "TÍNH CHẤT",
    "TÊN HÀNG HÓA, DỊCH VỤ",
    "ĐƠN VỊ TÍNH",
    "SỐ LƯỢNG",
    "ĐƠN GIÁ",
    "THUẾ SUẤT",
    "THÀNH TIỀN",
    "TIỀN THUẾ",
    "TỔNG TIỀN THANH TOÁN",
    "TỔNG TIỀN CHƯA THUẾ",
    "TỔNG TIỀN THUẾ",
];
const PRODUCT_MONEY: [usize; 5] = [18, 20, 21, 22, 23];
const PRODUCT_CENTERED: [usize; 6] = [1, 2, 3, 4, 11, 12];

/// Every line of every invoice, with the invoice repeated, so the sheet can be
/// filtered and pivoted on any invoice field.
pub fn product_rows(invoices: &[(Invoice, Option<InvoiceDetail>)]) -> Vec<Vec<Cell>> {
    let mut rows = Vec::new();
    let mut counter = 0;
    for (invoice, detail) in invoices {
        let Some(detail) = detail else {
            continue;
        };
        let parties = parties(invoice, Some(detail));
        for item in &detail.items {
            counter += 1;
            rows.push(vec![
                Cell::Number(counter as f64),
                Cell::Text(invoice.symbol_template.clone()),
                Cell::Text(invoice.symbol.clone()),
                Cell::Text(invoice.number.clone()),
                Cell::Text(invoice.issued_on.format("%d/%m/%Y").to_string()),
                Cell::Text(parties.seller_tax_code.clone()),
                Cell::Text(parties.seller_name.clone()),
                Cell::Text(parties.seller_address.clone()),
                Cell::Text(parties.buyer_tax_code.clone()),
                Cell::Text(parties.buyer_name.clone()),
                Cell::Text(parties.buyer_address.clone()),
                Cell::Text(currency(Some(detail))),
                Cell::Number(1.),
                Cell::Text(invoice.status.to_string()),
                Cell::Text(item.kind_label().to_string()),
                Cell::Text(item.name.clone()),
                Cell::Text(item.unit.clone()),
                Cell::Number(item.quantity),
                Cell::Money(item.price),
                Cell::Text(item.tax_rate.clone()),
                Cell::Money(item.amount),
                Cell::Money(item.tax),
                Cell::Money(detail.total),
                Cell::Money(detail.before_tax),
                Cell::Money(detail.tax),
            ]);
        }
    }
    rows
}

// -------------------------------------------------------------------- vat sheet

const VAT_TITLE: &str = "BẢNG KÊ THUẾ GTGT";
const VAT_HEADER: [&str; 17] = [
    "STT",
    "MẪU SỐ",
    "KÝ HIỆU HÓA ĐƠN",
    "SỐ HÓA ĐƠN",
    "NGÀY LẬP",
    "MST NGƯỜI BÁN",
    "TÊN NGƯỜI BÁN",
    "ĐỊA CHỈ NGƯỜI BÁN",
    "MST NGƯỜI MUA",
    "TÊN NGƯỜI MUA",
    "ĐỊA CHỈ NGƯỜI MUA",
    "ĐƠN VỊ TIỀN TỆ",
    "TRẠNG THÁI HÓA ĐƠN",
    "THUẾ SUẤT",
    "TIỀN CHƯA THUẾ",
    "TIỀN THUẾ",
    "TỔNG TIỀN",
];
const VAT_MONEY: [usize; 3] = [14, 15, 16];
const VAT_CENTERED: [usize; 5] = [1, 2, 3, 4, 13];

/// One row per invoice and tax rate — the shape a VAT return is read from.
pub fn vat_rows(invoices: &[(Invoice, Option<InvoiceDetail>)]) -> Vec<Vec<Cell>> {
    let mut rows = Vec::new();
    for (index, (invoice, detail)) in invoices.iter().enumerate() {
        let parties = parties(invoice, detail.as_ref());
        let identity = |row: &mut Vec<Cell>| {
            row[0] = Cell::Number((index + 1) as f64);
            row[1] = Cell::Text(invoice.symbol_template.clone());
            row[2] = Cell::Text(invoice.symbol.clone());
            row[3] = Cell::Text(invoice.number.clone());
            row[4] = Cell::Text(invoice.issued_on.format("%d/%m/%Y").to_string());
            row[5] = Cell::Text(parties.seller_tax_code.clone());
            row[6] = Cell::Text(parties.seller_name.clone());
            row[7] = Cell::Text(parties.seller_address.clone());
            row[8] = Cell::Text(parties.buyer_tax_code.clone());
            row[9] = Cell::Text(parties.buyer_name.clone());
            row[10] = Cell::Text(parties.buyer_address.clone());
            row[11] = Cell::Text(currency(detail.as_ref()));
            row[12] = Cell::Text(invoice.status.to_string());
        };

        let groups = detail
            .as_ref()
            .map(|detail| detail.tax_groups.clone())
            .unwrap_or_default();
        if groups.is_empty() {
            let mut row = vec![Cell::Empty; VAT_HEADER.len()];
            identity(&mut row);
            if let Some(detail) = detail {
                row[14] = Cell::Money(detail.before_tax);
                row[15] = Cell::Money(detail.tax);
                row[16] = Cell::Money(detail.total);
            }
            rows.push(row);
            continue;
        }

        for group in groups {
            let mut row = vec![Cell::Empty; VAT_HEADER.len()];
            identity(&mut row);
            row[13] = Cell::Text(group.rate);
            row[14] = Cell::Money(group.amount);
            row[15] = Cell::Money(group.tax);
            row[16] = Cell::Money(group.amount + group.tax);
            rows.push(row);
        }
    }
    rows
}

// ---------------------------------------------------------------------- writing

/// The whole workbook as bytes, ready to be written to a file. Invoices are
/// ordered by date then number, which is how a tax officer reads them.
pub fn build(
    invoices: &[(Invoice, Option<InvoiceDetail>)],
    range: DateRange,
    sheets: &[ExportSheet],
) -> Result<Vec<u8>, XlsxError> {
    let mut invoices = invoices.to_vec();
    invoices.sort_by(|left, right| {
        (left.0.issued_on, &left.0.number).cmp(&(right.0.issued_on, &right.0.number))
    });

    let tables: Vec<Table> = tables(&invoices, sheets);
    let mut workbook = Workbook::new();
    for table in &tables {
        write_table(&mut workbook, table, range)?;
    }
    workbook.save_to_buffer()
}

/// The chosen sheets, in the order the old app wrote them. An empty selection
/// still writes the invoice list, so an export is never an empty file.
pub fn tables(invoices: &[(Invoice, Option<InvoiceDetail>)], sheets: &[ExportSheet]) -> Vec<Table> {
    let wanted = |sheet: ExportSheet| sheets.is_empty() || sheets.contains(&sheet);
    let mut tables = Vec::new();
    if wanted(ExportSheet::InvoiceDetail) {
        tables.push(Table {
            name: ExportSheet::InvoiceDetail.sheet_name(),
            title: DETAIL_TITLE,
            header: &DETAIL_HEADER,
            rows: detail_rows(invoices),
            money: &DETAIL_MONEY,
            centered: &DETAIL_CENTERED,
        });
    }
    if wanted(ExportSheet::InvoiceList) {
        tables.push(Table {
            name: ExportSheet::InvoiceList.sheet_name(),
            title: SUMMARY_TITLE,
            header: &SUMMARY_HEADER,
            rows: summary_rows(invoices),
            money: &SUMMARY_MONEY,
            centered: &SUMMARY_CENTERED,
        });
    }
    if wanted(ExportSheet::ProductList) {
        tables.push(Table {
            name: ExportSheet::ProductList.sheet_name(),
            title: PRODUCT_TITLE,
            header: &PRODUCT_HEADER,
            rows: product_rows(invoices),
            money: &PRODUCT_MONEY,
            centered: &PRODUCT_CENTERED,
        });
    }
    if wanted(ExportSheet::VatSummary) {
        tables.push(Table {
            name: ExportSheet::VatSummary.sheet_name(),
            title: VAT_TITLE,
            header: &VAT_HEADER,
            rows: vat_rows(invoices),
            money: &VAT_MONEY,
            centered: &VAT_CENTERED,
        });
    }
    tables
}

fn write_table(workbook: &mut Workbook, table: &Table, range: DateRange) -> Result<(), XlsxError> {
    // Rows go to a temp file as they are written, so a 30 000-invoice export
    // holds one row plus the unique strings instead of the whole sheet.
    let sheet = workbook.add_worksheet_with_low_memory()?;
    sheet.set_name(table.name)?;

    let title = Format::new()
        .set_bold()
        .set_font_size(14)
        .set_align(FormatAlign::Center);
    let scope = Format::new().set_align(FormatAlign::Center);
    let header = Format::new()
        .set_bold()
        .set_text_wrap()
        .set_align(FormatAlign::Center)
        .set_align(FormatAlign::VerticalCenter)
        .set_border(FormatBorder::Thin)
        .set_background_color("#F8CBAC");
    let text = Format::new().set_border(FormatBorder::Thin);
    let centered = Format::new()
        .set_border(FormatBorder::Thin)
        .set_align(FormatAlign::Center);
    let money = Format::new()
        .set_border(FormatBorder::Thin)
        .set_num_format("#,##0");
    let total = Format::new()
        .set_bold()
        .set_border(FormatBorder::Thin)
        .set_num_format("#,##0");

    let last = (table.header.len() - 1) as u16;
    sheet.merge_range(0, 0, 0, last, table.title, &title)?;
    sheet.merge_range(
        1,
        0,
        1,
        last,
        &format!(
            "Từ ngày {} đến ngày {}",
            range.from.format("%d/%m/%Y"),
            range.to.format("%d/%m/%Y")
        ),
        &scope,
    )?;

    for (column, name) in table.header.iter().enumerate() {
        sheet.write_string_with_format(3, column as u16, *name, &header)?;
        let width = if table.money.contains(&column) {
            16.
        } else if table.centered.contains(&column) {
            13.
        } else {
            30.
        };
        sheet.set_column_width(column as u16, width)?;
    }

    for (offset, row) in table.rows.iter().enumerate() {
        let index = (offset + 4) as u32;
        for (column, cell) in row.iter().enumerate() {
            let column16 = column as u16;
            match cell {
                Cell::Empty => {}
                Cell::Text(value) => {
                    let format = if table.centered.contains(&column) {
                        &centered
                    } else {
                        &text
                    };
                    sheet.write_string_with_format(index, column16, value, format)?;
                }
                Cell::Money(value) => {
                    sheet.write_number_with_format(index, column16, *value, &money)?;
                }
                Cell::Number(value) => {
                    sheet.write_number_with_format(index, column16, *value, &centered)?;
                }
            }
        }
    }

    let totals_row = (table.rows.len() + 4) as u32;
    if !table.money.is_empty() {
        sheet.write_string_with_format(totals_row, 0, "TỔNG CỘNG", &total)?;
        for column in table.money {
            let sum: f64 = table
                .rows
                .iter()
                .map(|row| match row.get(*column) {
                    Some(Cell::Money(value)) => *value,
                    _ => 0.0,
                })
                .sum();
            sheet.write_number_with_format(totals_row, *column as u16, sum, &total)?;
        }
    }

    sheet.set_freeze_panes(4, 0)?;
    if !table.rows.is_empty() {
        sheet.autofilter(
            3,
            0,
            totals_row.saturating_sub(1),
            (table.header.len() - 1) as u16,
        )?;
    }
    Ok(())
}

// ------------------------------------------------------------------------ bits

struct Parties {
    seller_tax_code: String,
    seller_name: String,
    seller_address: String,
    buyer_tax_code: String,
    buyer_name: String,
    buyer_address: String,
    /// The other side of the trade: the seller in a purchase book, the buyer in
    /// a sold one.
    counterparty_tax_code: String,
    counterparty_name: String,
}

/// Both parties of one invoice: the stored detail knows them, a row without one
/// falls back to what the list itself carried.
fn parties(invoice: &Invoice, detail: Option<&InvoiceDetail>) -> Parties {
    let pick = |value: Option<String>, fallback: &str| {
        value
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| fallback.to_string())
    };
    let seller_name = pick(
        detail.map(|detail| detail.seller.name.clone()),
        match invoice.side {
            InvoiceSide::Purchase => &invoice.partner_name,
            InvoiceSide::Sold => "",
        },
    );
    let buyer_name = pick(
        detail.map(|detail| detail.buyer.name.clone()),
        match invoice.side {
            InvoiceSide::Sold => &invoice.partner_name,
            InvoiceSide::Purchase => "",
        },
    );
    let (counterparty_tax_code, counterparty_name) = match invoice.side {
        InvoiceSide::Purchase => (invoice.seller_tax_code.clone(), seller_name.clone()),
        InvoiceSide::Sold => (invoice.partner_tax_code.clone(), buyer_name.clone()),
    };

    Parties {
        seller_tax_code: invoice.seller_tax_code.clone(),
        seller_name,
        seller_address: pick(detail.map(|detail| detail.seller.address.clone()), ""),
        buyer_tax_code: pick(
            detail.map(|detail| detail.buyer.tax_code.clone()),
            match invoice.side {
                InvoiceSide::Sold => &invoice.partner_tax_code,
                InvoiceSide::Purchase => "",
            },
        ),
        buyer_name,
        buyer_address: pick(detail.map(|detail| detail.buyer.address.clone()), ""),
        counterparty_tax_code,
        counterparty_name,
    }
}

fn discount(detail: &InvoiceDetail) -> f64 {
    detail.items.iter().map(|item| item.discount).sum()
}

fn currency(detail: Option<&InvoiceDetail>) -> String {
    detail
        .map(|detail| detail.currency.clone())
        .filter(|currency| !currency.is_empty())
        .unwrap_or_else(|| "VND".into())
}

#[cfg(test)]
mod tests {
    use super::{Cell, build, detail_rows, product_rows, summary_rows, tables, vat_rows};
    use crate::application::ExportSheet;
    use crate::domain::{DateRange, Invoice, InvoiceDetail, InvoiceSide, InvoiceStatus};
    use chrono::NaiveDate;

    fn invoice(number: &str) -> Invoice {
        Invoice {
            id: format!("i{number}"),
            company_id: "c1".into(),
            side: InvoiceSide::Purchase,
            number: number.into(),
            symbol: "C26TLV".into(),
            symbol_template: "1".into(),
            seller_tax_code: "0106180909".into(),
            issued_on: NaiveDate::from_ymd_opt(2026, 8, 14).unwrap(),
            partner_name: "Bên bán".into(),
            partner_tax_code: "0106180909".into(),
            status: InvoiceStatus::New,
            total_vnd: 1_200_000,
            detail_loaded: false,
            file_path: None,
        }
    }

    fn detail() -> InvoiceDetail {
        InvoiceDetail::from_json(
            r#"{"shdon": 783, "khhdon": "C26TLV", "nbmst": "0106180909",
                "nbten": "CÔNG TY BÁN", "nbdchi": "Hà Nội",
                "nmmst": "2803238388", "nmten": "CÔNG TY MUA", "nmdchi": "Thanh Hóa",
                "tdlap": "2026-08-14T00:00:00Z",
                "tgtcthue": 1111111, "tgtthue": 88889, "tgtttbso": 1200000,
                "hdhhdvu": [
                    {"stt": 1, "ten": "A", "dvtinh": "Gói", "sluong": 1, "dgia": 1111111,
                     "ltsuat": "8%", "thtien": 1111111, "tthue": 88889, "stckhau": 0},
                    {"stt": 2, "ten": "B", "dvtinh": "Cái", "sluong": 2, "dgia": 500,
                     "ltsuat": "8%", "thtien": 1000, "tthue": 80, "stckhau": 0}],
                "thttltsuat": [{"tsuat": "8%", "thtien": 1111111, "tthue": 88889}]}"#,
        )
        .expect("detail")
    }

    #[test]
    fn the_detail_sheet_writes_the_invoice_once_per_invoice() {
        let rows = detail_rows(&[(invoice("783"), Some(detail()))]);
        assert_eq!(rows.len(), 2, "one row per item");
        assert_eq!(rows[0][3], Cell::Text("783".into()));
        assert_eq!(rows[0][6], Cell::Text("CÔNG TY BÁN".into()));
        assert_eq!(rows[0][11], Cell::Money(1_111_111.));
        assert_eq!(rows[1][3], Cell::Empty, "the invoice is not repeated");
        assert_eq!(rows[1][23], Cell::Text("B".into()));
        assert_eq!(rows[1][28], Cell::Money(1000.));
    }

    #[test]
    fn the_summary_sheet_has_one_row_and_the_first_line_as_its_note() {
        let rows = summary_rows(&[(invoice("783"), Some(detail()))]);
        assert_eq!(rows.len(), 1);
        assert!(matches!(&rows[0][0], Cell::Text(value) if value.ends_with("783-0106180909")));
        assert_eq!(rows[0][13], Cell::Text("A".into()), "the note is item 1");
        assert_eq!(rows[0][9], Cell::Money(1_200_000.));
    }

    #[test]
    fn the_product_sheet_is_one_row_per_line_with_the_invoice_repeated() {
        let rows = product_rows(&[(invoice("783"), Some(detail()))]);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0][3], Cell::Text("783".into()));
        assert_eq!(rows[1][3], Cell::Text("783".into()), "repeated here");
        assert_eq!(rows[1][15], Cell::Text("B".into()));
        // An invoice without a detail contributes no products.
        assert!(product_rows(&[(invoice("42"), None)]).is_empty());
    }

    #[test]
    fn the_vat_sheet_is_one_row_per_rate() {
        let rows = vat_rows(&[(invoice("783"), Some(detail()))]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][13], Cell::Text("8%".into()));
        assert_eq!(rows[0][14], Cell::Money(1_111_111.));

        // A row without a tax breakdown still gets its totals.
        let rows = vat_rows(&[(invoice("42"), None)]);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][16], Cell::Empty);
    }

    #[test]
    fn only_the_chosen_sheets_are_built() {
        let pairs = [(invoice("783"), Some(detail()))];
        assert_eq!(tables(&pairs, &ExportSheet::ALL).len(), 4);
        assert_eq!(tables(&pairs, &[ExportSheet::InvoiceList]).len(), 1);
        assert_eq!(
            tables(&pairs, &[ExportSheet::InvoiceList])[0].name,
            "Tong Hop HD"
        );
        // Nothing chosen means the invoice list, never an empty workbook.
        assert_eq!(tables(&pairs, &[]).len(), 4);
    }

    #[test]
    fn the_workbook_holds_four_sheets() {
        let range = DateRange::new(
            NaiveDate::from_ymd_opt(2026, 8, 1).unwrap(),
            NaiveDate::from_ymd_opt(2026, 8, 31).unwrap(),
        );
        let bytes = build(
            &[(invoice("783"), Some(detail()))],
            range,
            &ExportSheet::ALL,
        )
        .expect("workbook");
        assert!(bytes.starts_with(b"PK"), "xlsx is a zip");
        assert!(bytes.len() > 8_000, "four sheets, not one empty file");
    }
}
