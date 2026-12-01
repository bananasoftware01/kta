## Manage invoices

### Works today

- companies tree in the sidebar: `Hóa đơn` splits into `Bán ra` and `Mua vào` (each its own tab and table), plus `Documents`, all with counts
- add or edit a company in one dialog: name, tax code, hoadondientu account, what to pull, auto-sync cadence
- everything is local: one SQLite file in the user data directory, no server of ours
- invoices are imported from hoadondientu (e-invoice sale and buy sides) into that file
- auto-update re-reads only the current month, when each company's cadence is due; older months are read when you ask for them
- demo account: username `demo` (password optional) serves mock invoices instead of calling the tax portal — in pages, with pauses, so the progress display and pacing can be seen without credentials
- invoices are browsed by period: `Tháng`, `Quý`, `Năm`, or any two days picked from a calendar (`Tùy chọn`, opened where the period label sits), with a stepper and search over number, symbol, tax code and partner name
- the bottom "Nhật ký tải" dock is the queue: each row says which book it reads (`Bán ra` / `Mua vào`), each running read has a progress bar and a `Hủy` button, each queued range a `Bỏ` button, and its tab title keeps a spinner + "N đang tải" even when the dock is collapsed
- only the book you asked for is read: sales and purchases are separate jobs, so loading one never waits for the other
- `Hủy` stops a read, its queued ranges and its detail pass; days already written stay, a half-read month still counts as unread
- a range asked for while another is reading is queued, not dropped, and runs next
- each table names its partner correctly: `Người bán` in `Mua vào`, `Người mua` in `Bán ra`
- a bottom "Nhật ký tải" dock lists every read: đang chờ / đang tải / xong / lỗi, with the company, the range, a bar and the reason
- after the list, invoice details (line items) load in the background, one at a time: a "Chi tiết" column ticks each row, the header shows `· chi tiết 12/300`, and the pass stops when a new read starts
- the tab header says exactly what is on disk ("Tháng 12/2025 chưa tải", "Còn 27 ngày chưa tải", "Đã tải đủ lúc 14:22"), and one button either reads the shown range or re-reads it
- invoice and document tables per company, loaded only when the tab is opened
- dockable, draggable, reorderable and closable tabs (GPUI Kit dock)
- a failed read shows an error, not an empty table; a failed import says why in the tab header

### Not yet

- detail view for one invoice: the detail JSON is already stored per invoice, the screen that shows it is not built
- XML and original PDF download
- customize table columns
- POS (cash-register) invoices: the old app needed a browser extension for them
- import data:
    - from excel
    - documents from dichvucong (account and cadence are already stored per company)
- export data to:
    - to excel
    - to api
