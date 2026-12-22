# invoice-finder

Rust shared crate for Vietnamese e-invoice workflows, ported from the `hddt` project's
"tải PDF gốc" feature.

## Terminology

- **Provider catalog** (`src/catalog/`): static metadata directory of e-invoice platforms
  (tax code, name, homepage, lookup URL). Data only, no HTTP calls.
- **Provider implementation** (`src/providers/<name>.rs`): download and lookup logic for one
  provider, implementing `InvoiceProvider` (e.g. `VnptProvider`, `MeinvoiceProvider`).
- **Lookup** (`src/lookup.rs`): generic lookup code/candidates extraction and combining
  provider + catalog data into `LookupInfo`.
- **Download context** (`src/context.rs`): shared HTTP client + captcha configuration.
- **Downloader** (`src/download.rs`): owns a `ProviderRegistry` and selects the first provider
  whose `detect()` matches an invoice.

## Project layout

```text
src/
  catalog/
    mod.rs              # get_provider_detail + public portal URL resolution
    data.rs             # 108-platform static metadata table
  providers/
    mod.rs              # InvoiceProvider trait, registry, provider_status
    prelude.rs          # common imports for provider modules
    direct_link.rs
    easy_invoice.rs
    vnpt.rs             # VNPT download + lookup; portal tables in ../vnpt_data.rs
    ...                 # one file per provider
    portal_flow.rs      # shared Hilo/Haravan search + download flow
  captcha.rs            # OCR / NopeCHA / CapSolver backends
  context.rs            # DownloadContext
  download.rs           # Downloader + DownloadedPdf
  lookup.rs             # generic lookup extraction + LookupInfo
  model.rs              # Invoice/InvoiceItem/ExtraField
  xml.rs                # GDT XML + export-xml ZIP parsing
  pdf.rs                # PDF/ZIP extraction and validation
  util.rs               # small shared helpers
```

## Usage

```toml
[dependencies]
invoice-finder = { path = "../invoice-finder" }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

### Parse XML/JSON and get lookup info

```rust
use invoice_finder::{lookup_info, Invoice};

let invoice = Invoice::from_xml(xml_str)?;
// or from GDT export-xml ZIP:
// let invoice = Invoice::from_xml_bytes(&zip_bytes)?;
// or from GDT API JSON:
// let invoice = Invoice::from_json_str(json_str)?;

let info = lookup_info(&invoice);
println!("{:?}", info.provider);
println!("{:?}", info.lookup_url);
println!("{:?}", info.lookup_code);
println!("{:?}", info.direct_download_url);
println!("download supported: {}", info.download_supported);
```

One-call helper:

```rust
let info = invoice_finder::lookup_info_from_xml(xml_str)?;
```

### Download the original PDF

```rust
use invoice_finder::{download_original_pdf, Invoice};

let invoice = Invoice::from_xml(xml_str)?;
let pdf = download_original_pdf(&invoice, Some(gdt_jwt)).await?;
std::fs::write("invoice.pdf", pdf.as_bytes())?;
```

`download_original_pdf` uses `CaptchaConfig::from_env()`. For programmatic configuration,
reuse a `Downloader`:

```rust
use invoice_finder::{CaptchaConfig, Downloader, Invoice};

let captcha = CaptchaConfig::new()
    .with_ocr_endpoint("https://orc.example.com/solve")
    .with_ocr_api_key("ocr-key")
    .with_capsolver_key("capsolver-key")
    .with_nopecha_key("nopecha-key");

let downloader = Downloader::with_captcha(captcha)?;
let invoice = Invoice::from_xml(xml_str)?;
let pdf = downloader.download(&invoice, Some(gdt_jwt)).await?;
```

## Provider trait

Each provider file implements one method set:

```rust
pub trait InvoiceProvider: Send + Sync {
    fn name(&self) -> &'static str;
    fn detect(&self, invoice: &Invoice) -> bool;
    fn can_download(&self, invoice: &Invoice) -> bool { self.detect(invoice) }
    fn lookup_info(&self, invoice: &Invoice) -> ProviderLookupInfo;
    fn download<'a>(
        &'a self,
        ctx: &'a DownloadContext,
        invoice: &'a Invoice,
        jwt: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<u8>>>;
}

pub struct ProviderLookupInfo {
    pub url: Option<String>,
    pub code: Option<String>,
    pub info: Option<String>,
}
```

Built-in providers live in `src/providers/*.rs` and are registered in order in
`src/providers/mod.rs::builtin_providers()`.

### Adding a custom provider

```rust
use invoice_finder::{
    BoxFuture, CaptchaConfig, DownloadContext, Downloader, Invoice, ProviderLookupInfo,
    ProviderRegistry, InvoiceProvider, Result,
};

struct MyProvider;

impl InvoiceProvider for MyProvider {
    fn name(&self) -> &'static str { "My provider" }
    fn detect(&self, invoice: &Invoice) -> bool { invoice.msttcgp == "1234567890" }
    fn lookup_info(&self, _: &Invoice) -> ProviderLookupInfo {
        ProviderLookupInfo::new()
            .with_url("https://portal.example.com/lookup")
            .with_code("LOOKUP-CODE")
    }
    fn download<'a>(
        &'a self,
        ctx: &'a DownloadContext,
        _invoice: &'a Invoice,
        _jwt: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<u8>>> {
        Box::pin(async move {
            ctx.get_bytes("https://portal.example.com/file.pdf", None, None).await
        })
    }
}

let registry = ProviderRegistry::empty().with(MyProvider);
let downloader = Downloader::with_captcha(CaptchaConfig::default())?.with_registry(registry);
```

## Captcha solver

| Backend | Env vars | Used for |
| --- | --- | --- |
| OCR HTTP service | `CAPTCHA_OCR_ENDPOINT`, `CAPTCHA_OCR_API_KEY` | Image text captchas (multipart `image` -> JSON `{ "text": "..." }`) |
| CapSolver | `CAP_SOLVER_KEY` | reCAPTCHA v2/v3, Turnstile |
| NopeCHA | `NOPECHA_KEYS` / `NOPECHA_KEY` | Text captcha, reCAPTCHA v2/v3, Turnstile, slider (GeeTest) |
| Turnstile proxy for NopeCHA | `CAPTCHA_PROXY_URL` / `PROXY_VNPT2` / `PROXY_MEINVOICE` | Required only for NopeCHA Turnstile |

Optional base URL overrides for tests/proxies: `CAPSOLVER_API_BASE`, `NOPECHA_API_BASE`.

Captcha-requiring providers: EasyInvoice, VNPT (SearchByFkey + Portal/Index fallback),
M-Invoice (`reCAPTCHA v3`), PVOil, XInvoice (`Turnstile`), Hilo/Haravan (`reCAPTCHA v3`),
Vinvoice/Viettel (slider).

Other built-in providers: Direct link, MISA meInvoice, Fast, VN-Invoice, Bach Khoa / PMBK,
VietInvoice / ICORP, Nacencomm, SmartSign / MyInvoice, BKAV eHoadon, ACMAN, Tax24, Home Casta,
TS24, GiaoThongSo, GSM, Sapo, Central Retail, Panasonic.

## Notes / limitations

- `Invoice::from_json_str` accepts GDT-style lowercase JSON and loose numeric/string values.
- `Downloader` uses a cookie store so multi-step provider sessions work.
- `tax24`, `vn-invoice`, `bkav` can use `invoice.xml` / `invoice.dlhdon_id` directly or download
  the XML archive from GDT when a JWT is passed.
- Hilo/Haravan native PDF download is supported; portal HTML -> PDF fallback requires an
  external renderer and is not built in.
- M-Invoice XML fallback rendering is not built in; the reCAPTCHA v3 primary PDF path is used.
- Providers that require browser automation or unsupported captcha flows are reported as
  `download_supported = false` with a reason.

## Tests

```bash
cargo test
cargo clippy --all-targets -- -D warnings
```
