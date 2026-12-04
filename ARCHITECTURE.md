# KTA application architecture

Dependencies point inward:

```text
main (composition root, binary)
  ├── infrastructure ──> application ──> domain
  └── ui ──────────────> application / domain

All four layers live in the library crate (`src/lib.rs`); `main.rs` only wires
them together. Keeping `ui` in the library is what makes the UI testable with
`cargo test --lib`.
```

## Layers

- **`src/domain/`**: Enterprise business rules and data models.
  - `Company`: entity representing a business organization (`id`, `name`, and
    its `CompanySettings`). The settings hold the company's tax code, the
    hoadondientu login (`Account`) with the invoice sides and sources to pull
    (`InvoiceSync`: sale/buy, e-invoice/POS), the dichvucong login with the
    document types to pull (`DocumentSync`), and one auto-sync cadence in
    minutes per service, where `0` means off. The invoice account and cadence
    drive the hoadondientu import; the document ones are stored for the
    dichvucong import that does not exist yet.
  - `Invoice`: entity representing an invoice as the table shows it: side, number, symbol, mẫu số and seller MST (the two facts the portal needs to identify the invoice again), issue date, partner name and tax code, typed status, amount in whole đồng, and whether its detail is on disk. `InvoiceSide` and `InvoiceStatus` can be read and written by their stored names; `detail_loaded` is a read-side projection of the detail store, never written with the row.
  - `DateRange` / `Period` / `RangeCoverage`: the days a tab shows, the accounting period that produces them (`Tháng`, `Quý`, `Năm`, or days the user picked), and how much of a range the store has read. The portal accepts any `from..to`, so a range is the unit, never "everything". Coverage is kept **per day**, which is the only granularity that answers "do I have 05/03/2025?" exactly, for a single day, a month or a quarter alike. `range.rs` also owns the month arithmetic (`month_start`, `month_end`, `shift_months`) and the period stepping/labelling.
  - `InvoiceDetail`: one invoice as the detail view reads it — both parties, the line items, the tax groups, the totals and the amount in words, the signature. Parsed from the JSON the detail endpoint answers with (which carries the same facts as the original XML plus `tgtttbchu`), so the view works offline for every invoice already read. `tdlap` is a UTC stamp, so the date is shifted to Vietnam time before it is shown.
  - `Document`: entity representing a corporate document with typed category (`DocumentType`), status (`DocumentStatus`), issue date, and file size in KB.
  - `CompanyItem`: per-company counts for the explorer: sold invoices, purchase invoices, documents.
  - `CompanyItemKind`: what a tab shows — `Invoices(InvoiceSide)` or `Documents`. The side is part of the kind, not a filter, because a tax account keeps two separate books and mixing them makes both harder to read.
- **`src/application/`**: Use cases and application orchestrators.
  - `CompanyRepository`, `InvoiceRepository`, `DocumentRepository`: ports (traits), one per aggregate. `InvoiceRepository::count_side` sizes one book for the explorer's two invoice rows.
    `InvoiceRepository::detail` hands the detail view one invoice's stored JSON, or `None` when it has not been read yet.
    `CompanyRepository::save` creates a company when its id is empty and returns
    what was stored, so the caller gets the assigned id. Item lists are per company, so nothing is listed until a tab opens. Every method returns `RepositoryResult<T>`, so an adapter failure has somewhere to go.
  - `InvoiceQuery` / `InvoicePage`: one tab's request (day range, sides, statuses, search text) and its answer (the rows to draw, the count and sum of *everything* the filter matched, whether the row cap was hit, and the range's coverage). Filtering and the coverage count happen in the store, so a company with a hundred thousand invoices never has to be read whole.
  - `InvoiceSync`: port with two reads and one question. `fetch` reads one day range's invoices, `fetch_details` reads what is still missing for the invoices of that range — the original XML first, the JSON detail only when the portal has no original — one at a time, stoppable, because those endpoints are the portal's slowest — and `due` answers whether the current month is stale enough to read again by itself.
  - `RepositoryError`: the single error type ports return. Adapters map their own errors into it.
  - `WorkspaceTab`: value object representing an open tab target (company, item kind).
  - `Workspace`: application state holding the company groups plus the company/invoice/document ports, loading a company's items only when asked. `save_company` stores a company and keeps the group snapshot in step, `company` looks one up for a read, and `refresh_counts` re-reads the sidebar badges after one. Open tabs are the view's state, not this type's.
- **`src/infrastructure/`**: Secondary adapters implementing application ports.
  - `SqliteRepository`: the local database, a single SQLite file at `<user data dir>/kta/kta.db`. Implements all three repository ports, stores a company as JSON in one column (so a settings field needs no migration), keeps invoices and documents in typed columns, records coverage as one row per company and day, keeps each invoice's detail JSON in `invoice_details` (projected as `has_detail` by the invoice query) and one row per file in `invoice_files` (path, kind, SHA-256, size — the index the file store is read through), and upserts invoices by portal id so a status change updates a row instead of duplicating it. `PRAGMA user_version` drives small migrations (v2 added the invoice side, the lowercased search column and the coverage table; v4 rebuilds it per day; v7 adds the file index). Invoice queries filter and aggregate in SQL (`COUNT`, `SUM`, `IN`, `LIKE` on the pre-lowercased search text), read at most `MAX_ROWS` rows, and report the true totals separately. WAL plus a busy timeout let the import thread write while the UI reads.
  - `excel`: the `.xlsx` writer behind the `ExcelExport` port. Four sheets, each built by its own row function so the shape is testable without reading a spreadsheet back: `Hoa don Chi tiet SP` (one row per line, the invoice written on its first line only), `Tong Hop HD` (one row per invoice, its first line as `DIỄN GIẢI`), `DS san pham` (one row per line with the invoice repeated), `Bảng kê vat` (one row per invoice and tax rate). The columns, the invoice-number padding, the side-dependent party columns, the per-line tax balancing and the missing-figure fallbacks are the old app's, so an export of the same invoices matches one written there cell for cell. One `write_table` adds the title, the date range, the header, the frozen pane, the autofilter, the money format and a total row to each; every cell of a row is written, empty or not, so the grid has no holes. Sheets are written in `low_memory` mode (rows streamed to a temp file, unique strings in the shared table, the `constant_memory` feature), so a 30 000-invoice export peaks at ~290 MB instead of ~970 MB and loses no file size. Written from the store, so an export never asks the portal for anything. Not ported: status colouring, hyperlinks to the original files, and the validity sheet. The `mã hàng` column is written but empty when the invoice carries no product code, which the portal's detail answer often does.
  - `FileStore`: the invoice files under `<user data dir>/kta/files`, laid out by `domain::files` as `<company>/<book>/<yyyy>/<mm>/<kind>/<yyyy-mm-dd>_<nbmst>-<khhdon>-<shdon>.<kind>`, where `kind` is `xml` (the record), `html` (the rendition), `pdf` (reserved: the app does not fetch it, but a PDF dropped in is offered) or `json` (our cache of the portal's detail). One folder per kind keeps a month's listing readable, and `sibling_path` swaps `xml`→`pdf`/`html` without assuming the folder exists, so files from the older layout still resolve. The path carries the four fields that identify an invoice and the book it was read for, because the same invoice can be both sold and bought and two sellers can use the same number. `put` writes a temp file and renames it, then returns the relative path and the SHA-256; `missing` reports index rows whose file is gone, which is the startup check. The XML is the record; a JSON file only exists when the portal has no original, and `kind` says which so a derived file is never mistaken for one.
  - `GdtClient`: hoadondientu client. Also reads one invoice's original XML from `query/invoices/export-xml` (unzipping it when the portal ships a zip) and one invoice's JSON detail from `query/invoices/detail`, both identified by seller MST, symbol, number and mẫu số. Reads the portal captcha, solves it with the bundled glyph model (`captcha.rs`, ported from the old app's `svgcap`), logs in for a token, then pages through `query/invoices/{sold,purchase}` for the requested range and maps each row to a domain `Invoice`. A `tdlap` stamp with a zone is UTC, so it is read in Vietnam time: `2026-08-13T17:00:00Z` is the 14th, which is the date the invoice's own `NLap` carries. Reading the first ten characters instead put every invoice a day early. Retries captcha and overload answers only, never credentials. Two things keep a big read short: it asks for 100 rows per page (falling back to the old app's 25 if the portal refuses) and it paces itself from the portal's answers (120ms while it keeps up, backing off to 4s when it pushes back) instead of a flat 1.2s sleep; the paging loop follows the server cursor and never trusts `total`, so no extra sampling requests are needed.
  - `mock`: the old app's demo account. A username of `demo` (or `123456`) never
    reaches the portal; it yields ten deterministic mock invoices per side which
    go through the same database write, count and table refresh as a real import.
  - `GdtInvoiceSync`: implements `InvoiceSync`. After the list of a range, it walks the invoices that have no file yet, newest first, saving each answer; a single invoice the portal refuses is skipped rather than ending the pass, an expired session is renewed once, and `stop` ends the pass with the rest left queued. Reads the selected sides of one range (cut at today), writes the rows, then records every day of it. A range that starts in the future is refused, and days only count as read once the whole read succeeded. The session token is kept so reading a quarter does not solve four captchas, and a rejected/expired token is renewed once and the read retried. POS invoices are skipped: the old app needed a Chrome extension for them.
- **`src/ui/`**: Primary presentation adapter (GPUI), part of the library.
  - `ExplorerPanel`: implements `BasePanel` and `Panel` docked in `DockPlacement::Left`. Renders a hierarchical tree: each company, then a `Hóa đơn` folder holding the two books (`Hóa đơn Bán ra`, `Hóa đơn Mua vào`), then `Documents`, each with a count badge. The folders open no tab; a book or the documents row does. Emits `OpenTabRequested` when the selected row changes, `NewCompanyRequested` from the "Công ty mới" toolbar button, and `EditCompanyRequested` from each company row's settings button. `set_companies` rebuilds the tree after a save. `node_id` is the one place that turns a tab into a tree row id.
  - `CompanyForm` / `open_company_dialog`: one dialog for both adding and editing a company. The form is its own view (name and tax code inputs, one account + selection + auto-sync schedule per service) so its controls redraw themselves; the dialog only supplies the title and the Save/Cancel footer.
  - `DataViewPanel`: implements `BasePanel` and `Panel` docked in `DockPlacement::Center`. Holds a `ViewData`: one loaded table, or the error that stopped it loading. On an invoice tab it also owns the `InvoiceFilter` (period, side, search), the coverage of the shown range, and the `FetchState` of the read in progress, and renders four period chips (`Tháng`, `Quý`, `Năm`, `Tùy chọn`, which swaps the period label for a range calendar), a period stepper and a search box — no side chips: the tab itself is one book — plus a header line that states what the range holds ("Tháng 12/2025 chưa tải", "Đã tải đủ lúc 14:22", "Còn 27 ngày chưa tải", "Đang tải Tháng 11/2025 (2/3) · 450/1.200 hóa đơn…", "chờ 1 khoảng", "Tải lỗi: …") and one button whose label is the state ("Tải Quý 4/2025" / "Cập nhật Quý 4/2025"). The note truncates and the action group never shrinks, so the button cannot be pushed off the right edge. It emits `FilterChanged` and `FetchRangeRequested`. The body never shows a misleading empty table: an unread month says so and offers to read it. `set_page` swaps rows in place, so the open table is never rebuilt. Documents tabs keep the plain table. Progress bars and cancel controls are **not** here: they belong to the queue in the bottom dock.
  - Row files: the app never renders XML or PDF itself. Double-clicking an invoice row and the row's context menu (`Mở bản gốc`, `Hiện trong Finder`) hand the file to the OS through `reveal.rs` (`open` / `open -R`); a row with no file says `Chưa tải bản gốc` instead of hiding the action. The path reaches the table as `Invoice::file_path`, a read-side projection of `invoice_files` like `detail_loaded`, so a re-query is all it takes for a new file to become openable. `reveal.rs` resolves the store root itself, so the UI still does not depend on `infrastructure`.
  - Every invoice tab carries `Thư mục`, which opens the folder the shown period's files live in — the month when the range is one month, the book otherwise (`domain::range_folder`) — creating it first so "where do the files go?" answers itself. The same two actions are on the row menu: `Mở thư mục` and `Hiện trong Finder` (the latter disabled until an original is indexed).
  - The tab's `Excel` button asks first (`open_export_dialog`, the old app's `excelOptions` in its own words: `Chi tiết sản phẩm`, `DS hóa đơn`, `DS sản phẩm`, `Bảng kê VAT`; `BK mua vào` and `kiểm tra tính hợp lệ` are named as unsupported), then asks the OS where to save with a native save panel (`osascript`, on a background thread so the window never blocks), then builds the workbook off the UI thread. `Root::collect_export` reads `InvoiceRepository::all` (no `MAX_ROWS` cap) and only loads the stored details when a chosen sheet needs them — a list-only export of 30 000 invoices skips 30 000 detail reads. The chosen sheets are remembered for the session.
  - `invoice_table` / `document_table`: the `TableDelegate`s. Each owns the only copy of its rows (`Rc<[T]>`). The invoice delegate also carries the filtered count, filtered sum and the truncation flag from the store query, so the header stays true when the table is capped. It is built for one book, so there is no "Loại" column (the tab says it) and the partner column names the other party: `Người bán` for a purchase book, `Người mua` for a sold one.
  - `InvoiceDetailPanel`: one invoice, one **center-dock tab** (`HĐ 00000783`) in the list's own tab group — a full-width read, since a half-width column beside the table left too little room for the item table. It is an ordinary dock tab: drag it out into its own group, split it, zoom it, all from the dock. Several invoices can be open at once, and clicking the same row again selects the existing tab instead of opening a second; closing emits `DetailClosed` and the root drops it. Flat on purpose — a header (title, meta line, `Tag` status, `XML` / `HTML` buttons), two `DescriptionList`s for the parties with a 10px caption, the line items in a real `DataTable`, a `Separator` and a right-aligned `DescriptionList` of totals, then one muted signature line. Loading is the kit `Spinner`, failure is an `Alert`, an invoice with no lines is the kit `Empty`. No nested cards: the table is the only heavy element. The table is given the height its rows need (clamped 80–420px) so a two-line invoice does not leave a scrolling hole. It never asks the portal itself: when the store has no detail for that invoice, `Root` starts a pass for **that invoice alone** and fills the tab when it ends, or shows why it failed. One click on a row is enough — the table's `SelectRow` drives it, so arrow-key navigation works too, and the row menu still holds the file actions.
  - `detail_items_table`: the `TableDelegate` behind the detail view's line items — one row per line, the line type (`Khuyến mại`, `Chiết khấu`) as a second line under the name only when it is not an ordinary good.
  - `SyncLogPanel`: the bottom dock (`DockPlacement::Bottom`, 150px, collapsible). **Every line must be closed** (`Done` / `Failed` / `Đã hủy`) when its work ends — a line left on `Đang tải` is a bug the queue must never show. One line per read or detail pass — time, company, what was asked for, state (`Đang chờ` / `Đang tải` / `Xong` / `Lỗi` / `Đã hủy`), a **progress bar** while it runs, a note (rows so far, or why it failed), and the control that belongs to the state: `Hủy` on the running row (stops that company's read and drops its queue), `Bỏ` on a queued row (drops just that range). Newest first, 200 lines kept. Its own tab title carries a spinning icon and `N đang tải`, and it returns `None` from `tab_name` so the dock renders that title — that is what still shows work when the dock is collapsed.
  - `Root`: composes `DockArea` with `DockSkin` (with `PanelStyle::TabBar` and close buttons enabled). Owns the open panel entities, loads a company's items on first open of a tab, routes navigation to `select_panel` or `add_panel_view`, subscribes to each panel exactly once, and coordinates two-way active tab synchronization with the sidebar explorer. It also opens the company dialog for the explorer's new/edit requests and, after a save, rebuilds the sidebar and renames that company's open tabs. It holds the `InvoiceSync` port: at startup it reads the current month of every company whose auto-update is due, after a save it reads the current month of the company just configured, and it honours the panel's filter and fetch events. One read per company at a time (the portal is rate limited per tax account); a range asked for while that read runs is **queued** per company and started when the read ends, so changing the period mid-read never loses the click — the tab shows `· chờ N khoảng` and the queue's range appears in the log as `Đang chờ`. A requested range is walked **one month at a time** — the header shows which month is in flight, each finished month re-queries the open tab and refreshes the sidebar counts, and a single day is simply a one-request range. A failure stops the walk, names the month, and surfaces above the workspace, so a background read the user never watched still reports itself. Root mirrors whatever is in flight per company (`progress`) into a tab that is opened *after* the work started — the startup auto-update and the save-triggered read both do that — and the `reading`/`detailing` marks live in an `Rc<RefCell<HashSet>>` cleared by an RAII guard, so a task that ends badly can never leave the button dead. When the walk is over, `start_detail_pass` reads the details of those rows in a separate, stoppable pass: a new read stops the previous pass, the tab re-reads the table every 25 details so ticks appear, and the header carries the count.
- **`src/main.rs`**: Composition root wiring infrastructure into the application and launching the window: the SQLite file backs all three repository ports and the invoice importer reads the portal straight from this process. No server sits in between.

## Invoice Book: read a range, know what you have

A company can hold thousands of invoices a month and the portal answers 100 rows
per request, so the app never tries to hold "everything" and never hides which
days are on disk:

```text
GdtClient (captcha + login once, then query/invoices/{sold,purchase}, paged)
  └── GdtInvoiceSync.fetch(range) ──> invoices + one coverage row per day
        └── Root (one read per company, one month at a time) ──> panel query
```

- **The unit is a day range.** `Tháng`, `Quý`, `Năm` and `Tùy chọn` all produce one
  `DateRange`, so a quarter or a single day is the same request shape — a single
  day is one portal request. `Tùy chọn` swaps the period label for a range
  calendar (`DatePickerState::range`) **in the same slot**, so the control that
  defines a period sits where that period is shown, not at the far end of the
  toolbar. The calendar always shows the days the tab shows, so opening it
  continues from where the user is.
- **Coverage is per day**, so the header can be exact instead of vague: "Tháng
  12/2025 chưa tải", "Còn 27 ngày chưa tải", "Đã tải đủ lúc 14:22". Switching to a
  range that was never read says so and offers the button that reads it.
- **Terminology.** Reading is *tải*, re-reading is *cập nhật*, and "tự động cập
  nhật" means exactly one thing: re-read the **current month** when the company's
  cadence elapsed, because only that month keeps changing.
- **Speed and progress.** The portal is ~1 req/s and a month can be thousands of
  invoices, so: 100 rows per page (25 fallback), self-paced requests (120ms–4s,
  driven by how the portal answers), one login per read, no `total` sampling, and
  rows appearing in the tab after each month instead of at the end. The read
  publishes its page and row counters through `FetchProgress` (plain atomics) and
  the tab polls them twice a second, so the header reads
  `Đang tải Tháng 11/2025 (2/3) · 450 hóa đơn…` — no channel, no thread hand-off.
- **Volume in the table.** Range + side + search are filtered in SQL; the header
  shows the filtered count and sum even when only the newest rows are drawn; an
  empty result distinguishes "no invoices match" from "range not read".
- **Demo**: the `demo` account yields ten deterministic rows per side, dated
  inside the requested range, so the whole flow works without credentials.
- **Progress and cancel live in the queue.** `FetchProgress` carries pages, rows, the portal's reported total (a display estimate — paging never trusts it) and the detail counters; Root polls it twice a second and pushes it into the log row, whose bar follows the active phase (list first, then details). `Hủy` on the running row sets the read's stop flag, which is checked between pages, between months and between details, drops the queued ranges (their log lines close as `Đã hủy`) and stops the detail pass; days already written stay, but a partly read month is never marked as read, so the next attempt reads it again.
- **Two books, two tabs, two jobs.** `Hóa đơn` in the explorer holds `Bán ra` and `Mua vào`; each opens its own tab and its own query, and a read is a job for **one** book and one range — so only what you asked for is fetched, queued, cancelled and logged. Coverage is per (company, book, day), so reading sales leaves the purchase book correctly showing "chưa tải". Auto-update queues one job per book the company's settings enable.
- **One queue, one log.** A read is a unit of work; asking for another range while one runs queues it rather than dropping it, and the bottom dock lists every queued, running, finished and failed read (with the detail passes). The button is only disabled when the range on screen is the one being read — any other range is queued by a click.
- **Detail on click.** A row opens `InvoiceDetailPanel` on the right, from `invoice_details` when it is there and through a detail read of that one invoice when it is not. `InvoiceDetail::to_html` writes a printable rendition (`INV.xml.html`, beside the original, not indexed — it is derived) and the OS opens it; the official GDT template is still not ported, so the layout is ours while the figures are the invoice's.
- **Two phases.** The list read unblocks the table; then a second, slower pass
  fetches each invoice's `export-xml` and writes it under the file store, keeping
  the JSON detail in `invoice_details` as the cache the table and the detail view
  read. When the portal says it has no original, the JSON is written beside it as
  `kind = json` and the invoice is not asked again. The "Chi tiết" column shows a
  tick per row, the header shows `· chi tiết 12/300`, and the pass stops when a new
  read starts, leaving the rest queued for the next launch.
- **Files are the source of truth.** SQLite indexes them; nothing derived is the
  only copy. `invoice_files` holds path, kind, size and SHA-256 per invoice, so a
  deleted or edited file can be detected and read again. HTML/PDF and
  rebuild-the-database-from-the-folder are not built yet.
- **Local only**: rows land in the SQLite file and the folder beside it. Nothing is uploaded.

## Dock System & Tab Behavior

- **Native Dock Integration**: Each table view (invoices or documents) is a distinct `DataViewPanel` entity in `DockArea`.
- **Draggable & Reorderable**: As part of the GPUI Kit dock system, tabs are draggable within the tab bar to reorder and can be dragged to split the layout horizontally or vertically.
- **Closable & Zoomable**: Tabs feature close buttons (`close_button_visible(true)`) and toolbar zoom controls.
- **Navigation**:
  - Startup reads companies from the local database and reads the current month of the ones whose auto-update is due; no tab is open and the center area is blank.
  - An invoice tab opens on the current month and re-queries on every period, side or search change.
  - Clicking an item in the sidebar explorer loads that company's invoices/documents and then focuses the existing panel via `select_panel` or adds a new panel via `add_panel_view`.
  - Switching or selecting active tabs notifies the sidebar explorer to synchronize the active tree selection.
  - Closing a tab clears that selection, so the same row can open the tab again.

## Verification

```sh
cargo fmt --all -- --check
cargo test --lib
cargo check --all-targets
cargo clippy --all-targets -- -D warnings
```

`.github/workflows/ci.yml` runs the same four commands on every push. UI tests
use `#[gpui_kit::test]`, which needs the `test-support` feature that the
dev-dependency enables. Test modules must not `use super::*` where the parent
glob-imports `gpui_kit::*`, because that pulls GPUI's `test` attribute in and
shadows Rust's `#[test]`.
