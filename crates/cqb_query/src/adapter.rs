//! 把 `tantivy-query-grammar` 的 AST 适配为 [`QuerySpec`]。

use alloc::{alloc::Global, fmt, vec::Vec};
use core::alloc::AllocatorClone;

use abs_str::String as AbsString;
use cqb_core::{
    indexing::{
        DeclKind, QueryExpr, QueryField, QuerySpec, RelationKind, RelationResolution,
        parse_tag_filter,
    },
};
use tantivy_query_grammar::{
    Delimiter, Occur, UserInputAst, UserInputLeaf, parse_query as parse_tantivy_query,
    parse_query_lenient,
};

use crate::{
    error::QueryError,
    schema::FIELDS,
};

/// 把查询文本解析为类型化 [`QuerySpec`]。
///
/// 使用全局 allocator；需要自定义 allocator 时使用 [`parse_query_with`]。
pub fn parse_query(text: &str) -> Result<QuerySpec<Global>, QueryError<Global>> {
    parse_query_with(text, Global)
}

/// 使用给定 allocator 把查询文本解析为类型化 [`QuerySpec`]。
pub fn parse_query_with<A: AllocatorClone>(
    text: &str,
    alloc: A,
) -> Result<QuerySpec<A>, QueryError<A>> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(QueryError::new_in("查询为空", alloc));
    }
    let ast = match parse_tantivy_query(trimmed) {
        Ok(ast) => ast,
        Err(_) => {
            let (_, errors) = parse_query_lenient(trimmed);
            let mut error = QueryError::new_in("查询语法错误", A::clone(&alloc));
            if let Some(first) = errors.first() {
                error = error
                    .with_position(first.pos)
                    .with_candidates(core::iter::once(AbsString::from_str_in(
                        &first.message,
                        A::clone(&alloc),
                    )));
            }
            return Err(error);
        }
    };
    let allocator = A::clone(&alloc);
    let mut adapter = Adapter_ {
        nodes_: Vec::new_in(A::clone(&alloc)),
        alloc_: alloc,
        revision_: None,
    };
    let root = adapter.convert_ast_(&ast)?;
    let Some(root) = root else {
        return Err(QueryError::new_in(
            "查询除了 rev 之外还需要至少一个条件",
            allocator,
        ));
    };
    let spec = QuerySpec {
        nodes: adapter.nodes_,
        root,
        revision: adapter.revision_,
        limit: None,
        offset: None,
    };
    spec.validate()
        .map_err(|message| QueryError::new_in(message, allocator))?;
    Ok(spec)
}

/// 解析过程中的表达式构建器。
///
/// @ability search
/// @domain query
/// @layer query_layer
struct Adapter_<A: AllocatorClone> {
    /// 已构建的节点表。
    nodes_: Vec<QueryExpr<A>, A>,
    /// 结果分配器。
    alloc_: A,
    /// 提取出的目标版本。
    revision_: Option<AbsString<A>>,
}

impl<A: AllocatorClone> Adapter_<A> {
    /// 构造使用同一 allocator 的错误。
    fn error_(&self, message: &str) -> QueryError<A> {
        QueryError::new_in(message, A::clone(&self.alloc_))
    }

    /// 用格式化文本构造使用同一 allocator 的错误。
    fn format_error_(&self, args_: fmt::Arguments<'_>) -> QueryError<A> {
        let text = fmt::format(args_);
        self.error_(&text)
    }

    /// 把候选文本复制进同一 allocator。
    fn candidates_<I, S>(&self, items_: I) -> Vec<AbsString<A>, A>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut out = Vec::new_in(A::clone(&self.alloc_));
        for item in items_ {
            out.push(AbsString::from_str_in(
                item.as_ref(),
                A::clone(&self.alloc_),
            ));
        }
        out
    }

    /// 追加一个节点并返回其下标。
    fn push_(&mut self, node: QueryExpr<A>) -> Result<u32, QueryError<A>> {
        let index = u32::try_from(self.nodes_.len())
            .map_err(|_| self.error_("查询表达式节点过多"))?;
        self.nodes_.push(node);
        Ok(index)
    }

    /// 把文本复制进结果 allocator。
    fn string_(&self, text: &str) -> AbsString<A> {
        AbsString::from_str_in(text, A::clone(&self.alloc_))
    }

    /// 构造 AND 节点；只有一个子节点时直接返回该子节点。
    fn and_(
        &mut self,
        mut children: Vec<u32, A>,
    ) -> Result<Option<u32>, QueryError<A>> {
        match children.len() {
            0usize => Ok(None),
            1usize => Ok(children.pop()),
            _ => Ok(Some(self.push_(QueryExpr::And {
                children,
            })?)),
        }
    }

    /// 构造 OR 节点；只有一个子节点时直接返回该子节点。
    fn or_(&mut self, mut children: Vec<u32, A>) -> Result<Option<u32>, QueryError<A>> {
        match children.len() {
            0usize => Ok(None),
            1usize => Ok(children.pop()),
            _ => Ok(Some(self.push_(QueryExpr::Or {
                children,
            })?)),
        }
    }

    /// 把两个表达式用 AND 合并。
    fn combine_and_(
        &mut self,
        left: Option<u32>,
        right: Option<u32>,
    ) -> Result<Option<u32>, QueryError<A>> {
        match (left, right) {
            (None, right) => Ok(right),
            (left, None) => Ok(left),
            (Some(left), Some(right)) => {
                let mut children = Vec::new_in(A::clone(&self.alloc_));
                children.push(left);
                children.push(right);
                self.and_(children)
            }
        }
    }

    /// 转换 grammar AST；返回 `None` 表示该分支只包含 `rev`。
    fn convert_ast_(&mut self, ast: &UserInputAst) -> Result<Option<u32>, QueryError<A>> {
        match ast {
            UserInputAst::Boost(_, _) => Err(self.error_("不支持 boost（^）查询扩展")),
            UserInputAst::Leaf(leaf) => self.convert_leaf_(leaf),
            UserInputAst::Clause(clauses) => {
                let mut required = Vec::new_in(A::clone(&self.alloc_));
                let mut should = Vec::new_in(A::clone(&self.alloc_));
                let mut excluded = Vec::new_in(A::clone(&self.alloc_));
                for (occur, sub) in clauses {
                    let Some(index) = self.convert_ast_(sub)? else {
                        continue;
                    };
                    match occur {
                        None | Some(Occur::Must) => required.push(index),
                        Some(Occur::Should) => should.push(index),
                        Some(Occur::MustNot) => excluded.push(index),
                    }
                }
                let mut result = self.and_(required)?;
                if !should.is_empty() {
                    let should_expr = self.or_(should)?;
                    result = self.combine_and_(result, should_expr)?;
                }
                if !excluded.is_empty() {
                    let Some(excluded_expr) = self.or_(excluded)? else {
                        return Ok(result);
                    };
                    let not_index = self.push_(QueryExpr::Not {
                        child: excluded_expr,
                    })?;
                    result = self.combine_and_(result, Some(not_index))?;
                }
                Ok(result)
            }
        }
    }

    /// 转换叶子节点。
    fn convert_leaf_(&mut self, leaf: &UserInputLeaf) -> Result<Option<u32>, QueryError<A>> {
        match leaf {
            UserInputLeaf::Literal(literal) => {
                if literal.slop > 0u32 {
                    return Err(self.error_(
                        "不支持短语 slop/模糊匹配（~）",
                    ));
                }
                match literal.field_name.as_deref() {
                    None => {
                        let (value, prefix) = split_prefix_(literal);
                        let index = self.push_(QueryExpr::Text {
                            value: self.string_(value),
                            phrase: literal.delimiter != Delimiter::None,
                            prefix,
                        })?;
                        Ok(Some(index))
                    }
                    Some(field_name) => self.convert_field_(field_name, literal),
                }
            }
            UserInputLeaf::All => Err(self.error_("不支持通配符 *")),
            UserInputLeaf::Range {
                ..
            } => Err(self.error_("不支持 range 查询扩展（[.. TO ..]）")),
            UserInputLeaf::Set {
                ..
            } => Err(self.error_("不支持 IN/集合查询扩展")),
            UserInputLeaf::Exists {
                ..
            } => Err(self.error_("不支持 exists 查询扩展")),
            UserInputLeaf::Regex {
                ..
            } => Err(self.error_("不支持正则查询扩展（/.../）")),
        }
    }

    /// 转换 `键:值` 形式的字段条件。
    fn convert_field_(
        &mut self,
        field_name: &str,
        literal: &tantivy_query_grammar::UserInputLiteral,
    ) -> Result<Option<u32>, QueryError<A>> {
        let (raw_value, prefix) = split_prefix_(literal);
        let value = raw_value.trim();
        if field_name == "rev" {
            return self.convert_rev_(value, prefix);
        }
        let Some(field) = QueryField::parse_name(field_name) else {
            let mut candidates = self.candidates_(
                crate::schema::FIELDS.iter().map(|field| field.name),
            );
            candidates.push(AbsString::from_str_in(
                "rev",
                A::clone(&self.alloc_),
            ));
            return Err(self
                .format_error_(format_args!("未知查询字段：{field_name}"))
                .with_candidates(candidates));
        };
        if value.is_empty() {
            return Err(
                self.format_error_(format_args!("字段 {field_name} 缺少取值"))
            );
        }
        match field {
            QueryField::Kind => self.convert_kind_(value, prefix),
            QueryField::Tag => self.convert_tag_(value, prefix),
            QueryField::Resolution => self.convert_resolution_(value, prefix),
            QueryField::External => self.convert_external_(value, prefix),
            QueryField::RelationKind => self.convert_relation_kind_(value, prefix),
            _ => self.convert_generic_field_(field, value, prefix),
        }
    }

    /// 转换 `rev` 字段；它不产生过滤节点，只记录目标版本。
    fn convert_rev_(
        &mut self,
        value: &str,
        prefix: bool,
    ) -> Result<Option<u32>, QueryError<A>> {
        if prefix {
            return Err(self.error_("rev 字段不支持前缀匹配"));
        }
        if !is_valid_revision_(value) {
            return Err(self
                .error_("rev 需要提交号（十六进制）或 cidb 版本号 v<编号>")
                .with_candidates(self.candidates_(core::iter::once("<commit>"))));
        }
        if let Some(existing) = &self.revision_
            && existing.as_str() != value
        {
            return Err(self.error_("查询只能指定一个 rev 值"));
        }
        self.revision_ = Some(AbsString::from_str_in(
            value,
            A::clone(&self.alloc_),
        ));
        Ok(None)
    }

    /// 转换 `kind` 字段。
    fn convert_kind_(
        &mut self,
        value: &str,
        prefix: bool,
    ) -> Result<Option<u32>, QueryError<A>> {
        if prefix {
            return Err(self.error_("kind 字段不支持前缀匹配"));
        }
        let Some(kind) = DeclKind::parse_name(value) else {
            let spec = field_spec_("kind");
            return Err(self
                .format_error_(format_args!("未知符号种类：{value}"))
                .with_candidates(self.candidates_(spec.values.iter().copied())));
        };
        let index = self.push_(QueryExpr::Field {
            field: QueryField::Kind,
            value: self.string_(kind.name()),
            prefix: false,
        })?;
        Ok(Some(index))
    }

    /// 转换 `tag` 字段。
    fn convert_tag_(
        &mut self,
        value: &str,
        prefix: bool,
    ) -> Result<Option<u32>, QueryError<A>> {
        if prefix {
            return Err(self.error_("tag 字段不支持前缀匹配"));
        }
        let Some(filter) = parse_tag_filter(value) else {
            let spec = field_spec_("tag");
            return Err(self
                .format_error_(format_args!("非法标签：{value}"))
                .with_candidates(self.candidates_(spec.examples.iter().copied())));
        };
        let mut canonical = self.string_("@");
        canonical.push_str(filter.meta.meta_tag_name());
        if let Some(label) = filter.label {
            canonical.push(' ');
            canonical.push_str(label);
        }
        let index = self.push_(QueryExpr::Field {
            field: QueryField::Tag,
            value: canonical,
            prefix: false,
        })?;
        Ok(Some(index))
    }

    /// 转换 `resolution` 字段。
    fn convert_resolution_(
        &mut self,
        value: &str,
        prefix: bool,
    ) -> Result<Option<u32>, QueryError<A>> {
        if prefix {
            return Err(self.error_("resolution 字段不支持前缀匹配"));
        }
        let Some(resolution) = RelationResolution::parse_name(value) else {
            let spec = field_spec_("resolution");
            return Err(self
                .format_error_(format_args!("未知关系解析状态：{value}"))
                .with_candidates(self.candidates_(spec.values.iter().copied())));
        };
        let index = self.push_(QueryExpr::Field {
            field: QueryField::Resolution,
            value: self.string_(resolution.name()),
            prefix: false,
        })?;
        Ok(Some(index))
    }

    /// 转换 `external` 字段。
    fn convert_external_(
        &mut self,
        value: &str,
        prefix: bool,
    ) -> Result<Option<u32>, QueryError<A>> {
        if prefix {
            return Err(self.error_("external 字段不支持前缀匹配"));
        }
        if !matches!(value, "true" | "false") {
            let spec = field_spec_("external");
            return Err(self
                .format_error_(format_args!(
                    "external 字段只接受 true/false：{value}"
                ))
                .with_candidates(self.candidates_(spec.values.iter().copied())));
        }
        let index = self.push_(QueryExpr::Field {
            field: QueryField::External,
            value: self.string_(value),
            prefix: false,
        })?;
        Ok(Some(index))
    }

    /// 转换 `relation-kind` 字段。
    fn convert_relation_kind_(
        &mut self,
        value: &str,
        prefix: bool,
    ) -> Result<Option<u32>, QueryError<A>> {
        if prefix {
            return Err(self.error_("relation-kind 字段不支持前缀匹配"));
        }
        let Some(kind) = RelationKind::parse_name(value) else {
            let spec = field_spec_("relation-kind");
            return Err(self
                .format_error_(format_args!("未知关系种类：{value}"))
                .with_candidates(self.candidates_(spec.values.iter().copied())));
        };
        let index = self.push_(QueryExpr::Field {
            field: QueryField::RelationKind,
            value: self.string_(kind.name()),
            prefix: false,
        })?;
        Ok(Some(index))
    }

    /// 转换自由文本/关系字段。
    fn convert_generic_field_(
        &mut self,
        field: QueryField,
        value: &str,
        prefix: bool,
    ) -> Result<Option<u32>, QueryError<A>> {
        let index = self.push_(QueryExpr::Field {
            field,
            value: self.string_(value),
            prefix,
        })?;
        Ok(Some(index))
    }
}

/// 返回 schema 中指定字段的说明。
fn field_spec_(name: &str) -> &'static crate::schema::FieldSpec {
    FIELDS
        .iter()
        .find(|spec| spec.name == name)
        .expect("schema 应包含字段")
}

/// 拆出前缀匹配标记；引号内的词尾 `*` 也按前缀处理。
fn split_prefix_(
    literal: &tantivy_query_grammar::UserInputLiteral,
) -> (&str, bool) {
    if literal.prefix {
        return (literal.phrase.as_str(), true);
    }
    if let Some(stripped) = literal.phrase.strip_suffix('*')
        && !stripped.is_empty()
    {
        return (stripped, true);
    }
    (literal.phrase.as_str(), false)
}

/// 校验目标版本写法。
fn is_valid_revision_(value: &str) -> bool {
    if value.is_empty() {
        return false;
    }
    if let Some(number) = value.strip_prefix('v') {
        return !number.is_empty() && number.chars().all(|ch| ch.is_ascii_digit());
    }
    (4usize..=64usize).contains(&value.len())
        && value.chars().all(|ch| ch.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests_ {
    use cqb_core::indexing::{QueryExpr, QueryField};

    use super::*;

    /// 收集 QuerySpec 中所有 Field 叶子。
    fn fields_of_(spec: &QuerySpec<Global>) -> Vec<(QueryField, String, bool)> {
        let mut out = Vec::new();
        for node in &spec.nodes {
            if let QueryExpr::Field {
                field,
                value,
                prefix,
            } = node
            {
                out.push((*field, value.as_str().to_string(), *prefix));
            }
        }
        out
    }

    /// 测试目标：结构化字段、布尔运算、关系字段与 rev 能映射为 QuerySpec。
    /// Test goal: structured fields, boolean operators, relation fields and rev map into
    /// QuerySpec.
    ///
    /// - 手段：解析 `kind:fn name:show`、`domain -display`、`(a OR b) AND c`、
    ///   `referenced-by:"foo::Bar"`、`tag:"@domain label"` 与 `rev:<hex>` 等查询。
    /// - 判定：字段归一化、AND/OR/NOT 节点、关系字段与目标版本均符合预期。
    /// - Method: parse queries such as `kind:fn name:show`, `domain -display`,
    ///   `(a OR b) AND c`, `referenced-by:"foo::Bar"`, `tag:"@domain label"` and
    ///   `rev:<hex>`.
    /// - Verdict: field normalization, AND/OR/NOT nodes, relation fields and the target
    ///   revision all match expectations.
    #[test]
    fn query_adapter_builds_spec_() {
        let spec = parse_query("kind:fn name:show").expect("查询应解析成功");
        assert!(spec.validate().is_ok());
        let fields = fields_of_(&spec);
        assert!(fields.iter().any(|(field, value, prefix)| {
            *field == QueryField::Kind && value == "function" && !*prefix
        }));
        assert!(fields.iter().any(|(field, value, prefix)| {
            *field == QueryField::Name && value == "show" && !*prefix
        }));
        assert!(matches!(
            spec.root_expr(),
            Some(QueryExpr::And {
                children,
            }) if children.len() == 2usize
        ));

        let spec = parse_query("domain -display").expect("查询应解析成功");
        assert!(matches!(
            spec.root_expr(),
            Some(QueryExpr::And {
                children,
            }) if children.len() == 2usize
        ));
        assert!(spec
            .nodes
            .iter()
            .any(|node| matches!(node, QueryExpr::Not { .. })));

        let spec = parse_query("(a OR b) AND c").expect("查询应解析成功");
        assert!(matches!(
            spec.root_expr(),
            Some(QueryExpr::And {
                children,
            }) if children.len() == 2usize
        ));

        let spec =
            parse_query("referenced-by:\"foo::Bar\"").expect("关系查询应解析成功");
        assert!(spec.has_relation());
        let fields = fields_of_(&spec);
        assert!(fields.iter().any(|(field, value, _)| {
            *field == QueryField::ReferencedBy && value == "foo::Bar"
        }));

        let spec = parse_query("tag:\"@domain label\"").expect("标签查询应解析成功");
        let fields = fields_of_(&spec);
        assert!(fields.iter().any(|(field, value, _)| {
            *field == QueryField::Tag && value == "@arch::domain label"
        }));

        let revision = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let spec = parse_query(&format!("kind:struct rev:{revision}")).expect("应解析成功");
        assert_eq!(
            spec.revision.as_ref().map(|value| value.as_str()),
            Some(revision)
        );
        let fields = fields_of_(&spec);
        assert_eq!(fields.len(), 1usize);
    }

    /// 测试目标：非法字段、非法取值与不支持的 Lucene 扩展给出明确错误。
    /// Test goal: unknown fields, invalid values and unsupported Lucene extensions produce
    /// clear errors.
    ///
    /// - 手段：分别解析 `unknown:x`、`kind:nope`、`tag:"@bad label"`、`foo~1`、
    ///   `[a TO b]`、`name:` 与仅包含 `rev` 的查询。
    /// - 判定：全部返回 Err，非法字段错误包含候选字段，语法错误带位置信息。
    /// - Method: parse `unknown:x`, `kind:nope`, `tag:"@bad label"`, `foo~1`,
    ///   `[a TO b]`, `name:` and a rev-only query separately.
    /// - Verdict: all return Err; unknown-field errors list candidates and syntax errors
    ///   carry position information.
    #[test]
    fn query_adapter_reports_errors_() {
        let error = parse_query("unknown:x").expect_err("未知字段应失败");
        assert!(error.message.contains("未知查询字段"));
        assert!(error.candidates.iter().any(|name| name == "kind"));

        let error = parse_query("kind:nope").expect_err("未知种类应失败");
        assert!(error.candidates.iter().any(|name| name == "function"));

        let error = parse_query("tag:\"@bad label\"").expect_err("非法标签应失败");
        assert!(error.message.contains("非法标签"));

        assert!(
            parse_query("\"foo bar\"~2").is_err(),
            "slop 应被拒绝"
        );
        assert!(parse_query("[a TO b]").is_err(), "range 应被拒绝");
        assert!(parse_query("name:").is_err(), "缺少取值应失败");
        assert!(parse_query("rev:abcdef").is_err(), "仅 rev 应失败");

        let error = parse_query("name:\"unterminated").expect_err("语法错误应失败");
        assert!(
            error.position.is_some() || error.candidates.iter().any(|c| c.contains("delimiter")),
            "语法错误应带位置或提示：{error}"
        );
    }

    /// 测试目标：语义关系字段与解析状态/外部/关系种类过滤字段能映射为 QuerySpec。
    /// Test goal: semantic relation fields and resolution/external/relation-kind filters map
    /// into QuerySpec.
    ///
    /// - 手段：解析含 contains/contained-by/depends/depended-by/nests/nested-by/
    ///   external-depends/external-depended-by/resolution/external/relation-kind 的查询，并解析
    ///   非法取值；同时检查 schema 包含这些字段。
    /// - 判定：所有字段保留预期取值（relation-kind 归一化），关系模式为真；非法
    ///   resolution/external/relation-kind 返回带候选的错误；schema JSON 列出全部新字段。
    /// - Method: parse queries using contains/contained-by/depends/depended-by/nests/
    ///   nested-by/external-depends/external-depended-by/resolution/external/relation-kind,
    ///   parse invalid values, and inspect the schema.
    /// - Verdict: all fields keep expected values (relation-kind normalized) and relation mode
    ///   is true; invalid resolution/external/relation-kind return errors with candidates; the
    ///   schema JSON lists every new field.
    #[test]
    fn query_adapter_semantic_fields_() {
        let spec = parse_query(
            "contains:\"demo::A\" contained-by:\"demo::B\" depends:\"demo::C\" depended-by:\"demo::D\" \
             nests:\"demo::E\" nested-by:\"demo::F\" external-depends:\"demo::G\" \
             external-depended-by:std resolution:external external:true relation-kind:type_depends",
        )
        .expect("语义关系字段查询应解析成功");
        assert!(spec.has_relation());
        let fields = fields_of_(&spec);
        for (field, value) in [
            (QueryField::Contains, "demo::A"),
            (QueryField::ContainedBy, "demo::B"),
            (QueryField::Depends, "demo::C"),
            (QueryField::DependedBy, "demo::D"),
            (QueryField::Nests, "demo::E"),
            (QueryField::NestedBy, "demo::F"),
            (QueryField::ExternalDepends, "demo::G"),
            (QueryField::ExternalDependedBy, "std"),
            (QueryField::Resolution, "external"),
            (QueryField::External, "true"),
            (QueryField::RelationKind, "type_depends"),
        ] {
            assert!(
                fields
                    .iter()
                    .any(|(found, found_value, _)| *found == field && found_value == value),
                "字段 {field:?} 应映射为值 {value}"
            );
        }

        for (query, hint) in [
            ("resolution:nope", "resolved"),
            ("external:maybe", "true"),
            ("relation-kind:nope", "type_contains"),
        ] {
            let error = parse_query(query).expect_err("非法过滤值应失败");
            assert!(
                error.candidates.iter().any(|candidate| candidate == hint),
                "{query} 的错误应包含候选 {hint}：{error}"
            );
        }

        let schema = crate::schema::schema_json();
        for name in [
            "contains",
            "contained-by",
            "depends",
            "depended-by",
            "nests",
            "nested-by",
            "external-depends",
            "external-depended-by",
            "resolution",
            "external",
            "relation-kind",
        ] {
            assert!(
                schema.contains(&format!("\"name\":\"{name}\"")),
                "schema 应包含字段 {name}"
            );
        }
    }

    /// 测试目标：字段值与裸词在引号内以 * 结尾时都转换为前缀匹配。
    /// Test goal: field values and bare terms ending in * inside quotes become prefix
    /// matches.
    ///
    /// - 手段：解析 `path:"cidb::db::*"`、`name:"parse_*"` 与裸词 `"foo*"`。
    /// - 判定：字段值为去掉 * 的文本且 prefix=true；裸词查询也以 foo 为前缀且 prefix=true。
    /// - Method: parse `path:"cidb::db::*"`, `name:"parse_*"` and the bare quoted term
    ///   `"foo*"`.
    /// - Verdict: field values drop the trailing star with prefix=true, and the bare term
    ///   becomes a prefix query for foo.
    #[test]
    fn query_adapter_strips_trailing_star_from_quoted_values_() {
        let spec = parse_query("path:\"cidb::db::*\"").expect("查询应解析成功");
        let fields = fields_of_(&spec);
        assert!(fields.iter().any(|(field, value, prefix)| {
            *field == QueryField::Path && value == "cidb::db::" && *prefix
        }));
        let spec = parse_query("name:\"parse_*\"").expect("查询应解析成功");
        let fields = fields_of_(&spec);
        assert!(fields.iter().any(|(field, value, prefix)| {
            *field == QueryField::Name && value == "parse_" && *prefix
        }));
        let spec = parse_query("\"foo*\"").expect("裸词查询应解析成功");
        assert!(matches!(
            spec.root_expr(),
            Some(QueryExpr::Text { value, prefix: true, .. }) if value.as_str() == "foo"
        ));
    }


    /// 测试目标：查询解析与 schema 输出可使用 `BumpListAlloc` 作为 allocator。
    /// Test goal: query parsing and schema output accept `BumpListAlloc` as the allocator.
    ///
    /// - 手段：用 `BumpListAlloc::new(PageSize::P64K)` 调用 `parse_query_with` 与
    ///   `schema_json_in`。
    /// - 判定：解析得到预期节点数，schema 仍包含字段定义，说明自定义 allocator 贯穿类型。
    /// - Method: call `parse_query_with` and `schema_json_in` with
    ///   `BumpListAlloc::new(PageSize::P64K)`.
    /// - Verdict: parsing yields the expected node count and the schema still contains field
    ///   definitions, proving the custom allocator flows through the types.
    #[test]
    fn query_allocates_with_bump_list_alloc_() {
        use bumplist_alloc::{BumpListAlloc, PageSize};

        let alloc = BumpListAlloc::new(PageSize::P64K).expect("P64K 应受支持");
        let spec = parse_query_with("kind:fn name:show", alloc.clone())
            .expect("查询应解析成功");
        assert!(spec.validate().is_ok());
        assert!(spec.nodes.len() >= 2usize);
        let schema = crate::schema::schema_json_in(alloc);
        assert!(schema.as_str().contains("\"name\":\"kind\""));
    }
}
