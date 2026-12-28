CREATE TABLE journal_number_sequences (
  company_id UUID NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
  fiscal_year INTEGER NOT NULL,
  prefix TEXT NOT NULL,
  last_number BIGINT NOT NULL DEFAULT 0 CHECK (last_number >= 0),
  PRIMARY KEY (company_id, fiscal_year, prefix)
);

CREATE OR REPLACE FUNCTION next_journal_number(
  p_company_id UUID,
  p_entry_date DATE,
  p_prefix TEXT
)
RETURNS TEXT AS $$
DECLARE
  v_number BIGINT;
  v_entry_no TEXT;
BEGIN
  LOOP
    INSERT INTO journal_number_sequences (company_id, fiscal_year, prefix, last_number)
    VALUES (p_company_id, EXTRACT(YEAR FROM p_entry_date)::INTEGER, p_prefix, 1)
    ON CONFLICT (company_id, fiscal_year, prefix)
    DO UPDATE SET last_number = journal_number_sequences.last_number + 1
    RETURNING last_number INTO v_number;

    v_entry_no := p_prefix || '-' ||
      EXTRACT(YEAR FROM p_entry_date)::INTEGER::TEXT || '-' ||
      lpad(v_number::TEXT, greatest(4, length(v_number::TEXT)), '0');

    IF NOT EXISTS (
      SELECT 1 FROM journal_entries
      WHERE company_id = p_company_id AND entry_no = v_entry_no
    ) THEN
      RETURN v_entry_no;
    END IF;
  END LOOP;
END;
$$ LANGUAGE plpgsql;
