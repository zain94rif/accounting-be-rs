-- Restore UUID defaults on installations whose schema was provisioned without
-- the defaults declared in the initial migration.
ALTER TABLE companies
  ALTER COLUMN id SET DEFAULT public.uuid_generate_v4();

ALTER TABLE users
  ALTER COLUMN id SET DEFAULT public.uuid_generate_v4();

ALTER TABLE accounts
  ALTER COLUMN id SET DEFAULT public.uuid_generate_v4();

ALTER TABLE journal_entries
  ALTER COLUMN id SET DEFAULT public.uuid_generate_v4();

ALTER TABLE journal_lines
  ALTER COLUMN id SET DEFAULT public.uuid_generate_v4();

ALTER TABLE accounting_periods
  ALTER COLUMN id SET DEFAULT public.uuid_generate_v4();
