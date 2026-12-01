# Accounting Topcoat UI

Topcoat server-rendered UI yang dimount sebagai fallback service di Axum melalui Tower.
UI dan REST API berjalan dalam satu process dan listener.

## Jalankan

```bash
cargo run
```

Buka `http://localhost:3000`. API Axum tetap di port yang sama:

- `GET /health`
- `GET /v1/accounts`
- `GET /v1/journals`

Halaman Topcoat:

- `/`
- `/accounts`
- `/journals`
- `/cash-flows`
- `/login`

COA supports create, edit, and soft delete. Cash receipts and payments are
double-entry journal drafts that can be edited, posted, or soft-deleted; posted
entries stay immutable and can be reversed from the journal page.

To load repeatable demo data from the repository root, run
`APP_ENV=development cargo run --bin seed-demo`. Then select the demo company
ID shown in the root README on `/login`.
