//! Gmail as a second source for original invoice PDFs.
//!
//! The app logs into the company's Gmail mailbox over IMAP with an app password,
//! scans messages in the invoice's period (padded a little for delivery lag),
//! reads PDF/XML attachments and saves a PDF beside the matching invoice. An XML
//! attachment identifies the invoice exactly; when an email only has a PDF, its
//! filename/subject/body are matched against the pending invoices of that book.

use std::collections::{HashMap, HashSet};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use chrono::TimeDelta;
use mailparse::{MailHeaderMap, ParsedMail, parse_mail};

use crate::application::{FetchProgress, RepositoryError, RepositoryResult};
use crate::domain::{Company, DateRange, Invoice, InvoiceSide};

use super::files::FileStore;
use super::pdf::{pdf_on_disk, store_pdf_file};
use super::sqlite::SqliteRepository;

const GMAIL_HOST: &str = "imap.gmail.com";
const GMAIL_PORT: u16 = 993;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const IO_TIMEOUT: Duration = Duration::from_secs(60);
/// Delivery of an invoice email can land a few days after the invoice date, and
/// a range's last day can arrive just after midnight.
const DATE_PADDING_DAYS: i64 = 14;

/// Scans one company's Gmail mailbox and stores matching PDF attachments.
#[allow(clippy::too_many_arguments)]
pub(crate) fn fetch_gmail_pdfs(
    repository: &SqliteRepository,
    files: &FileStore,
    company: &Company,
    side: InvoiceSide,
    range: DateRange,
    only: Option<&str>,
    progress: &FetchProgress,
    stop: &AtomicBool,
) -> RepositoryResult<usize> {
    let account = &company.settings.gmail.account;
    let username = account.username.trim();
    let password = account.password.trim();
    if username.is_empty() || password.is_empty() {
        return Err(RepositoryError(
            "Chưa đặt tài khoản Gmail cho công ty này".into(),
        ));
    }

    let mut targets = repository.pending_pdfs(&company.id, side, range)?;
    if let Some(only) = only {
        targets.retain(|invoice| invoice.id == only);
    }
    targets.retain(|invoice| !pdf_on_disk(files, company, invoice));
    progress.set_details_total(targets.len());
    if targets.is_empty() {
        return Ok(0);
    }

    let identities: HashMap<(String, String, String), Vec<usize>> = targets
        .iter()
        .enumerate()
        .fold(HashMap::new(), |mut map, (ix, invoice)| {
            map.entry(invoice_identity(
                &invoice.seller_tax_code,
                &invoice.symbol,
                &invoice.number,
            ))
            .or_default()
            .push(ix);
            map
        });

    let from = range.from - TimeDelta::days(DATE_PADDING_DAYS);
    let before = range.to + TimeDelta::days(DATE_PADDING_DAYS + 1);
    let query = format!(
        "SINCE {} BEFORE {} X-GM-RAW \"has:attachment\"",
        from.format("%d-%b-%Y"),
        before.format("%d-%b-%Y"),
    );

    let mut session = connect_gmail(username, password)?;
    if session.select("[Gmail]/All Mail").is_err() {
        session
            .select("INBOX")
            .map_err(|error| RepositoryError(format!("Không mở được hộp thư Gmail: {error}")))?;
    }
    let mut uids: Vec<u32> = session
        .uid_search(&query)
        .map_err(|error| RepositoryError(format!("Không tìm được thư Gmail: {error}")))?
        .into_iter()
        .collect();
    uids.sort_unstable();

    let mut saved_ids: HashSet<String> = HashSet::new();
    let mut stored = 0;
    for uid in uids {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let Ok(messages) = session.uid_fetch(uid.to_string(), "(RFC822)") else {
            continue;
        };
        let Some(raw) = messages.iter().next().and_then(|message| message.body()) else {
            continue;
        };
        let Ok(parsed) = parse_email(raw) else {
            continue;
        };
        let stored_now = process_email(
            repository,
            files,
            company,
            &targets,
            &identities,
            &mut saved_ids,
            &parsed,
            progress,
            stop,
        )?;
        stored += stored_now;
    }
    let _ = session.logout();
    Ok(stored)
}

fn connect_gmail(
    username: &str,
    password: &str,
) -> RepositoryResult<imap::Session<native_tls::TlsStream<TcpStream>>> {
    let mut addresses = (GMAIL_HOST, GMAIL_PORT)
        .to_socket_addrs()
        .map_err(|error| RepositoryError(format!("Không phân giải được imap.gmail.com: {error}")))?;
    let address = addresses
        .next()
        .ok_or_else(|| RepositoryError("Không tìm thấy địa chỉ imap.gmail.com".into()))?;
    let tcp = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT)
        .map_err(|error| RepositoryError(format!("Không kết nối được Gmail: {error}")))?;
    tcp.set_read_timeout(Some(IO_TIMEOUT)).ok();
    tcp.set_write_timeout(Some(IO_TIMEOUT)).ok();
    let connector = native_tls::TlsConnector::builder()
        .build()
        .map_err(|error| RepositoryError(format!("Không tạo được kết nối bảo mật: {error}")))?;
    let tls = connector
        .connect(GMAIL_HOST, tcp)
        .map_err(|error| RepositoryError(format!("Không bảo mật được kết nối Gmail: {error}")))?;
    let mut client = imap::Client::new(tls);
    client
        .read_greeting()
        .map_err(|error| RepositoryError(format!("Gmail không trả lời: {error}")))?;
    client.login(username, password).map_err(|(error, _)| {
        RepositoryError(format!(
            "Không đăng nhập được Gmail (kiểm tra email và mật khẩu ứng dụng): {error}"
        ))
    })
}

/// One email's invoice attachments and the text used to match a PDF that ships
/// without an XML sibling.
#[derive(Debug, Default)]
pub(crate) struct ParsedEmail {
    pub subject: String,
    pub text: String,
    pub pdfs: Vec<(String, Vec<u8>)>,
    pub xmls: Vec<Vec<u8>>,
}

/// Reads the MIME tree, collecting PDF/XML attachments and plain text bodies.
pub(crate) fn parse_email(raw: &[u8]) -> Result<ParsedEmail, mailparse::MailParseError> {
    let mail = parse_mail(raw)?;
    let subject = mail
        .get_headers()
        .get_first_value("Subject")
        .unwrap_or_default();
    let mut parsed = ParsedEmail {
        subject,
        ..ParsedEmail::default()
    };
    for part in mail.parts() {
        let mime = part.ctype.mimetype.to_lowercase();
        if mime.starts_with("multipart/") {
            continue;
        }
        let filename = part_filename(part);
        let lower_name = filename.to_lowercase();
        let raw_body = part.get_body_raw().unwrap_or_default();
        let is_pdf = lower_name.ends_with(".pdf")
            || mime == "application/pdf"
            || looks_like_pdf(&raw_body);
        if is_pdf {
            if looks_like_pdf(&raw_body) {
                let name = if filename.trim().is_empty() {
                    "invoice.pdf".to_string()
                } else {
                    filename
                };
                parsed.pdfs.push((name, raw_body));
            }
            continue;
        }
        let is_xml = lower_name.ends_with(".xml")
            || mime.contains("xml")
            || looks_like_invoice_xml(&raw_body);
        if is_xml {
            parsed.xmls.push(raw_body);
            continue;
        }
        if (mime == "text/plain" || mime == "text/html")
            && let Ok(text) = part.get_body()
        {
            parsed.text.push_str(&text);
            parsed.text.push('\n');
        }
    }
    Ok(parsed)
}

fn part_filename(part: &ParsedMail<'_>) -> String {
    let disposition = part.get_content_disposition();
    disposition
        .params
        .get("filename")
        .or_else(|| part.ctype.params.get("name"))
        .cloned()
        .unwrap_or_default()
}

fn looks_like_pdf(bytes: &[u8]) -> bool {
    let start = bytes
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    bytes.get(start..).is_some_and(|tail| tail.starts_with(b"%PDF"))
}

fn looks_like_invoice_xml(bytes: &[u8]) -> bool {
    let start = bytes
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let Some(tail) = bytes.get(start..start.saturating_add(4096)) else {
        return false;
    };
    let sample = String::from_utf8_lossy(tail);
    sample.contains("<HDon") || sample.contains("<DLHDon") || sample.contains("<TTChung")
}

/// Processes one parsed email: each PDF attachment is saved to the matching
/// pending invoice(s). Returns how many PDFs were stored.
#[allow(clippy::too_many_arguments)]
fn process_email(
    repository: &SqliteRepository,
    files: &FileStore,
    company: &Company,
    targets: &[Invoice],
    identities: &HashMap<(String, String, String), Vec<usize>>,
    saved_ids: &mut HashSet<String>,
    email: &ParsedEmail,
    progress: &FetchProgress,
    stop: &AtomicBool,
) -> RepositoryResult<usize> {
    if email.pdfs.is_empty() {
        return Ok(0);
    }
    let xml_identities: Vec<(String, String, String)> = email
        .xmls
        .iter()
        .filter_map(|bytes| xml_identity(bytes))
        .collect();
    let mut stored = 0;
    for (filename, bytes) in &email.pdfs {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let mut matches: Vec<usize> = Vec::new();
        for identity in &xml_identities {
            if let Some(indices) = identities.get(identity) {
                for ix in indices {
                    if !saved_ids.contains(&targets[*ix].id) && !matches.contains(ix) {
                        matches.push(*ix);
                    }
                }
            }
        }
        if matches.is_empty() {
            let search = SearchText::new(&[&email.subject, &email.text, filename]);
            matches = match_pdf_targets(&search, targets, saved_ids);
        }
        for ix in matches {
            let invoice = &targets[ix];
            if saved_ids.contains(&invoice.id) || pdf_on_disk(files, company, invoice) {
                continue;
            }
            store_pdf_file(repository, files, company, invoice, bytes)?;
            saved_ids.insert(invoice.id.clone());
            progress.add_detail();
            stored += 1;
        }
    }
    Ok(stored)
}

fn xml_identity(bytes: &[u8]) -> Option<(String, String, String)> {
    if let Ok(invoice) = invoice_finder::Invoice::from_xml_bytes(bytes)
        && !invoice.nbmst.trim().is_empty()
        && !invoice.shdon.trim().is_empty()
    {
        return Some(invoice_identity(
            &invoice.nbmst,
            &invoice.khhdon,
            &invoice.shdon,
        ));
    }
    if let Ok(parsed) = crate::domain::parse_invoice_xml(bytes) {
        return Some(invoice_identity(
            &parsed.seller_tax_code,
            &parsed.symbol,
            &parsed.number,
        ));
    }
    None
}

fn invoice_identity(seller: &str, symbol: &str, number: &str) -> (String, String, String) {
    (
        normalized_alnum(seller),
        normalized_alnum(symbol),
        normalized_number(number),
    )
}

fn normalized_alnum(value: &str) -> String {
    value
        .trim()
        .chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn normalized_number(value: &str) -> String {
    let normalized = normalized_alnum(value);
    let trimmed = normalized.trim_start_matches('0');
    if trimmed.is_empty() && !normalized.is_empty() {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Text we are willing to match an attachment against, prepared once per PDF so
/// the per-invoice checks are cheap.
struct SearchText {
    lower: String,
    tokens: HashSet<String>,
    digit_runs: HashSet<String>,
}

impl SearchText {
    fn new(parts: &[&str]) -> Self {
        let lower = parts.join(" ").to_lowercase();
        let tokens: HashSet<String> = lower
            .split(|ch: char| !ch.is_alphanumeric())
            .filter(|token| !token.is_empty())
            .map(str::to_string)
            .collect();
        let mut digit_runs = HashSet::new();
        let mut run = String::new();
        for ch in lower.chars().chain(std::iter::once(' ')) {
            if ch.is_ascii_digit() {
                run.push(ch);
            } else if !run.is_empty() {
                let trimmed = run.trim_start_matches('0');
                let key = if trimmed.is_empty() && !run.is_empty() {
                    "0"
                } else {
                    trimmed
                };
                digit_runs.insert(key.to_string());
                run.clear();
            }
        }
        Self {
            lower,
            tokens,
            digit_runs,
        }
    }

    fn has_number(&self, number: &str) -> bool {
        let normalized = normalized_alnum(number);
        if normalized.is_empty() {
            return false;
        }
        if normalized.chars().all(|ch| ch.is_ascii_digit()) {
            let digits = normalized.trim_start_matches('0');
            let key = if digits.is_empty() { "0" } else { digits };
            self.digit_runs.contains(key)
        } else {
            self.tokens.contains(&normalized)
        }
    }

    fn has_value(&self, value: &str) -> bool {
        let normalized = normalized_alnum(value);
        !normalized.is_empty()
            && (self.tokens.contains(&normalized) || self.lower.contains(&normalized))
    }
}

/// Chooses the pending invoice(s) a PDF matches from its number plus at least
/// one stronger clue (seller tax code or symbol), or a unique number when there
/// is only one candidate email-wide.
fn match_pdf_targets(
    search: &SearchText,
    targets: &[Invoice],
    saved_ids: &HashSet<String>,
) -> Vec<usize> {
    let mut best_score = 0;
    let mut best: Vec<usize> = Vec::new();
    for (ix, invoice) in targets.iter().enumerate() {
        if saved_ids.contains(&invoice.id) {
            continue;
        }
        if !search.has_number(&invoice.number) {
            continue;
        }
        let mut score = 1;
        if search.has_value(&invoice.seller_tax_code) {
            score += 2;
        }
        if search.has_value(&invoice.symbol) {
            score += 2;
        }
        if score > best_score {
            best_score = score;
            best.clear();
            best.push(ix);
        } else if score == best_score {
            best.push(ix);
        }
    }
    if best_score >= 3 || (best_score >= 1 && best.len() == 1) {
        best
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ParsedEmail, invoice_identity, match_pdf_targets, parse_email, process_email, SearchText,
    };
    use crate::application::FetchProgress;
    use crate::domain::{Company, Invoice, InvoiceSide, InvoiceStatus};
    use crate::infrastructure::{FileStore, SqliteRepository};
    use chrono::NaiveDate;
    use std::collections::{HashMap, HashSet};
    use std::sync::atomic::AtomicBool;

    fn base64(input: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in input.chunks(3) {
            let b = [
                chunk[0],
                *chunk.get(1).unwrap_or(&0),
                *chunk.get(2).unwrap_or(&0),
            ];
            out.push(TABLE[(b[0] >> 2) as usize] as char);
            out.push(TABLE[(((b[0] & 0b11) << 4) | (b[1] >> 4)) as usize] as char);
            out.push(if chunk.len() > 1 {
                TABLE[(((b[1] & 0b1111) << 2) | (b[2] >> 6)) as usize] as char
            } else {
                '='
            });
            out.push(if chunk.len() > 2 {
                TABLE[(b[2] & 0b11_1111) as usize] as char
            } else {
                '='
            });
        }
        out
    }

    const XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<HDon><DLHDon><TTChung><KHMSHDon>1</KHMSHDon><KHHDon>1C25TAA</KHHDon>
<SHDon>00001000</SHDon><NLap>2025-03-10</NLap></TTChung><NDHDon>
<NBan><Ten>Bên bán</Ten><MST>0101248141</MST></NBan>
<NMua><Ten>Bên mua</Ten><MST>0304043037</MST></NMua>
</NDHDon></DLHDon></HDon>"#;

    fn mime_email(subject: &str, xml: Option<&str>, pdf: &[u8], pdf_name: &str) -> Vec<u8> {
        let boundary = "b1";
        let mut body = format!(
            "From: seller@example.com\r\nSubject: {subject}\r\nMIME-Version: 1.0\r\n\
             Content-Type: multipart/mixed; boundary=\"{boundary}\"\r\n\r\n"
        );
        body.push_str(&format!(
            "--{boundary}\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n\
             Hóa đơn số 1000 ký hiệu 1C25TAA gửi công ty.\r\n"
        ));
        if let Some(xml) = xml {
            body.push_str(&format!(
                "--{boundary}\r\nContent-Type: application/xml; name=\"invoice.xml\"\r\n\
                 Content-Disposition: attachment; filename=\"invoice.xml\"\r\n\
                 Content-Transfer-Encoding: base64\r\n\r\n{}\r\n",
                base64(xml.as_bytes())
            ));
        }
        body.push_str(&format!(
            "--{boundary}\r\nContent-Type: application/pdf; name=\"{pdf_name}\"\r\n\
             Content-Disposition: attachment; filename=\"{pdf_name}\"\r\n\
             Content-Transfer-Encoding: base64\r\n\r\n{}\r\n--{boundary}--\r\n",
            base64(pdf)
        ));
        body.into_bytes()
    }

    #[test]
    fn parses_pdf_and_xml_attachments_from_an_email() {
        let raw = mime_email("Hóa đơn", Some(XML), b"%PDF-1.4\nbody", "HD_1000.pdf");
        let parsed = parse_email(&raw).expect("parsed");
        assert_eq!(parsed.subject, "Hóa đơn");
        assert_eq!(parsed.pdfs.len(), 1);
        assert_eq!(parsed.pdfs[0].0, "HD_1000.pdf");
        assert_eq!(parsed.pdfs[0].1, b"%PDF-1.4\nbody");
        assert_eq!(parsed.xmls.len(), 1);
        assert!(parsed.text.contains("1000"));
    }

    fn invoice(id: &str, number: &str) -> Invoice {
        Invoice {
            id: id.into(),
            company_id: "c1".into(),
            side: InvoiceSide::Purchase,
            number: number.into(),
            symbol: "1C25TAA".into(),
            symbol_template: "1".into(),
            seller_tax_code: "0101248141".into(),
            issued_on: NaiveDate::from_ymd_opt(2025, 3, 10).unwrap(),
            partner_name: "Bên bán".into(),
            partner_tax_code: "0101248141".into(),
            related: Default::default(),
            status: InvoiceStatus::New,
            total_vnd: 110,
            detail_loaded: true,
            file_path: None,
        }
    }

    #[test]
    fn a_pdf_without_xml_matches_by_number_and_seller_tax_code() {
        let targets = vec![invoice("i1", "1000"), invoice("i2", "2000")];
        let search = SearchText::new(&[
            "Hóa đơn điện tử",
            "MST 0101248141 gửi kèm HD_00001000.pdf",
        ]);
        let matched = match_pdf_targets(&search, &targets, &HashSet::new());
        assert_eq!(matched, vec![0]);

        // A bare number shared by two invoices is not guessed.
        let search = SearchText::new(&["Hóa đơn số 1000"]);
        let targets = vec![invoice("i1", "1000"), invoice("i2", "0001000")];
        assert!(match_pdf_targets(&search, &targets, &HashSet::new()).is_empty());
    }

    #[test]
    fn an_email_with_xml_stores_its_pdf_on_the_matching_invoice() {
        let path = std::env::temp_dir().join(format!("kta-gmail-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let files_root = path.with_extension("files");
        let _ = std::fs::remove_dir_all(&files_root);
        let repository = SqliteRepository::open(&path).expect("db");
        let files = FileStore::new(&files_root);
        let company = Company::new("c1", "Acme");
        let inv = invoice("i1", "00001000");
        repository
            .upsert_invoices("c1", std::slice::from_ref(&inv))
            .expect("invoice");
        let targets = vec![inv.clone()];
        let mut identities: HashMap<_, Vec<usize>> = HashMap::new();
        identities.insert(
            invoice_identity(&inv.seller_tax_code, &inv.symbol, &inv.number),
            vec![0],
        );
        let raw = mime_email("Hóa đơn", Some(XML), b"%PDF-1.4\nbody", "HD_1000.pdf");
        let parsed = parse_email(&raw).expect("parsed");
        let mut saved = HashSet::new();
        let progress = FetchProgress::default();
        progress.set_details_total(1);
        let stop = AtomicBool::new(false);
        let stored = process_email(
            &repository,
            &files,
            &company,
            &targets,
            &identities,
            &mut saved,
            &parsed,
            &progress,
            &stop,
        )
        .expect("processed");
        assert_eq!(stored, 1);
        assert_eq!(progress.details(), (1, 1));
        assert_eq!(
            repository
                .pending_pdfs("c1", InvoiceSide::Purchase, crate::domain::DateRange::new(inv.issued_on, inv.issued_on))
                .unwrap()
                .len(),
            0
        );
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir_all(&files_root);
    }

    #[test]
    fn a_corrupt_or_non_pdf_attachment_is_ignored() {
        let raw = format!(
            "Subject: x\r\nMIME-Version: 1.0\r\nContent-Type: text/plain\r\n\r\nbody"
        );
        let parsed = parse_email(raw.as_bytes()).expect("parsed");
        assert!(parsed.pdfs.is_empty());
        let _: ParsedEmail = parsed;
    }
}
