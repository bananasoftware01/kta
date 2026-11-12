# KTA application architecture

Dependencies point inward:

```text
main (composition root)
  ├── infrastructure ──> application ──> domain
  └── ui ──────────────> application / domain
```

## Layers

- **`src/domain/`**: Enterprise business rules and data models.
  - `Company`: entity representing a business organization (`id`, `name`).
  - `Invoice`: entity representing an invoice with typed status (`Paid`, `Pending`, `Unpaid`), payment method, issue date, and amount in integer cents.
  - `Document`: entity representing a corporate document with typed category (`DocumentType`), status (`DocumentStatus`), issue date, and file size in KB.
  - `CompanyGroup`: domain grouping aggregating invoice and document counts per company for sidebar navigation.
  - `CompanyItemKind`: enumeration distinguishing `Invoices` and `Documents`.
- **`src/application/`**: Use cases and application orchestrators.
  - `WorkspaceRepository`: port (trait) for retrieving companies, invoices, and documents.
  - `WorkspaceTab`: value object representing an open tab target (company, item kind).
  - `Workspace`: application state managing domain entities, company queries, and workspace tabs.
  - `LoadWorkspace`: use case orchestrating repository loading into domain entities and establishing initial workspace state.
- **`src/infrastructure/`**: Secondary adapters implementing application ports.
  - `DemoRepository`: in-memory implementation of `WorkspaceRepository` providing sample companies with associated invoices and documents.
- **`src/ui/`**: Primary presentation adapter (GPUI).
  - `ExplorerPanel`: implements `BasePanel` and `Panel` docked in `DockPlacement::Left`. Renders a hierarchical tree listing companies at root level, each containing `Invoices` and `Documents` child items with item count badges. Emits `OpenTabRequested`.
  - `DataViewPanel`: implements `BasePanel` and `Panel` docked in `DockPlacement::Center`. Represents a genuine panel in the GPUI Kit Dock system. Renders the table view (`DataTable`), summary statistics, and participates in native tab dragging, reordering, splitting, and closing.
  - `Root`: composes `DockArea` with `DockSkin` (with `PanelStyle::TabBar` and close buttons enabled). Manages open dock panel entities, routes navigation requests to `select_panel` or `add_panel_view`, and coordinates two-way active tab synchronization with the sidebar explorer.
- **`src/main.rs`**: Composition root wiring infrastructure into the application and launching the window.

## Dock System & Tab Behavior

- **Native Dock Integration**: Each table view (invoices or documents) is a distinct `DataViewPanel` entity in `DockArea`.
- **Draggable & Reorderable**: As part of the GPUI Kit dock system, tabs are draggable within the tab bar to reorder and can be dragged to split the layout horizontally or vertically.
- **Closable & Zoomable**: Tabs feature close buttons (`close_button_visible(true)`) and toolbar zoom controls.
- **Navigation**:
  - Clicking an item in the sidebar explorer focuses the existing panel via `select_panel` or adds a new panel via `add_panel_view`.
  - Switching or selecting active tabs notifies the sidebar explorer to synchronize the active tree selection.

## Verification

```sh
cargo fmt --all -- --check
cargo test --lib
cargo check --all-targets
cargo clippy --all-targets -- -D warnings
```
