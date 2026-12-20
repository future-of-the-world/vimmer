-- Apply to the monitoring database, never to the disposable discovery index.
-- A scheduled observation is one atomic record, including the route and workers.
CREATE TABLE snapshots (
    scope TEXT NOT NULL,
    scheduled INTEGER NOT NULL,
    observed INTEGER NOT NULL,
    seqno INTEGER NOT NULL,
    data TEXT NOT NULL CHECK (json_valid(data)),
    PRIMARY KEY (scope, scheduled)
) WITHOUT ROWID;
