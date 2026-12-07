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
- [ ] an *edited* file is hashed but not compared, and the folder cannot rebuild
      the index yet.
