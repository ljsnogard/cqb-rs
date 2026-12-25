//! Turso 存储层：schema、版本、符号、标签与关系的读写及快照/增量应用。

use core::str::FromStr;
use std::collections::BTreeMap;

use abs_str::String as AbsString;
use cqb_core::{
    indexing::{
        CheckStatus, DeclKind, Delta, RelationChange, RelationKind, RelationResolution,
        RelationSnapshot, RelationTarget, Snapshot, SourcePos, SourceSpan, SymbolChange, SymbolId,
        SymbolSnapshot, TagKind, TagOccurrence, TextRange, VersionInfo, VersionMeta, Visibility,
    },
    labels::MetaLabel,
};
use turso::{Connection, Database, Row, Value as SqlValue};

use crate::{error::DbError, tables::SCHEMA_SQL};

/// 一个 worker 线程独占的连接状态。
///
/// @ability indexing
/// @domain index
/// @layer persistence_layer
pub(crate) struct WorkerState_ {
    /// 保持数据库句柄存活。
    pub(crate) _db_: Database,
    /// 当前连接。
    pub(crate) conn_: Connection,
}

/// SQL 参数列表。
///
/// @ability indexing
/// @domain query
/// @layer persistence_layer
pub(crate) type SqlParams_ = Vec<SqlValue>;

/// 版本行。
///
/// @ability indexing
/// @domain index
/// @layer persistence_layer
pub(crate) struct VersionRow_ {
    /// 版本号。
    pub(crate) id_: i64,
    /// 版本元数据。
    pub(crate) meta_: VersionMeta<std::alloc::Global>,
    /// 是否当前版本。
    pub(crate) current_: bool,
}

impl VersionRow_ {
    /// 转换为协议版本信息。
    pub(crate) fn info_(&self) -> VersionInfo {
        VersionInfo {
            id: i64_to_u64_(self.id_),
            meta: self.meta_.clone(),
            current: self.current_,
        }
    }

    /// 返回版本的可读标识（提交号或 `v<编号>`）。
    pub(crate) fn revision_(&self) -> String {
        self.meta_
            .commit
            .as_ref()
            .map(|commit| commit.as_str().to_string())
            .unwrap_or_else(|| format!("v{}", self.id_))
    }
}

/// 把 Turso 错误转为 cidb 错误。
pub(crate) fn db_err_(error: turso::Error) -> DbError {
    DbError::database(error.to_string())
}

/// 文本参数。
fn text_(value: impl Into<String>) -> SqlValue {
    SqlValue::Text(value.into())
}

/// 可选文本参数。
fn opt_text_(value: Option<&str>) -> SqlValue {
    match value {
        Some(value) => SqlValue::Text(value.to_string()),
        None => SqlValue::Null,
    }
}

/// 整数参数。
fn int_(value: i64) -> SqlValue {
    SqlValue::Integer(value)
}

/// 无符号整数转 i64（饱和）。
fn u64_to_i64_(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// i64 转无符号整数（截断负数）。
fn i64_to_u64_(value: i64) -> u64 {
    u64::try_from(value.max(0)).unwrap_or(0)
}

/// 读取文本列。
fn row_text_(row: &Row, index: usize) -> Result<String, DbError> {
    match row.get_value(index).map_err(db_err_)? {
        SqlValue::Text(value) => Ok(value),
        SqlValue::Null => Ok(String::new()),
        other => Err(DbError::database(format!(
            "列 {index} 不是文本：{other:?}"
        ))),
    }
}

/// 读取可选文本列。
fn row_opt_text_(row: &Row, index: usize) -> Result<Option<String>, DbError> {
    match row.get_value(index).map_err(db_err_)? {
        SqlValue::Text(value) => Ok(Some(value)),
        SqlValue::Null => Ok(None),
        other => Err(DbError::database(format!(
            "列 {index} 不是文本：{other:?}"
        ))),
    }
}

/// 读取整数列。
fn row_int_(row: &Row, index: usize) -> Result<i64, DbError> {
    match row.get_value(index).map_err(db_err_)? {
        SqlValue::Integer(value) => Ok(value),
        SqlValue::Real(value) => Ok(value as i64),
        other => Err(DbError::database(format!(
            "列 {index} 不是整数：{other:?}"
        ))),
    }
}

/// 读取无符号整数文本列。
fn row_u64_text_(row: &Row, index: usize) -> Result<u64, DbError> {
    let text = row_text_(row, index)?;
    text.parse::<u64>()
        .map_err(|error| DbError::database(format!("列 {index} 不是 u64：{error}")))
}

/// 把路径段编码为存储文本。
fn encode_path_(path: &[AbsString]) -> String {
    let mut out = String::new();
    for (index, part) in path.iter().enumerate() {
        if index > 0usize {
            out.push('\u{1f}');
        }
        out.push_str(part.as_str());
    }
    out
}

/// 解码存储中的路径段。
fn decode_path_(text: &str) -> Vec<AbsString> {
    let mut out = Vec::new();
    if text.is_empty() {
        return out;
    }
    for part in text.split('\u{1f}') {
        out.push(AbsString::from_str_in(
            part,
            std::alloc::Global,
        ));
    }
    out
}

/// 把模块路径编码为 `::` 连接文本。
fn encode_module_path_(module_path: &[AbsString]) -> String {
    let mut out = String::new();
    for (index, part) in module_path.iter().enumerate() {
        if index > 0usize {
            out.push_str("::");
        }
        out.push_str(part.as_str());
    }
    out
}

/// 解码模块路径。
fn decode_module_path_(text: &str) -> Vec<AbsString> {
    let mut out = Vec::new();
    if text.is_empty() {
        return out;
    }
    for part in text.split("::") {
        out.push(AbsString::from_str_in(
            part,
            std::alloc::Global,
        ));
    }
    out
}

/// 符号身份的存储键。
pub(crate) fn encode_symbol_key_(id: &SymbolId) -> String {
    let mut key = String::new();
    key.push_str(id.file.as_str());
    key.push('\u{1e}');
    key.push_str(id.kind.name());
    key.push('\u{1e}');
    key.push_str(&encode_path_(&id.path));
    key
}

/// 从存储键解析符号身份。
pub(crate) fn decode_symbol_key_(key: &str) -> Result<SymbolId, DbError> {
    let mut parts = key.splitn(3usize, '\u{1e}');
    let file = parts
        .next()
        .ok_or_else(|| DbError::database("符号键缺少文件"))?;
    let kind = parts
        .next()
        .and_then(DeclKind::parse_name)
        .ok_or_else(|| DbError::database("符号键种类非法"))?;
    let path = parts
        .next()
        .ok_or_else(|| DbError::database("符号键缺路径"))?;
    Ok(SymbolId {
        file: AbsString::from_str_in(file, std::alloc::Global),
        kind,
        path: decode_path_(path),
    })
}

/// 可见性的存储文本。
fn visibility_to_string_(visibility: &Visibility) -> String {
    visibility.to_string()
}

/// 从存储文本恢复可见性。
fn visibility_from_string_(text: &str) -> Visibility {
    match text {
        "pub" => Visibility::Public,
        "private" => Visibility::Private,
        "pub(crate)" => Visibility::Crate,
        "pub(super)" => Visibility::Super,
        "pub(self)" => Visibility::Self_,
        other => other
            .strip_prefix("pub(in ")
            .and_then(|inner| inner.strip_suffix(')'))
            .map(|path| {
                Visibility::Restricted(AbsString::from_str_in(
                    path,
                    std::alloc::Global,
                ))
            })
            .unwrap_or(Visibility::Private),
    }
}

/// 标签类别名。
fn tag_kind_name_(kind: TagKind) -> &'static str {
    match kind {
        TagKind::Meta => "meta",
        TagKind::User => "user",
    }
}

/// 解析标签类别名。
fn tag_kind_from_name_(name: &str) -> Result<TagKind, DbError> {
    match name {
        "meta" => Ok(TagKind::Meta),
        "user" => Ok(TagKind::User),
        other => Err(DbError::database(format!("未知标签类别：{other}"))),
    }
}

/// 计算写入 FTS 的标签文本。
fn tags_text_of_(tags: &[TagOccurrence]) -> String {
    let mut out = String::new();
    for tag in tags {
        for part in [
            tag.meta.meta_tag_name(),
            tag.meta.category_name(),
            tag.meta.value_name(),
        ] {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(part);
        }
        if let Some(label) = &tag.label {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(label.as_str());
        }
    }
    out
}

/// 关系目标的存储表示。
fn relation_target_parts_(target: &RelationTarget) -> (&'static str, String) {
    match target {
        RelationTarget::Symbol(id) => ("symbol", encode_symbol_key_(id)),
        RelationTarget::External(path) => ("external", path.as_str().to_string()),
    }
}

/// 关系边的存储键。
pub(crate) fn encode_relation_key_(relation: &RelationSnapshot) -> String {
    let (target_kind, target_ref) = relation_target_parts_(&relation.target);
    let mut key = String::new();
    key.push_str(&encode_symbol_key_(&relation.source));
    key.push('\u{1d}');
    key.push_str(relation.kind.name());
    key.push('\u{1d}');
    key.push_str(target_kind);
    key.push('\u{1d}');
    key.push_str(&target_ref);
    key.push('\u{1d}');
    key.push_str(relation.span.file.as_str());
    key.push('\u{1d}');
    key.push_str(&relation.span.range.start.to_string());
    key.push('\u{1d}');
    key.push_str(&relation.span.range.end.to_string());
    key.push('\u{1d}');
    key.push_str(&relation.span.start.line.to_string());
    key.push('\u{1d}');
    key.push_str(&relation.span.start.column.to_string());
    key.push('\u{1d}');
    key.push_str(&relation.span.end.line.to_string());
    key.push('\u{1d}');
    key.push_str(&relation.span.end.column.to_string());
    key
}

/// 版本列名。
const VERSION_COLUMNS_: &str =
    "id, repo, branch, commit_id, parent_commit, created_at, workspace, check_status, is_current";

/// 符号列名。
const SYMBOL_COLUMNS_: &str = "key, name, full_path, crate_name, module_path, visibility, signature, doc, fingerprint, file, span_start_byte, span_end_byte, start_line, start_col, end_line, end_col";

/// 关系列名。
const RELATION_COLUMNS_: &str = "relation_key, source_key, kind, target_kind, target_ref, resolution, span_file, start_byte, end_byte, start_line, start_col, end_line, end_col";

/// 解析版本行。
fn version_from_row_(row: &Row) -> Result<VersionRow_, DbError> {
    Ok(VersionRow_ {
        id_: row_int_(row, 0usize)?,
        meta_: VersionMeta {
            repo: AbsString::from_str_in(&row_text_(row, 1usize)?, std::alloc::Global),
            branch: AbsString::from_str_in(&row_text_(row, 2usize)?, std::alloc::Global),
            commit: row_opt_text_(row, 3usize)?
                .map(|value| AbsString::from_str_in(&value, std::alloc::Global)),
            parent: row_opt_text_(row, 4usize)?
                .map(|value| AbsString::from_str_in(&value, std::alloc::Global)),
            created_at: i64_to_u64_(row_int_(row, 5usize)?),
            workspace: row_int_(row, 6usize)? != 0,
            check: CheckStatus::parse_name(&row_text_(row, 7usize)?)
                .ok_or_else(|| DbError::database("版本检查状态非法"))?,
        },
        current_: row_int_(row, 8usize)? != 0,
    })
}

/// 解析标签行（从列偏移开始，不含 symbol_key）。
fn tag_from_row_(row: &Row, offset: usize) -> Result<TagOccurrence, DbError> {
    let kind = tag_kind_from_name_(&row_text_(row, offset)?)?;
    let meta_text = row_text_(row, offset + 1usize)?;
    let meta = MetaLabel::from_str(&meta_text)
        .map_err(|_| DbError::database(format!("未知元标签：{meta_text}")))?;
    let label = row_opt_text_(row, offset + 2usize)?
        .map(|value| AbsString::from_str_in(&value, std::alloc::Global));
    let file = row_text_(row, offset + 3usize)?;
    let span = SourceSpan {
        file: AbsString::from_str_in(&file, std::alloc::Global),
        range: TextRange {
            start: i64_to_u64_(row_int_(row, offset + 4usize)?),
            end: i64_to_u64_(row_int_(row, offset + 5usize)?),
        },
        start: SourcePos {
            line: u32::try_from(row_int_(row, offset + 6usize)?).unwrap_or(u32::MAX),
            column: u32::try_from(row_int_(row, offset + 7usize)?).unwrap_or(u32::MAX),
        },
        end: SourcePos {
            line: u32::try_from(row_int_(row, offset + 8usize)?).unwrap_or(u32::MAX),
            column: u32::try_from(row_int_(row, offset + 9usize)?).unwrap_or(u32::MAX),
        },
    };
    Ok(TagOccurrence {
        kind,
        meta,
        label,
        span,
    })
}

/// 解析符号行。
fn symbol_from_row_(row: &Row, tags: Vec<TagOccurrence>) -> Result<SymbolSnapshot, DbError> {
    let key = row_text_(row, 0usize)?;
    let id = decode_symbol_key_(&key)?;
    let crate_name = row_opt_text_(row, 3usize)?
        .map(|value| AbsString::from_str_in(&value, std::alloc::Global));
    let module_path = decode_module_path_(&row_text_(row, 4usize)?);
    let file = row_text_(row, 9usize)?;
    Ok(SymbolSnapshot {
        id,
        name: AbsString::from_str_in(&row_text_(row, 1usize)?, std::alloc::Global),
        full_path: AbsString::from_str_in(&row_text_(row, 2usize)?, std::alloc::Global),
        crate_name,
        module_path,
        visibility: visibility_from_string_(&row_text_(row, 5usize)?),
        signature: AbsString::from_str_in(&row_text_(row, 6usize)?, std::alloc::Global),
        doc: AbsString::from_str_in(&row_text_(row, 7usize)?, std::alloc::Global),
        fingerprint: row_u64_text_(row, 8usize)?,
        span: SourceSpan {
            file: AbsString::from_str_in(&file, std::alloc::Global),
            range: TextRange {
                start: i64_to_u64_(row_int_(row, 10usize)?),
                end: i64_to_u64_(row_int_(row, 11usize)?),
            },
            start: SourcePos {
                line: u32::try_from(row_int_(row, 12usize)?).unwrap_or(u32::MAX),
                column: u32::try_from(row_int_(row, 13usize)?).unwrap_or(u32::MAX),
            },
            end: SourcePos {
                line: u32::try_from(row_int_(row, 14usize)?).unwrap_or(u32::MAX),
                column: u32::try_from(row_int_(row, 15usize)?).unwrap_or(u32::MAX),
            },
        },
        tags,
    })
}

/// 解析关系行。
fn relation_from_row_(row: &Row) -> Result<RelationSnapshot, DbError> {
    let source_key = row_text_(row, 1usize)?;
    let kind = RelationKind::parse_name(&row_text_(row, 2usize)?)
        .ok_or_else(|| DbError::database("关系类型非法"))?;
    let target_kind = row_text_(row, 3usize)?;
    let target_ref = row_text_(row, 4usize)?;
    let target = match target_kind.as_str() {
        "symbol" => RelationTarget::Symbol(decode_symbol_key_(&target_ref)?),
        "external" => RelationTarget::External(AbsString::from_str_in(
            &target_ref,
            std::alloc::Global,
        )),
        other => {
            return Err(DbError::database(format!("未知关系目标种类：{other}")));
        }
    };
    let resolution = RelationResolution::parse_name(&row_text_(row, 5usize)?)
        .ok_or_else(|| DbError::database("关系解析状态非法"))?;
    Ok(RelationSnapshot {
        source: decode_symbol_key_(&source_key)?,
        target,
        kind,
        resolution,
        span: SourceSpan {
            file: AbsString::from_str_in(
                &row_text_(row, 6usize)?,
                std::alloc::Global,
            ),
            range: TextRange {
                start: i64_to_u64_(row_int_(row, 7usize)?),
                end: i64_to_u64_(row_int_(row, 8usize)?),
            },
            start: SourcePos {
                line: u32::try_from(row_int_(row, 9usize)?).unwrap_or(u32::MAX),
                column: u32::try_from(row_int_(row, 10usize)?).unwrap_or(u32::MAX),
            },
            end: SourcePos {
                line: u32::try_from(row_int_(row, 11usize)?).unwrap_or(u32::MAX),
                column: u32::try_from(row_int_(row, 12usize)?).unwrap_or(u32::MAX),
            },
        },
    })
}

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
    pub(crate) fn ensure_schema_(&self) -> Result<(), DbError> {
        for sql in SCHEMA_SQL {
            self.exec_(sql, Vec::new())?;
        }
        Ok(())
    }

    /// 在事务中执行一段工作，失败时回滚。
    fn with_transaction_<T>(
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
    fn insert_version_(&self, meta: &VersionMeta) -> Result<i64, DbError> {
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
    fn set_current_(&self, version_id: i64) -> Result<(), DbError> {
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
    fn count_versions_(&self) -> Result<u64, DbError> {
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

    /// 写入一个符号及其标签。
    fn insert_symbol_(&self, version_id: i64, symbol: &SymbolSnapshot) -> Result<(), DbError> {
        let key = encode_symbol_key_(&symbol.id);
        let path = encode_path_(&symbol.id.path);
        let module_path = encode_module_path_(&symbol.module_path);
        let tags_text = tags_text_of_(&symbol.tags);
        self.exec_(
            "INSERT INTO symbols (version_id, key, file, kind, path, name, full_path, crate_name, module_path, visibility, signature, doc, tags_text, fingerprint, span_start_byte, span_end_byte, start_line, start_col, end_line, end_col) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            vec![
                int_(version_id),
                text_(key.as_str()),
                text_(symbol.id.file.as_str()),
                text_(symbol.id.kind.name()),
                text_(path),
                text_(symbol.name.as_str()),
                text_(symbol.full_path.as_str()),
                opt_text_(symbol.crate_name.as_ref().map(|value| value.as_str())),
                text_(module_path),
                text_(visibility_to_string_(&symbol.visibility)),
                text_(symbol.signature.as_str()),
                text_(symbol.doc.as_str()),
                text_(tags_text),
                text_(symbol.fingerprint.to_string()),
                int_(u64_to_i64_(symbol.span.range.start)),
                int_(u64_to_i64_(symbol.span.range.end)),
                int_(i64::from(symbol.span.start.line)),
                int_(i64::from(symbol.span.start.column)),
                int_(i64::from(symbol.span.end.line)),
                int_(i64::from(symbol.span.end.column)),
            ],
        )?;
        for (index, tag) in symbol.tags.iter().enumerate() {
            self.exec_(
                "INSERT INTO tags (version_id, symbol_key, tag_index, kind, meta, label, file, start_byte, end_byte, start_line, start_col, end_line, end_col) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                vec![
                    int_(version_id),
                    text_(key.as_str()),
                    int_(u64_to_i64_(index as u64)),
                    text_(tag_kind_name_(tag.kind)),
                    text_(tag.meta.meta_tag_name()),
                    opt_text_(tag.label.as_ref().map(|value| value.as_str())),
                    text_(tag.span.file.as_str()),
                    int_(u64_to_i64_(tag.span.range.start)),
                    int_(u64_to_i64_(tag.span.range.end)),
                    int_(i64::from(tag.span.start.line)),
                    int_(i64::from(tag.span.start.column)),
                    int_(i64::from(tag.span.end.line)),
                    int_(i64::from(tag.span.end.column)),
                ],
            )?;
        }
        Ok(())
    }

    /// 删除符号及其标签。
    fn delete_symbol_(&self, version_id: i64, key: &str) -> Result<(), DbError> {
        self.exec_(
            "DELETE FROM tags WHERE version_id = ? AND symbol_key = ?",
            vec![int_(version_id), text_(key)],
        )?;
        self.exec_(
            "DELETE FROM symbols WHERE version_id = ? AND key = ?",
            vec![int_(version_id), text_(key)],
        )?;
        Ok(())
    }

    /// 写入一条关系。
    fn insert_relation_(&self, version_id: i64, relation: &RelationSnapshot) -> Result<(), DbError> {
        let relation_key = encode_relation_key_(relation);
        let (target_kind, target_ref) = relation_target_parts_(&relation.target);
        self.exec_(
            "INSERT INTO relations (version_id, relation_key, source_key, kind, target_kind, target_ref, resolution, span_file, start_byte, end_byte, start_line, start_col, end_line, end_col) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            vec![
                int_(version_id),
                text_(relation_key),
                text_(encode_symbol_key_(&relation.source)),
                text_(relation.kind.name()),
                text_(target_kind),
                text_(target_ref),
                text_(relation.resolution.name()),
                text_(relation.span.file.as_str()),
                int_(u64_to_i64_(relation.span.range.start)),
                int_(u64_to_i64_(relation.span.range.end)),
                int_(i64::from(relation.span.start.line)),
                int_(i64::from(relation.span.start.column)),
                int_(i64::from(relation.span.end.line)),
                int_(i64::from(relation.span.end.column)),
            ],
        )?;
        Ok(())
    }

    /// 删除一条关系。
    fn delete_relation_(&self, version_id: i64, relation_key: &str) -> Result<(), DbError> {
        self.exec_(
            "DELETE FROM relations WHERE version_id = ? AND relation_key = ?",
            vec![int_(version_id), text_(relation_key)],
        )?;
        Ok(())
    }

    /// 复制父版本的全部符号、标签与关系行。
    fn clone_version_rows_(&self, parent_id: i64, new_id: i64) -> Result<(), DbError> {
        self.exec_(
            "INSERT INTO symbols (version_id, key, file, kind, path, name, full_path, crate_name, module_path, visibility, signature, doc, tags_text, fingerprint, span_start_byte, span_end_byte, start_line, start_col, end_line, end_col) SELECT ?, key, file, kind, path, name, full_path, crate_name, module_path, visibility, signature, doc, tags_text, fingerprint, span_start_byte, span_end_byte, start_line, start_col, end_line, end_col FROM symbols WHERE version_id = ?",
            vec![int_(new_id), int_(parent_id)],
        )?;
        self.exec_(
            "INSERT INTO tags (version_id, symbol_key, tag_index, kind, meta, label, file, start_byte, end_byte, start_line, start_col, end_line, end_col) SELECT ?, symbol_key, tag_index, kind, meta, label, file, start_byte, end_byte, start_line, start_col, end_line, end_col FROM tags WHERE version_id = ?",
            vec![int_(new_id), int_(parent_id)],
        )?;
        self.exec_(
            "INSERT INTO relations (version_id, relation_key, source_key, kind, target_kind, target_ref, resolution, span_file, start_byte, end_byte, start_line, start_col, end_line, end_col) SELECT ?, relation_key, source_key, kind, target_kind, target_ref, resolution, span_file, start_byte, end_byte, start_line, start_col, end_line, end_col FROM relations WHERE version_id = ?",
            vec![int_(new_id), int_(parent_id)],
        )?;
        Ok(())
    }

    /// 应用一条符号变化。
    fn apply_symbol_change_(
        &self,
        version_id: i64,
        change: &SymbolChange,
    ) -> Result<(), DbError> {
        match change {
            SymbolChange::Added(symbol) => {
                // 增量基线可能是同一提交下的早期工作区版本；先删除同键行，
                // 让增量在键级幂等。
                self.delete_symbol_(version_id, &encode_symbol_key_(&symbol.id))?;
                self.insert_symbol_(version_id, symbol)
            }
            SymbolChange::Removed(symbol) => {
                self.delete_symbol_(version_id, &encode_symbol_key_(&symbol.id))
            }
            SymbolChange::Updated {
                old,
                new,
            }
            | SymbolChange::Moved {
                old,
                new,
            }
            | SymbolChange::Renamed {
                old,
                new,
            } => {
                self.delete_symbol_(version_id, &encode_symbol_key_(&old.id))?;
                self.delete_symbol_(version_id, &encode_symbol_key_(&new.id))?;
                self.insert_symbol_(version_id, new)
            }
        }
    }

    /// 应用一条关系变化。
    fn apply_relation_change_(
        &self,
        version_id: i64,
        change: &RelationChange,
    ) -> Result<(), DbError> {
        match change {
            RelationChange::Added(relation) => {
                self.delete_relation_(version_id, &encode_relation_key_(relation))?;
                self.insert_relation_(version_id, relation)
            }
            RelationChange::Removed(relation) => {
                self.delete_relation_(version_id, &encode_relation_key_(relation))
            }
            RelationChange::Updated {
                old,
                new,
            }
            | RelationChange::Moved {
                old,
                new,
            }
            | RelationChange::Renamed {
                old,
                new,
            } => {
                self.delete_relation_(version_id, &encode_relation_key_(old))?;
                self.delete_relation_(version_id, &encode_relation_key_(new))?;
                self.insert_relation_(version_id, new)
            }
        }
    }

    /// 应用一个完整快照并原子切换当前版本。
    pub(crate) fn apply_snapshot_(
        &self,
        snapshot: &Snapshot,
    ) -> Result<(VersionInfo, u64), DbError> {
        let applied = snapshot.symbols.len() as u64 + snapshot.relations.len() as u64;
        let version = self.with_transaction_(|state| {
            let version_id = state.insert_version_(&snapshot.meta)?;
            for symbol in &snapshot.symbols {
                state.insert_symbol_(version_id, symbol)?;
            }
            for relation in &snapshot.relations {
                state.insert_relation_(version_id, relation)?;
            }
            state.set_current_(version_id)?;
            Ok(state.version_by_id_(version_id)?.info_())
        })?;
        Ok((version, applied))
    }

    /// 应用一个增量并原子切换当前版本。
    pub(crate) fn apply_delta_(&self, delta: &Delta) -> Result<(VersionInfo, u64), DbError> {
        let applied = (delta.symbol_changes.len() + delta.relation_changes.len()) as u64;
        let version = self.with_transaction_(|state| {
            let current = state
                .current_version_()?
                .ok_or(DbError::NotIndexed)?;
            if let Some(base) = &delta.base {
                let commit_matches = current
                    .meta_
                    .commit
                    .as_ref()
                    .map(|commit| commit.as_str() == base.as_str())
                    .unwrap_or(false);
                let version_matches = base
                    .as_str()
                    .strip_prefix('v')
                    .and_then(|number| number.parse::<i64>().ok())
                    .map(|id| id == current.id_)
                    .unwrap_or(false);
                if !commit_matches && !version_matches {
                    return Err(DbError::BaseMismatch {
                        expected: base.as_str().to_string(),
                        actual: current
                            .meta_
                            .commit
                            .as_ref()
                            .map(|commit| commit.as_str().to_string()),
                    });
                }
            }
            let new_id = state.insert_version_(&delta.head)?;
            state.clone_version_rows_(current.id_, new_id)?;
            for change in &delta.symbol_changes {
                state.apply_symbol_change_(new_id, change)?;
            }
            for change in &delta.relation_changes {
                state.apply_relation_change_(new_id, change)?;
            }
            state.set_current_(new_id)?;
            Ok(state.version_by_id_(new_id)?.info_())
        })?;
        Ok((version, applied))
    }

    /// 加载指定版本中的标签。
    fn load_tags_(&self, version_id: i64, symbol_key: &str) -> Result<Vec<TagOccurrence>, DbError> {
        let rows = self.rows_(
            "SELECT kind, meta, label, file, start_byte, end_byte, start_line, start_col, end_line, end_col FROM tags WHERE version_id = ? AND symbol_key = ? ORDER BY tag_index ASC",
            vec![int_(version_id), text_(symbol_key)],
        )?;
        let mut tags = Vec::new();
        for row in &rows {
            tags.push(tag_from_row_(row, 0usize)?);
        }
        Ok(tags)
    }

    /// 加载指定版本中的一个符号。
    pub(crate) fn load_symbol_(
        &self,
        version_id: i64,
        key: &str,
    ) -> Result<Option<SymbolSnapshot>, DbError> {
        let rows = self.rows_(
            &format!(
                "SELECT {SYMBOL_COLUMNS_} FROM symbols WHERE version_id = ? AND key = ?"
            ),
            vec![int_(version_id), text_(key)],
        )?;
        let Some(row) = rows.first() else {
            return Ok(None);
        };
        let tags = self.load_tags_(version_id, key)?;
        Ok(Some(symbol_from_row_(row, tags)?))
    }

    /// 加载指定版本中的一条关系。
    pub(crate) fn load_relation_(
        &self,
        version_id: i64,
        relation_key: &str,
    ) -> Result<Option<RelationSnapshot>, DbError> {
        let rows = self.rows_(
            &format!(
                "SELECT {RELATION_COLUMNS_} FROM relations WHERE version_id = ? AND relation_key = ?"
            ),
            vec![int_(version_id), text_(relation_key)],
        )?;
        rows.first().map(relation_from_row_).transpose()
    }

    /// 加载指定版本的完整快照。
    pub(crate) fn load_snapshot_(&self, version_id: i64) -> Result<Snapshot, DbError> {
        let version = self.version_by_id_(version_id)?;
        let symbol_rows = self.rows_(
            &format!(
                "SELECT {SYMBOL_COLUMNS_} FROM symbols WHERE version_id = ? ORDER BY file ASC, start_line ASC, start_col ASC, kind ASC, path ASC, key ASC"
            ),
            vec![int_(version_id)],
        )?;
        let tag_rows = self.rows_(
            "SELECT symbol_key, kind, meta, label, file, start_byte, end_byte, start_line, start_col, end_line, end_col FROM tags WHERE version_id = ? ORDER BY symbol_key ASC, tag_index ASC",
            vec![int_(version_id)],
        )?;
        let mut tags_by_key: BTreeMap<String, Vec<TagOccurrence>> = BTreeMap::new();
        for row in &tag_rows {
            let key = row_text_(row, 0usize)?;
            let tag = tag_from_row_(row, 1usize)?;
            tags_by_key.entry(key).or_default().push(tag);
        }
        let mut symbols = Vec::new();
        for row in &symbol_rows {
            let key = row_text_(row, 0usize)?;
            let tags = tags_by_key.remove(&key).unwrap_or_default();
            symbols.push(symbol_from_row_(row, tags)?);
        }
        let relation_rows = self.rows_(
            &format!(
                "SELECT {RELATION_COLUMNS_} FROM relations WHERE version_id = ? ORDER BY span_file ASC, start_line ASC, start_col ASC, kind ASC, source_key ASC, relation_key ASC"
            ),
            vec![int_(version_id)],
        )?;
        let mut relations = Vec::new();
        for row in &relation_rows {
            relations.push(relation_from_row_(row)?);
        }
        Ok(Snapshot {
            meta: version.meta_,
            symbols,
            relations,
            diagnostics: Vec::new(),
        })
    }

    /// 按名称或全路径查找符号，按位置排序。
    pub(crate) fn find_symbols_named_(
        &self,
        version_id: i64,
        symbol: &str,
    ) -> Result<Vec<SymbolSnapshot>, DbError> {
        let key = symbol.to_string();
        let rows = self.rows_(
            &format!(
                "SELECT {SYMBOL_COLUMNS_} FROM symbols WHERE version_id = ? AND (full_path = ? OR name = ? OR key = ?) ORDER BY file ASC, start_line ASC, start_col ASC, kind ASC, path ASC"
            ),
            vec![
                int_(version_id),
                text_(symbol),
                text_(symbol),
                text_(key.as_str()),
            ],
        )?;
        let mut out = Vec::new();
        for row in &rows {
            let key = row_text_(row, 0usize)?;
            let tags = self.load_tags_(version_id, &key)?;
            out.push(symbol_from_row_(row, tags)?);
        }
        Ok(out)
    }

    /// 当前索引健康信息。
    pub(crate) fn health_(&self) -> Result<cqb_core::indexing::HealthResponse, DbError> {
        let current = self.current_version_()?;
        let versions = self.count_versions_()?;
        match current {
            Some(row) => {
                let symbols = self.count_symbols_(row.id_)?;
                let relations = self.count_relations_(row.id_)?;
                let check = row.meta_.check;
                Ok(cqb_core::indexing::HealthResponse {
                    indexed: true,
                    version: Some(row.info_()),
                    symbols,
                    relations,
                    versions,
                    check,
                })
            }
            None => Ok(cqb_core::indexing::HealthResponse {
                indexed: false,
                version: None,
                symbols: 0,
                relations: 0,
                versions,
                check: CheckStatus::Skipped,
            }),
        }
    }
}
