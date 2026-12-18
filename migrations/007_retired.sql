-- Retired notable stations: history preserved, hidden by default in
-- listening lists. ISO yyyy-mm-dd, NULL while a station is on air.
ALTER TABLE notable_frequencies ADD COLUMN retired_as_of TEXT;
