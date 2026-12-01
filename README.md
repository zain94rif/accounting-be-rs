# Accounting App (Rust Axum + Topcoat + PostgreSQL)

Accounting app dengan REST API dan web UI server-rendered:
- Chart of Accounts (COA)
- Journal Entries + Journal Lines
- Posting (draft -> posted) dengan validasi debit = kredit
- Web dashboard, halaman COA, dan daftar jurnal menggunakan Topcoat

## Requirements
- Rust stable
- PostgreSQL
- sqlx-cli

## Setup
1) Copy `.env.example` menjadi `.env` lalu sesuaikan DATABASE_URL
2) Buat DB:
   ```bash
   cargo install sqlx-cli --no-default-features --features postgres
   sqlx database create
   ```
3) Jalankan API dan web UI bersamaan dengan satu command:
   ```bash
   cargo run
   ```
4) Buka `http://localhost:3000`. Axum menangani API, sedangkan halaman yang bukan endpoint API dilayani Topcoat pada server/port yang sama.

## Web UI
- `/` - Dashboard ringkasan akun dan jurnal
- `/accounts` - Chart of Accounts
- `/journals` - Daftar journal entries
- `/cash-flows` - Catat kas masuk dan kas keluar sebagai jurnal double-entry
- `/login` - Pemilihan company untuk POC

## Seed data demo (development/test only)
Seed demo tidak berjalan otomatis dan aman dijalankan berulang kali:
```bash
APP_ENV=development cargo run --bin seed-demo
```
Company ID demo: `acc00000-0000-4000-8000-000000000001`

Seed membuat COA, satu transaksi kas masuk posted, satu transaksi kas keluar posted, dan satu jurnal draft. Gunakan company ID demo di halaman `/login`.

## API Endpoints
- GET  /health
- GET  /api/health (Topcoat/DB health)
- POST /v1/accounts
- GET  /v1/accounts
- GET  /v1/accounts/:id
- PUT  /v1/accounts/:id
- DELETE /v1/accounts/:id (soft delete; akun yang sudah dipakai harus dinonaktifkan)

- POST /v1/journals
- GET  /v1/journals
- GET  /v1/journals/:id
- PUT  /v1/journals/:id (draft only)
- DELETE /v1/journals/:id (soft delete; draft only)
- POST /v1/journals/:id/post
- POST /v1/journals/:id/reverse (posted only; creates and posts a reversal)

## Notes
- Topcoat UI masih proof of concept. Login saat ini hanya memilih company ID, belum mengautentikasi user.
- Session POC disimpan di memory dan akan hilang saat proses restart.
- Jurnal posted tidak dapat diedit atau dihapus; buat reversal untuk mempertahankan audit trail.
- Untuk produksi: tambahkan autentikasi/otorisasi dan filter company_id dari session/token tepercaya (bukan dari body).
- Untuk uang: idealnya pakai rust_decimal end-to-end.
