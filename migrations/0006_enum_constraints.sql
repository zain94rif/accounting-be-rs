-- Validasi enum akuntansi di level database (selain validasi di handler API).
ALTER TABLE accounts
  DROP CONSTRAINT IF EXISTS accounts_account_type_check,
  ADD CONSTRAINT accounts_account_type_check
    CHECK (account_type IN ('asset', 'liability', 'equity', 'revenue', 'expense'));

ALTER TABLE accounts
  DROP CONSTRAINT IF EXISTS accounts_normal_balance_check,
  ADD CONSTRAINT accounts_normal_balance_check
    CHECK (normal_balance IN ('debit', 'credit'));

ALTER TABLE users
  DROP CONSTRAINT IF EXISTS users_role_check,
  ADD CONSTRAINT users_role_check
    CHECK (role IN ('admin', 'accountant', 'viewer'));

-- Status jurnal juga dibatasi agar nilai di luar draft/posted tidak mungkin.
ALTER TABLE journal_entries
  DROP CONSTRAINT IF EXISTS journal_entries_status_check,
  ADD CONSTRAINT journal_entries_status_check
    CHECK (status IN ('draft', 'posted'));

-- Tutup celah: trigger saat ini hanya menolak UPDATE/DELETE baris, sehingga
-- baris baru bisa disisipkan ke jurnal yang sudah posted. Fungsi ini menolak
-- semua modifikasi line pada jurnal posted (lihat 0002).
CREATE OR REPLACE FUNCTION reject_posted_journal_line_changes()
RETURNS TRIGGER AS $$
DECLARE
  v_status TEXT;
BEGIN
  SELECT status INTO v_status
  FROM journal_entries
  WHERE id = COALESCE(NEW.journal_entry_id, OLD.journal_entry_id);

  IF v_status = 'posted' THEN
    RAISE EXCEPTION 'Cannot modify journal lines of a posted entry';
  END IF;

  RETURN COALESCE(NEW, OLD);
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS trg_enforce_balanced_journal ON journal_lines;
CREATE TRIGGER trg_enforce_balanced_journal
BEFORE INSERT OR UPDATE OR DELETE ON journal_lines
FOR EACH ROW EXECUTE FUNCTION reject_posted_journal_line_changes();
