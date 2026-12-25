//! 版本化的符号、关系、标签与变化追踪协议。
//!
//! 这些类型是 rs_scan 与 cidb 之间的新协议：rs_scan 产出当前版本的完整快照或相对
//! 父版本的增量，cidb 负责以版本为单位持久化与查询。旧的声明协议
//! [`DeclSnapshot`](super::model::DeclSnapshot) 仍保留，并可通过
//! [`symbol_from_decl`] 迁移为新模型。

use alloc::{alloc::Global, vec::Vec};
use core::{alloc::Allocator, fmt, hash::{Hash, Hasher}};

use abs_str::String;
use denco_macro::{Decode, Encode};

use crate::wire_enum::impl_wire_string_enum_;

use super::model::{
    DeclId, DeclKind, DeclSnapshot, SourceSpan, TagOccurrence,
};

/// 符号在某个版本中的稳定身份。
///
/// 身份由源文件、声明种类与文件内语法路径组成；改名、移动文件或路径变化会在
/// 差异计算中被识别为 [`SymbolChange::Renamed`] / [`SymbolChange::Moved`]。
///
/// @ability model
/// @domain symbol
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct SymbolId<A: Allocator = Global> {
    /// 源文件路径。
    pub file: String<A>,
    /// 符号种类。
    pub kind: DeclKind,
    /// 文件内语法路径。
    pub path: Vec<String<A>, A>,
}

impl<A: Allocator> SymbolId<A> {
    /// 判断两个符号身份是否相同。
    pub fn eq_id(&self, other: &Self) -> bool {
        self.file.as_str() == other.file.as_str()
            && self.kind == other.kind
            && self.path.len() == other.path.len()
            && self
                .path
                .iter()
                .zip(other.path.iter())
                .all(|(left, right)| left.as_str() == right.as_str())
    }
}

impl<A: Allocator> PartialEq for SymbolId<A> {
    fn eq(&self, other: &Self) -> bool {
        self.eq_id(other)
    }
}

impl<A: Allocator> Eq for SymbolId<A> {}

impl<A: Allocator> Hash for SymbolId<A> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.file.as_str().hash(state);
        self.kind.hash(state);
        for part in &self.path {
            part.as_str().hash(state);
        }
    }
}

impl<A: Allocator> From<DeclId<A>> for SymbolId<A> {
    fn from(decl: DeclId<A>) -> Self {
        Self {
            file: decl.file,
            kind: decl.kind,
            path: decl.path,
        }
    }
}

impl<A: Allocator> From<SymbolId<A>> for DeclId<A> {
    fn from(symbol: SymbolId<A>) -> Self {
        Self {
            file: symbol.file,
            kind: symbol.kind,
            path: symbol.path,
        }
    }
}

/// 声明的可见性。
///
/// @ability model
/// @domain symbol
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode, Eq, PartialEq)]
#[denco(tagged)]
pub enum Visibility<A: Allocator = Global> {
    /// `pub`。
    Public,
    /// 无可见性修饰符（私有）。
    Private,
    /// `pub(crate)`。
    Crate,
    /// `pub(super)`。
    Super,
    /// `pub(self)`。
    Self_,
    /// 其他 `pub(in path)` 形式。
    Restricted(String<A>),
}

/// 一个被索引的代码符号。
///
/// @ability model
/// @domain symbol
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct SymbolSnapshot<A: Allocator = Global> {
    /// 符号身份。
    pub id: SymbolId<A>,
    /// 符号名；impl 块取被实现的类型基名。
    pub name: String<A>,
    /// crate/module 全路径，例如 `cqb_core::indexing::SymbolId`。
    pub full_path: String<A>,
    /// 所属 crate 名；无法判断时为 `None`。
    pub crate_name: Option<String<A>>,
    /// 文件级模块路径，按段存储。
    pub module_path: Vec<String<A>, A>,
    /// 可见性。
    pub visibility: Visibility<A>,
    /// 折叠空白后的签名头部文本。
    pub signature: String<A>,
    /// 关联文档正文（多行文档以换行连接）。
    pub doc: String<A>,
    /// 整个声明的位置。
    pub span: SourceSpan<A>,
    /// 关联的标签。
    pub tags: Vec<TagOccurrence<A>, A>,
    /// 内容指纹（不含位置与自身名字）。
    pub fingerprint: u64,
}

/// 关系边类型。
///
/// @ability model
/// @domain relation
/// @layer model_layer
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum RelationKind {
    /// AST 包含关系。
    Contains,
    /// impl 关系。
    Impl,
    /// use/路径依赖引用。
    Uses,
    /// 函数/方法调用。
    Calls,
    /// 类型引用。
    TypeRef,
    /// crate/module 依赖。
    Depends,
    /// 类型包含：类型 A 的字段或枚举变体类型中出现项目类型 B。
    TypeContains,
    /// 函数签名依赖：函数 F 的参数或返回类型中出现项目类型 P。
    SignatureDepends,
    /// 类型依赖：关联函数的签名依赖提升到所属类型或 trait。
    TypeDepends,
    /// 外部 crate 依赖：任意关系指向项目外目标时归一化到外部 crate。
    ExternalDepends,
}

impl_wire_string_enum_!(RelationKind, {
    Contains => "contains",
    Impl => "impl",
    Uses => "uses",
    Calls => "calls",
    TypeRef => "type_ref",
    Depends => "depends",
    TypeContains => "type_contains",
    SignatureDepends => "signature_depends",
    TypeDepends => "type_depends",
    ExternalDepends => "external_depends",
});

/// 关系目标的解析状态。
///
/// @ability model
/// @domain relation
/// @layer model_layer
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum RelationResolution {
    /// 已解析到当前快照中的符号。
    Resolved,
    /// 目标已确认属于外部 crate，`RelationTarget::External` 中保存 crate 根名。
    External,
    /// 未能解析；保留为显式外部路径节点。
    Unresolved,
}

impl_wire_string_enum_!(RelationResolution, {
    Resolved => "resolved",
    External => "external",
    Unresolved => "unresolved",
});

/// 关系边的目标：内部符号或外部路径。
///
/// @ability model
/// @domain relation
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub enum RelationTarget<A: Allocator = Global> {
    /// 已解析到符号身份的目标。
    Symbol(SymbolId<A>),
    /// 外部 crate 根名（解析状态为 external）或未解析的原始路径文本（unresolved）。
    External(String<A>),
}

impl<A: Allocator> RelationTarget<A> {
    /// 判断两个关系目标是否相同。
    pub fn eq_target(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Symbol(left), Self::Symbol(right)) => left.eq_id(right),
            (Self::External(left), Self::External(right)) => left.as_str() == right.as_str(),
            _ => false,
        }
    }
}

impl<A: Allocator> PartialEq for RelationTarget<A> {
    fn eq(&self, other: &Self) -> bool {
        self.eq_target(other)
    }
}

impl<A: Allocator> Eq for RelationTarget<A> {}

/// 一条符号间或到外部路径的关系边。
///
/// @ability model
/// @domain relation
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct RelationSnapshot<A: Allocator = Global> {
    /// 关系源符号。
    pub source: SymbolId<A>,
    /// 关系目标。
    pub target: RelationTarget<A>,
    /// 关系类型。
    pub kind: RelationKind,
    /// 解析状态。
    pub resolution: RelationResolution,
    /// 关系发生位置（如 call、use、类型引用或声明的位置）。
    pub span: SourceSpan<A>,
}

/// 构建检查状态。
///
/// @ability analyze, report
/// @domain diagnostic
/// @layer model_layer
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum CheckStatus {
    /// 检查通过。
    Passed,
    /// 检查失败（存在编译错误）。
    Failed,
    /// 未运行检查。
    Skipped,
}

impl_wire_string_enum_!(CheckStatus, {
    Passed => "passed",
    Failed => "failed",
    Skipped => "skipped",
});

/// cargo 诊断级别。
///
/// @ability analyze, report
/// @domain diagnostic
/// @layer model_layer
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum DiagnosticLevel {
    /// 错误。
    Error,
    /// 警告。
    Warning,
    /// 提示。
    Note,
}

impl_wire_string_enum_!(DiagnosticLevel, {
    Error => "error",
    Warning => "warning",
    Note => "note",
});

/// 一条来自 `cargo check` 的诊断摘要。
///
/// @ability analyze, report
/// @domain diagnostic
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct CheckDiagnostic<A: Allocator = Global> {
    /// 级别。
    pub level: DiagnosticLevel,
    /// 诊断说明。
    pub message: String<A>,
    /// 诊断位置；没有位置时为 `None`。
    pub span: Option<SourceSpan<A>>,
}

/// 一次索引版本的元数据。
///
/// @ability report, indexing
/// @domain index
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct VersionMeta<A: Allocator = Global> {
    /// 仓库标识（当前为仓库根路径或仓库名的文本表示）。
    pub repo: String<A>,
    /// 分支名。
    pub branch: String<A>,
    /// 提交号；工作区快照可以为 `None`，兼容 SHA-256 64 位哈希。
    pub commit: Option<String<A>>,
    /// 父提交号。
    pub parent: Option<String<A>>,
    /// 创建时间（Unix 秒）。
    pub created_at: u64,
    /// 是否为工作区（可能包含未提交修改）版本。
    pub workspace: bool,
    /// 构建检查状态。
    pub check: CheckStatus,
}

/// 一个具体版本的编号与元数据。
///
/// @ability report, indexing
/// @domain index
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct VersionInfo<A: Allocator = Global> {
    /// cidb 分配的自增版本号。
    pub id: u64,
    /// 版本元数据。
    pub meta: VersionMeta<A>,
    /// 是否为当前版本。
    pub current: bool,
}

/// 一个版本的完整符号、关系与标签快照。
///
/// @ability report, indexing
/// @domain index
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct Snapshot<A: Allocator = Global> {
    /// 版本元数据。
    pub meta: VersionMeta<A>,
    /// 当前版本的全部符号。
    pub symbols: Vec<SymbolSnapshot<A>, A>,
    /// 当前版本的全部关系。
    pub relations: Vec<RelationSnapshot<A>, A>,
    /// 构建检查诊断。
    pub diagnostics: Vec<CheckDiagnostic<A>, A>,
}

/// 单条符号的变化。
///
/// @ability report, indexing
/// @domain symbol
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub enum SymbolChange<A: Allocator = Global> {
    /// 新增符号。
    Added(SymbolSnapshot<A>),
    /// 删除符号。
    Removed(SymbolSnapshot<A>),
    /// 同一身份的符号内容变化。
    Updated {
        /// 旧符号。
        old: SymbolSnapshot<A>,
        /// 新符号。
        new: SymbolSnapshot<A>,
    },
    /// 同一身份的符号位置变化。
    Moved {
        /// 旧符号。
        old: SymbolSnapshot<A>,
        /// 新符号。
        new: SymbolSnapshot<A>,
    },
    /// 符号改名或跨文件/路径移动。
    Renamed {
        /// 旧符号。
        old: SymbolSnapshot<A>,
        /// 新符号。
        new: SymbolSnapshot<A>,
    },
}

/// 单条关系的变化。
///
/// @ability report, indexing
/// @domain relation
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub enum RelationChange<A: Allocator = Global> {
    /// 新增关系。
    Added(RelationSnapshot<A>),
    /// 删除关系。
    Removed(RelationSnapshot<A>),
    /// 关系解析状态或属性变化。
    Updated {
        /// 旧关系。
        old: RelationSnapshot<A>,
        /// 新关系。
        new: RelationSnapshot<A>,
    },
    /// 关系位置变化。
    Moved {
        /// 旧关系。
        old: RelationSnapshot<A>,
        /// 新关系。
        new: RelationSnapshot<A>,
    },
    /// 关系端点因符号改名/移动而变化。
    Renamed {
        /// 旧关系。
        old: RelationSnapshot<A>,
        /// 新关系。
        new: RelationSnapshot<A>,
    },
}

/// 相对父版本的增量。
///
/// @ability report, indexing
/// @domain index
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct Delta<A: Allocator = Global> {
    /// 父版本提交号；为 `None` 时 cidb 使用当前版本作为父版本。
    pub base: Option<String<A>>,
    /// 新版本元数据。
    pub head: VersionMeta<A>,
    /// 符号变化。
    pub symbol_changes: Vec<SymbolChange<A>, A>,
    /// 关系变化。
    pub relation_changes: Vec<RelationChange<A>, A>,
    /// 构建检查诊断。
    pub diagnostics: Vec<CheckDiagnostic<A>, A>,
}

/// 提交给 cqb_svr 的索引请求。
///
/// @ability report, indexing
/// @domain index
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub enum IndexRequest<A: Allocator = Global> {
    /// 完整快照（初始化或全量重算）。
    Snapshot(Snapshot<A>),
    /// 相对父版本的增量。
    Delta(Delta<A>),
}

/// 索引请求的响应。
///
/// @ability report, indexing
/// @domain index
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct IndexResponse<A: Allocator = Global> {
    /// 本次应用的新增/更新/删除项数量。
    pub applied: u64,
    /// 当前版本信息。
    pub version: VersionInfo<A>,
    /// 当前版本的符号数。
    pub symbols: u64,
    /// 当前版本的关系数。
    pub relations: u64,
}

/// 把旧的声明快照迁移为符号快照。
///
/// 旧协议不包含 crate/module 路径、可见性与签名，因此这些字段使用保守的默认值：
/// `full_path` 由语法路径以 `::` 连接，可见性为私有，签名为空，文档为空。
pub fn symbol_from_decl<A: Allocator + Clone>(
    decl: DeclSnapshot<A>,
    alloc: &A,
) -> SymbolSnapshot<A> {
    let mut full_path = String::new_in(A::clone(alloc));
    for (index, part) in decl.id.path.iter().enumerate() {
        if index > 0usize {
            full_path.push_str("::");
        }
        full_path.push_str(part.as_str());
    }
    SymbolSnapshot {
        id: decl.id.into(),
        name: decl
            .name
            .unwrap_or_else(|| String::from_str_in("", A::clone(alloc))),
        full_path,
        crate_name: None,
        module_path: Vec::new_in(A::clone(alloc)),
        visibility: Visibility::Private,
        signature: String::from_str_in("", A::clone(alloc)),
        doc: String::from_str_in("", A::clone(alloc)),
        span: decl.span,
        tags: decl.tags,
        fingerprint: decl.fingerprint,
    }
}

/// 判断两个符号位置是否相同。
fn span_eq_<A: Allocator>(left: &SourceSpan<A>, right: &SourceSpan<A>) -> bool {
    left.file.as_str() == right.file.as_str()
        && left.range.start == right.range.start
        && left.range.end == right.range.end
        && left.start.line == right.start.line
        && left.start.column == right.start.column
        && left.end.line == right.end.line
        && left.end.column == right.end.column
}

/// 对比两份符号快照，产出符号级变化。
///
/// 匹配顺序：
/// 1. 身份（[`SymbolId`]）相同：指纹不同为 [`SymbolChange::Updated`]，只有位置
///    变化为 [`SymbolChange::Moved`]，否则不变；
/// 2. 剩余项按“同符号种类 + 同内容指纹”唯一配对为 [`SymbolChange::Renamed`]；
/// 3. 仍未匹配的旧项为 [`SymbolChange::Removed`]，新项为 [`SymbolChange::Added`]。
pub fn diff_symbols<A: Allocator + Clone>(
    old: &[SymbolSnapshot<A>],
    new: &[SymbolSnapshot<A>],
    alloc: &A,
) -> Vec<SymbolChange<A>, A> {
    let mut old_matched = Vec::new_in(A::clone(alloc));
    old_matched.resize(old.len(), false);
    let mut new_matched = Vec::new_in(A::clone(alloc));
    new_matched.resize(new.len(), false);
    let mut changes = Vec::new_in(A::clone(alloc));

    for old_index in 0..old.len() {
        for new_index in 0..new.len() {
            if new_matched[new_index]
                || !old[old_index].id.eq_id(&new[new_index].id)
            {
                continue;
            }
            old_matched[old_index] = true;
            new_matched[new_index] = true;
            let old_snapshot = &old[old_index];
            let new_snapshot = &new[new_index];
            if old_snapshot.fingerprint == new_snapshot.fingerprint {
                if !span_eq_(&old_snapshot.span, &new_snapshot.span) {
                    changes.push(SymbolChange::Moved {
                        old: old_snapshot.clone(),
                        new: new_snapshot.clone(),
                    });
                }
            } else {
                changes.push(SymbolChange::Updated {
                    old: old_snapshot.clone(),
                    new: new_snapshot.clone(),
                });
            }
            break;
        }
    }

    for old_index in 0..old.len() {
        if old_matched[old_index] {
            continue;
        }
        let old_snapshot = &old[old_index];
        let mut candidate = None;
        let mut count = 0usize;
        for new_index in 0..new.len() {
            if new_matched[new_index] {
                continue;
            }
            let new_snapshot = &new[new_index];
            if new_snapshot.id.kind == old_snapshot.id.kind
                && new_snapshot.fingerprint == old_snapshot.fingerprint
            {
                count += 1usize;
                candidate = Some(new_index);
            }
        }
        if count == 1usize
            && let Some(new_index) = candidate
        {
            old_matched[old_index] = true;
            new_matched[new_index] = true;
            changes.push(SymbolChange::Renamed {
                old: old_snapshot.clone(),
                new: new[new_index].clone(),
            });
        }
    }

    for old_index in 0..old.len() {
        if !old_matched[old_index] {
            changes.push(SymbolChange::Removed(old[old_index].clone()));
        }
    }
    for new_index in 0..new.len() {
        if !new_matched[new_index] {
            changes.push(SymbolChange::Added(new[new_index].clone()));
        }
    }
    changes
}

/// 查找符号在符号变化表中的新身份映射。
fn remap_symbol_id_<A: Allocator + Clone>(
    id: &SymbolId<A>,
    changes: &[SymbolChange<A>],
) -> Option<SymbolId<A>> {
    for change in changes {
        if let SymbolChange::Renamed { old, new } = change
            && old.id.eq_id(id)
        {
            return Some(new.id.clone());
        }
    }
    None
}

/// 用符号改名映射改写关系端点。
fn remap_relation_<A: Allocator + Clone>(
    relation: &RelationSnapshot<A>,
    changes: &[SymbolChange<A>],
    alloc: &A,
) -> RelationSnapshot<A> {
    let source = remap_symbol_id_(&relation.source, changes).unwrap_or_else(|| relation.source.clone());
    let target = match &relation.target {
        RelationTarget::Symbol(id) => RelationTarget::Symbol(
            remap_symbol_id_(id, changes).unwrap_or_else(|| id.clone()),
        ),
        RelationTarget::External(path) => {
            RelationTarget::External(String::from_str_in(path.as_str(), A::clone(alloc)))
        }
    };
    RelationSnapshot {
        source,
        target,
        kind: relation.kind,
        resolution: relation.resolution,
        span: relation.span.clone(),
    }
}

/// 判断两条关系的端点与类型是否相同（忽略解析状态与位置）。
fn relation_endpoints_eq_<A: Allocator>(
    left: &RelationSnapshot<A>,
    right: &RelationSnapshot<A>,
) -> bool {
    left.kind == right.kind && left.source == right.source && left.target == right.target
}

/// 对比两份关系快照，产出关系级变化。
///
/// 关系的身份由 `(kind, source, target)` 决定；符号改名会先把旧关系的端点映射到
/// 新符号身份，再与新的关系匹配。匹配后按位置、解析状态与端点变化区分
/// [`RelationChange::Moved`]、[`RelationChange::Updated`] 与
/// [`RelationChange::Renamed`]。
pub fn diff_relations<A: Allocator + Clone>(
    old: &[RelationSnapshot<A>],
    new: &[RelationSnapshot<A>],
    symbol_changes: &[SymbolChange<A>],
    alloc: &A,
) -> Vec<RelationChange<A>, A> {
    let mut new_matched = Vec::new_in(A::clone(alloc));
    new_matched.resize(new.len(), false);
    let mut old_matched = Vec::new_in(A::clone(alloc));
    old_matched.resize(old.len(), false);
    let mut changes = Vec::new_in(A::clone(alloc));

    for old_index in 0..old.len() {
        let old_relation = &old[old_index];
        let mapped = remap_relation_(old_relation, symbol_changes, alloc);
        let mut candidate = None;
        for new_index in 0..new.len() {
            if new_matched[new_index] {
                continue;
            }
            let new_relation = &new[new_index];
            if relation_endpoints_eq_(&mapped, new_relation) {
                candidate = Some(new_index);
                break;
            }
        }
        let Some(new_index) = candidate else {
            continue;
        };
        old_matched[old_index] = true;
        new_matched[new_index] = true;
        let new_relation = &new[new_index];
        let renamed = mapped.source != old_relation.source
            || mapped.target != old_relation.target;
        if renamed {
            changes.push(RelationChange::Renamed {
                old: old_relation.clone(),
                new: new_relation.clone(),
            });
        } else if old_relation.resolution != new_relation.resolution {
            changes.push(RelationChange::Updated {
                old: old_relation.clone(),
                new: new_relation.clone(),
            });
        } else if !span_eq_(&old_relation.span, &new_relation.span) {
            changes.push(RelationChange::Moved {
                old: old_relation.clone(),
                new: new_relation.clone(),
            });
        }
    }

    for old_index in 0..old.len() {
        if !old_matched[old_index] {
            changes.push(RelationChange::Removed(old[old_index].clone()));
        }
    }
    for new_index in 0..new.len() {
        if !new_matched[new_index] {
            changes.push(RelationChange::Added(new[new_index].clone()));
        }
    }
    changes
}

/// 由新旧完整快照计算增量。
///
/// 增量的 `base` 取旧快照的提交号；`head`、诊断取新快照。父版本定位失败时由
/// cidb 在应用增量时报告。
pub fn delta_from_snapshots<A: Allocator + Clone>(
    old: &Snapshot<A>,
    new: &Snapshot<A>,
    alloc: &A,
) -> Delta<A> {
    let symbol_changes = diff_symbols(&old.symbols, &new.symbols, alloc);
    let relation_changes =
        diff_relations(&old.relations, &new.relations, &symbol_changes, alloc);
    Delta {
        base: old.meta.commit.clone(),
        head: new.meta.clone(),
        symbol_changes,
        relation_changes,
        diagnostics: new.diagnostics.clone(),
    }
}

impl<A: Allocator> fmt::Display for Visibility<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Visibility::Public => f.write_str("pub"),
            Visibility::Private => f.write_str("private"),
            Visibility::Crate => f.write_str("pub(crate)"),
            Visibility::Super => f.write_str("pub(super)"),
            Visibility::Self_ => f.write_str("pub(self)"),
            Visibility::Restricted(path) => write!(f, "pub(in {})", path.as_str()),
        }
    }
}
