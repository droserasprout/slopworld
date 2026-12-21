-- flows.sqlite3 (SW-690). Idempotent; runs on every open. Contract owned by the flows branch:
-- the engine (runs, journal, waits, sources, positions) and the Inbox (decisions) share it.

-- Flow source versions by content hash, for replay: a run pins the hashes it loaded.
CREATE TABLE IF NOT EXISTS sources (
    hash TEXT PRIMARY KEY,            -- sha256 hex of the text
    project TEXT NOT NULL,
    path TEXT NOT NULL,               -- relative to the project's flow directory: deliver.star
    text TEXT NOT NULL,
    created_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS runs (
    id TEXT PRIMARY KEY,              -- short random id, unique per daemon
    project TEXT NOT NULL,
    flow TEXT NOT NULL,               -- flow name (file stem)
    entry TEXT NOT NULL REFERENCES sources(hash),
    loads TEXT NOT NULL DEFAULT '{}', -- JSON {path: hash} of every load() the run pinned
    inputs TEXT NOT NULL,             -- JSON object, typed values resolved at start
    trigger TEXT NOT NULL,            -- JSON of RunTrigger
    key TEXT,                         -- value of the declared key input, when declared
    subject TEXT,                     -- JSON reference: {"$ref": "worktree", "id": ..}
    owner TEXT NOT NULL,              -- JSON of events::Actor (Host or Agent)
    mode TEXT NOT NULL,               -- on | dry_run
    status TEXT NOT NULL,             -- RunStatus
    agent_override TEXT,              -- JSON agent reference after `run reassign`
    parent TEXT REFERENCES runs(id),  -- run that started this one with flows.start
    depth INTEGER NOT NULL DEFAULT 1, -- cascade chain depth
    result TEXT,                      -- JSON of main's return value when done
    error TEXT,                       -- failure or cancellation reason
    evaluations INTEGER NOT NULL DEFAULT 0,
    started_ms INTEGER NOT NULL,
    updated_ms INTEGER NOT NULL,
    finished_ms INTEGER
);
CREATE INDEX IF NOT EXISTS runs_by_flow ON runs(project, flow, started_ms);
CREATE INDEX IF NOT EXISTS runs_live ON runs(status) WHERE status NOT IN ('done', 'failed', 'cancelled');
-- At most one live run per key value.
CREATE UNIQUE INDEX IF NOT EXISTS runs_live_key ON runs(project, flow, key)
    WHERE key IS NOT NULL AND status NOT IN ('done', 'failed', 'cancelled');

-- The run's journal: every API call in order. A row is written `started` before the call
-- executes and `finished` after; a `started` row found at restart makes the run uncertain.
CREATE TABLE IF NOT EXISTS journal (
    run TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    idx INTEGER NOT NULL,             -- 0-based call position
    name TEXT NOT NULL,               -- api::call::Call.name
    args TEXT NOT NULL,               -- JSON api::call::Call.args
    state TEXT NOT NULL,              -- started | finished | skipped
    outcome TEXT,                     -- JSON {"value": ..} or {"error": ".."} when finished
    line INTEGER,                     -- script line of the call, for the timeline
    started_ms INTEGER NOT NULL,
    finished_ms INTEGER,
    PRIMARY KEY (run, idx)
);

-- What a waiting run waits on (at most one row per run: its current call).
CREATE TABLE IF NOT EXISTS waits (
    run TEXT PRIMARY KEY REFERENCES runs(id) ON DELETE CASCADE,
    idx INTEGER NOT NULL,             -- journal position of the waiting call
    spec TEXT NOT NULL,               -- JSON of WaitSpec
    effect TEXT NOT NULL DEFAULT 'null', -- JSON of exec::Executed::Wait.effect (task sent, ...)
    deadline_ms INTEGER,              -- timeout; the maintenance tick fails or resolves it
    since_ms INTEGER NOT NULL
);

-- print() output and engine notes, newest last.
CREATE TABLE IF NOT EXISTS run_log (
    run TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    seq INTEGER NOT NULL,
    at_ms INTEGER NOT NULL,
    line TEXT NOT NULL,
    PRIMARY KEY (run, seq)
);

-- Decisions (Inbox, M4). Asked by a run (run, idx set) or by an agent outside flows.
CREATE TABLE IF NOT EXISTS decisions (
    id TEXT PRIMARY KEY,
    project TEXT NOT NULL,
    asker TEXT NOT NULL,              -- JSON of events::Actor
    run TEXT REFERENCES runs(id) ON DELETE SET NULL,
    idx INTEGER,                      -- journal position of the ask
    thread TEXT NOT NULL,             -- repeated asks of one run and call site share a thread
    title TEXT NOT NULL,
    body TEXT NOT NULL,               -- Markdown
    about TEXT NOT NULL DEFAULT '[]', -- JSON list of references (worktree, card, task, run)
    choices TEXT NOT NULL DEFAULT '[]', -- JSON [{"key","label","comment": none|optional|required}]
    comment TEXT NOT NULL DEFAULT 'none', -- for open questions (no choices)
    deadline_ms INTEGER,
    default_choice TEXT,
    state TEXT NOT NULL,              -- open | answered | withdrawn | expired
    choice TEXT,
    answer_comment TEXT,
    answered_by TEXT,                 -- host | deadline
    answered_ms INTEGER,
    created_ms INTEGER NOT NULL,
    -- Added after the first release; older files gain them in store::migrate (SW-716).
    items TEXT NOT NULL DEFAULT '[]', -- JSON [{"key","label","description","checked","input"}]
    answer_items TEXT                 -- JSON [{"key","checked","text"}] once answered
);
CREATE INDEX IF NOT EXISTS decisions_open ON decisions(state, created_ms);
CREATE INDEX IF NOT EXISTS decisions_thread ON decisions(thread, created_ms);

-- The engine's read position per event outbox (events::Outbox::as_str).
CREATE TABLE IF NOT EXISTS positions (
    outbox TEXT PRIMARY KEY,
    seq INTEGER NOT NULL
);

-- Terminal runs whose open tasks, workers and decisions still need cleaning up; written in the
-- transaction that sets the terminal status, deleted when cleanup is done. Recovery retries each.
CREATE TABLE IF NOT EXISTS cleanups (
    run_id TEXT PRIMARY KEY REFERENCES runs(id) ON DELETE CASCADE,
    since_ms INTEGER NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0
);

-- Worker capacity held by each dispatched worker.spawn attempt (engine::capacity).
--   open:     written by the capacity decision that lets the spawn execute, in the same transaction;
--             holds capacity while its run is live or its run's cleanup is pending.
--   bound:    the spawn's worker exists; agent is its identity. Moved from open by the step that
--             records the spawn's outcome or wait, by a capacity decision or a refused retry that sees
--             the run's unbound live worker, or by the ended run's cleanup. Charges workers_per_day once.
--   released: no worker came of it. Moved from open by the step that records a spawn error, by a
--             refused retry, by a run that ends before the spawn executed, or by the ended run's
--             cleanup when no unbound live worker of the run is visible.
-- A retried uncertain spawn reuses its open attempt, or opens attempt + 1 when the last one is bound.
CREATE TABLE IF NOT EXISTS reservations (
    run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
    idx INTEGER NOT NULL,
    attempt INTEGER NOT NULL,
    project TEXT NOT NULL,
    flow TEXT NOT NULL,
    state TEXT NOT NULL,              -- open | bound | released
    agent TEXT,
    created_ms INTEGER NOT NULL,
    settled_ms INTEGER,
    PRIMARY KEY (run_id, idx, attempt)
);
CREATE INDEX IF NOT EXISTS reservations_by_flow ON reservations(project, flow, state);

-- Starts per flow, for rate limits and workers_per_day (pruned after a day).
CREATE TABLE IF NOT EXISTS counters (
    project TEXT NOT NULL,
    flow TEXT NOT NULL,
    kind TEXT NOT NULL,               -- run | worker
    at_ms INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS counters_by_flow ON counters(project, flow, kind, at_ms);
