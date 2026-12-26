//! cidb 查询 SQL 的低层参数与转义辅助。

use turso::Value as SqlValue;

/// SQL 参数收集器。
///
/// @ability search
/// @domain query
/// @layer persistence_layer
pub(super) struct Params_ {
    /// 按占位符出现顺序排列的参数。
    pub(super) values_: Vec<SqlValue>,
}

impl Params_ {
    /// 创建空参数列表。
    pub(super) fn new_() -> Self {
        Self { values_: Vec::new() }
    }

    /// 追加参数并返回 `?` 占位符。
    pub(super) fn push_(&mut self, value: SqlValue) -> &'static str {
        self.values_.push(value);
        "?"
    }
}

/// 文本参数辅助。
pub(super) fn push_text_(params: &mut Params_, value: impl Into<String>) -> &'static str {
    params.push_(SqlValue::Text(value.into()))
}

/// 整数参数辅助。
pub(super) fn push_int_(params: &mut Params_, value: i64) -> &'static str {
    params.push_(SqlValue::Integer(value))
}

/// 转义 LIKE 前缀。
fn like_prefix_(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out.push('%');
    out
}

/// 构造等值或前缀匹配条件。
pub(super) fn match_column_(params: &mut Params_, expr: &str, value: &str, prefix: bool) -> String {
    if prefix {
        let placeholder = params.push_(SqlValue::Text(like_prefix_(value)));
        format!("{expr} LIKE {placeholder} ESCAPE '\\'")
    } else {
        let placeholder = params.push_(SqlValue::Text(value.to_string()));
        format!("{expr} = {placeholder}")
    }
}

/// 转义 Lucene 词项中的特殊字符。
fn escape_lucene_word_(value: &str) -> String {
    let mut out = String::new();
    for ch in value.chars() {
        if matches!(
            ch,
            '\\' | '+' | '-' | '!' | '(' | ')' | '{' | '}' | '[' | ']' | '^' | '"' | '~' | '*'
                | '?' | ':' | ' '
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// 把文本值包成 Lucene 引号短语。
fn lucene_quote_(value: &str) -> String {
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '"' | '\\' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// 构造传给 Turso FTS 的查询字符串。
pub(super) fn fts_query_string_(value: &str, _phrase: bool, prefix: bool) -> String {
    if prefix {
        format!("{}*", escape_lucene_word_(value))
    } else {
        lucene_quote_(value)
    }
}

/// 源符号主体匹配条件。
pub(super) fn subject_match_(params: &mut Params_, alias: &str, value: &str, prefix: bool) -> String {
    let full_path = match_column_(
        params,
        &format!("{alias}.full_path"),
        value,
        prefix,
    );
    let name = match_column_(params, &format!("{alias}.name"), value, prefix);
    format!("({full_path} OR {name})")
}

/// 关系目标主体匹配条件（用于入向关系）。
pub(super) fn target_subject_match_(params: &mut Params_, value: &str, prefix: bool) -> String {
    let external = match_column_(params, "r.target_ref", value, prefix);
    let target_full = match_column_(params, "t.full_path", value, prefix);
    let target_name = match_column_(params, "t.name", value, prefix);
    format!(
        "((r.target_kind = 'external' AND {external}) OR EXISTS (SELECT 1 FROM symbols t WHERE t.version_id = r.version_id AND t.key = r.target_ref AND ({target_full} OR {target_name})))"
    )
}

