//! cidb 存储层的版本与计数查询。

use cqb_core::indexing::{VersionInfo, VersionMeta};
use turso::Row;

use crate::{error::DbError, tables::SCHEMA_SQL};

use super::{
    rows::{
        VERSION_COLUMNS_, i64_to_u64_, int_, opt_text_, row_int_, text_, u64_to_i64_,
        version_from_row_,
    },
    state::{SqlParams_, VersionRow_, WorkerState_, db_err_},
};

impl WorkerState_ {
    /// 执行一条不返回结果集的 SQL。
    pub(crate) fn exec_(&self, sql: &str, params: SqlParams_) -> Result<u64, DbError> {
        futures::executor::block_on(self.conn_.execute(sql, params)).map_err(db_err_)
    }

    /// 执行查询并收集全部行。
    pub(crate) fn rows_(&self, sql: &str, params: SqlParams_) -> Result<Vec<Row>, DbError> {
        futures::executor::block_on(async {
            let mut rows = self.conn_.query(sql, params).await?;
            let mut out = Vec::new();
            while let Some(row) = rows.next().await? {
                out.push(row);
            }
            Ok::<_, turso::Error>(out)
        })
        .map_err(db_err_)
    }

    /// 确保 schema 存在。
    ///
    /// 首次创建用户标签词汇表时，把旧数据库 `tags` 表中已有的用户标签收录为未批准条目，
    /// 并按“元标签有效、未批准用户标签无效”重算 `symbols.tags_text`。
    pub(crate) fn ensure_schema_(&self) -> Result<(), DbError> {
        let had_vocabulary = !self
            .rows_(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?",
                vec![text_("tag_vocabulary")],
            )?
            .is_empty();
        for sql in SCHEMA_SQL {
            self.exec_(sql, Vec::new())?;
        }
        if !had_vocabulary {
            self.sync_vocabulary_from_all_tags_()?;
            self.refresh_all_tags_text_()?;
        }
        Ok(())
    }

    /// 在事务中执行一段工作，失败时回滚。
    pub(super) fn with_transaction_<T>(
        &self,
        work: impl FnOnce(&Self) -> Result<T, DbError>,
    ) -> Result<T, DbError> {
        self.exec_("BEGIN", Vec::new())?;
        match work(self) {
            Ok(value) => {
                self.exec_("COMMIT", Vec::new())?;
                Ok(value)
            }
            Err(error) => {
                let _ = self.exec_("ROLLBACK", Vec::new());
                Err(error)
            }
        }
    }

    /// 插入版本行并返回自增编号。
    pub(super) fn insert_version_(&self, meta: &VersionMeta) -> Result<i64, DbError> {
        self.exec_(
            "INSERT INTO versions (repo, branch, commit_id, parent_commit, created_at, workspace, check_status, is_current) VALUES (?, ?, ?, ?, ?, ?, ?, 0)",
            vec![
                text_(meta.repo.as_str()),
                text_(meta.branch.as_str()),
                opt_text_(meta.commit.as_ref().map(|value| value.as_str())),
                opt_text_(meta.parent.as_ref().map(|value| value.as_str())),
                int_(u64_to_i64_(meta.created_at)),
                int_(if meta.workspace { 1 } else { 0 }),
                text_(meta.check.name()),
            ],
        )?;
        Ok(self.conn_.last_insert_rowid())
    }

    /// 原子切换当前版本。
    pub(super) fn set_current_(&self, version_id: i64) -> Result<(), DbError> {
        self.exec_("UPDATE versions SET is_current = 0 WHERE is_current = 1", Vec::new())?;
        self.exec_(
            "UPDATE versions SET is_current = 1 WHERE id = ?",
            vec![int_(version_id)],
        )?;
        Ok(())
    }

    /// 按编号查询版本行。
    pub(crate) fn version_by_id_(&self, id: i64) -> Result<VersionRow_, DbError> {
        let rows = self.rows_(
            &format!("SELECT {VERSION_COLUMNS_} FROM versions WHERE id = ?"),
            vec![int_(id)],
        )?;
        let row = rows
            .first()
            .ok_or_else(|| DbError::VersionNotFound(format!("v{id}")))?;
        version_from_row_(row)
    }

    /// 查询当前版本。
    pub(crate) fn current_version_(&self) -> Result<Option<VersionRow_>, DbError> {
        let rows = self.rows_(
            &format!(
                "SELECT {VERSION_COLUMNS_} FROM versions WHERE is_current = 1 ORDER BY id DESC LIMIT 1"
            ),
            Vec::new(),
        )?;
        rows.first().map(version_from_row_).transpose()
    }

    /// 按提交号或 `v<编号>` 解析版本；缺省取当前版本。
    pub(crate) fn version_by_revision_(
        &self,
        revision: Option<&str>,
    ) -> Result<VersionRow_, DbError> {
        let Some(revision) = revision else {
            return self
                .current_version_()?
                .ok_or(DbError::NotIndexed);
        };
        if let Some(number) = revision.strip_prefix('v')
            && !number.is_empty()
            && number.chars().all(|ch| ch.is_ascii_digit())
            && let Ok(id) = number.parse::<i64>()
        {
            return self
                .version_by_id_(id)
                .map_err(|_| DbError::VersionNotFound(revision.to_string()));
        }
        let rows = self.rows_(
            &format!(
                "SELECT {VERSION_COLUMNS_} FROM versions WHERE commit_id = ? ORDER BY id DESC LIMIT 1"
            ),
            vec![text_(revision)],
        )?;
        let row = rows
            .first()
            .ok_or_else(|| DbError::VersionNotFound(revision.to_string()))?;
        version_from_row_(row)
    }

    /// 解析版本文本并返回版本信息。
    pub(crate) fn version_info_(
        &self,
        revision: Option<&str>,
    ) -> Result<VersionInfo, DbError> {
        Ok(self.version_by_revision_(revision)?.info_())
    }

    /// 全部版本，按编号升序。
    pub(crate) fn all_versions_(&self) -> Result<Vec<VersionRow_>, DbError> {
        let rows = self.rows_(
            &format!("SELECT {VERSION_COLUMNS_} FROM versions ORDER BY id ASC"),
            Vec::new(),
        )?;
        rows.iter().map(version_from_row_).collect()
    }

    /// 版本总数。
    pub(super) fn count_versions_(&self) -> Result<u64, DbError> {
        let rows = self.rows_("SELECT COUNT(*) FROM versions", Vec::new())?;
        let row = rows
            .first()
            .ok_or_else(|| DbError::database("COUNT 无结果"))?;
        Ok(i64_to_u64_(row_int_(row, 0usize)?))
    }

    /// 当前版本的符号数。
    pub(crate) fn count_symbols_(&self, version_id: i64) -> Result<u64, DbError> {
        let rows = self.rows_(
            "SELECT COUNT(*) FROM symbols WHERE version_id = ?",
            vec![int_(version_id)],
        )?;
        let row = rows
            .first()
            .ok_or_else(|| DbError::database("COUNT 无结果"))?;
        Ok(i64_to_u64_(row_int_(row, 0usize)?))
    }

    /// 当前版本的关系数。
    pub(crate) fn count_relations_(&self, version_id: i64) -> Result<u64, DbError> {
        let rows = self.rows_(
            "SELECT COUNT(*) FROM relations WHERE version_id = ?",
            vec![int_(version_id)],
        )?;
        let row = rows
            .first()
            .ok_or_else(|| DbError::database("COUNT 无结果"))?;
        Ok(i64_to_u64_(row_int_(row, 0usize)?))
    }

    /// 复制父版本的全部符号、标签与关系行。
    pub(super) fn clone_version_rows_(&self, parent_id: i64, new_id: i64) -> Result<(), DbError> {
        self.exec_(
            "INSERT INTO symbols (version_id, key, file, kind, path, name, full_path, crate_name, module_path, visibility, signature, doc, tags_text, fingerprint, span_start_byte, span_end_byte, start_line, start_col, end_line, end_col) SELECT ?, key, file, kind, path, name, full_path, crate_name, module_path, visibility, signature, doc, tags_text, fingerprint, span_start_byte, span_end_byte, start_line, start_col, end_line, end_col FROM symbols WHERE version_id = ?",
            vec![int_(new_id), int_(parent_id)],
        )?;
        self.exec_(
            "INSERT INTO tags (version_id, symbol_key, tag_index, kind, meta, label, file, start_byte, end_byte, start_line, start_col, end_line, end_col) SELECT ?, symbol_key, tag_index, kind, meta, label, file, start_byte, end_byte, start_line, start_col, end_line, end_col FROM tags WHERE version_id = ?",
            vec![int_(new_id), int_(parent_id)],
        )?;
        self.exec_(
            "INSERT INTO symbol_cfg (version_id, symbol_key, conditions, test_entry) SELECT ?, symbol_key, conditions, test_entry FROM symbol_cfg WHERE version_id = ?",
            vec![int_(new_id), int_(parent_id)],
        )?;
        self.exec_(
            "INSERT INTO relations (version_id, relation_key, source_key, kind, target_kind, target_ref, resolution, span_file, start_byte, end_byte, start_line, start_col, end_line, end_col) SELECT ?, relation_key, source_key, kind, target_kind, target_ref, resolution, span_file, start_byte, end_byte, start_line, start_col, end_line, end_col FROM relations WHERE version_id = ?",
            vec![int_(new_id), int_(parent_id)],
        )?;
        Ok(())
    }
}
