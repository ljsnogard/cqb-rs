//! 类型化查询协议：DSL 适配层与 cidb 共用的 [`QuerySpec`] 及 HTTP 查询请求/响应。

use alloc::{alloc::Global, vec::Vec};
use core::alloc::Allocator;

use denco_macro::{Decode, Encode};

use crate::{
    labels::MetaLabel,
    wire_enum::impl_wire_string_enum_,
};

use super::{
    model::TagKind,
    symbol::{
        CheckStatus, RelationKind, RelationResolution, RelationSnapshot, SymbolSnapshot,
        VersionInfo,
    },
};

/// 查询中可用的结构化字段。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum QueryField {
    /// 符号种类。
    Kind,
    /// 符号名。
    Name,
    /// crate/module 全路径。
    Path,
    /// crate 名。
    Crate,
    /// 文件级模块路径。
    Module,
    /// 源文件路径。
    File,
    /// 标签；值为 `@meta::value` 或 `@meta::value label` 形式。
    Tag,
    /// 符号使用了什么（出向引用关系）。
    References,
    /// 符号在哪里被使用（入向引用关系）。
    ReferencedBy,
    /// 符号调用了什么（出向调用关系）。
    Calls,
    /// 符号被谁调用（入向调用关系）。
    CalledBy,
    /// trait 被哪些类型实现（指向 trait 的 impl 关系）。
    Implements,
    /// 类型实现了哪些 trait（以类型为源符号的 impl 关系）。
    ImplementedBy,
    /// 类型包含什么（出向 `TypeContains` 关系）。
    Contains,
    /// 类型被谁包含（入向 `TypeContains` 关系）。
    ContainedBy,
    /// 符号依赖什么（出向 `SignatureDepends`/`TypeDepends` 关系）。
    Depends,
    /// 符号被谁依赖（入向 `SignatureDepends`/`TypeDepends` 关系）。
    DependedBy,
    /// 词法包含什么（出向 `Contains` 关系）。
    Nests,
    /// 被谁词法包含（入向 `Contains` 关系）。
    NestedBy,
    /// 外部 crate 依赖（出向 `ExternalDepends` 关系）。
    ExternalDepends,
    /// 被哪些项目符号依赖（入向 `ExternalDepends` 关系，目标为外部 crate）。
    ExternalDependedBy,
    /// 按关系解析状态过滤（仅关系查询模式）。
    Resolution,
    /// 按目标是否为外部 crate 过滤（仅关系查询模式）。
    External,
    /// 按关系种类过滤（仅关系查询模式）。
    RelationKind,
}

impl_wire_string_enum_!(QueryField, {
    Kind => "kind",
    Name => "name",
    Path => "path",
    Crate => "crate",
    Module => "module",
    File => "file",
    Tag => "tag",
    References => "references",
    ReferencedBy => "referenced-by",
    Calls => "calls",
    CalledBy => "called-by",
    Implements => "implements",
    ImplementedBy => "implemented-by",
    Contains => "contains",
    ContainedBy => "contained-by",
    Depends => "depends",
    DependedBy => "depended-by",
    Nests => "nests",
    NestedBy => "nested-by",
    ExternalDepends => "external-depends",
    ExternalDependedBy => "external-depended-by",
    Resolution => "resolution",
    External => "external",
    RelationKind => "relation-kind",
});

impl QueryField {
    /// 该字段是否查询关系边。
    pub const fn is_relation(&self) -> bool {
        matches!(
            self,
            QueryField::References
                | QueryField::ReferencedBy
                | QueryField::Calls
                | QueryField::CalledBy
                | QueryField::Implements
                | QueryField::ImplementedBy
                | QueryField::Contains
                | QueryField::ContainedBy
                | QueryField::Depends
                | QueryField::DependedBy
                | QueryField::Nests
                | QueryField::NestedBy
                | QueryField::ExternalDepends
                | QueryField::ExternalDependedBy
                | QueryField::Resolution
                | QueryField::External
                | QueryField::RelationKind
        )
    }
}

/// 类型化查询表达式节点。
///
/// 表达式以 arena 形式存放在 [`QuerySpec::nodes`] 中：布尔节点的 `children` /
/// `child` 是节点下标，且必须指向编号更小的节点（后序排列），因此不会形成环。
/// [`QuerySpec::validate`] 会校验这一不变量。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub enum QueryExpr<A: Allocator = Global> {
    /// 裸词全文搜索。
    Text {
        /// 搜索词。
        value: abs_str::String<A>,
        /// 是否来自引号包围的短语。
        phrase: bool,
        /// 是否为前缀匹配。
        prefix: bool,
    },
    /// 字段过滤。
    Field {
        /// 字段。
        field: QueryField,
        /// 字段值。
        value: abs_str::String<A>,
        /// 是否为前缀匹配。
        prefix: bool,
    },
    /// 逻辑与。
    And {
        /// 子表达式。
        children: Vec<u32, A>,
    },
    /// 逻辑或。
    Or {
        /// 子表达式。
        children: Vec<u32, A>,
    },
    /// 逻辑非。
    Not {
        /// 子表达式下标。
        child: u32,
    },
}

/// 一次类型化查询的完整规格。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct QuerySpec<A: Allocator = Global> {
    /// 表达式节点表，按后序排列。
    pub nodes: Vec<QueryExpr<A>, A>,
    /// 根节点下标。
    pub root: u32,
    /// 目标版本（提交号，或 cidb 的 `v<编号>`）。
    pub revision: Option<abs_str::String<A>>,
    /// 最多返回的结果数。
    pub limit: Option<u64>,
    /// 跳过的结果数。
    pub offset: Option<u64>,
}

impl<A: Allocator> QuerySpec<A> {
    /// 返回指定下标的表达式节点。
    pub fn node(&self, index: u32) -> Option<&QueryExpr<A>> {
        self.nodes.get(usize::try_from(index).ok()?)
    }

    /// 返回根节点。
    pub fn root_expr(&self) -> Option<&QueryExpr<A>> {
        self.node(self.root)
    }

    /// 校验表达式结构：根节点存在、子节点下标更小、布尔节点非空、文本值非空。
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.nodes.is_empty() {
            return Err("查询表达式为空");
        }
        let root = usize::try_from(self.root).map_err(|_| "查询根节点下标非法")?;
        if root >= self.nodes.len() {
            return Err("查询根节点越界");
        }
        for (index, node) in self.nodes.iter().enumerate() {
            let child_valid = |child: u32| -> bool {
                usize::try_from(child)
                    .map(|child| child < index)
                    .unwrap_or(false)
            };
            match node {
                QueryExpr::Text {
                    value, ..
                } => {
                    if value.as_str().is_empty() {
                        return Err("全文搜索词不能为空");
                    }
                }
                QueryExpr::Field {
                    value, ..
                } => {
                    if value.as_str().is_empty() {
                        return Err("查询字段值不能为空");
                    }
                }
                QueryExpr::And {
                    children,
                }
                | QueryExpr::Or {
                    children,
                } => {
                    if children.is_empty() {
                        return Err("布尔查询节点不能没有子表达式");
                    }
                    if !children.iter().all(|child| child_valid(*child)) {
                        return Err("查询子节点下标非法或存在环");
                    }
                }
                QueryExpr::Not {
                    child,
                } => {
                    if !child_valid(*child) {
                        return Err("查询 NOT 子节点下标非法或存在环");
                    }
                }
            }
        }
        Ok(())
    }

    /// 判断从根节点可达的表达式是否包含关系字段。
    pub fn has_relation(&self) -> bool {
        if self.root_expr().is_none() {
            return false;
        }
        let mut pending = alloc::vec::Vec::new();
        pending.push(self.root);
        while let Some(index) = pending.pop() {
            let Some(node) = self.node(index) else {
                continue;
            };
            match node {
                QueryExpr::Text { .. } => {}
                QueryExpr::Field {
                    field, ..
                } => {
                    if field.is_relation() {
                        return true;
                    }
                }
                QueryExpr::And {
                    children,
                }
                | QueryExpr::Or {
                    children,
                } => {
                    pending.extend(children.iter().copied());
                }
                QueryExpr::Not {
                    child,
                } => pending.push(*child),
            }
        }
        false
    }
}

/// HTTP 查询请求。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct QueryRequest<A: Allocator = Global> {
    /// 文本查询表达式；与 `spec` 二者必须且只能提供一个。
    pub query: Option<abs_str::String<A>>,
    /// 类型化查询规格；与 `query` 二者必须且只能提供一个。
    pub spec: Option<QuerySpec<A>>,
    /// 覆盖文本查询的目标版本。
    pub revision: Option<abs_str::String<A>>,
    /// 覆盖最大返回数。
    pub limit: Option<u64>,
    /// 覆盖跳过数。
    pub offset: Option<u64>,
}

/// 关系方向。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum RelationDirection {
    /// 以给定符号为源。
    Outgoing,
    /// 以给定符号为目标。
    Incoming,
}

impl_wire_string_enum_!(RelationDirection, {
    Outgoing => "outgoing",
    Incoming => "incoming",
});

/// cidb 关系查询参数。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct RelationQuery<A: Allocator = Global> {
    /// 作为查询主体的符号名或全路径。
    pub symbol: abs_str::String<A>,
    /// 关系方向。
    pub direction: RelationDirection,
    /// 限定关系类型；为 `None` 时使用引用关系集合。
    pub kind: Option<RelationKind>,
    /// 目标版本。
    pub revision: Option<abs_str::String<A>>,
    /// 最多返回的结果数。
    pub limit: Option<u64>,
    /// 跳过的结果数。
    pub offset: Option<u64>,
}

/// 一条符号命中。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct SymbolHit<A: Allocator = Global> {
    /// 命中的符号。
    pub symbol: SymbolSnapshot<A>,
    /// 命中所在版本（提交号或 `v<编号>`）。
    pub revision: Option<abs_str::String<A>>,
}

/// 一条关系命中。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct RelationHit<A: Allocator = Global> {
    /// 关系边本身。
    pub relation: RelationSnapshot<A>,
    /// 关系源符号。
    pub source: SymbolSnapshot<A>,
    /// 关系目标符号；目标为外部路径或未解析时为 `None`。
    pub target: Option<SymbolSnapshot<A>>,
    /// 命中所在版本（提交号或 `v<编号>`）。
    pub revision: Option<abs_str::String<A>>,
}

/// 查询结果项。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
#[allow(clippy::large_enum_variant)]
pub enum QueryResult<A: Allocator = Global> {
    /// 符号结果。
    Symbol(SymbolHit<A>),
    /// 关系结果。
    Relation(RelationHit<A>),
}

/// 查询响应。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct QueryResponse<A: Allocator = Global> {
    /// 原始文本查询；类型化查询时为 `None`。
    pub query: Option<abs_str::String<A>>,
    /// 实际查询的版本。
    pub revision: Option<abs_str::String<A>>,
    /// 当前页结果。
    pub results: Vec<QueryResult<A>, A>,
    /// 满足条件的总结果数。
    pub total: u64,
}

/// `/deps` 任意度数依赖查询的默认最大深度。
pub const DEPS_DEFAULT_MAX_DEPTH: u32 = 5u32;

/// `/deps` 任意度数依赖查询允许的最大深度上限。
pub const DEPS_MAX_DEPTH: u32 = 32u32;

/// `/deps` 任意度数依赖查询请求。
///
/// `direction` 缺省为 outgoing；`kinds` 缺省为 TypeContains、SignatureDepends、
/// TypeDepends；`max_depth` 缺省为 [`DEPS_DEFAULT_MAX_DEPTH`] 且不得超过
/// [`DEPS_MAX_DEPTH`]；`include_external` 缺省为 false。`include_external` 为 true 时
/// 额外允许遍历 ExternalDepends 边并返回外部 crate 终点，外部 crate 不继续展开。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct DepsRequest<A: Allocator = Global> {
    /// 起点符号名或全路径（类型或函数）。
    pub symbol: abs_str::String<A>,
    /// 遍历方向；`None` 表示 outgoing。
    pub direction: Option<RelationDirection>,
    /// 允许遍历的关系种类；`None` 或空列表表示默认语义依赖种类。
    pub kinds: Option<Vec<RelationKind, A>>,
    /// 最大深度；1 表示直接边，`None` 表示默认值。
    pub max_depth: Option<u32>,
    /// 是否包含并遍历外部 crate 终点的依赖边。
    pub include_external: Option<bool>,
    /// 目标版本（提交号或 `v<编号>`）。
    pub revision: Option<abs_str::String<A>>,
}

/// `/deps` 响应中的一条最短依赖路径。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct DepsEntry<A: Allocator = Global> {
    /// 终点符号（项目符号全路径或外部 crate 根名）。
    pub symbol: abs_str::String<A>,
    /// 最短度数：1 为直接边，2 为经过一条中间边。
    pub degree: u32,
    /// 从起点到终点的最短路径，包含起点与终点。
    pub path: Vec<abs_str::String<A>, A>,
    /// 路径最后一条边的关系种类。
    pub kind: RelationKind,
    /// 路径最后一条边的解析状态。
    pub resolution: RelationResolution,
}

/// `/deps` 任意度数依赖查询响应。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct DepsResponse<A: Allocator = Global> {
    /// 请求的起点符号。
    pub symbol: abs_str::String<A>,
    /// 实际遍历方向。
    pub direction: RelationDirection,
    /// 实际查询的版本。
    pub revision: Option<abs_str::String<A>>,
    /// 实际使用的最大深度。
    pub max_depth: u32,
    /// 实际是否包含外部 crate。
    pub include_external: bool,
    /// 依赖结果条目，按最短度数与符号稳定排序。
    pub entries: Vec<DepsEntry<A>, A>,
    /// 条目总数。
    pub total: u64,
}

/// 符号历史中的一个变化类别。
///
/// @ability search
/// @domain history
/// @layer model_layer
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum HistoryChange {
    /// 新增。
    Added,
    /// 删除。
    Removed,
    /// 内容更新。
    Updated,
    /// 位置移动。
    Moved,
    /// 改名或路径变化。
    Renamed,
    /// 无变化。
    Unchanged,
}

impl_wire_string_enum_!(HistoryChange, {
    Added => "added",
    Removed => "removed",
    Updated => "updated",
    Moved => "moved",
    Renamed => "renamed",
    Unchanged => "unchanged",
});

/// 符号历史中的一项。
///
/// @ability search
/// @domain history
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct SymbolHistoryEntry<A: Allocator = Global> {
    /// 版本信息。
    pub version: VersionInfo<A>,
    /// 该版本中的符号；删除时可为 `None`。
    pub symbol: Option<SymbolSnapshot<A>>,
    /// 相对上一版本的变化类别。
    pub change: HistoryChange,
}

/// HTTP 历史查询请求。
///
/// @ability search
/// @domain history
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct HistoryRequest<A: Allocator = Global> {
    /// 符号名或全路径。
    pub symbol: abs_str::String<A>,
    /// 只查询到该版本为止。
    pub revision: Option<abs_str::String<A>>,
}

/// HTTP 历史查询响应。
///
/// @ability search
/// @domain history
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct HistoryResponse<A: Allocator = Global> {
    /// 查询的符号。
    pub symbol: abs_str::String<A>,
    /// 查询截止版本。
    pub revision: Option<abs_str::String<A>>,
    /// 历史条目。
    pub entries: Vec<SymbolHistoryEntry<A>, A>,
    /// 条目总数。
    pub total: u64,
}

/// `/health` 的响应。
///
/// @ability indexing, search
/// @domain index
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct HealthResponse<A: Allocator = Global> {
    /// 是否已经索引过至少一个版本。
    pub indexed: bool,
    /// 当前版本。
    pub version: Option<VersionInfo<A>>,
    /// 当前版本的符号数。
    pub symbols: u64,
    /// 当前版本的关系数。
    pub relations: u64,
    /// 历史版本数。
    pub versions: u64,
    /// 当前版本的检查状态。
    pub check: CheckStatus,
}

/// 解析后的标签过滤条件。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TagFilter<'a> {
    /// 标签类别（元标签或用户标签）。
    pub kind: TagKind,
    /// 元标签部分。
    pub meta: MetaLabel,
    /// 用户标签名；元标签为 `None`。
    pub label: Option<&'a str>,
}

/// 解析标签查询值。
///
/// 接受以下形式（前导 `@` 可省略）：
/// - `role::define` / `@role::define`：元标签；
/// - `domain label` / `@domain label` / `@arch::domain label`：用户标签；
/// - `define` / `@define`：以取值名书写的元标签。
pub fn parse_tag_filter(text: &str) -> Option<TagFilter<'_>> {
    let text = text.trim();
    let text = text.strip_prefix('@').unwrap_or(text);
    if text.is_empty() {
        return None;
    }
    let mut parts = text.splitn(2usize, char::is_whitespace);
    let meta_text = parts.next()?.trim();
    let label = parts.next().map(str::trim);
    let meta = if meta_text.contains("::") {
        let (category, value) = meta_text.split_once("::")?;
        MetaLabel::from_meta_tag(category, value)?
    } else {
        MetaLabel::from_value_name(meta_text)?
    };
    match label {
        Some(label) if !label.is_empty() && !label.chars().any(char::is_whitespace) => {
            Some(TagFilter {
                kind: TagKind::User,
                meta,
                label: Some(label),
            })
        }
        Some(_) => None,
        None => Some(TagFilter {
            kind: TagKind::Meta,
            meta,
            label: None,
        }),
    }
}
