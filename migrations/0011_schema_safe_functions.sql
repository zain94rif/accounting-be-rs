-- Pin the search_path of PL/pgSQL helpers and triggers to the schema where
-- they were installed, so direct SQL maintenance performed with a different
-- search_path cannot make a trigger resolve tables in the wrong schema.
DO $$
DECLARE
  v_schema TEXT := current_schema();
  fn RECORD;
BEGIN
  FOR fn IN
    SELECT p.oid, p.proname, pg_get_function_identity_arguments(p.oid) AS args
    FROM pg_proc p
    JOIN pg_namespace n ON n.oid = p.pronamespace
    JOIN pg_language l ON l.oid = p.prolang
    WHERE n.nspname = v_schema
      AND l.lanname = 'plpgsql'
      AND p.prokind = 'f'
  LOOP
    EXECUTE format(
      'ALTER FUNCTION %I.%I(%s) SET search_path = %I, public',
      v_schema, fn.proname, fn.args, v_schema
    );
  END LOOP;
END $$;
