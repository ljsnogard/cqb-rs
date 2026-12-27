//! 查询字段 schema：供 `cqb schema --json` 与 `--help` 输出。

use core::alloc::{Allocator, AllocatorClone};
use std::{
    alloc::Global,
    fmt::Write as _,
};

use abs_denco::{
    driver::sync::XtWriteEncode,
    message::TrEncode,
};
use abs_str::String as AbsString;
use denco_macro::Encode;
use json_denco::message::{JsonEncoder, JsonFormatConfig};

/// 一个查询字段的说明。
///
/// @ability search
/// @domain query
/// @layer query_layer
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
        examples: &[
            "path:\"cqb_core::indexing::SymbolId\"",
            "path:\"cqb_core::indexing::*\"",
        ],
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
        name: "contains",
        description: "给定类型包含哪些类型（字段/变体类型中的项目类型，出向 TypeContains 关系边；默认不含 unresolved）。",
        values: &[],
        examples: &["contains:\"cqb_core::indexing::symbol::SymbolId\""],
        relation: true,
    },
    FieldSpec {
        name: "contained-by",
        description: "给定类型被哪些类型包含（入向 TypeContains 关系边；默认不含 unresolved）。",
        values: &[],
        examples: &["contained-by:\"cqb_core::indexing::model::DeclKind\""],
        relation: true,
    },
    FieldSpec {
        name: "depends",
        description: "给定符号依赖什么（出向 SignatureDepends/TypeDepends 签名依赖边；默认不含 unresolved）。",
        values: &[],
        examples: &["depends:\"cqb_core::labels::MetaLabel\""],
        relation: true,
    },
    FieldSpec {
        name: "depended-by",
        description: "给定符号被谁依赖（入向 SignatureDepends/TypeDepends 关系边；默认不含 unresolved）。",
        values: &[],
        examples: &["depended-by:\"cqb_core::labels::RoleLabel\""],
        relation: true,
    },
    FieldSpec {
        name: "nests",
        description: "给定符号词法上包含什么（出向 Contains 关系边，不等同于类型包含）。",
        values: &[],
        examples: &["nests:\"cqb_core::labels\""],
        relation: true,
    },
    FieldSpec {
        name: "nested-by",
        description: "给定符号被谁词法包含（入向 Contains 关系边）。",
        values: &[],
        examples: &["nested-by:\"cqb_core::labels::MetaLabel\""],
        relation: true,
    },
    FieldSpec {
        name: "external-depends",
        description: "给定符号依赖哪些外部 crate（出向 ExternalDepends 关系边；目标只保留 crate 根名）。",
        values: &[],
        examples: &["external-depends:\"cqb_core::indexing::symbol::SymbolId\""],
        relation: true,
    },
    FieldSpec {
        name: "external-depended-by",
        description: "给定外部 crate 被哪些项目符号依赖（入向 ExternalDepends 关系边）。",
        values: &[],
        examples: &["external-depended-by:std"],
        relation: true,
    },
    FieldSpec {
        name: "resolution",
        description: "按关系解析状态过滤：resolved、external 或 unresolved（仅关系查询模式）。",
        values: &["resolved", "external", "unresolved"],
        examples: &["references:\"cqb_core::labels\" resolution:external"],
        relation: true,
    },
    FieldSpec {
        name: "external",
        description: "按关系目标是否为外部 crate 过滤：true 或 false（仅关系查询模式）。",
        values: &["true", "false"],
        examples: &["depends:\"cqb_core::indexing::symbol::SymbolId\" external:true"],
        relation: true,
    },
    FieldSpec {
        name: "relation-kind",
        description: "按关系种类过滤（仅关系查询模式）。",
        values: &[
            "contains",
            "impl",
            "uses",
            "calls",
            "type_ref",
            "depends",
            "type_contains",
            "signature_depends",
            "type_depends",
            "external_depends",
        ],
        examples: &["contains:\"cqb_core::labels::MetaLabel\" relation-kind:type_contains"],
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

/// 使用给定 allocator 返回全部字段名。
pub fn field_names_in<A: AllocatorClone>(allocator: A) -> Vec<&'static str, A> {
    let mut names = Vec::with_capacity_in(FIELDS.len(), allocator);
    names.extend(FIELDS.iter().map(|field| field.name));
    names
}

/// 返回全部字段名。
pub fn field_names() -> Vec<&'static str, Global> {
    field_names_in(Global)
}

/// schema JSON 中一个字段的固定结构。
#[derive(Encode)]
struct FieldSpecJson_<'a, A: Allocator = Global> {
    name: &'a str,
    description: &'a str,
    values: Vec<&'a str, A>,
    examples: Vec<&'a str, A>,
    relation: bool,
}

/// schema JSON 的固定顶层结构。
#[derive(Encode)]
struct SchemaJson_<'a, A: Allocator = Global> {
    syntax: SchemaSyntaxJson_<'a>,
    fields: Vec<FieldSpecJson_<'a, A>, A>,
}

/// schema JSON 的语法说明字段。
#[derive(Encode)]
struct SchemaSyntaxJson_<'a> {
    and: &'a str,
    or: &'a str,
    not: &'a str,
    group: &'a str,
    quote: &'a str,
    prefix: &'a str,
}

/// 把静态字符串切片复制进给定 allocator 的 `Vec`。
fn str_slice_in_<'a, A: AllocatorClone>(
    items: &[&'a str],
    allocator: &A,
) -> Vec<&'a str, A> {
    let mut out = Vec::with_capacity_in(items.len(), A::clone(allocator));
    out.extend(items.iter().copied());
    out
}

/// 构造 schema 的固定静态结构。
fn schema_value_<A: AllocatorClone>(allocator: &A) -> SchemaJson_<'static, A> {
    let mut fields = Vec::with_capacity_in(FIELDS.len(), A::clone(allocator));
    for field in FIELDS {
        fields.push(FieldSpecJson_ {
            name: field.name,
            description: field.description,
            values: str_slice_in_(field.values, allocator),
            examples: str_slice_in_(field.examples, allocator),
            relation: field.relation,
        });
    }
    SchemaJson_ {
        syntax: SchemaSyntaxJson_ {
            and: "空白或 AND",
            or: "OR",
            not: "- 或 NOT",
            group: "( ... )",
            quote: "含空格或特殊字符的值需要加引号",
            prefix: "词尾 * 表示前缀匹配（引号内外均可）",
        },
        fields,
    }
}

/// 用 `json_denco` 把 schema 编码为紧凑 JSON 文本。
///
/// 编码缓冲使用 `json_denco` 的 `Vec<u8>` 汇聚边界，结果再复制进给定 allocator。
fn encode_schema_<A: AllocatorClone>(
    allocator: &A,
) -> Result<AbsString<A>, String> {
    let value = schema_value_(allocator);
    let config = JsonFormatConfig::compact_default();
    let generator = value.encoder_with_ctx(config.message);
    let mut encoder = JsonEncoder::new(generator, config);
    let mut out = Vec::new();
    let mut window = [0u8; 8192usize];
    out.encode::<SchemaJson_<'static, A>, _>(&mut encoder, &mut window)
        .map_err(|error| format!("编码查询 schema 失败：{error}"))?;
    let text = core::str::from_utf8(&out)
        .map_err(|error| format!("查询 schema 不是合法 UTF-8：{error}"))?;
    Ok(AbsString::from_str_in(text, A::clone(allocator)))
}

/// 以紧凑 JSON 输出字段 schema 到给定 allocator。
pub fn schema_json_in<A: AllocatorClone>(allocator: A) -> AbsString<A> {
    encode_schema_(&allocator)
        .unwrap_or_else(|_| AbsString::from_str_in("{}", allocator))
}

/// 以紧凑 JSON 输出字段 schema。
pub fn schema_json() -> AbsString<Global> {
    schema_json_in(Global)
}

/// 以格式化 JSON 输出字段 schema 到给定 allocator。
pub fn schema_json_pretty_in<A: AllocatorClone>(allocator: A) -> AbsString<A> {
    let compact = schema_json_in(A::clone(&allocator));
    pretty_json_(compact.as_str(), allocator)
}

/// 以格式化 JSON 输出字段 schema。
pub fn schema_json_pretty() -> AbsString<Global> {
    schema_json_pretty_in(Global)
}

/// 给紧凑 JSON 插入换行与缩进；只处理结构空白，字符串内容原样保留。
fn pretty_json_<A: AllocatorClone>(
    compact: &str,
    allocator: A,
) -> AbsString<A> {
    let mut out = AbsString::new_in(allocator);
    let mut indent = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    let mut chars = compact.chars().peekable();
    while let Some(ch) = chars.next() {
        if in_string {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => {
                in_string = true;
                out.push(ch);
            }
            '{' | '[' => {
                out.push(ch);
                let closing = if ch == '{' { '}' } else { ']' };
                if chars.peek() == Some(&closing) {
                    out.push(closing);
                    chars.next();
                } else {
                    indent += 1usize;
                    out.push('\n');
                    for _ in 0usize..indent {
                        out.push_str("  ");
                    }
                }
            }
            '}' | ']' => {
                indent = indent.saturating_sub(1usize);
                out.push('\n');
                for _ in 0usize..indent {
                    out.push_str("  ");
                }
                out.push(ch);
            }
            ',' => {
                out.push(',');
                out.push('\n');
                for _ in 0usize..indent {
                    out.push_str("  ");
                }
            }
            ':' => {
                out.push(':');
                out.push(' ');
            }
            _ => out.push(ch),
        }
    }
    out
}

/// 以人类可读文本输出字段 schema 到给定 allocator，供 `cqb schema --help` 使用。
pub fn schema_text_in<A: AllocatorClone>(allocator: A) -> AbsString<A> {
    let mut out = AbsString::new_in(allocator);
    out.push_str(
        "语法：空白/AND、OR、-/NOT、括号分组、字段:值。含空格或 :: 等特殊字符的值请加引号；引号内的词尾 * 同样按前缀匹配。\n\n",
    );
    for field in FIELDS {
        let _ = writeln!(out, "{}: {}", field.name, field.description);
        if !field.values.is_empty() {
            out.push_str("  取值：");
            for (index, value) in field.values.iter().enumerate() {
                if index > 0usize {
                    out.push_str(", ");
                }
                out.push_str(value);
            }
            out.push('\n');
        }
        if !field.examples.is_empty() {
            out.push_str("  示例：");
            for (index, example) in field.examples.iter().enumerate() {
                if index > 0usize {
                    out.push_str("  ");
                }
                out.push_str(example);
            }
            out.push('\n');
        }
    }
    out
}

/// 以人类可读文本输出字段 schema，供 `cqb schema --help` 使用。
pub fn schema_text() -> AbsString<Global> {
    schema_text_in(Global)
}

#[cfg(test)]
mod tests_ {
    use super::*;

    /// 测试目标：紧凑 JSON schema 输出可解析并包含全部字段定义。
    /// Test goal: the compact JSON schema output parses and contains every field definition.
    ///
    /// - 手段：调用 `schema_json_pretty` 并用 `serde_json::from_str` 解析。
    /// - 判定：解析成功，`fields` 数组长度等于 `FIELDS.len()`，且包含 `kind` 与 `rev` 字段。
    /// - Method: call `schema_json_pretty` and parse it with `serde_json::from_str`.
    /// - Verdict: parsing succeeds, `fields` has `FIELDS.len()` entries and includes `kind`
    ///   and `rev`.
    #[test]
    fn schema_json_pretty_lists_fields_() {
        let text = schema_json_pretty();
        let value: serde_json::Value = serde_json::from_str(&text).expect("schema 应为合法 JSON");
        let fields = value["fields"].as_array().expect("fields 应为数组");
        assert_eq!(fields.len(), FIELDS.len());
        assert!(fields.iter().any(|field| field["name"] == "kind"));
        assert!(fields.iter().any(|field| field["name"] == "rev"));
    }

    /// 测试目标：文本 schema 列出每个字段名与语法说明。
    /// Test goal: the text schema lists every field name and the syntax note.
    ///
    /// - 手段：调用 `schema_text` 并把结果与 `FIELDS` 中每个字段名拼接后的 `name:` 比较。
    /// - 判定：输出包含语法说明以及所有字段名。
    /// - Method: call `schema_text` and compare the result against each `name:` in `FIELDS`.
    /// - Verdict: the output contains the syntax note and every field name.
    #[test]
    fn schema_text_lists_all_fields_() {
        let text = schema_text();
        assert!(text.contains("语法："));
        for field in FIELDS {
            assert!(text.contains(&format!("{}:", field.name)), "缺少字段 {}", field.name);
        }
    }

    /// 测试目标：紧凑与格式化 schema 输出语义一致，格式化版本带缩进换行。
    /// Test goal: compact and pretty schema outputs carry the same semantics, and the
    /// pretty form has indentation and newlines.
    ///
    /// - 手段：分别调用 `schema_json` 与 `schema_json_pretty` 并用 `serde_json` 解析。
    /// - 判定：两个 JSON 值相等；格式化文本包含换行与缩进，紧凑文本不含换行。
    /// - Method: call `schema_json` and `schema_json_pretty` and parse both with
    ///   `serde_json`.
    /// - Verdict: the JSON values are equal; the pretty text has newlines and indentation,
    ///   while the compact text has none.
    #[test]
    fn schema_json_compact_and_pretty_agree_() {
        let compact = schema_json();
        let pretty = schema_json_pretty();
        assert!(!compact.contains('\n'));
        assert!(pretty.contains("\n  \"syntax\""));
        let compact_value: serde_json::Value =
            serde_json::from_str(&compact).expect("紧凑 schema 应为合法 JSON");
        let pretty_value: serde_json::Value =
            serde_json::from_str(&pretty).expect("格式化 schema 应为合法 JSON");
        assert_eq!(compact_value, pretty_value);
    }
}
