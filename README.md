# Accounting App (Rust Axum + Topcoat + PostgreSQL)

Accounting app dengan REST API dan web UI server-rendered:
- Chart of Accounts (COA)
- Journal Entries + Journal Lines
- Posting (draft -> posted) dengan validasi debit = kredit
- Reversal jurnal posted (audit trail tetap terjaga)
- Web dashboard, halaman COA, daftar jurnal, dan kas masuk/keluar (Topcoat)

## Requirements
- Rust stable
- PostgreSQL
- sqlx-cli (opsional; migrasi dijalankan otomatis saat startup)

## Setup
1) Copy `.env.example` menjadi `.env` lalu sesuaikan `DATABASE_URL`
2) Buat database, lalu jalankan seed demo:
   ```bash
   APP_ENV=development cargo run --bin seed-demo
   ```
   Seed membuat company demo (`acc00000-0000-4000-8000-000000000001`),
   COA, jurnal kas masuk/keluar posted, satu draft, dan user admin
   (`admin@local` / password default `admin123`). Password bisa diganti lewat
   `APP_BOOTSTRAP_PASSWORD` saat menjalankan seed.
3) Jalankan API dan web UI dalam satu proses:
   ```bash
   cargo run
   ```
4) Buka `http://localhost:3000`, login dengan `admin@local` / password seed.

> Untuk lingkungan produksi, wajib set `APP_ENV=production` agar cookie
> session ber-flag `Secure` (HTTPS) dan ganti password default.

## Autentikasi & API

Semua endpoint `/v1/*` dan halaman UI (kecuali `/health`, `/login`,
`/api/v1/login`) membutuhkan cookie session. `company_id` diambil dari sesi
user, bukan dari body/query.

| Method | Endpoint | Keterangan |
|---|---|---|
| GET | `/health` | Health check publik |
| POST | `/api/v1/login` | Login `{email, password}`, set cookie HttpOnly |
| POST | `/api/v1/logout` | Hapus session (204) |
| GET | `/me` | Data user & company dari sesi |
| GET | `/v1/company` | Profil company saat ini |
| PUT | `/v1/company` | Update nama company (admin) |
| GET | `/v1/users?limit=&offset=` | Daftar user company (admin) |
| POST | `/v1/users` | Undang user `{email, initial_password, role}` (admin) |
| PUT | `/v1/users/:id/role` | Ubah role (admin; company harus tetap punya admin aktif) |
| POST | `/v1/users/:id/reset-password` | Reset password dan cabut semua sesi user (admin) |
| POST | `/v1/accounts` | Buat akun (company dari sesi) |
| GET | `/v1/accounts?limit=&offset=` | Daftar akun milik company |
| GET | `/v1/accounts/:id` | Detail akun |
| PUT | `/v1/accounts/:id` | Update akun |
| DELETE | `/v1/accounts/:id` | Soft delete (akun terpakai harus dinonaktifkan) |
| POST | `/v1/journals` | Buat draft `{entry_no?, entry_date, memo?, reference?, lines}`; nomor otomatis jika kosong |
| GET | `/v1/journals?limit=&offset=` | Daftar jurnal milik company |
| GET | `/v1/journals/:id` | Detail jurnal + lines |
| PUT | `/v1/journals/:id` | Update draft (cek balance & akun company) |
| DELETE | `/v1/journals/:id` | Soft delete draft |
| POST | `/v1/journals/:id/post` | Posting (validasi balance + akun) |
| POST | `/v1/journals/:id/reverse` | Buat & posting reversal |

Contoh login + akses API:
```bash
curl -c cookies.txt -X POST http://localhost:3000/api/v1/login \
  -H 'content-type: application/json' \
  -d '{"email":"admin@local","password":"admin123"}'
curl -b cookies.txt http://localhost:3000/me
curl -b cookies.txt http://localhost:3000/v1/accounts
```

## Web UI
- `/` — Dashboard ringkasan akun & jurnal milik company
- `/accounts` — Chart of Accounts
- `/journals` — Daftar journal entries
- `/cash-flows` — Kas masuk/keluar double-entry
- `/login` — Login user (email + password)

Nomor jurnal dapat diisi manual. Jika dikosongkan, sistem membuat nomor
berurutan yang aman untuk request bersamaan: `JV-YYYY-NNNN` untuk jurnal umum,
`CI-YYYY-NNNN` untuk kas masuk, dan `CO-YYYY-NNNN` untuk kas keluar.

## Integritas Data
- Password di-hash dengan Argon2id; session token hanya disimpan sebagai hash
  di tabel `sessions`, cookie HttpOnly + SameSite=Lax (Secure di production).
- Jurnal posted bersifat immutable; koreksi dibuat sebagai reversal.
- Trigger DB menolak INSERT/UPDATE/DELETE baris pada jurnal posted.
- `post_journal_entry()` memvalidasi minimal 2 baris, debit = kredit, akun
  aktif, dan akun milik company yang sama.
- Constraint DB membatasi `account_type`, `normal_balance`, `role`, dan
  `status` ke nilai yang sah.
- Manajemen user hanya berlaku untuk company pada sesi admin. Pembuatan user
  menerima password awal untuk disampaikan secara aman di luar aplikasi;
  pengiriman email undangan belum tersedia.

## Catatan
- Session tersimpan di PostgreSQL sehingga tetap berlaku setelah restart.
- UI Topcoat masih POC, tetapi sudah memakai session/auth yang sama dengan API.
- Admin dapat mengelola akun user company; perubahan password/role mencabut
  sesi user terdampak dan company tidak dapat kehilangan admin aktif terakhir.
- `rust_decimal` dipakai untuk uang; DB memakai `NUMERIC(18,2)`.

Lihat `progress.md` untuk status dan `prd.md` untuk roadmap pengembangan.
