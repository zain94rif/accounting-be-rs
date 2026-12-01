CREATE OR REPLACE FUNCTION post_journal_entry(p_entry_id UUID)
RETURNS VOID AS $$
DECLARE
  v_debit NUMERIC(18,2);
  v_credit NUMERIC(18,2);
  v_line_count BIGINT;
  v_status TEXT;
  v_deleted_at TIMESTAMPTZ;
  v_company_id UUID;
BEGIN
  SELECT status, deleted_at, company_id
    INTO v_status, v_deleted_at, v_company_id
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

  IF EXISTS (
    SELECT 1
    FROM journal_lines jl
    JOIN accounts a ON a.id = jl.account_id
    WHERE jl.journal_entry_id = p_entry_id
      AND (a.company_id <> v_company_id OR NOT a.is_active OR a.deleted_at IS NOT NULL)
  ) THEN
    RAISE EXCEPTION 'Journal entry must use active accounts from the same company';
  END IF;

  IF v_debit <> v_credit THEN
    RAISE EXCEPTION 'Entry not balanced: debit % credit %', v_debit, v_credit;
  END IF;

  UPDATE journal_entries
  SET status = 'posted', posted_at = now()
  WHERE id = p_entry_id;
END;
$$ LANGUAGE plpgsql;
