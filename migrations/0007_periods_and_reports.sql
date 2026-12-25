-- Accounting periods (close book). A closed period blocks new/changed journal entries
-- whose entry_date falls within the period.

CREATE TABLE IF NOT EXISTS accounting_periods (
  id UUID PRIMARY KEY DEFAULT uuid_generate_v4(),
  company_id UUID NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  start_date DATE NOT NULL,
  end_date DATE NOT NULL,
  status TEXT NOT NULL DEFAULT 'open',
  closed_at TIMESTAMPTZ NULL,
  closed_by UUID NULL REFERENCES users(id) ON DELETE SET NULL,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  UNIQUE (company_id, name),
  CONSTRAINT accounting_periods_status_check CHECK (status IN ('open', 'closed')),
  CONSTRAINT accounting_periods_date_check CHECK (start_date <= end_date)
);

CREATE INDEX IF NOT EXISTS idx_accounting_periods_company_dates
  ON accounting_periods(company_id, start_date, end_date);

-- Prevent overlapping periods per company.
CREATE OR REPLACE FUNCTION prevent_overlapping_periods()
RETURNS TRIGGER AS $$
BEGIN
  IF EXISTS (
    SELECT 1 FROM accounting_periods p
    WHERE p.company_id = NEW.company_id
      AND p.id <> COALESCE(NEW.id, '00000000-0000-0000-0000-000000000000'::uuid)
      AND p.start_date <= NEW.end_date
      AND NEW.start_date <= p.end_date
  ) THEN
    RAISE EXCEPTION 'Accounting period overlaps an existing period for this company';
  END IF;
  RETURN NEW;
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS trg_prevent_overlapping_periods ON accounting_periods;
CREATE TRIGGER trg_prevent_overlapping_periods
BEFORE INSERT OR UPDATE ON accounting_periods
FOR EACH ROW EXECUTE FUNCTION prevent_overlapping_periods();

-- Block journal mutations inside a closed period.
CREATE OR REPLACE FUNCTION reject_journal_in_closed_period()
RETURNS TRIGGER AS $$
DECLARE
  v_company_id UUID;
  v_date DATE;
BEGIN
  v_company_id := COALESCE(NEW.company_id, OLD.company_id);
  v_date := COALESCE(NEW.entry_date, OLD.entry_date);

  IF EXISTS (
    SELECT 1 FROM accounting_periods p
    WHERE p.company_id = v_company_id
      AND p.status = 'closed'
      AND v_date BETWEEN p.start_date AND p.end_date
  ) THEN
    RAISE EXCEPTION 'Cannot create or modify journal entries in a closed accounting period';
  END IF;
  RETURN COALESCE(NEW, OLD);
END;
$$ LANGUAGE plpgsql;

DROP TRIGGER IF EXISTS trg_reject_journal_in_closed_period ON journal_entries;
CREATE TRIGGER trg_reject_journal_in_closed_period
BEFORE INSERT OR UPDATE ON journal_entries
FOR EACH ROW EXECUTE FUNCTION reject_journal_in_closed_period();
