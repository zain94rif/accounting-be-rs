-- Authentication looks up users by email without a company selector, so
-- identities must be unique case-insensitively across the installation.
CREATE UNIQUE INDEX users_email_lower_unique
  ON users (lower(email));
