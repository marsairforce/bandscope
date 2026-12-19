-- Day/night character for shortwave broadcast meter bands.
-- Ratings are rules of thumb for a learner, not predictions:
-- poor | fair | good | excellent.
ALTER TABLE shortwave_bands ADD COLUMN day_rating TEXT NOT NULL DEFAULT 'fair';
ALTER TABLE shortwave_bands ADD COLUMN night_rating TEXT NOT NULL DEFAULT 'fair';
ALTER TABLE shortwave_bands ADD COLUMN propagation_note TEXT NOT NULL DEFAULT '';
