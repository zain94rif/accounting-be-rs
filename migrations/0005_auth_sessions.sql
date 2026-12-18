-- Real user authentication + persistent sessions.
ALTER TABLE users
  ADD COLUMN password_changed_at TIMESTAMPTZ NULL,
  ADD COLUMN is_active BOOLEAN NOT NULL DEFAULT true,
  ADD COLUMN last_login_at TIMESTAMPTZ NULL;

CREATE TABLE sessions (
  token_hash BYTEA PRIMARY KEY,
  user_id UUID NOT NULL REFERENCES users(id) ON DELETE CASCADE,
  company_id UUID NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
  expires_at TIMESTAMPTZ NOT NULL,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX idx_sessions_user ON sessions(user_id);
CREATE INDEX idx_sessions_company ON sessions(company_id);

-- Catatan: seeding user awal dilakukan oleh binary `seed-demo`, bukan migrasi,
-- karena hash password perlu dihitung di aplikasi (argon2) dan migrasi harus
-- tetap deterministik. Lihat src/bin/seed_demo.rs.
