ALTER TABLE accounts
  ADD COLUMN deleted_at TIMESTAMPTZ NULL;

ALTER TABLE journal_entries
  ADD COLUMN entry_type TEXT NOT NULL DEFAULT 'general',
  ADD COLUMN reference TEXT NULL,
  ADD COLUMN deleted_at TIMESTAMPTZ NULL,
  ADD COLUMN reversal_of_id UUID NULL REFERENCES journal_entries(id),
  ADD COLUMN cash_account_id UUID NULL REFERENCES accounts(id),
  ADD COLUMN counterpart_account_id UUID NULL REFERENCES accounts(id),
  ADD COLUMN cash_amount NUMERIC(18,2) NULL;

ALTER TABLE journal_entries
  ADD CONSTRAINT journal_entries_entry_type_check
  CHECK (entry_type IN ('general', 'cash_in', 'cash_out', 'reversal'));

ALTER TABLE journal_entries
  ADD CONSTRAINT journal_entries_cash_metadata_check
  CHECK (
    (entry_type IN ('cash_in', 'cash_out')
      AND cash_account_id IS NOT NULL
      AND counterpart_account_id IS NOT NULL
      AND cash_amount IS NOT NULL
      AND cash_amount > 0
      AND cash_account_id <> counterpart_account_id)
    OR
    (entry_type NOT IN ('cash_in', 'cash_out')
      AND cash_account_id IS NULL
      AND counterpart_account_id IS NULL
      AND cash_amount IS NULL)
  );

CREATE UNIQUE INDEX idx_journal_entries_reversal_of
  ON journal_entries(reversal_of_id)
  WHERE reversal_of_id IS NOT NULL AND deleted_at IS NULL;

CREATE INDEX idx_accounts_company_active
  ON accounts(company_id, code)
  WHERE deleted_at IS NULL;

CREATE INDEX idx_journal_entries_company_active_date
  ON journal_entries(company_id, entry_date DESC)
  WHERE deleted_at IS NULL;

CREATE INDEX idx_journal_entries_cash_flow
  ON journal_entries(company_id, entry_date DESC)
  WHERE deleted_at IS NULL AND entry_type IN ('cash_in', 'cash_out');

CREATE OR REPLACE FUNCTION post_journal_entry(p_entry_id UUID)
RETURNS VOID AS $$
DECLARE
  v_debit NUMERIC(18,2);
  v_credit NUMERIC(18,2);
  v_line_count BIGINT;
  v_status TEXT;
  v_deleted_at TIMESTAMPTZ;
BEGIN
  SELECT status, deleted_at
    INTO v_status, v_deleted_at
  FROM journal_entries
  WHERE id = p_entry_id
  FOR UPDATE;

  IF v_status IS DISTINCT FROM 'draft' OR v_deleted_at IS NOT NULL THEN
    RAISE EXCEPTION 'Only active draft entries can be posted';
  END IF;

  SELECT COALESCE(SUM(debit), 0), COALESCE(SUM(credit), 0), COUNT(*)
    INTO v_debit, v_credit, v_line_count
  FROM journal_lines
  WHERE journal_entry_id = p_entry_id;

  IF v_line_count < 2 THEN
    RAISE EXCEPTION 'Journal entry must contain at least two lines';
  END IF;

  IF v_debit <> v_credit THEN
    RAISE EXCEPTION 'Entry not balanced: debit % credit %', v_debit, v_credit;
  END IF;

  UPDATE journal_entries
  SET status = 'posted', posted_at = now()
  WHERE id = p_entry_id;
END;
$$ LANGUAGE plpgsql;
