PRAGMA foreign_keys = ON;
CREATE TABLE IF NOT EXISTS board_prefixes (prefix TEXT PRIMARY KEY COLLATE NOCASE NOT NULL, owner TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS board_counters (owner TEXT PRIMARY KEY NOT NULL, issued INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS boards (
    id TEXT PRIMARY KEY NOT NULL, prefix TEXT NOT NULL REFERENCES board_prefixes(prefix), name TEXT NOT NULL, archived INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS columns (
    id TEXT PRIMARY KEY NOT NULL, board TEXT NOT NULL REFERENCES boards ON DELETE CASCADE,
    position INTEGER NOT NULL, name TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS columns_location ON columns(board, position);
-- What land, prime and moves by role treat a column as, at most one column per role on a
-- board; an untyped column has no row. The daemon validates the role (ROLES in edits.rs):
-- no CHECK here, so adding a role needs no table rebuild.
CREATE TABLE IF NOT EXISTS column_roles (
    col TEXT PRIMARY KEY NOT NULL REFERENCES columns ON DELETE CASCADE,
    board TEXT NOT NULL REFERENCES boards ON DELETE CASCADE,
    role TEXT NOT NULL,
    UNIQUE(board, role)
);
CREATE TABLE IF NOT EXISTS cards (
    id TEXT PRIMARY KEY NOT NULL, public_key TEXT NOT NULL UNIQUE, col TEXT NOT NULL REFERENCES columns ON DELETE CASCADE,
    position INTEGER NOT NULL, title TEXT NOT NULL, description TEXT NOT NULL DEFAULT '',
    assignee TEXT NOT NULL DEFAULT '', priority TEXT NOT NULL DEFAULT '',
    -- Zero on the board; the archive time otherwise. An archived card keeps its column.
    archived_ms INTEGER NOT NULL DEFAULT 0,
    -- The store revision at which the card or any of its details last changed; -1 while
    -- the open transaction has changed it and not yet stamped the revision. Position and
    -- column are not content: delta reads list every card's place.
    changed INTEGER NOT NULL DEFAULT -1,
    -- When the card was added, and when its content last changed (see card_touched_*).
    -- Zero when unknown: cards from before these columns whose history held no time.
    created_ms INTEGER NOT NULL DEFAULT 0,
    updated_ms INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS cards_location ON cards(col, position);
CREATE INDEX IF NOT EXISTS cards_changed ON cards(changed);
-- Covers the card order a delta read lists, so it never reads card content.
CREATE INDEX IF NOT EXISTS cards_place ON cards(col, archived_ms, position, id);
-- Reference reads match keys as slopctl does, case-insensitively.
CREATE INDEX IF NOT EXISTS cards_key_nocase ON cards(public_key COLLATE NOCASE);
CREATE TABLE IF NOT EXISTS card_key_aliases (
    public_key TEXT PRIMARY KEY NOT NULL, card TEXT NOT NULL REFERENCES cards ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS aliases_card ON card_key_aliases(card);
CREATE INDEX IF NOT EXISTS aliases_key_nocase ON card_key_aliases(public_key COLLATE NOCASE);
CREATE TRIGGER IF NOT EXISTS recycle_card_key AFTER UPDATE OF public_key ON cards
WHEN OLD.public_key != NEW.public_key
BEGIN
    DELETE FROM card_key_aliases WHERE card=OLD.id;
    INSERT INTO card_key_aliases(public_key,card) VALUES(OLD.public_key,OLD.id);
END;
CREATE TABLE IF NOT EXISTS comments (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT, card TEXT NOT NULL REFERENCES cards ON DELETE CASCADE,
    author TEXT NOT NULL, text TEXT NOT NULL, timestamp_ms INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS comments_card ON comments(card, sequence);
CREATE TABLE IF NOT EXISTS links (
    card TEXT NOT NULL REFERENCES cards ON DELETE CASCADE, kind TEXT NOT NULL, target TEXT NOT NULL,
    PRIMARY KEY(card,kind,target)
);
CREATE INDEX IF NOT EXISTS task_link_targets ON links(target,card) WHERE kind='task';
-- The HEAD of a linked worktree when its card last entered the review-role column. Land
-- refuses a branch that moved since. Kept when the link goes, so relinking keeps it.
CREATE TABLE IF NOT EXISTS reviewed_heads (
    card TEXT NOT NULL REFERENCES cards ON DELETE CASCADE, worktree TEXT NOT NULL, head TEXT NOT NULL,
    PRIMARY KEY(card,worktree)
);
CREATE TABLE IF NOT EXISTS card_activity (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT, card TEXT NOT NULL REFERENCES cards ON DELETE CASCADE,
    author TEXT NOT NULL, text TEXT NOT NULL, timestamp_ms INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS activity_card ON card_activity(card, sequence);
-- The cards an Inbox answer was recorded on, so a replay writes each activity row once.
CREATE TABLE IF NOT EXISTS decision_activity (
    decision TEXT NOT NULL, card TEXT NOT NULL REFERENCES cards ON DELETE CASCADE,
    PRIMARY KEY(decision,card)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS card_labels (
    card TEXT NOT NULL REFERENCES cards ON DELETE CASCADE, label TEXT NOT NULL COLLATE NOCASE,
    PRIMARY KEY(card,label)
);
CREATE TABLE IF NOT EXISTS checklist_items (
    sequence INTEGER PRIMARY KEY AUTOINCREMENT, card TEXT NOT NULL REFERENCES cards ON DELETE CASCADE,
    text TEXT NOT NULL, done INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS checklist_card ON checklist_items(card, sequence);
-- Pictures pasted into cards. `data` is last so snapshot reads that skip it stay on the row's first pages.
CREATE TABLE IF NOT EXISTS attachments (
    id TEXT PRIMARY KEY NOT NULL, card TEXT NOT NULL REFERENCES cards ON DELETE CASCADE,
    name TEXT NOT NULL, mime TEXT NOT NULL, size INTEGER NOT NULL, author TEXT NOT NULL,
    timestamp_ms INTEGER NOT NULL, data BLOB NOT NULL
);
CREATE INDEX IF NOT EXISTS attachments_card ON attachments(card, timestamp_ms);
-- One row: a random store identity and a counter that each transaction changing rows bumps.
CREATE TABLE IF NOT EXISTS board_revision (
    id INTEGER PRIMARY KEY CHECK (id = 0), store TEXT NOT NULL, counter INTEGER NOT NULL
);
INSERT OR IGNORE INTO board_revision(id,store,counter) VALUES(0, lower(hex(randomblob(8))), 0);
-- A new card starts at -1. Mark a card changed when it or a detail table changes. `changed` is not among the
-- watched columns, so marking never fires these triggers again.
CREATE TRIGGER IF NOT EXISTS card_content_changed
AFTER UPDATE OF title, description, assignee, priority, archived_ms, public_key ON cards
BEGIN UPDATE cards SET changed=-1 WHERE id=NEW.id AND changed!=-1; END;

CREATE TRIGGER IF NOT EXISTS comments_added AFTER INSERT ON comments
BEGIN UPDATE cards SET changed=-1 WHERE id=NEW.card AND changed!=-1; END;
CREATE TRIGGER IF NOT EXISTS comments_edited AFTER UPDATE ON comments
BEGIN UPDATE cards SET changed=-1 WHERE id IN (OLD.card, NEW.card) AND changed!=-1; END;
CREATE TRIGGER IF NOT EXISTS comments_removed AFTER DELETE ON comments
BEGIN UPDATE cards SET changed=-1 WHERE id=OLD.card AND changed!=-1; END;
CREATE TRIGGER IF NOT EXISTS card_activity_added AFTER INSERT ON card_activity
BEGIN UPDATE cards SET changed=-1 WHERE id=NEW.card AND changed!=-1; END;
CREATE TRIGGER IF NOT EXISTS card_activity_edited AFTER UPDATE ON card_activity
BEGIN UPDATE cards SET changed=-1 WHERE id IN (OLD.card, NEW.card) AND changed!=-1; END;
CREATE TRIGGER IF NOT EXISTS card_activity_removed AFTER DELETE ON card_activity
BEGIN UPDATE cards SET changed=-1 WHERE id=OLD.card AND changed!=-1; END;
CREATE TRIGGER IF NOT EXISTS card_labels_added AFTER INSERT ON card_labels
BEGIN UPDATE cards SET changed=-1 WHERE id=NEW.card AND changed!=-1; END;
CREATE TRIGGER IF NOT EXISTS card_labels_edited AFTER UPDATE ON card_labels
BEGIN UPDATE cards SET changed=-1 WHERE id IN (OLD.card, NEW.card) AND changed!=-1; END;
CREATE TRIGGER IF NOT EXISTS card_labels_removed AFTER DELETE ON card_labels
BEGIN UPDATE cards SET changed=-1 WHERE id=OLD.card AND changed!=-1; END;
CREATE TRIGGER IF NOT EXISTS checklist_items_added AFTER INSERT ON checklist_items
BEGIN UPDATE cards SET changed=-1 WHERE id=NEW.card AND changed!=-1; END;
CREATE TRIGGER IF NOT EXISTS checklist_items_edited AFTER UPDATE ON checklist_items
BEGIN UPDATE cards SET changed=-1 WHERE id IN (OLD.card, NEW.card) AND changed!=-1; END;
CREATE TRIGGER IF NOT EXISTS checklist_items_removed AFTER DELETE ON checklist_items
BEGIN UPDATE cards SET changed=-1 WHERE id=OLD.card AND changed!=-1; END;
CREATE TRIGGER IF NOT EXISTS attachments_added AFTER INSERT ON attachments
BEGIN UPDATE cards SET changed=-1 WHERE id=NEW.card AND changed!=-1; END;
CREATE TRIGGER IF NOT EXISTS attachments_edited AFTER UPDATE ON attachments
BEGIN UPDATE cards SET changed=-1 WHERE id IN (OLD.card, NEW.card) AND changed!=-1; END;
CREATE TRIGGER IF NOT EXISTS attachments_removed AFTER DELETE ON attachments
BEGIN UPDATE cards SET changed=-1 WHERE id=OLD.card AND changed!=-1; END;
CREATE TRIGGER IF NOT EXISTS links_added AFTER INSERT ON links
BEGIN UPDATE cards SET changed=-1 WHERE id=NEW.card AND changed!=-1; END;
CREATE TRIGGER IF NOT EXISTS links_edited AFTER UPDATE ON links
BEGIN UPDATE cards SET changed=-1 WHERE id IN (OLD.card, NEW.card) AND changed!=-1; END;
CREATE TRIGGER IF NOT EXISTS links_removed AFTER DELETE ON links
BEGIN UPDATE cards SET changed=-1 WHERE id=OLD.card AND changed!=-1; END;
CREATE TRIGGER IF NOT EXISTS reviewed_heads_added AFTER INSERT ON reviewed_heads
BEGIN UPDATE cards SET changed=-1 WHERE id=NEW.card AND changed!=-1; END;
CREATE TRIGGER IF NOT EXISTS reviewed_heads_edited AFTER UPDATE ON reviewed_heads
BEGIN UPDATE cards SET changed=-1 WHERE id IN (OLD.card, NEW.card) AND changed!=-1; END;
CREATE TRIGGER IF NOT EXISTS card_key_aliases_added AFTER INSERT ON card_key_aliases
BEGIN UPDATE cards SET changed=-1 WHERE id=NEW.card AND changed!=-1; END;
CREATE TRIGGER IF NOT EXISTS card_key_aliases_edited AFTER UPDATE ON card_key_aliases
BEGIN UPDATE cards SET changed=-1 WHERE id IN (OLD.card, NEW.card) AND changed!=-1; END;
CREATE TRIGGER IF NOT EXISTS card_key_aliases_removed AFTER DELETE ON card_key_aliases
BEGIN UPDATE cards SET changed=-1 WHERE id=OLD.card AND changed!=-1; END;

-- `updated_ms` follows what a person sees change on the card: an activity entry (every
-- recorded edit, move, archive and restore), a comment, or a checklist edit, which records
-- no activity. Key changes, review heads and bare reorders are not updates. Removing an
-- activity entry is housekeeping, not an update.
CREATE TRIGGER IF NOT EXISTS card_touched_activity AFTER INSERT ON card_activity
BEGIN UPDATE cards SET updated_ms=CAST(unixepoch('subsec')*1000 AS INTEGER) WHERE id=NEW.card; END;
CREATE TRIGGER IF NOT EXISTS card_touched_comment_added AFTER INSERT ON comments
BEGIN UPDATE cards SET updated_ms=CAST(unixepoch('subsec')*1000 AS INTEGER) WHERE id=NEW.card; END;
CREATE TRIGGER IF NOT EXISTS card_touched_comment_edited AFTER UPDATE OF text ON comments
BEGIN UPDATE cards SET updated_ms=CAST(unixepoch('subsec')*1000 AS INTEGER) WHERE id=NEW.card; END;
CREATE TRIGGER IF NOT EXISTS card_touched_comment_removed AFTER DELETE ON comments
BEGIN UPDATE cards SET updated_ms=CAST(unixepoch('subsec')*1000 AS INTEGER) WHERE id=OLD.card; END;
CREATE TRIGGER IF NOT EXISTS card_touched_check_added AFTER INSERT ON checklist_items
BEGIN UPDATE cards SET updated_ms=CAST(unixepoch('subsec')*1000 AS INTEGER) WHERE id=NEW.card; END;
CREATE TRIGGER IF NOT EXISTS card_touched_check_edited AFTER UPDATE ON checklist_items
BEGIN UPDATE cards SET updated_ms=CAST(unixepoch('subsec')*1000 AS INTEGER) WHERE id=NEW.card; END;
CREATE TRIGGER IF NOT EXISTS card_touched_check_removed AFTER DELETE ON checklist_items
BEGIN UPDATE cards SET updated_ms=CAST(unixepoch('subsec')*1000 AS INTEGER) WHERE id=OLD.card; END;

-- Flow runs' board writes (SW-693): one row per applied edit, keyed by the run, the call's
-- journal index and the edit's place in the call, so a retried call skips what already
-- applied. `created` is the card an add-card made, empty otherwise. Old rows are pruned on
-- insert (`once::RETAIN_MS`); a run retries within minutes, never weeks.
CREATE TABLE IF NOT EXISTS flow_writes (
    token TEXT PRIMARY KEY NOT NULL,
    created TEXT NOT NULL DEFAULT '',
    at_ms INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS flow_writes_age ON flow_writes(at_ms);
