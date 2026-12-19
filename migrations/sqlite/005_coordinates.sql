-- GPS coordinates for map pins. Plain nullable lat/lon (WGS84 decimal
-- degrees): SQLite has no spatial type, and personal-scale pins need
-- none. If this ever moves to PostgreSQL, PostGIS geography(Point)
-- can replace the pair; see PATTERNS.md.
ALTER TABLE log_entries ADD COLUMN latitude REAL;
ALTER TABLE log_entries ADD COLUMN longitude REAL;
ALTER TABLE notable_frequencies ADD COLUMN latitude REAL;
ALTER TABLE notable_frequencies ADD COLUMN longitude REAL;
