## Manage invoices

### TODO:
- [x] rename "chi tiết" to đã tải — the tab counter reads `· đã tải 12/300`, and
      the per-invoice fact is the dot at the start of the `Số HĐ` column (theme
      green when the detail is on disk, muted until it is) instead of a column of
      its own. The sync log keeps the job name `Chi tiết …` because that line *is*
      the detail pass, running or done.
- [x] pdf — the portal has no PDF, so none is fetched: a PDF is either dropped
      into the invoice's `pdf/` folder (the `PDF` button opens it) or saved there
      from the `HTML` rendition's print dialog (`⌘P` → `Save as PDF`). Export in
      bulk stays the `Excel` button.
- [x] custom file folder — **per company**, from the invoice tab's `⋯` menu
      (`Đổi thư mục tệp…`) or the company dialog's `Tệp hóa đơn` card. That company's files are moved into the new empty
      folder, so nothing is re-read; a folder that already holds them is used as
      it is, which is the way to move them by hand. One line per company in
      `<user data dir>/kta/files-roots`; the other companies are untouched.
- [x] a file deleted by hand is dropped from the index at startup, so its invoice
      is read again instead of the table offering a file that is not there.
- [x] sync state, in four answers the tab can never disagree on: `chưa tải`,
      `còn N ngày`, `còn N chi tiết`, `đã tải đủ` — one status line under the
      header (always on), a theme-coloured icon, a spinner and the percentage
      while a read runs (the bar and the cancel button live in the `Nhật ký tải`
      dock, which opens itself when you ask for a read), and a button that names
      the next step
      (`Tải Tháng 12/2025`, `Tải nốt 19 ngày`, `Tải chi tiết`, `Cập nhật`,
      `Thử lại`). The row dot's tooltip explains green vs grey. The `Nhật ký tải`
      dock opens itself on a click, so the bar, the count and `Hủy` are in one
      place instead of a second bar in the tab.
- [x] import an invoice XML by hand: opened from the title bar (`Mở tệp`, ⌘O) or
      from a book tab's `⋯` (`Mở tệp XML…`), it is an **invoice tab** — the same detail
      layout as a stored invoice. From a book, the header is one `Nhập vào`; opened
      on its own, it is `Nhập vào…` and you pick the company and the book, because a
      file is just a file until you file it. Validation happens only on that click;
      a refusal shows in a strip and the invoice stays readable. Importing writes
      the file, the row and the detail, and moves the book tab to that invoice's
      month.
- [x] another source for original PDFs — **Gmail**: each company can save a Gmail
      address and app password on the `Gmail` tab of its settings. The invoice
      list's `⋯ → Tải PDF từ Gmail cho kỳ này` scans that mailbox for the shown
      period (padded by 14 days for delivery lag), and `Bản gốc → Tìm trong
      Gmail` scans for one invoice. XML attachments identify the invoice exactly;
      PDF-only mail is matched by invoice number plus seller tax code/symbol (or a
      unique number) before the PDF is saved and indexed like any other original.
      The scan only fills invoices missing a PDF and runs in the background with
      progress, timeout and cancel in the queue dock.
- [x] app-wide settings (`⌘,` / `Ctrl+,`, the gear in the title bar, or
      `Cài đặt…` in the command palette): theme picker (applies immediately) and
      the NopeCHA keys used for original-PDF downloads, plus the proxy needed by
      NopeCHA Turnstile providers such as XInvoice; both rows have a `Kiểm tra`
      button (NopeCHA checks the keys/credit, Proxy opens NopeCHA through the
      proxy). An `Nâng cao` toggle hides the rarer image-OCR endpoint/key and
      optional CapSolver fields. Saved in
      `<user data dir>/kta/settings.json`; empty fields fall back to the
      corresponding environment variables, and saving applies to the next PDF
      download without restarting. Future sections can be added as defaulted
      fields so older files still load.
- [x] the red banners have a close button.
- [x] `Bản thuế` sits **in the invoice tab** (`Chi tiết | Bản thuế`), and it works
      the same for an invoice opened from a file. It is the **official GDT
      rendition**, not a lookalike: the hddt web
      app's `lib/xml-to-html.ts` is compiled into `src/ui/official/rendition.js` and
      run inside the viewer's web view, so the tab shows exactly what
      `app/doc-file-xml` shows (gold double rule, GDT template, no app theme).
- [x] the seller's PDF opens **in the app, in the same tab**: `Chi tiết | Bản thuế |
      Bản gốc` are three views of one invoice, and `Bản gốc` draws the PDF with the
      system web view (`wry` → WKWebView, WebView2 on Windows) — no Preview, no
      browser, no second tab. `In…` prints it through the system print panel.
      Original PDFs are downloaded straight in the app (the vendored
      `invoice-finder` crate; no `invoice-api` call) only when asked: the detail
      tab's `Tải PDF gốc` button or the row menu's `Tải PDF gốc` handles one
      invoice, and `⋯ → Tải PDF gốc cho kỳ này` syncs the missing PDFs of the
      shown period in bulk. A list/detail read never fetches PDFs by itself.
- [x] an invoice's tab is named `HĐ 210 · C26TAA` (number **and** ký hiệu), the
      same label as the breadcrumb's last crumb.
- [x] the detail tab's header names the invoice instead of repeating its number:
      the other party as the title, then `Số … · ký hiệu · ngày · tổng ₫`, the
      status tag and a `cổng thuế` / `tệp xml` chip; `Thư mục` moved to the strip.
- [x] the detail tab speaks the user's words: **`Bản gốc`** (the seller's PDF, or
      the XML when there is no PDF) and **`Bản thuế`** — the official GDT rendition,
      in the same tab, with `In…` that opens the **system print panel** (the web
      view prints itself) and `Trình duyệt` to open the same page in a browser. No
      "HTML", no "XML" button, no external app needed to *look* at an invoice. Validation: the company needs a mã
      số thuế, a sold invoice must have the company as its seller, a purchase one
      as its buyer, and the same invoice imported twice updates one row. The detail
      header says `nguồn: cổng thuế` or `nguồn: tệp xml`.
- [x] the invoice list is paged (50 rows a page) with `‹ Trang 2/51 · 51–100 /
      2.541 hóa đơn ›` under the table, so a big company costs one page per query
      instead of twenty thousand rows. Filter changes go back to page one; Excel
      still exports the whole filter.
- [x] closing a tab goes back to the tab that was in front before it (the order
      you worked in), not to the tab sitting next to it in the tab bar.
- [x] a failed download reports itself in the `Nhật ký tải`, not as a banner above
      the table: the queue line keeps the whole error (it wraps instead of being
      cut off), so it can be read again later. The banner is left for things that
      are not a read: export, file folder, settings window.
- [x] no more `0/0 đã tải` lines: a detail pass the store says has nothing to
      read is not started at all; one that runs with an empty range says
      `không có chi tiết nào cần tải`.
- [x] export waits for missing details: a sheet built from invoice lines reads
      them first (a detail pass, logged and cancellable), then writes the file, so
      no sheet is quietly half empty.
- [x] account logins are free text — letters, digits and separators such as
      `2456456456-001` or `45645645-QL` are accepted and saved verbatim (only
      surrounding whitespace is trimmed); the hoadondientu and dichvucong
      account fields apply no numeric mask or pattern.
- [x] a sync clicked with no account (missing login/password) does not start
      and fail: the company settings open directly on the account tab that
      service needs (`Hóa đơn điện tử` or `Dịch vụ công`), with its username
      field focused, so the account can be filled in on the spot.
- [x] chứng từ / tờ khai đã nộp: the "Chứng từ" explorer row opens submitted
      declarations from Cổng DVC (01/07/2025 onward, search on `/tthc/ho-so/search`)
      and Thuế điện tử (before it, through Cổng DVC's `/tthc/tchs/thuedientu`
      bridge). The company dialog's dichvucong account logs in with a captcha
      image the app shows (pre-01/07/2025 ranges also ask one search captcha),
      then a range read lists mã hồ sơ, tờ khai, kỳ, loại, lần nộp, ngày nộp,
      trạng thái and file state; a second pass downloads each declaration's
      original XML (`ToKhai.xml`), notifications and attachments into
      `<files>/<company>/chungtu/<yyyy>/<mm>/<mã hồ sơ>/`
      summary. The tab has the same period/search/status-line/`Tải` button as an
      invoice tab; the table's menu opens the folder or XML. Auto-sync reads the
      current month on the company's cadence when a session is live. Demo
      accounts get deterministic mock declarations, split at 01/07/2025.
- [ ] an *edited* file is hashed but not compared, and the folder cannot rebuild
      the index yet.
- [ ] direct thuedientu.gdt.gov.vn login/fallback for old declarations is not
      ported; old filings go through Cổng DVC's Thuế điện tử bridge.

### Debugging the portal

Every hoadondientu call is appended to `<user data dir>/kta/http.log`
(`~/Library/Application Support/kta/http.log` on macOS), one line per request —
time, method, status, duration, size, full URL, and the portal's answer when it
is not a 2xx, so a 429 storm reads like the network tab after the fact. Request
bodies are never written (the login one carries the password). The file is
emptied on every launch, so it is one run's calls; a list tab's `⋯` menu opens it
with `Mở nhật ký HTTP`. `KTA_HTTP_LOG=0` turns it off
and `KTA_HTTP_LOG=/some/path` writes it elsewhere.
