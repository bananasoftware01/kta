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
  - `Company`: entity representing a business organization (`id`, `name`).
  - `Invoice`: entity representing an invoice with typed status (`Paid`, `Pending`, `Unpaid`), payment method, issue date, and amount in integer cents.
  - `Document`: entity representing a corporate document with typed category (`DocumentType`), status (`DocumentStatus`), issue date, and file size in KB.
  - `CompanyGroup`: domain grouping aggregating invoice and document counts per company for sidebar navigation.
  - `CompanyItemKind`: enumeration distinguishing `Invoices` and `Documents`.
- **`src/application/`**: Use cases and application orchestrators.
  - `CompanyRepository`, `InvoiceRepository`, `DocumentRepository`: ports (traits), one per aggregate. Item lists are per company, so nothing is listed until a tab opens. Every method returns `RepositoryResult<T>`, so an adapter failure has somewhere to go.
  - `RepositoryError`: the single error type ports return. Adapters map their own errors into it.
  - `WorkspaceTab`: value object representing an open tab target (company, item kind).
  - `Workspace`: application state holding the company groups plus the invoice/document ports, loading a company's items only when asked. Open tabs are the view's state, not this type's.
- **`src/infrastructure/`**: Secondary adapters implementing application ports.
  - `DemoRepository`: in-memory implementation of all three ports, providing sample companies with associated invoices and documents.
- **`src/ui/`**: Primary presentation adapter (GPUI), part of the library.
  - `ExplorerPanel`: implements `BasePanel` and `Panel` docked in `DockPlacement::Left`. Renders a hierarchical tree listing companies at root level, each containing `Invoices` and `Documents` child items with item count badges. Emits `OpenTabRequested` when the selected row changes. `node_id` is the one place that turns a tab into a tree row id.
  - `DataViewPanel`: implements `BasePanel` and `Panel` docked in `DockPlacement::Center`. Holds a `ViewData`: one loaded table, or the error that stopped it loading. Renders the table view (`DataTable`), summary statistics read from the table delegate, and participates in native tab dragging, reordering, splitting, and closing.
  - `invoice_table` / `document_table`: the `TableDelegate`s. Each owns the only copy of its rows (`Rc<[T]>`) and computes the header count and total.
  - `Root`: composes `DockArea` with `DockSkin` (with `PanelStyle::TabBar` and close buttons enabled). Owns the open panel entities, loads a company's items on first open of a tab, routes navigation to `select_panel` or `add_panel_view`, subscribes to each panel exactly once, and coordinates two-way active tab synchronization with the sidebar explorer.
- **`src/main.rs`**: Composition root wiring infrastructure into the application and launching the window.

## Dock System & Tab Behavior

- **Native Dock Integration**: Each table view (invoices or documents) is a distinct `DataViewPanel` entity in `DockArea`.
- **Draggable & Reorderable**: As part of the GPUI Kit dock system, tabs are draggable within the tab bar to reorder and can be dragged to split the layout horizontally or vertically.
- **Closable & Zoomable**: Tabs feature close buttons (`close_button_visible(true)`) and toolbar zoom controls.
- **Navigation**:
  - Startup reads companies only: no tab is open and the center area is blank.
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
