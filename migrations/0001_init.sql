-- i128 amounts are stored as TEXT (decimal) since SQLite has no native
-- 128-bit integer type; application code parses/formats them.

CREATE TABLE employers (
    address TEXT PRIMARY KEY,
    balance TEXT NOT NULL DEFAULT '0',
    yield_shares TEXT NOT NULL DEFAULT '0',
    updated_at TEXT NOT NULL
);

CREATE TABLE employees (
    address TEXT PRIMARY KEY,
    employer TEXT NOT NULL REFERENCES employers(address),
    rate_per_second TEXT NOT NULL,
    last_claim_time INTEGER NOT NULL,
    active INTEGER NOT NULL DEFAULT 1,
    updated_at TEXT NOT NULL
);

CREATE INDEX idx_employees_employer ON employees(employer);

-- Raw append-only log of every indexed vault event, kept even after the
-- derived employer/employee rows above are updated, so the index can be
-- rebuilt or audited independently of current state.
CREATE TABLE vault_events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    ledger INTEGER NOT NULL,
    ledger_closed_at TEXT NOT NULL,
    tx_hash TEXT NOT NULL,
    event_type TEXT NOT NULL,
    topics_json TEXT NOT NULL,
    data_json TEXT NOT NULL,
    indexed_at TEXT NOT NULL
);

CREATE INDEX idx_vault_events_ledger ON vault_events(ledger);
CREATE INDEX idx_vault_events_type ON vault_events(event_type);

-- Single-row table tracking how far the indexer has progressed, so a
-- restart resumes from the last indexed ledger instead of re-scanning
-- from the configured start ledger every time.
CREATE TABLE indexer_cursor (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    last_ledger INTEGER NOT NULL
);

CREATE TABLE withdrawals (
    id TEXT PRIMARY KEY,
    employee TEXT NOT NULL,
    amount TEXT NOT NULL,
    status TEXT NOT NULL,
    anchor_transaction_id TEXT,
    interactive_url TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX idx_withdrawals_employee ON withdrawals(employee);
