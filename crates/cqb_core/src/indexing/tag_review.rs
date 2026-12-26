//! 标签审核协议：标签状态、审核动作与缺失标签查询消息。
//!
//! `rs_scan` 扫描出的标签先作为原始证据保存；只有审核决策为
//! [`TagStatus::Approved`] 或 [`TagStatus::Locked`] 的标签才作为有效标签参与查询与
//! 架构分析。本模块定义 `cqb_svr` 与 `cqb_navi` GUI 之间的标签审核 HTTP 协议。

use alloc::{alloc::Global, vec::Vec};
use core::alloc::Allocator;

use denco_macro::{Decode, Encode};

use crate::{
    indexing::{
        model::{DeclKind, TagOccurrence},
        symbol::{SymbolId, SymbolSnapshot},
    },
    labels::MetaLabel,
    wire_enum::impl_wire_string_enum_,
};

/// 标签在审核流程中的状态。
///
/// @ability model
/// @domain tag
/// @layer model_layer
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum TagStatus {
    /// 扫描到但尚未审核，不作为有效标签。
    Pending,
    /// 已批准；同一标签仍存在于当前版本时生效。
    Approved,
    /// 已锁定；不受后续扫描是否继续产出该标签影响。
    Locked,
    /// 已删除/抑制；即使扫描再次产出也不生效。
    Deleted,
}

impl_wire_string_enum_!(TagStatus, {
    Pending => "pending",
    Approved => "approved",
    Locked => "locked",
    Deleted => "deleted",
});

impl TagStatus {
    /// 该状态是否表示标签有效。
    pub const fn is_effective(&self) -> bool {
        matches!(self, TagStatus::Approved | TagStatus::Locked)
    }
}

/// 对标签执行的审核动作。
///
/// @ability model
/// @domain tag
/// @layer model_layer
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum TagAction {
    /// 批准标签生效。
    Approve,
    /// 锁定标签，使其不依赖当前扫描结果持续有效。
    Lock,
    /// 删除标签并抑制其生效。
    Delete,
}

impl_wire_string_enum_!(TagAction, {
    Approve => "approve",
    Lock => "lock",
    Delete => "delete",
});

impl TagAction {
    /// 返回该动作执行后标签进入的状态。
    pub const fn resulting_status(&self) -> TagStatus {
        match self {
            TagAction::Approve => TagStatus::Approved,
            TagAction::Lock => TagStatus::Locked,
            TagAction::Delete => TagStatus::Deleted,
        }
    }
}

/// 标签审核列表请求。
///
/// @ability model
/// @domain tag
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct TagListRequest<A: Allocator = Global> {
    /// 目标版本；缺省为当前版本。
    pub revision: Option<abs_str::String<A>>,
    /// 只返回指定状态的标签；缺省返回全部状态。
    pub status: Option<TagStatus>,
    /// 最多返回的条目数。
    pub limit: Option<u64>,
    /// 跳过的条目数。
    pub offset: Option<u64>,
}

/// 一条标签审核记录。
///
/// @ability model
/// @domain tag
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct TagReviewEntry<A: Allocator = Global> {
    /// 标签所属符号。
    pub symbol: SymbolSnapshot<A>,
    /// 标签出现（锁定记录可能来自最近一次审核时的位置）。
    pub tag: TagOccurrence<A>,
    /// 当前审核状态。
    pub status: TagStatus,
}

/// 标签审核列表响应。
///
/// @ability model
/// @domain tag
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct TagListResponse<A: Allocator = Global> {
    /// 实际查询的版本。
    pub revision: Option<abs_str::String<A>>,
    /// 当前页条目。
    pub entries: Vec<TagReviewEntry<A>, A>,
    /// 满足条件的总条目数。
    pub total: u64,
}

/// 标签审核动作请求。
///
/// @ability model
/// @domain tag
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct TagReviewRequest<A: Allocator = Global> {
    /// 目标版本；缺省为当前版本。
    pub revision: Option<abs_str::String<A>>,
    /// 标签所属符号身份。
    pub symbol: SymbolId<A>,
    /// 待审核的标签出现；其位置同时作为决策的最近位置。
    pub tag: TagOccurrence<A>,
    /// 审核动作。
    pub action: TagAction,
}

/// 标签审核动作响应。
///
/// @ability model
/// @domain tag
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct TagReviewResponse<A: Allocator = Global> {
    /// 实际查询的版本。
    pub revision: Option<abs_str::String<A>>,
    /// 动作执行后的标签状态。
    pub status: TagStatus,
}

/// 缺失标签查询请求。
///
/// `kinds` 为空时使用 [`default_tag_gap_kinds`]；`required` 为空时使用
/// [`default_tag_gap_required`]。
///
/// @ability model
/// @domain tag
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct TagGapRequest<A: Allocator = Global> {
    /// 目标版本；缺省为当前版本。
    pub revision: Option<abs_str::String<A>>,
    /// 需要检查的符号种类；空表示默认建模对象。
    pub kinds: Vec<DeclKind, A>,
    /// 要求存在的元标签类别；空表示 `@ability/@domain/@layer`。
    pub required: Vec<MetaLabel, A>,
    /// 最多返回的条目数。
    pub limit: Option<u64>,
    /// 跳过的条目数。
    pub offset: Option<u64>,
}

/// 一条缺失标签记录。
///
/// @ability model
/// @domain tag
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct TagGapEntry<A: Allocator = Global> {
    /// 缺失标签的符号。
    pub symbol: SymbolSnapshot<A>,
    /// 该符号缺少的元标签类别。
    pub missing: Vec<MetaLabel, A>,
}

/// 缺失标签查询响应。
///
/// @ability model
/// @domain tag
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct TagGapResponse<A: Allocator = Global> {
    /// 实际查询的版本。
    pub revision: Option<abs_str::String<A>>,
    /// 当前页条目。
    pub entries: Vec<TagGapEntry<A>, A>,
    /// 满足条件的总条目数。
    pub total: u64,
}

/// 缺失标签查询的默认符号种类：类型声明与函数。
///
/// @ability model
/// @domain tag
/// @layer model_layer
pub const fn default_tag_gap_kinds() -> [DeclKind; 6usize] {
    [
        DeclKind::Struct,
        DeclKind::Enum,
        DeclKind::Union,
        DeclKind::Trait,
        DeclKind::TypeAlias,
        DeclKind::Function,
    ]
}

/// 缺失标签查询的默认要求元标签：`@ability`、`@domain`、`@layer`。
///
/// @ability model
/// @domain tag
/// @layer model_layer
pub const fn default_tag_gap_required() -> [MetaLabel; 3usize] {
    [
        MetaLabel::Arch(crate::labels::ArchLabel::Ability),
        MetaLabel::Arch(crate::labels::ArchLabel::Domain),
        MetaLabel::Arch(crate::labels::ArchLabel::Layer),
    ]
}
