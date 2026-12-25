//! 查询字段 schema：供 `cqb schema --json` 与 `--help` 输出。

/// 一个查询字段的说明。
///
/// @ability search
/// @domain cqb_query_search_schema
/// @layer cqb_query_search_layer
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FieldSpec {
    /// 字段名。
    pub name: &'static str,
    /// 字段用途说明。
    pub description: &'static str,
    /// 允许的取值形式或枚举值；空切片表示自由文本。
    pub values: &'static [&'static str],
    /// 常用示例。
    pub examples: &'static [&'static str],
    /// 是否返回关系边。
    pub relation: bool,
}

/// 全部支持的查询字段。
pub const FIELDS: &[FieldSpec] = &[
    FieldSpec {
        name: "kind",
        description: "按符号种类过滤；别名 fn/mod/type 等会归一化为规范名。",
        values: &[
            "function",
            "struct",
            "enum",
            "union",
            "trait",
            "type_alias",
            "const",
            "static",
            "module",
            "impl",
            "macro",
        ],
        examples: &["kind:function", "kind:struct"],
        relation: false,
    },
    FieldSpec {
        name: "name",
        description: "按符号名精确匹配；尾部 * 表示前缀匹配。",
        values: &[],
        examples: &["name:show", "name:parse_*"],
        relation: false,
    },
    FieldSpec {
        name: "path",
        description: "按 crate/module 全路径精确匹配；尾部 * 表示前缀匹配。",
        values: &[],
        examples: &["path:\"cqb_core::indexing::SymbolId\""],
        relation: false,
    },
    FieldSpec {
        name: "crate",
        description: "按所属 crate 名匹配。",
        values: &[],
        examples: &["crate:cqb_core"],
        relation: false,
    },
    FieldSpec {
        name: "module",
        description: "按文件级模块路径匹配，例如 cqb_core::indexing。",
        values: &[],
        examples: &["module:indexing"],
        relation: false,
    },
    FieldSpec {
        name: "file",
        description: "按源文件路径匹配；尾部 * 表示前缀匹配。",
        values: &[],
        examples: &["file:src/lib.rs"],
        relation: false,
    },
    FieldSpec {
        name: "tag",
        description: "按标签过滤；元标签写 @role::define，用户标签写 @domain label。多个 tag 条件为 AND。",
        values: &[],
        examples: &["tag:\"@role::define\"", "tag:\"@domain label\""],
        relation: false,
    },
    FieldSpec {
        name: "references",
        description: "给定符号使用了什么（uses/type_ref/calls 的出向关系边）。",
        values: &[],
        examples: &["references:\"foo::Bar\""],
        relation: true,
    },
    FieldSpec {
        name: "referenced-by",
        description: "给定符号在哪里被使用（入向引用关系边）。",
        values: &[],
        examples: &["referenced-by:\"foo::Bar\""],
        relation: true,
    },
    FieldSpec {
        name: "calls",
        description: "给定符号调用了什么（出向调用关系边）。",
        values: &[],
        examples: &["calls:run"],
        relation: true,
    },
    FieldSpec {
        name: "called-by",
        description: "给定符号被谁调用（入向调用关系边）。",
        values: &[],
        examples: &["called-by:run"],
        relation: true,
    },
    FieldSpec {
        name: "implements",
        description: "哪些类型实现了给定 trait（指向 trait 的 impl 关系边）。",
        values: &[],
        examples: &["implements:\"fmt::Display\""],
        relation: true,
    },
    FieldSpec {
        name: "implemented-by",
        description: "给定类型实现了哪些 trait（以该类型为源符号的 impl 关系边）。",
        values: &[],
        examples: &["implemented-by:Demo"],
        relation: true,
    },
    FieldSpec {
        name: "rev",
        description: "选择历史版本（提交号，或 cidb 版本号 v<编号>）；不构成结果过滤条件。",
        values: &[],
        examples: &["rev:<commit>"],
        relation: false,
    },
];

/// 返回全部支持的字段说明。
pub fn fields() -> &'static [FieldSpec] {
    FIELDS
}

/// 返回全部字段名。
pub fn field_names() -> Vec<&'static str> {
    FIELDS.iter().map(|field| field.name).collect()
}

/// 以紧凑 JSON 输出字段 schema。
pub fn schema_json() -> String {
    let value = serde_json::json!({
        "syntax": {
            "and": "空白或 AND",
            "or": "OR",
            "not": "- 或 NOT",
            "group": "( ... )",
            "quote": "含空格或特殊字符的值需要加引号",
            "prefix": "词尾 * 表示前缀匹配",
        },
        "fields": FIELDS,
    });
    value.to_string()
}

/// 以格式化 JSON 输出字段 schema。
pub fn schema_json_pretty() -> String {
    let value = serde_json::json!({
        "syntax": {
            "and": "空白或 AND",
            "or": "OR",
            "not": "- 或 NOT",
            "group": "( ... )",
            "quote": "含空格或特殊字符的值需要加引号",
            "prefix": "词尾 * 表示前缀匹配",
        },
        "fields": FIELDS,
    });
    serde_json::to_string_pretty(&value).unwrap_or_else(|_| value.to_string())
}

/// 以人类可读文本输出字段 schema，供 `cqb schema --help` 使用。
pub fn schema_text() -> String {
    let mut out = String::new();
    out.push_str(
        "语法：空白/AND、OR、-/NOT、括号分组、字段:值。含空格或 :: 等特殊字符的值请加引号。\n\n",
    );
    for field in FIELDS {
        out.push_str(&format!("{}: {}\n", field.name, field.description));
        if !field.values.is_empty() {
            out.push_str(&format!("  取值：{}\n", field.values.join(", ")));
        }
        if !field.examples.is_empty() {
            out.push_str(&format!("  示例：{}\n", field.examples.join("  ")));
        }
    }
    out
}

impl serde::Serialize for FieldSpec {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("FieldSpec", 5usize)?;
        state.serialize_field("name", self.name)?;
        state.serialize_field("description", self.description)?;
        state.serialize_field("values", self.values)?;
        state.serialize_field("examples", self.examples)?;
        state.serialize_field("relation", &self.relation)?;
        state.end()
    }
}
