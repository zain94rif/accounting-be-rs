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
- `/reports`
- `/periods`
- `/users` (admin)
- `/company` (admin edit)
- `/audit-logs` (read-only)
- `/login`

COA supports create, edit, and soft delete. Cash receipts and payments are
double-entry journal drafts that can be edited, posted, or soft-deleted; posted
entries stay immutable and can be reversed from the journal page.

Admins can manage company users, role changes, password resets, and the company
display name. The audit trail is company-scoped and read-only; password values
are not recorded. Invitations are created with a temporary password but are
not sent by email.

To load repeatable demo data from the repository root, run
`APP_ENV=development cargo run --bin seed-demo`. Then select the demo company
ID shown in the root README on `/login`.

## Struktur UI

Router publik berada di `src/lib.rs`, lalu route halaman dan aksi dirangkai di
`src/ui/mod.rs`. Implementasi dipecah per area ke `accounts.rs`, `journals.rs`,
`cash_flows.rs`, `reports.rs`, `periods.rs`, `admin.rs`, dan `auth.rs`.
`layout.rs` memuat shell aplikasi, `shared.rs` memuat model/form serta helper
session dan audit, dan `components.rs` menyediakan komponen Topcoat yang
digunakan lintas halaman.
