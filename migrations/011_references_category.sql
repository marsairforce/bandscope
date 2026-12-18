-- External links grow beyond canonical allocation references:
-- categorize them (callsign lookup, propagation, listening, ...).
ALTER TABLE external_references ADD COLUMN category TEXT NOT NULL DEFAULT 'regulators';
