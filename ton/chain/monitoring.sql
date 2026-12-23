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

-- One optimistic checkpoint across the related streams. A page and its
-- daily totals commit together. No messages, payer addresses or tokens.
CREATE TABLE activity (
    scope TEXT PRIMARY KEY,
    revision INTEGER NOT NULL,
    state TEXT NOT NULL CHECK (json_valid(state))
) WITHOUT ROWID;
CREATE TABLE daily (
    scope TEXT NOT NULL,
    day INTEGER NOT NULL,
    totals TEXT NOT NULL CHECK (json_valid(totals)),
    PRIMARY KEY (scope, day)
) WITHOUT ROWID;
