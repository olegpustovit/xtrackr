-- Workspaces that never chose an IP mode store truncated addresses.
ALTER TABLE insights_settings ALTER COLUMN ip_mode SET DEFAULT 1;
