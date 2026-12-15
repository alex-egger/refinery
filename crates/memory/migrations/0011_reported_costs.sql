-- Whether the provider priced each model call, and what a tool's own run cost.
-- A null keeps what the rows written before this cannot say: in them a cost of 0 may be a
-- price the provider never reported rather than one it reported as zero.

ALTER TABLE model_requests ADD COLUMN cost_reported INTEGER;

ALTER TABLE tool_runs ADD COLUMN cost_usd REAL;
