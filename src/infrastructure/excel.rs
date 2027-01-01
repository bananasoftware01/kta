//! Excel export: one workbook, straight from the store.
//!
//! The sheets are the old app's, column for column, so a file exported here
//! reads the same as one exported there: the same rows, the same figures, the
//! same invoice number padding and the same fallbacks when a figure is missing.
//!
//! - `Hoa don Chi tiet SP` — one row per invoice line, the invoice written on
//!   its first line only.
//! - `DS hoa don` — one row per invoice with every list field, including the
//!   related invoice and lookup columns.
//! - `Tong Hop HD` — one row per invoice, with its first line as the note.
//! - `DS san pham` — one row per line, invoice identity repeated.
//! - `Bảng kê vat` — one row per invoice and tax rate.
//!
//! `rows()` returns plain cells so the shape of each sheet is testable without
//! reading a spreadsheet back.

use chrono::NaiveDate;
use rust_xlsxwriter::{Format, FormatAlign, FormatBorder, Workbook, XlsxError};

use crate::application::{ExcelExport, ExportSheet, RepositoryError, RepositoryResult};
use crate::domain::{
    Company, DateRange, DetailExport, DetailItem, Invoice, InvoiceDetail, InvoiceSide, TaxGroup,
    printed_number,
};

/// The port implementation the composition root hands to the UI.
pub struct ExcelExporter;

impl ExcelExport for ExcelExporter {
    fn workbook(
        &self,
        invoices: &[(Invoice, Option<InvoiceDetail>)],
        range: DateRange,
        sheets: &[ExportSheet],
        company: &Company,
    ) -> RepositoryResult<Vec<u8>> {
        build(invoices, range, sheets, company)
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
    /// A real date, so the column sorts and filters as a date.
    Date(NaiveDate),
}

/// One sheet, ready to be written.
pub struct Table {
    /// The sheet tab's name.
    pub name: &'static str,
    title: &'static str,
    header: &'static [&'static str],
    rows: Vec<Vec<Cell>>,
    /// Columns that hold money: numbered with thousands separators.
    money: &'static [usize],
    /// Columns summed in the total row.
    totals: &'static [usize],
    /// Columns that read better centred (codes, dates, counters).
    centered: &'static [usize],
}

/// What one invoice and its stored detail say, read the way the old app's
/// spreadsheet read the portal's JSON.
struct Facts<'a> {
    invoice: &'a Invoice,
    detail: Option<&'a InvoiceDetail>,
    /// The exporting company: the invoice's own side, which the list row names
    /// but the detail only sometimes does.
    company: &'a Company,
}

impl<'a> Facts<'a> {
    fn new(invoice: &'a Invoice, detail: Option<&'a InvoiceDetail>, company: &'a Company) -> Self {
        Self {
            invoice,
            detail,
            company,
        }
    }

    /// The detail's own facts; a page without a stored detail still exports,
    /// with the figures the list row carried.
    fn export(&self) -> Option<&DetailExport> {
        self.detail.map(|detail| &detail.export)
    }

    fn number(&self) -> String {
        let printed = self
            .detail
            .map(|detail| detail.number.clone())
            .filter(|number| !number.is_empty())
            .unwrap_or_else(|| self.invoice.number.clone());
        printed_number(&printed)
    }

    fn symbol(&self) -> String {
        self.detail
            .map(|detail| detail.symbol.clone())
            .filter(|symbol| !symbol.is_empty())
            .unwrap_or_else(|| self.invoice.symbol.clone())
    }

    /// Mẫu số (`hdon`, the template) — `1` for the common form.
    fn template(&self) -> String {
        self.invoice.symbol_template.clone()
    }

    fn date(&self) -> NaiveDate {
        self.invoice.issued_on
    }

    fn seller_tax_code(&self) -> String {
        self.detail
            .map(|detail| detail.seller.tax_code.clone())
            .filter(|code| !code.is_empty())
            .unwrap_or_else(|| self.invoice.seller_tax_code.clone())
    }

    fn seller_name(&self) -> String {
        match self.export() {
            Some(export) if !export.seller_name.is_empty() => export.seller_name.clone(),
            _ if self.invoice.side == InvoiceSide::Purchase => self.invoice.partner_name.clone(),
            _ => self.company.name.clone(),
        }
    }

    fn seller_address(&self) -> String {
        self.export()
            .map(|export| export.seller_address.clone())
            .unwrap_or_default()
    }

    /// `nmmst || nmcmnd`: an individual buyer has an ID number, not a tax code.
    fn buyer_tax_code(&self) -> String {
        let detail = self.detail;
        let stored = detail
            .map(|detail| {
                if detail.buyer.tax_code.is_empty() {
                    detail.export.buyer_ident.clone()
                } else {
                    detail.buyer.tax_code.clone()
                }
            })
            .filter(|code| !code.is_empty());
        match (stored, self.invoice.side) {
            (Some(code), _) => code,
            (None, InvoiceSide::Sold) => self.invoice.partner_tax_code.clone(),
            (None, InvoiceSide::Purchase) => self.company.settings.tax_code.clone(),
        }
    }

    fn buyer_name(&self) -> String {
        let stored = self
            .detail
            .map(|detail| detail.buyer.name.clone())
            .filter(|name| !name.is_empty());
        match (stored, self.invoice.side) {
            (Some(name), _) => name,
            (None, InvoiceSide::Sold) => self.invoice.partner_name.clone(),
            (None, InvoiceSide::Purchase) => self.company.name.clone(),
        }
    }

    fn buyer_address(&self) -> String {
        self.export()
            .map(|export| export.buyer_address.clone())
            .unwrap_or_default()
    }

    /// The other side of the trade: the seller in a purchase book, the buyer in
    /// a sold one.
    fn counterparty_tax_code(&self) -> String {
        match self.invoice.side {
            InvoiceSide::Purchase => self.seller_tax_code(),
            InvoiceSide::Sold => self.buyer_tax_code(),
        }
    }

    fn counterparty_name(&self) -> String {
        match self.invoice.side {
            InvoiceSide::Purchase => self.seller_name(),
            InvoiceSide::Sold => self.buyer_name(),
        }
    }

    fn before_tax(&self) -> Option<f64> {
        self.export().and_then(|export| export.before_tax)
    }

    /// The invoice's tax; `0` when it states none, which is what the old app
    /// wrote and what the total row then sums.
    fn tax(&self) -> f64 {
        self.export().and_then(|export| export.tax).unwrap_or(0.0)
    }

    fn discount(&self) -> Option<f64> {
        self.export().and_then(|export| export.discount_total)
    }

    fn fee(&self) -> Option<f64> {
        self.export().and_then(|export| export.fee)
    }

    /// `tgtttbso`, falling back to the pre-tax total like the old app did.
    fn total(&self) -> f64 {
        let stated = self.export().and_then(|export| export.total);
        match stated.or(self.before_tax()) {
            Some(total) => total,
            // Without a detail the list row's payable total is all there is.
            None => self.invoice.total_vnd as f64,
        }
    }

    fn currency(&self) -> String {
        self.export()
            .map(|export| export.currency.clone())
            .unwrap_or_default()
    }

    /// `tgia`, and 1 when the invoice trades in đồng like every other.
    fn exchange_rate(&self) -> f64 {
        match self.export().map(|export| export.exchange_rate) {
            Some(rate) if rate > 0.0 => rate,
            _ => 1.0,
        }
    }

    /// `tgia` as stored: the products sheet kept the invoice's own figure and
    /// left the cell empty when it carried none.
    fn stored_exchange_rate(&self) -> Option<f64> {
        self.export()
            .map(|export| export.exchange_rate)
            .filter(|rate| *rate > 0.0)
    }

    fn status(&self) -> String {
        self.invoice.status.to_string()
    }

    fn check_result(&self) -> String {
        self.export()
            .map(|export| export.check_result.clone())
            .unwrap_or_default()
    }

    fn related(&self) -> String {
        let from_detail = self
            .export()
            .map(|export| export.related.display())
            .unwrap_or_default();
        if from_detail.is_empty() {
            self.invoice.related.display()
        } else {
            from_detail
        }
    }

    fn payment(&self) -> String {
        self.export()
            .map(|export| export.payment.clone())
            .unwrap_or_default()
    }

    fn license_plate(&self) -> String {
        self.export()
            .map(|export| export.license_plate.clone())
            .unwrap_or_default()
    }

    fn other_info(&self) -> String {
        self.export()
            .map(|export| export.other.clone())
            .unwrap_or_default()
    }

    fn lookup_url(&self) -> String {
        self.export()
            .map(|export| export.lookup_url.clone())
            .unwrap_or_default()
    }

    fn lookup_code(&self) -> String {
        self.export()
            .map(|export| export.lookup_code.clone())
            .unwrap_or_default()
    }

    fn branch(&self) -> (String, String, String) {
        match self.export() {
            Some(export) => (
                export.branch_name.clone(),
                export.branch_address.clone(),
                export.branch_tax_code.clone(),
            ),
            None => (String::new(), String::new(), String::new()),
        }
    }

    fn items(&self) -> &[DetailItem] {
        self.detail
            .map(|detail| detail.items.as_slice())
            .unwrap_or_default()
    }

    /// The note the old app printed: the first line's name.
    fn note(&self) -> String {
        self.items().first().map(product_name).unwrap_or_default()
    }
}

/// The line's name with the invoice's own `GChu` note after it.
fn product_name(item: &DetailItem) -> String {
    if item.note.is_empty() {
        item.name.clone()
    } else {
        format!("{} {}", item.name, item.note)
    }
}

// ----------------------------------------------------------------- list sheet

const LIST_TITLE: &str = "DANH SÁCH HÓA ĐƠN";
const LIST_HEADER: [&str; 32] = [
    "LOẠI HÓA ĐƠN",
    "STT",
    "MẪU SỐ",
    "KÝ HIỆU",
    "SỐ",
    "NGÀY LẬP",
    "NGÀY KÝ",
    "MST NGƯỜI BÁN",
    "TÊN NGƯỜI BÁN",
    "ĐỊA CHỈ NGƯỜI BÁN",
    "MST NGƯỜI MUA",
    "TÊN NGƯỜI MUA",
    "ĐỊA CHỈ NGƯỜI MUA",
    "TỔNG TIỀN CHƯA THUẾ",
    "TỔNG TIỀN THUẾ",
    "TỔNG CKTM",
    "TỔNG PHÍ",
    "TỔNG THANH TOÁN",
    "TIỀN TỆ",
    "TỶ GIÁ",
    "TRẠNG THÁI",
    "KQ KIỂM TRA",
    "Hình thức thanh toán",
    "Có XML",
    "Hóa đơn liên quan",
    "Biển số",
    "THÔNG TIN KHÁC",
    "Link tra cứu",
    "Mã tra cứu",
    "Tên chi nhánh",
    "Địa chỉ chi nhánh",
    "MST chi nhánh",
];
const LIST_MONEY: [usize; 5] = [13, 14, 15, 16, 17];
const LIST_CENTERED: [usize; 8] = [1, 2, 3, 4, 5, 6, 19, 23];

/// The old app's `DS hoa don` sheet: one row per invoice, every list field
/// from the portal, with the related invoice and lookup columns it carries.
pub fn list_rows(
    invoices: &[(Invoice, Option<InvoiceDetail>)],
    company: &Company,
) -> Vec<Vec<Cell>> {
    invoices
        .iter()
        .enumerate()
        .map(|(index, (invoice, detail))| {
            let facts = Facts::new(invoice, detail.as_ref(), company);
            let kind = if is_cash_register_symbol(&facts.symbol()) {
                "HĐ từ máy tính tiền"
            } else {
                "HĐ điện tử"
            };
            vec![
                text(kind),
                Cell::Number((index + 1) as f64),
                number_or_blank(&facts.template()),
                text(&facts.symbol()),
                text(&facts.number()),
                Cell::Date(facts.date()),
                Cell::Date(facts.date()),
                text(&facts.seller_tax_code()),
                text(&facts.seller_name()),
                text(&facts.seller_address()),
                text(&facts.buyer_tax_code()),
                text(&facts.buyer_name()),
                text(&facts.buyer_address()),
                money(facts.before_tax()),
                Cell::Money(facts.tax()),
                money(facts.discount()),
                money(facts.fee()),
                Cell::Money(facts.total()),
                text(&facts.currency()),
                Cell::Number(facts.exchange_rate()),
                text(&facts.status()),
                text(&facts.check_result()),
                text(&facts.payment()),
                text(if invoice.file_path.is_some() {
                    "Có"
                } else {
                    "Không"
                }),
                text(&facts.related()),
                text(&facts.license_plate()),
                text(&facts.other_info()),
                text(&facts.lookup_url()),
                text(&facts.lookup_code()),
                text(&facts.branch().0),
                text(&facts.branch().1),
                text(&facts.branch().2),
            ]
        })
        .collect()
}

/// Cash-register invoices have `M` at the type position of their symbol, the
/// same rule the portal query uses to choose its `sco-query` source.
fn is_cash_register_symbol(symbol: &str) -> bool {
    let chars: Vec<char> = symbol.trim().chars().collect();
    let position = if chars.first().is_some_and(|ch| ch.is_ascii_digit()) {
        4
    } else {
        3
    };
    chars
        .get(position)
        .is_some_and(|ch| ch.eq_ignore_ascii_case(&'M'))
}

// ---------------------------------------------------------------- detail sheet

const DETAIL_TITLE: &str = "DANH SÁCH CHI TIẾT HÓA ĐƠN (kèm sản phẩm)";
const DETAIL_HEADER: [&str; 33] = [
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
    "Tên chi nhánh",
    "Địa chỉ chi nhánh",
    "MST chi nhánh",
];
const DETAIL_MONEY: [usize; 8] = [11, 12, 13, 14, 15, 26, 28, 29];
const DETAIL_TOTALS: [usize; 7] = [11, 12, 13, 14, 15, 28, 29];
const DETAIL_CENTERED: [usize; 6] = [1, 2, 3, 4, 17, 18];

/// The detail sheet's rows: the invoice on its first line, the item on every
/// line. An invoice with no stored lines still gets one row, so it is never
/// silently missing from the export.
pub fn detail_rows(
    invoices: &[(Invoice, Option<InvoiceDetail>)],
    company: &Company,
) -> Vec<Vec<Cell>> {
    let mut rows = Vec::new();
    for (index, (invoice, detail)) in invoices.iter().enumerate() {
        let facts = Facts::new(invoice, detail.as_ref(), company);
        let items = facts.items();
        let groups = if items.is_empty() {
            invoice_groups(detail.as_ref())
        } else {
            Vec::new()
        };
        let lines = if items.is_empty() { 1 } else { items.len() };

        for line in 0..lines {
            let mut row = vec![Cell::Empty; DETAIL_HEADER.len()];
            if line == 0 {
                let (branch_name, branch_address, branch_tax_code) = facts.branch();
                row[0] = Cell::Number((index + 1) as f64);
                row[1] = number_or_blank(&facts.template());
                row[2] = text(&facts.symbol());
                row[3] = text(&facts.number());
                row[4] = Cell::Date(facts.date());
                row[5] = text(&facts.seller_tax_code());
                row[6] = text(&facts.seller_name());
                row[7] = text(&facts.seller_address());
                row[8] = text(&facts.buyer_tax_code());
                row[9] = text(&facts.buyer_name());
                row[10] = text(&facts.buyer_address());
                row[11] = money(facts.before_tax());
                row[12] = Cell::Money(facts.tax());
                row[13] = money(facts.discount());
                row[14] = money(facts.fee());
                row[15] = Cell::Money(facts.total());
                row[16] = text(&facts.currency());
                row[17] = Cell::Number(facts.exchange_rate());
                row[18] = text(&facts.status());
                row[19] = text(&facts.check_result());
                row[20] = text(&facts.related());
                row[30] = text(&branch_name);
                row[31] = text(&branch_address);
                row[32] = text(&branch_tax_code);
            }

            if let Some(item) = items.get(line) {
                row[21] = text(item.kind_label());
                row[22] = text(&item.code);
                row[23] = text(&product_name(item));
                row[24] = text(&item.unit);
                row[25] = if item.quantity_absent {
                    Cell::Empty
                } else {
                    Cell::Number(item.quantity)
                };
                row[26] = Cell::Money(item.price);
                row[27] = text(&item.tax_rate);
                row[28] = Cell::Money(signed(item.kind, item.amount));
                row[29] = Cell::Money(signed(item.kind, item.tax));
            } else if groups.len() > 1 && line < groups.len() {
                // A detail page without lines: one row per rate the invoice states.
                let group = &groups[line];
                row[23] = text(&format!("Thuế suất {}", group.rate));
                row[27] = text(&group.rate);
                row[28] = Cell::Money(group.amount);
                row[29] = Cell::Money(group.tax);
            }
            rows.push(row);
        }
    }
    rows
}

// --------------------------------------------------------------- summary sheet

const SUMMARY_TITLE: &str = "TỔNG HỢP HÓA ĐƠN";
/// The old app titled the two party columns after the side being exported.
const SUMMARY_HEADER_PURCHASE: [&str; 14] = [
    "Ngày hóa đơn - số hóa đơn - MST",
    "Số hóa đơn",
    "Ngày hóa đơn",
    "MST người bán",
    "Tên người bán",
    "Giá trị chưa có thuế",
    "Chiết khấu",
    "Tổng tiền phí",
    "Thuế GTGT",
    "Tổng thanh toán",
    "Đơn vị tiền tệ",
    "Tỷ giá",
    "Trạng thái hóa đơn",
    "Diễn giải",
];
const SUMMARY_HEADER_SOLD: [&str; 14] = [
    "Ngày hóa đơn - số hóa đơn - MST",
    "Số hóa đơn",
    "Ngày hóa đơn",
    "MST người mua",
    "Tên người mua",
    "Giá trị chưa có thuế",
    "Chiết khấu",
    "Tổng tiền phí",
    "Thuế GTGT",
    "Tổng thanh toán",
    "Đơn vị tiền tệ",
    "Tỷ giá",
    "Trạng thái hóa đơn",
    "Diễn giải",
];
const SUMMARY_MONEY: [usize; 5] = [5, 6, 7, 8, 9];
const SUMMARY_CENTERED: [usize; 4] = [1, 2, 11, 12];

/// One row per invoice; the first line of the invoice is the note, which is
/// what the old app's `DIỄN GIẢI` column held.
pub fn summary_rows(
    invoices: &[(Invoice, Option<InvoiceDetail>)],
    company: &Company,
) -> Vec<Vec<Cell>> {
    invoices
        .iter()
        .map(|(invoice, detail)| {
            let facts = Facts::new(invoice, detail.as_ref(), company);
            let date = day_text(facts.date());
            vec![
                Cell::Text(format!(
                    "{date}-{}-{}",
                    facts.number(),
                    facts.counterparty_tax_code()
                )),
                Cell::Text(facts.number()),
                Cell::Date(facts.date()),
                text(&facts.counterparty_tax_code()),
                text(&facts.counterparty_name()),
                money(facts.before_tax()),
                money(facts.discount()),
                money(facts.fee()),
                Cell::Money(facts.tax()),
                Cell::Money(facts.total()),
                text(&facts.currency()),
                Cell::Number(facts.exchange_rate()),
                text(&facts.status()),
                text(&facts.note()),
            ]
        })
        .collect()
}

// --------------------------------------------------------------- products sheet

const PRODUCT_TITLE: &str = "DANH SÁCH SẢN PHẨM";
const PRODUCT_HEADER: [&str; 30] = [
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
    "THÔNG TIN KHÁC",
    "Loại hàng hoá đặc trưng",
    "Tên chi nhánh",
    "Địa chỉ chi nhánh",
    "MST chi nhánh",
];
const PRODUCT_MONEY: [usize; 3] = [21, 23, 24];
const PRODUCT_CENTERED: [usize; 6] = [1, 2, 3, 4, 11, 12];

/// Every line of every invoice, with the invoice repeated, so the sheet can be
/// filtered and pivoted on any invoice field.
pub fn product_rows(
    invoices: &[(Invoice, Option<InvoiceDetail>)],
    company: &Company,
) -> Vec<Vec<Cell>> {
    let mut rows = Vec::new();
    let mut counter = 0;
    for (invoice, detail) in invoices {
        let facts = Facts::new(invoice, detail.as_ref(), company);
        let (branch_name, branch_address, branch_tax_code) = facts.branch();
        for item in facts.items() {
            counter += 1;
            rows.push(vec![
                Cell::Number(counter as f64),
                number_or_blank(&facts.template()),
                text(&facts.symbol()),
                text(&facts.number()),
                Cell::Date(facts.date()),
                text(&facts.seller_tax_code()),
                text(&facts.seller_name()),
                text(&facts.seller_address()),
                text(&facts.buyer_tax_code()),
                text(&facts.buyer_name()),
                text(&facts.buyer_address()),
                text(&facts.currency()),
                money(facts.stored_exchange_rate()),
                text(&facts.status()),
                text(&facts.check_result()),
                text(&facts.related()),
                text(item.kind_label()),
                text(&item.code),
                text(&product_name(item)),
                text(&item.unit),
                if item.quantity_absent {
                    Cell::Empty
                } else {
                    Cell::Number(item.quantity)
                },
                Cell::Money(item.price),
                text(&item.tax_rate),
                Cell::Money(signed(item.kind, item.amount)),
                Cell::Money(signed(item.kind, item.tax)),
                text(&item.other),
                text(&item.kind_of_goods),
                text(&branch_name),
                text(&branch_address),
                text(&branch_tax_code),
            ]);
        }
    }
    rows
}

// -------------------------------------------------------------------- vat sheet

const VAT_TITLE: &str = "BẢNG KÊ THUẾ GTGT";
const VAT_HEADER: [&str; 20] = [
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
    "KẾT QUẢ KIỂM TRA HÓA ĐƠN",
    "HÓA ĐƠN LIÊN QUAN",
    "THUẾ SUẤT",
    "TIỀN CHƯA THUẾ",
    "TIỀN THUẾ",
    "TỔNG TIỀN",
];
const VAT_MONEY: [usize; 3] = [17, 18, 19];
const VAT_CENTERED: [usize; 5] = [1, 2, 3, 4, 12];

/// One row per invoice and tax rate — the shape a VAT return is read from.
pub fn vat_rows(
    invoices: &[(Invoice, Option<InvoiceDetail>)],
    company: &Company,
) -> Vec<Vec<Cell>> {
    let mut rows = Vec::new();
    let mut counter = 0;
    for (invoice, detail) in invoices {
        let facts = Facts::new(invoice, detail.as_ref(), company);
        for group in vat_groups(detail.as_ref()) {
            counter += 1;
            let currency = facts.currency();
            rows.push(vec![
                Cell::Number(counter as f64),
                number_or_blank(&facts.template()),
                text(&facts.symbol()),
                text(&facts.number()),
                Cell::Date(facts.date()),
                text(&facts.seller_tax_code()),
                text(&facts.seller_name()),
                text(&facts.seller_address()),
                text(&facts.buyer_tax_code()),
                text(&facts.buyer_name()),
                text(&facts.buyer_address()),
                text(if currency.is_empty() {
                    "VND"
                } else {
                    &currency
                }),
                Cell::Number(facts.exchange_rate()),
                text(&facts.status()),
                text(&facts.check_result()),
                text(&facts.related()),
                text(&group.rate),
                Cell::Money(group.amount),
                Cell::Money(group.tax),
                Cell::Money(group.amount + group.tax),
            ]);
        }
    }
    rows
}

// ------------------------------------------------------------------ tax groups

/// The rate a display group prints: the invoice's own label, or `0%`.
fn display_rate(label: &str) -> String {
    if label.trim().is_empty() {
        "0%".to_string()
    } else {
        label.to_string()
    }
}

/// The invoice's stated rates, with the amount worked out from the tax when the
/// invoice only states the tax. Used for a detail page that has no lines.
fn invoice_groups(detail: Option<&InvoiceDetail>) -> Vec<TaxGroup> {
    let Some(detail) = detail else {
        return Vec::new();
    };
    let rate = |group: &TaxGroup| display_rate(&group.rate);
    let stated = |group: &TaxGroup| group.tax != 0.0 || group.amount != 0.0;
    let meaningful: Vec<&TaxGroup> = detail
        .tax_groups
        .iter()
        .filter(|group| stated(group))
        .collect();
    let active: Vec<&TaxGroup> = if meaningful.is_empty() {
        detail.tax_groups.iter().collect()
    } else {
        meaningful
    };
    let before_tax = detail.export.before_tax.unwrap_or(0.0);

    if active.is_empty() {
        let tax = detail.export.tax.unwrap_or(0.0);
        let label = if tax > 0.0 && before_tax > 0.0 {
            format!("{}%", (tax / before_tax * 100.0).round())
        } else {
            "0%".to_string()
        };
        return vec![TaxGroup {
            rate: label,
            amount: before_tax,
            tax,
        }];
    }

    let stated_total: f64 = active.iter().map(|group| group.amount).sum();
    if (before_tax == 0.0 || (stated_total - before_tax).abs() <= 1.0) && active.len() > 1 {
        return active
            .iter()
            .map(|group| TaxGroup {
                rate: rate(group),
                amount: group.amount,
                tax: group.tax,
            })
            .collect();
    }

    // Only the tax is trustworthy, so the amount is derived from it and the
    // rounding difference lands on the largest group.
    let mut calculated = 0.0;
    let mut groups: Vec<TaxGroup> = Vec::new();
    for group in &active {
        let fraction = crate::domain::parse_tax_rate(&group.rate);
        let amount = if fraction > 0.0 && group.tax != 0.0 {
            let amount = (group.tax / fraction).round();
            calculated += amount;
            amount
        } else {
            0.0
        };
        groups.push(TaxGroup {
            rate: rate(group),
            amount,
            tax: group.tax,
        });
    }
    if let Some(zero) = groups
        .iter_mut()
        .find(|group| crate::domain::parse_tax_rate(&group.rate) == 0.0)
    {
        zero.amount = (before_tax - calculated).max(0.0);
        calculated += zero.amount;
    }
    if before_tax > 0.0 && !groups.is_empty() {
        let difference = before_tax - calculated;
        if difference != 0.0 {
            let largest = groups
                .iter_mut()
                .fold(None::<&mut TaxGroup>, |largest, group| match largest {
                    Some(current) if current.amount >= group.amount => Some(current),
                    _ => Some(group),
                });
            if let Some(largest) = largest {
                largest.amount += difference;
            }
        }
    }
    let keep_empty = groups.len() == 1;
    groups.retain(|group| keep_empty || group.amount != 0.0 || group.tax != 0.0);
    groups
}

/// The rates a VAT return is read from: the lines grouped by rate, matched
/// against the invoice's own summary so the tax is the invoice's figure.
fn vat_groups(detail: Option<&InvoiceDetail>) -> Vec<TaxGroup> {
    let Some(detail) = detail else {
        // Without a stored detail the invoice still gets its row: the old app
        // took the figures from the list row, and there is no rate to name, so
        // the row is the invoice's identity and a 0% line.
        return vec![TaxGroup {
            rate: "0%".to_string(),
            amount: 0.0,
            tax: 0.0,
        }];
    };
    let lines: Vec<&DetailItem> = detail
        .items
        .iter()
        .filter(|item| !(item.kind == 4 && item.amount == 0.0 && item.tax == 0.0))
        .collect();

    let mut item_groups: Vec<TaxGroup> = Vec::new();
    for item in &lines {
        let rate = display_rate(&item.tax_label());
        let key = rate_key(&rate);
        // A discount or a credit note leaves the invoice's total in the negative,
        // and the group it lands in has to carry that sign.
        let is_discount = item.kind == 3 || item.amount < 0.0 || item.tax < 0.0;
        let amount = if is_discount {
            -item.amount.abs()
        } else {
            item.amount.abs()
        };
        let fraction = item.rate();
        let tax = if item.tax != 0.0 {
            if is_discount {
                -item.tax.abs()
            } else {
                item.tax.abs()
            }
        } else if fraction > 0.0 && amount != 0.0 {
            (amount * fraction).round()
        } else {
            0.0
        };
        match item_groups
            .iter_mut()
            .find(|group| rate_key(&group.rate) == key)
        {
            Some(group) => {
                group.amount += amount;
                group.tax += tax;
            }
            None => item_groups.push(TaxGroup { rate, amount, tax }),
        }
    }

    let stated = |group: &TaxGroup| group.tax != 0.0 || group.amount != 0.0;
    let meaningful: Vec<&TaxGroup> = detail
        .tax_groups
        .iter()
        .filter(|group| stated(group))
        .collect();
    let active: Vec<&TaxGroup> = if meaningful.is_empty() {
        detail.tax_groups.iter().collect()
    } else {
        meaningful
    };
    let matches = |left: &str, right: &str| {
        left == right || (left.starts_with("KHAC") && right.starts_with("KHAC"))
    };
    let unrepresented = active.iter().filter(|group| group.tax != 0.0).any(|group| {
        let key = rate_key(&group.rate);
        !item_groups
            .iter()
            .any(|item| matches(&key, &rate_key(&item.rate)))
    });

    if !item_groups.is_empty() && !unrepresented {
        for group in item_groups.iter_mut() {
            let key = rate_key(&group.rate);
            let stated = active
                .iter()
                .find(|other| matches(&key, &rate_key(&other.rate)));
            let Some(stated) = stated else {
                if group.rate_fraction() > 0.0 {
                    group.tax = (group.amount * group.rate_fraction()).round();
                } else {
                    group.tax = 0.0;
                }
                continue;
            };
            let rounded = (group.amount * group.rate_fraction()).round();
            if (stated.amount - group.amount).abs() <= 1.0 {
                group.tax = stated.tax;
            } else if group.rate_fraction() > 0.0 {
                if group.tax == 0.0 || (group.tax - rounded).abs() > 2.0 {
                    group.tax = rounded;
                }
            } else {
                group.tax = 0.0;
            }
        }
        return item_groups;
    }

    invoice_groups(Some(detail))
}

/// `8%` and `8 %` are the same rate when grouping.
fn rate_key(rate: &str) -> String {
    rate.trim()
        .to_uppercase()
        .chars()
        .filter(|character| character.is_alphanumeric() || "%.:-".contains(*character))
        .collect()
}

impl TaxGroup {
    /// The group's rate as a fraction (`0.08`).
    fn rate_fraction(&self) -> f64 {
        crate::domain::parse_tax_rate(&self.rate)
    }
}

// ---------------------------------------------------------------------- writing

/// The whole workbook as bytes, ready to be written to a file. Invoices are
/// ordered by date then number, which is how a tax officer reads them.
pub fn build(
    invoices: &[(Invoice, Option<InvoiceDetail>)],
    range: DateRange,
    sheets: &[ExportSheet],
    company: &Company,
) -> Result<Vec<u8>, XlsxError> {
    let mut invoices = invoices.to_vec();
    invoices.sort_by(|left, right| {
        let left_key = (left.0.issued_on, number_value(&left.0.number));
        let right_key = (right.0.issued_on, number_value(&right.0.number));
        left_key.cmp(&right_key)
    });

    let tables: Vec<Table> = tables(&invoices, sheets, company);
    let mut workbook = Workbook::new();
    for table in &tables {
        write_table(&mut workbook, table, range)?;
    }
    workbook.save_to_buffer()
}

/// The invoice number as a number, which is how the old app ordered same-day
/// invoices (`00000179` and `179` are the same invoice).
fn number_value(number: &str) -> i64 {
    number.trim().parse().unwrap_or(i64::MAX)
}

/// The chosen sheets, in the order the old app wrote them. An empty selection
/// still writes the invoice list, so an export is never an empty file.
pub fn tables(
    invoices: &[(Invoice, Option<InvoiceDetail>)],
    sheets: &[ExportSheet],
    company: &Company,
) -> Vec<Table> {
    let wanted = |sheet: ExportSheet| sheets.is_empty() || sheets.contains(&sheet);
    let mut tables = Vec::new();
    if wanted(ExportSheet::InvoiceDetail) {
        tables.push(Table {
            name: ExportSheet::InvoiceDetail.sheet_name(),
            title: DETAIL_TITLE,
            header: &DETAIL_HEADER,
            rows: detail_rows(invoices, company),
            money: &DETAIL_MONEY,
            totals: &DETAIL_TOTALS,
            centered: &DETAIL_CENTERED,
        });
    }
    if wanted(ExportSheet::InvoiceList) {
        tables.push(Table {
            name: "DS hoa don",
            title: LIST_TITLE,
            header: &LIST_HEADER,
            rows: list_rows(invoices, company),
            money: &LIST_MONEY,
            totals: &LIST_MONEY,
            centered: &LIST_CENTERED,
        });
        // The party columns are named after the side being exported.
        let purchased = invoices
            .first()
            .is_none_or(|(invoice, _)| invoice.side == InvoiceSide::Purchase);
        tables.push(Table {
            name: ExportSheet::InvoiceList.sheet_name(),
            title: SUMMARY_TITLE,
            header: if purchased {
                &SUMMARY_HEADER_PURCHASE
            } else {
                &SUMMARY_HEADER_SOLD
            },
            rows: summary_rows(invoices, company),
            money: &SUMMARY_MONEY,
            totals: &SUMMARY_MONEY,
            centered: &SUMMARY_CENTERED,
        });
    }
    if wanted(ExportSheet::ProductList) {
        tables.push(Table {
            name: ExportSheet::ProductList.sheet_name(),
            title: PRODUCT_TITLE,
            header: &PRODUCT_HEADER,
            rows: product_rows(invoices, company),
            money: &PRODUCT_MONEY,
            totals: &PRODUCT_MONEY,
            centered: &PRODUCT_CENTERED,
        });
    }
    if wanted(ExportSheet::VatSummary) {
        tables.push(Table {
            name: ExportSheet::VatSummary.sheet_name(),
            title: VAT_TITLE,
            header: &VAT_HEADER,
            rows: vat_rows(invoices, company),
            money: &VAT_MONEY,
            totals: &VAT_MONEY,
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
    let date = Format::new()
        .set_border(FormatBorder::Thin)
        .set_align(FormatAlign::Center)
        .set_num_format("dd/mm/yyyy");
    let money = Format::new()
        .set_border(FormatBorder::Thin)
        .set_num_format("#,##0");
    let total = Format::new()
        .set_bold()
        .set_border(FormatBorder::Thin)
        .set_num_format("#,##0");

    // Rows 2 and 3 hold the title and the period, above the header, and the old
    // app spanned them over the first ten columns only.
    let last = (table.header.len().min(10) - 1) as u16;
    sheet.merge_range(1, 0, 1, last, table.title, &title)?;
    sheet.merge_range(
        2,
        0,
        2,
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
        // Written per header column, not per row cell, so a row shorter than its
        // header still gets its grid: an empty cell is written blank with the
        // column's format, otherwise it would have no border.
        for column in 0..table.header.len() {
            let column16 = column as u16;
            let format = if table.money.contains(&column) {
                &money
            } else if table.centered.contains(&column) {
                &centered
            } else {
                &text
            };
            match row.get(column).unwrap_or(&Cell::Empty) {
                Cell::Empty => {
                    sheet.write_blank(index, column16, format)?;
                }
                Cell::Text(value) => {
                    sheet.write_string_with_format(index, column16, value, format)?;
                }
                Cell::Money(value) => {
                    sheet.write_number_with_format(index, column16, *value, format)?;
                }
                Cell::Number(value) => {
                    sheet.write_number_with_format(index, column16, *value, format)?;
                }
                Cell::Date(value) => {
                    sheet.write_number_with_format(index, column16, serial(*value), &date)?;
                }
            }
        }
    }

    let totals_row = (table.rows.len() + 4) as u32;
    if !table.totals.is_empty() {
        for column in 0..table.header.len() {
            if column == 0 {
                sheet.write_string_with_format(totals_row, 0, "TỔNG CỘNG", &total)?;
            } else {
                sheet.write_blank(totals_row, column as u16, &total)?;
            }
        }
        for column in table.totals {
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

/// A date as a spreadsheet serial number, counting days from 1899-12-30.
fn serial(day: NaiveDate) -> f64 {
    let epoch = NaiveDate::from_ymd_opt(1899, 12, 30).expect("the spreadsheet epoch");
    (day - epoch).num_days() as f64
}

/// `dd/mm/yyyy` for text cells that carry a date.
fn day_text(day: NaiveDate) -> String {
    day.format("%d/%m/%Y").to_string()
}

fn text(value: &str) -> Cell {
    if value.is_empty() {
        Cell::Empty
    } else {
        Cell::Text(value.to_string())
    }
}

fn money(value: Option<f64>) -> Cell {
    value.map(Cell::Money).unwrap_or(Cell::Empty)
}

/// A printed code that is really a number (`1` for mẫu số 01) goes in as a
/// number, which is how the old app wrote it.
fn number_or_blank(value: &str) -> Cell {
    match value.trim().parse::<f64>() {
        Ok(number) => Cell::Number(number),
        Err(_) => text(value),
    }
}

/// A discount line is negative on the invoice; it is written with its sign.
fn signed(kind: u32, value: f64) -> f64 {
    if kind == 3 { -value } else { value }
}

#[cfg(test)]
mod tests {
    use super::{
        Cell, DETAIL_HEADER, build, detail_rows, list_rows, product_rows, summary_rows, tables,
        vat_rows,
    };
    use crate::application::ExportSheet;
    use crate::domain::{Company, DateRange, Invoice, InvoiceDetail, InvoiceSide, InvoiceStatus};
    use chrono::NaiveDate;

    /// The exporting company: the invoice's own side.
    fn company() -> Company {
        let mut company = Company::new("c1", "CÔNG TY BÁN");
        company.settings.tax_code = "0106180909".into();
        company
    }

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
            related: Default::default(),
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
                "tdlap": "2026-08-13T17:00:00Z", "ttxly": 5, "tgia": 1,
                "tgtcthue": 1111111, "ttcktmai": 0, "tgtthue": 88889, "tgtttbso": 1200000,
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
        let rows = detail_rows(&[(invoice("783"), Some(detail()))], &company());
        assert_eq!(rows.len(), 2, "one row per item");
        assert_eq!(rows[0][3], Cell::Text("00000783".into()));
        assert_eq!(rows[0][6], Cell::Text("CÔNG TY BÁN".into()));
        assert_eq!(rows[0][11], Cell::Money(1_111_111.));
        assert_eq!(rows[0][19], Cell::Text("Đã cấp mã hóa đơn".into()));
        assert_eq!(rows[1][3], Cell::Empty, "the invoice is not repeated");
        assert_eq!(rows[1][23], Cell::Text("B".into()));
        assert_eq!(rows[1][28], Cell::Money(1000.));
        // The lines are moved to add up to the invoice's own tax summary, so the
        // 80 written on the second line lands where the invoice says it does.
        assert_eq!(rows[1][29], Cell::Money(0.));
    }

    #[test]
    fn the_summary_sheet_has_one_row_and_the_first_line_as_its_note() {
        let rows = summary_rows(&[(invoice("783"), Some(detail()))], &company());
        assert_eq!(rows.len(), 1);
        assert!(
            matches!(&rows[0][0], Cell::Text(value) if value.ends_with("00000783-0106180909")),
            "date - number - tax code: {:?}",
            rows[0][0]
        );
        assert_eq!(rows[0][13], Cell::Text("A".into()), "the note is item 1");
        assert_eq!(rows[0][9], Cell::Money(1_200_000.));
    }

    #[test]
    fn the_product_sheet_is_one_row_per_line_with_the_invoice_repeated() {
        let rows = product_rows(&[(invoice("783"), Some(detail()))], &company());
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0][3], Cell::Text("00000783".into()));
        assert_eq!(rows[1][3], Cell::Text("00000783".into()), "repeated here");
        assert_eq!(rows[1][18], Cell::Text("B".into()));
        // An invoice without a detail contributes no products.
        assert!(product_rows(&[(invoice("42"), None)], &company()).is_empty());
    }

    #[test]
    fn the_vat_sheet_is_one_row_per_rate() {
        let rows = vat_rows(&[(invoice("783"), Some(detail()))], &company());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][16], Cell::Text("8%".into()));
        // The lines' own amounts are kept, and their tax is recomputed because
        // they do not add up to the invoice's summary line.
        assert_eq!(rows[0][17], Cell::Money(1_112_111.));
        assert_eq!(rows[0][18], Cell::Money(88_969.));

        // A row without a detail still gets one line, with nothing to report.
        let rows = vat_rows(&[(invoice("42"), None)], &company());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][16], Cell::Text("0%".into()));
    }

    #[test]
    fn the_list_sheet_needs_the_stored_detail_for_pre_tax_figures() {
        assert!(ExportSheet::InvoiceList.needs_detail());
        let rows = list_rows(&[(invoice("783"), None)], &company());
        assert_eq!(rows[0][13], Cell::Empty);
        assert_eq!(rows[0][17], Cell::Money(1_200_000.));
    }

    #[test]
    fn the_list_sheet_has_the_old_columns_and_the_related_invoice() {
        let rows = list_rows(&[(invoice("783"), Some(detail()))], &company());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].len(), 32);
        assert_eq!(rows[0][0], Cell::Text("HĐ điện tử".into()));
        assert_eq!(rows[0][3], Cell::Text("C26TLV".into()));
        assert_eq!(rows[0][4], Cell::Text("00000783".into()));
        assert_eq!(rows[0][5], Cell::Date(invoice("783").issued_on));
        assert_eq!(rows[0][13], Cell::Money(1_111_111.));
        assert_eq!(rows[0][17], Cell::Money(1_200_000.));
        assert_eq!(rows[0][24], Cell::Empty);

        let mut linked = invoice("784");
        linked.related = crate::domain::RelatedInvoice {
            template: "1".into(),
            symbol: "C26TLV".into(),
            number: "783".into(),
            ..Default::default()
        };
        let rows = list_rows(&[(linked, None)], &company());
        assert_eq!(rows[0][24], Cell::Text("Mẫu số: 1, Ký hiệu: C26TLV, Số: 783".into()));
    }

    #[test]
    fn only_the_chosen_sheets_are_built() {
        let pairs = [(invoice("783"), Some(detail()))];
        assert_eq!(tables(&pairs, &ExportSheet::ALL, &company()).len(), 5);
        let list_only = tables(&pairs, &[ExportSheet::InvoiceList], &company());
        assert_eq!(list_only.len(), 2);
        assert_eq!(list_only[0].name, "DS hoa don");
        assert_eq!(list_only[1].name, "Tong Hop HD");
        // Nothing chosen means the invoice list, never an empty workbook.
        assert_eq!(tables(&pairs, &[], &company()).len(), 5);
    }

    #[test]
    fn the_workbook_holds_five_sheets() {
        let range = DateRange::new(
            NaiveDate::from_ymd_opt(2026, 8, 1).unwrap(),
            NaiveDate::from_ymd_opt(2026, 8, 31).unwrap(),
        );
        let bytes = build(
            &[(invoice("783"), Some(detail()))],
            range,
            &ExportSheet::ALL,
            &company(),
        )
        .expect("workbook");
        assert!(bytes.starts_with(b"PK"), "xlsx is a zip");
        assert!(bytes.len() > 8_000, "five sheets, not one empty file");
    }

    /// A cell a row leaves empty must still be written, or it has no border and
    /// the sheet's grid is full of holes.
    #[test]
    fn every_data_cell_is_written_even_when_empty() {
        use std::io::Read;

        let range = DateRange::new(
            NaiveDate::from_ymd_opt(2026, 8, 1).unwrap(),
            NaiveDate::from_ymd_opt(2026, 8, 31).unwrap(),
        );
        let bytes = build(
            &[(invoice("783"), Some(detail()))],
            range,
            &[ExportSheet::InvoiceDetail],
            &company(),
        )
        .expect("workbook");
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("zip");
        let mut xml = String::new();
        archive
            .by_name("xl/worksheets/sheet1.xml")
            .expect("detail sheet")
            .read_to_string(&mut xml)
            .expect("xml");

        let row = |number: &str| {
            xml.split(&format!("<row r=\"{number}\""))
                .nth(1)
                .and_then(|row| row.split("</row>").next())
                .expect("row")
                .to_string()
        };
        // Row 6 is the invoice's second line: the identity columns are empty
        // there, and row 7 is the total, which is only summed in money columns.
        assert_eq!(row("6").matches("<c ").count(), DETAIL_HEADER.len());
        assert_eq!(row("7").matches("<c ").count(), DETAIL_HEADER.len());
    }
}
