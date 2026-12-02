ALTER TABLE model_configs
ADD COLUMN gemini_extra_params_enabled INTEGER NOT NULL DEFAULT 0
CHECK(gemini_extra_params_enabled IN (0, 1));

ALTER TABLE model_configs
ADD COLUMN gemini_extra_params_json TEXT NOT NULL DEFAULT '{}';
