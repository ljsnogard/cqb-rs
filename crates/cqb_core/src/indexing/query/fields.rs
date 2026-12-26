//! 查询字段定义。

use crate::wire_enum::impl_wire_string_enum_;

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

