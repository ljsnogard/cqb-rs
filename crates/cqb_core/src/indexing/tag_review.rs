//! 标签词汇表协议：用户标签词汇表、词汇表锁定、审核动作与缺失标签查询消息。
//!
//! `rs_scan` 扫描出的用户标签先作为出现记录保存；用户标签词汇表（`tag_vocabulary`）汇总
//! 所有搜集到的用户标签，每个 `(元标签类别, 标签名)` 只出现一次。批准是词汇表级的：某个
//! 词汇表标签被批准后，其所有出现位置一并生效。元标签（如 `@role::define`）是引擎内置
//! 枚举，不进入用户标签词汇表。

use alloc::{alloc::Global, vec::Vec};
use core::alloc::Allocator;

use denco_macro::{Decode, Encode};

use crate::{
    indexing::{
        model::{DeclKind, TagOccurrence},
        symbol::SymbolSnapshot,
    },
    labels::MetaLabel,
    wire_enum::impl_wire_string_enum_,
};

/// 标签的批准状态。
///
/// 用户标签在词汇表中默认为 `Pending`（未批准）；批准后为 `Approved`，所有出现位置
/// 一并生效。元标签不使用词汇表，始终有效。
///
/// @ability model
/// @domain tag
/// @layer model_layer
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum TagStatus {
    /// 未批准；标签出现已记录，但不作为有效标签。
    Pending,
    /// 已批准；该标签的全部出现作为有效标签。
    Approved,
}

impl_wire_string_enum_!(TagStatus, {
    Pending => "pending",
    Approved => "approved",
});

impl TagStatus {
    /// 该状态是否表示标签有效。
    pub const fn is_effective(&self) -> bool {
        matches!(self, TagStatus::Approved)
    }
}

/// 对词汇表标签执行的审核动作。
///
/// @ability model
/// @domain tag
/// @layer model_layer
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum TagAction {
    /// 批准词汇表标签，使其全部出现生效。
    Approve,
    /// 从词汇表删除标签，使其出现不再生效。
    Delete,
}

impl_wire_string_enum_!(TagAction, {
    Approve => "approve",
    Delete => "delete",
});

/// 标签词汇表列表请求。
///
/// @ability model
/// @domain tag
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct TagListRequest<A: Allocator = Global> {
    /// 统计出现次数与查看未收录标签的目标版本；缺省为当前版本。
    pub revision: Option<abs_str::String<A>>,
    /// 只返回指定状态的标签；缺省返回全部状态。
    pub status: Option<TagStatus>,
    /// 最多返回的条目数。
    pub limit: Option<u64>,
    /// 跳过的条目数。
    pub offset: Option<u64>,
}

/// 标签词汇表中的一个唯一用户标签。
///
/// @ability model
/// @domain tag
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct TagVocabularyEntry<A: Allocator = Global> {
    /// 元标签类别（如 `arch::domain`）。
    pub meta: MetaLabel,
    /// 用户标签名（如 `label`）。
    pub label: abs_str::String<A>,
    /// 批准状态。
    pub status: TagStatus,
    /// 所查版本中的标签出现次数。
    pub occurrences: u64,
    /// 是否已经收录在用户标签词汇表中；锁定期间扫描到的新标签为 `false`。
    pub in_vocabulary: bool,
}

/// 标签词汇表列表响应。
///
/// @ability model
/// @domain tag
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct TagListResponse<A: Allocator = Global> {
    /// 实际查询的版本。
    pub revision: Option<abs_str::String<A>>,
    /// 用户标签词汇表当前是否锁定。
    pub locked: bool,
    /// 当前页唯一用户标签条目。
    pub entries: Vec<TagVocabularyEntry<A>, A>,
    /// 满足条件的总条目数。
    pub total: u64,
}

/// 词汇表标签审核请求。
///
/// @ability model
/// @domain tag
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct TagReviewRequest<A: Allocator = Global> {
    /// 元标签类别。
    pub meta: MetaLabel,
    /// 用户标签名。
    pub label: abs_str::String<A>,
    /// 审核动作。
    pub action: TagAction,
}

/// 词汇表标签审核响应。
///
/// @ability model
/// @domain tag
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct TagReviewResponse<A: Allocator = Global> {
    /// 被审核的元标签类别。
    pub meta: MetaLabel,
    /// 被审核的用户标签名。
    pub label: abs_str::String<A>,
    /// 审核后的状态；删除后该标签已不在词汇表中，因此为 `None`。
    pub status: Option<TagStatus>,
    /// 用户标签词汇表当前是否锁定。
    pub locked: bool,
}

/// 词汇表锁定/解锁请求。
///
/// @ability model
/// @domain tag
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct TagVocabularyLockRequest {
    /// `true` 锁定词汇表（禁止新增条目），`false` 解锁。
    pub locked: bool,
}

/// 词汇表锁定/解锁响应。
///
/// @ability model
/// @domain tag
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct TagVocabularyLockResponse {
    /// 操作后的词汇表锁定状态。
    pub locked: bool,
}

/// 一条用户标签出现记录。
///
/// @ability model
/// @domain tag
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct TagOccurrenceEntry<A: Allocator = Global> {
    /// 标签所属符号。
    pub symbol: SymbolSnapshot<A>,
    /// 标签出现及其位置。
    pub tag: TagOccurrence<A>,
    /// 该标签当前的批准状态。
    pub status: TagStatus,
}

/// 用户标签出现位置查询请求。
///
/// @ability model
/// @domain tag
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct TagOccurrenceRequest<A: Allocator = Global> {
    /// 目标版本；缺省为当前版本。
    pub revision: Option<abs_str::String<A>>,
    /// 元标签类别。
    pub meta: MetaLabel,
    /// 用户标签名。
    pub label: abs_str::String<A>,
    /// 最多返回的条目数。
    pub limit: Option<u64>,
    /// 跳过的条目数。
    pub offset: Option<u64>,
}

/// 用户标签出现位置查询响应。
///
/// @ability model
/// @domain tag
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct TagOccurrenceResponse<A: Allocator = Global> {
    /// 实际查询的版本。
    pub revision: Option<abs_str::String<A>>,
    /// 当前页出现记录。
    pub entries: Vec<TagOccurrenceEntry<A>, A>,
    /// 满足条件的总出现次数。
    pub total: u64,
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
