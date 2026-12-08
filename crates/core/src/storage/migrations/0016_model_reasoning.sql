-- How much a model is asked to reason (#415): the word sent to its provider as
-- `reasoning_effort` with every request to that model (`low`, `high`, `off`, as the
-- provider names its levels). NULL sends nothing and the model decides, as before. It is
-- the user's setting, kept with the model's limits and prices; a new read of the
-- catalogue leaves it alone. See docs/architecture/providers.md.

ALTER TABLE provider_model ADD COLUMN reasoning_effort TEXT
    CHECK (reasoning_effort IS NULL OR length(reasoning_effort) BETWEEN 1 AND 32);
