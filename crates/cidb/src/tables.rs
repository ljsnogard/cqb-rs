//! cidb 的 SQL schema。

/// 全部建表/建索引语句，均可重复执行。
pub(crate) const SCHEMA_SQL: &[&str] = &[
    "CREATE TABLE IF NOT EXISTS versions (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        repo TEXT NOT NULL,
        branch TEXT NOT NULL,
        commit_id TEXT,
        parent_commit TEXT,
        created_at INTEGER NOT NULL,
        workspace INTEGER NOT NULL,
        check_status TEXT NOT NULL,
        is_current INTEGER NOT NULL DEFAULT 0
    )",
    "CREATE TABLE IF NOT EXISTS symbols (
        version_id INTEGER NOT NULL,
        key TEXT NOT NULL,
        file TEXT NOT NULL,
        kind TEXT NOT NULL,
        path TEXT NOT NULL,
        name TEXT NOT NULL,
        full_path TEXT NOT NULL,
        crate_name TEXT,
        module_path TEXT NOT NULL,
        visibility TEXT NOT NULL,
        signature TEXT NOT NULL,
        doc TEXT NOT NULL,
        tags_text TEXT NOT NULL,
        fingerprint TEXT NOT NULL,
        span_start_byte INTEGER NOT NULL,
        span_end_byte INTEGER NOT NULL,
        start_line INTEGER NOT NULL,
        start_col INTEGER NOT NULL,
        end_line INTEGER NOT NULL,
        end_col INTEGER NOT NULL,
        PRIMARY KEY (version_id, key)
    )",
    "CREATE TABLE IF NOT EXISTS tags (
        version_id INTEGER NOT NULL,
        symbol_key TEXT NOT NULL,
        tag_index INTEGER NOT NULL,
        kind TEXT NOT NULL,
        meta TEXT NOT NULL,
        label TEXT,
        file TEXT NOT NULL,
        start_byte INTEGER NOT NULL,
        end_byte INTEGER NOT NULL,
        start_line INTEGER NOT NULL,
        start_col INTEGER NOT NULL,
        end_line INTEGER NOT NULL,
        end_col INTEGER NOT NULL,
        PRIMARY KEY (version_id, symbol_key, tag_index)
    )",
    "CREATE TABLE IF NOT EXISTS tag_vocabulary (
        meta TEXT NOT NULL,
        label TEXT NOT NULL,
        approved INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (meta, label)
    )",
    "CREATE TABLE IF NOT EXISTS tag_vocabulary_state (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        locked INTEGER NOT NULL
    )",
    "CREATE TABLE IF NOT EXISTS symbol_cfg (
        version_id INTEGER NOT NULL,
        symbol_key TEXT NOT NULL,
        conditions TEXT NOT NULL,
        test_entry INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (version_id, symbol_key)
    )",
    "CREATE TABLE IF NOT EXISTS relations (
        version_id INTEGER NOT NULL,
        relation_key TEXT NOT NULL,
        source_key TEXT NOT NULL,
        kind TEXT NOT NULL,
        target_kind TEXT NOT NULL,
        target_ref TEXT NOT NULL,
        resolution TEXT NOT NULL,
        span_file TEXT NOT NULL,
        start_byte INTEGER NOT NULL,
        end_byte INTEGER NOT NULL,
        start_line INTEGER NOT NULL,
        start_col INTEGER NOT NULL,
        end_line INTEGER NOT NULL,
        end_col INTEGER NOT NULL,
        PRIMARY KEY (version_id, relation_key)
    )",
    "CREATE INDEX IF NOT EXISTS symbols_fts ON symbols USING fts (name, full_path, signature, doc, tags_text)",
    "CREATE INDEX IF NOT EXISTS versions_current ON versions (is_current)",
    "CREATE INDEX IF NOT EXISTS symbols_full_path ON symbols (version_id, full_path)",
    "CREATE INDEX IF NOT EXISTS symbols_file ON symbols (version_id, file)",
    "CREATE INDEX IF NOT EXISTS tags_symbol ON tags (version_id, symbol_key)",
    "CREATE INDEX IF NOT EXISTS relations_source ON relations (version_id, source_key)",
    "CREATE INDEX IF NOT EXISTS tag_vocabulary_approved ON tag_vocabulary (approved)",
];
