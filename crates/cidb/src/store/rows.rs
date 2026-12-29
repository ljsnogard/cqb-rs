//! cidb 存储层的 SQL 参数辅助与行解码。

use core::str::FromStr;

use abs_str::String as AbsString;
use cqb_core::{
    indexing::{
        CfgCondition, CheckStatus, RelationKind, RelationResolution, RelationSnapshot,
        RelationTarget, SourcePos, SourceSpan, SymbolSnapshot, TagOccurrence, TextRange,
        VersionMeta,
    },
    labels::MetaLabel,
};
use turso::{Row, Value as SqlValue};

use crate::error::DbError;

use super::{
    keys::{decode_module_path_, decode_symbol_key_, tag_kind_from_name_, visibility_from_string_},
    state::{VersionRow_, db_err_},
};

/// 文本参数。
pub(super) fn text_(value: impl Into<String>) -> SqlValue {
    SqlValue::Text(value.into())
}

/// 可选文本参数。
pub(super) fn opt_text_(value: Option<&str>) -> SqlValue {
    match value {
        Some(value) => SqlValue::Text(value.to_string()),
        None => SqlValue::Null,
    }
}

/// 整数参数。
pub(super) fn int_(value: i64) -> SqlValue {
    SqlValue::Integer(value)
}

/// 无符号整数转 i64（饱和）。
pub(super) fn u64_to_i64_(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// i64 转无符号整数（截断负数）。
pub(super) fn i64_to_u64_(value: i64) -> u64 {
    u64::try_from(value.max(0)).unwrap_or(0)
}

/// 读取文本列。
pub(super) fn row_text_(row: &Row, index: usize) -> Result<String, DbError> {
    match row.get_value(index).map_err(db_err_)? {
        SqlValue::Text(value) => Ok(value),
        SqlValue::Null => Ok(String::new()),
        other => Err(DbError::database(format!(
            "列 {index} 不是文本：{other:?}"
        ))),
    }
}

/// 读取可选文本列。
pub(super) fn row_opt_text_(row: &Row, index: usize) -> Result<Option<String>, DbError> {
    match row.get_value(index).map_err(db_err_)? {
        SqlValue::Text(value) => Ok(Some(value)),
        SqlValue::Null => Ok(None),
        other => Err(DbError::database(format!(
            "列 {index} 不是文本：{other:?}"
        ))),
    }
}

/// 读取整数列。
pub(super) fn row_int_(row: &Row, index: usize) -> Result<i64, DbError> {
    match row.get_value(index).map_err(db_err_)? {
        SqlValue::Integer(value) => Ok(value),
        SqlValue::Real(value) => Ok(value as i64),
        other => Err(DbError::database(format!(
            "列 {index} 不是整数：{other:?}"
        ))),
    }
}

/// 读取无符号整数文本列。
pub(super) fn row_u64_text_(row: &Row, index: usize) -> Result<u64, DbError> {
    let text = row_text_(row, index)?;
    text.parse::<u64>()
        .map_err(|error| DbError::database(format!("列 {index} 不是 u64：{error}")))
}

/// 版本列名。
pub(super) const VERSION_COLUMNS_: &str =
    "id, repo, branch, commit_id, parent_commit, created_at, workspace, check_status, is_current";

/// 符号列名。
pub(super) const SYMBOL_COLUMNS_: &str = "key, name, full_path, crate_name, module_path, visibility, signature, doc, fingerprint, file, span_start_byte, span_end_byte, start_line, start_col, end_line, end_col";

/// 关系列名。
pub(super) const RELATION_COLUMNS_: &str = "relation_key, source_key, kind, target_kind, target_ref, resolution, span_file, start_byte, end_byte, start_line, start_col, end_line, end_col";

/// 解析版本行。
pub(super) fn version_from_row_(row: &Row) -> Result<VersionRow_, DbError> {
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

/// 编码 cfg 条件列表（每个条件为“长度:文本”）。
pub(super) fn encode_cfg_conditions_(conditions: &[abs_str::String]) -> String {
    let mut out = String::new();
    for condition in conditions {
        let text = condition.as_str();
        out.push_str(&text.len().to_string());
        out.push(':');
        out.push_str(text);
    }
    out
}

/// 解码 cfg 条件列表。
pub(super) fn decode_cfg_conditions_(
    encoded: &str,
) -> Result<Vec<abs_str::String>, DbError> {
    let mut out = Vec::new();
    let mut rest = encoded;
    while !rest.is_empty() {
        let Some((length_text, tail)) = rest.split_once(':') else {
            return Err(DbError::database("cfg 条件编码缺少分隔符"));
        };
        let length = length_text
            .parse::<usize>()
            .map_err(|_| DbError::database("cfg 条件长度非法"))?;
        if tail.len() < length {
            return Err(DbError::database("cfg 条件编码长度不足"));
        }
        let (condition, next) = tail.split_at(length);
        out.push(AbsString::from_str_in(condition, std::alloc::Global));
        rest = next;
    }
    Ok(out)
}

/// 解析标签行（从列偏移开始，不含 symbol_key）。
pub(super) fn tag_from_row_(row: &Row, offset: usize) -> Result<TagOccurrence, DbError> {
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
pub(super) fn symbol_from_row_(
    row: &Row,
    tags: Vec<TagOccurrence>,
    cfg: Option<CfgCondition>,
) -> Result<SymbolSnapshot, DbError> {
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
        cfg,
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
pub(super) fn relation_from_row_(row: &Row) -> Result<RelationSnapshot, DbError> {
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
