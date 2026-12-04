//! The demo account, carried over from the old app: logging in as `demo` (or
//! `123456`) imports a fixed month of mock invoices instead of calling the tax
//! portal, so the import, the local database and the tables can be tried
//! without real credentials. Everything downstream is the real code path.

use std::time::Duration;

use crate::application::FetchProgress;
use crate::domain::{DateRange, Invoice, InvoiceSide, InvoiceStatus};

/// Rows per demo page, matching the real client's fallback page size.
const DEMO_PAGE_ROWS: usize = 25;
/// Pause between demo pages. The demo imitates the portal on purpose: a read that
/// is instant would hide the progress display and the pacing that real users get.
const DEMO_PAGE_PAUSE: Duration = Duration::from_millis(250);
/// Pause before the first demo page, standing in for the captcha and login.
const DEMO_CONNECT_PAUSE: Duration = Duration::from_millis(400);
/// Pause between demo details, standing in for the slower detail endpoint.
pub const DEMO_DETAIL_PAUSE: Duration = Duration::from_millis(120);
/// Every seventh day carries a second invoice, so a month has more than one page
/// worth of rows and a quarter looks like a quarter.
const EXTRA_INVOICE_EVERY: u32 = 7;

/// The old app skipped login for these usernames, with any password.
pub fn is_demo_account(username: &str) -> bool {
    matches!(username.trim().to_lowercase().as_str(), "demo" | "123456")
}

/// Deterministic mock rows for `side` inside `range`, served the way the portal
/// would: in pages, with a pause and a growing `progress` between them.
///
/// The ids carry the side, the day and the row's place on that day, so reading a
/// range twice updates the same rows and reading another range adds its own days.
pub fn invoices(
    company_id: &str,
    side: InvoiceSide,
    range: DateRange,
    progress: &FetchProgress,
    stop: &std::sync::atomic::AtomicBool,
) -> Vec<Invoice> {
    std::thread::sleep(DEMO_CONNECT_PAUSE);
    let rows = rows_for(company_id, side, range);
    // The portal reports how many rows the range holds; so does the demo.
    progress.set_expected(rows.len());
    for page in rows.chunks(DEMO_PAGE_ROWS) {
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        progress.add_page(page.len());
        std::thread::sleep(DEMO_PAGE_PAUSE);
    }
    rows
}

/// A stand-in for one invoice's detail: two line items, the same shape the
/// portal's `invoices/detail` answers with.
pub fn detail(invoice_id: &str) -> String {
    serde_json::json!({
        "id": invoice_id,
        "hdhhdvu": [
            {"stt": 1, "ten": "Sản phẩm mock 1", "dvtinh": "Cái", "sluong": 1,
             "dgia": 500000, "thtien": 500000, "ltsuat": "10%", "tthue": 50000, "tchat": 1},
            {"stt": 2, "ten": "Sản phẩm mock 2", "dvtinh": "Bộ", "sluong": 2,
             "dgia": 250000, "thtien": 500000, "ltsuat": "10%", "tthue": 50000, "tchat": 1}
        ],
        "tgtttbso": 1_100_000,
        "mock": true
    })
    .to_string()
}

/// A stand-in for one invoice's original XML: the shape the portal exports,
/// with the same fields the JSON detail carries.
pub fn xml(invoice_id: &str) -> Vec<u8> {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
<HDon><DLHDon><TTChung><KHMSHDon>1</KHMSHDon><KHHDon>1C25TAA</KHHDon>\
<SHDon>{invoice_id}</SHDon><NLap>2025-12-01</NLap><THDon>Hóa đơn GTGT</THDon>\
</TTChung><NDHDon><NBan><Ten>Công ty mock</Ten><MST>0304043037</MST></NBan>\
<NMua><Ten>Công ty mua</Ten></NMua><HHDVu><STT>1</STT>\
<THHDVu>Sản phẩm mock</THHDVu><SLuong>1</SLuong><DGia>500000</DGia>\
<ThTien>500000</ThTien><TSuat>10%</TSuat></HHDVu></NDHDon></DLHDon></HDon>"
    )
    .into_bytes()
}

/// The rows themselves, with no pauses: one invoice per day, plus a second one
/// every seventh day.
fn rows_for(company_id: &str, side: InvoiceSide, range: DateRange) -> Vec<Invoice> {
    let side_name = match side {
        InvoiceSide::Sold => "sold",
        InvoiceSide::Purchase => "purchase",
    };
    let mut rows = Vec::new();
    let mut day = range.from;
    let mut index = 0;
    while day <= range.to {
        let per_day = if index % EXTRA_INVOICE_EVERY == 0 {
            2
        } else {
            1
        };
        for slot in 0..per_day {
            let (partner_name, partner_tax_code) = if (index + slot) % 2 == 0 {
                ("CÔNG TY MOCK A", "0109744141")
            } else {
                ("CÔNG TY MOCK B", "0304043037")
            };
            rows.push(Invoice {
                id: format!("mock-{side_name}-{}-{slot}", day.format("%Y%m%d")),
                company_id: company_id.to_string(),
                side,
                number: (1000 + index * 2 + slot).to_string(),
                symbol: "K25THA".into(),
                symbol_template: "1".into(),
                seller_tax_code: "0109744141".into(),
                issued_on: day,
                partner_name: partner_name.into(),
                partner_tax_code: partner_tax_code.into(),
                status: InvoiceStatus::New,
                total_vnd: 1_100_000,
                detail_loaded: false,
                file_path: None,
            });
        }
        index += 1;
        day = match day.succ_opt() {
            Some(next) => next,
            None => break,
        };
    }
    rows.reverse();
    rows
}

#[cfg(test)]
mod tests {
    use super::{DEMO_PAGE_ROWS, invoices, is_demo_account, rows_for};
    use crate::application::FetchProgress;
    use crate::domain::{DateRange, InvoiceSide};
    use chrono::{Datelike, NaiveDate};

    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2025, 3, day).expect("valid date")
    }

    fn range(from: u32, to: u32) -> DateRange {
        DateRange::new(date(from), date(to))
    }

    #[test]
    fn the_old_demo_usernames_are_recognised() {
        for username in ["demo", " DEMO ", "123456"] {
            assert!(is_demo_account(username), "{username}");
        }
        for username in ["", "demo2", "0101248141"] {
            assert!(!is_demo_account(username), "{username}");
        }
    }

    #[test]
    fn a_demo_range_has_one_invoice_per_day_plus_a_second_every_seventh() {
        // 20 days: days 1, 8, 15 carry a second invoice, so 20 + 3 rows.
        let rows = rows_for("c1", InvoiceSide::Purchase, range(1, 20));
        assert_eq!(rows.len(), 23);
        assert_eq!(rows[0].side, InvoiceSide::Purchase);
        assert_eq!(rows[0].issued_on, date(20), "newest first");
        assert_eq!(rows.last().map(|row| row.issued_on), Some(date(1)));
        assert!(rows.iter().all(|row| row.symbol == "K25THA"));
        assert!(rows.iter().all(|row| row.total_vnd == 1_100_000));
        assert!(
            rows.iter()
                .all(|row| row.status == super::InvoiceStatus::New)
        );
        assert!(rows.iter().all(|row| range(1, 20).contains(row.issued_on)));
    }

    #[test]
    fn a_read_reports_every_page_it_serves() {
        let progress = FetchProgress::default();
        // Two months of days: enough rows to need several pages.
        let two_months = DateRange::new(
            NaiveDate::from_ymd_opt(2025, 1, 1).unwrap(),
            NaiveDate::from_ymd_opt(2025, 2, 28).unwrap(),
        );
        let stop = std::sync::atomic::AtomicBool::new(false);
        let rows = invoices("c1", InvoiceSide::Purchase, two_months, &progress, &stop);
        assert_eq!(rows.len(), 68, "59 days plus 9 second invoices");
        assert_eq!(progress.pages(), rows.len().div_ceil(DEMO_PAGE_ROWS));
        assert_eq!(progress.invoices(), rows.len());
    }

    #[test]
    fn the_two_sides_and_two_days_do_not_collide_on_ids() {
        let sold = rows_for("c1", InvoiceSide::Sold, range(1, 5));
        let purchase = rows_for("c1", InvoiceSide::Purchase, range(1, 5));
        assert!(
            sold.iter()
                .all(|row| !purchase.iter().any(|other| other.id == row.id))
        );

        // A single day is still served, and carries two rows (day zero is a
        // seventh day).
        let same_day = rows_for("c1", InvoiceSide::Purchase, range(5, 5));
        assert_eq!(same_day.len(), 2);
        assert!(same_day.iter().all(|row| row.issued_on == date(5)));

        // Another month adds its own days instead of replacing them.
        let april = rows_for(
            "c1",
            InvoiceSide::Purchase,
            DateRange::new(
                NaiveDate::from_ymd_opt(2025, 4, 1).unwrap(),
                NaiveDate::from_ymd_opt(2025, 4, 30).unwrap(),
            ),
        );
        assert!(april.iter().all(|row| row.issued_on.month() == 4));
        assert!(
            april
                .iter()
                .all(|row| !purchase.iter().any(|other| other.id == row.id))
        );
    }
}
