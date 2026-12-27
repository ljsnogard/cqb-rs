//! 关系目标的语义分类辅助：种类匹配、泛型/原始类型排除、prelude 与外部 crate 归一化。
//!
//! 这些规则是 rs_scan 的事实层启发式：类型路径按关系种类筛选候选符号，泛型参数、
//! `Self` 与原始类型不产生类型依赖边；prelude 名称按固定表映射到定义 crate；未解析
//! 的本地名称保持 unresolved，不能伪装成外部 crate。

use alloc::{collections::BTreeSet, vec::Vec};
use core::alloc::{Allocator, AllocatorClone};

use abs_str::String as AbsString;
use cqb_core::indexing::{DeclKind, RelationKind};

/// 判断声明种类是否属于可被类型路径引用的类型。
pub(crate) fn is_type_kind_(kind: DeclKind) -> bool {
    matches!(
        kind,
        DeclKind::Struct
            | DeclKind::Enum
            | DeclKind::Union
            | DeclKind::Trait
            | DeclKind::TypeAlias
    )
}

/// 判断候选符号种类是否符合关系种类的目标语义。
///
/// `Impl` 符号是同一文件中多个 impl 块的合成节点，不属于可被路径引用的命名空间，
/// 因此任何关系都不匹配它。
pub(crate) fn kind_allows_relation_(kind: RelationKind, target: DeclKind) -> bool {
    if target == DeclKind::Impl {
        return false;
    }
    match kind {
        RelationKind::TypeRef
        | RelationKind::TypeContains
        | RelationKind::SignatureDepends
        | RelationKind::TypeDepends => is_type_kind_(target),
        RelationKind::Calls => target == DeclKind::Function,
        RelationKind::Impl => target == DeclKind::Trait,
        RelationKind::Uses | RelationKind::Contains | RelationKind::Depends => true,
        RelationKind::ExternalDepends => false,
    }
}

/// 判断名称是否属于 Rust 原始类型。
pub(crate) fn is_primitive_name_(name: &str) -> bool {
    matches!(
        name,
        "bool"
            | "char"
            | "str"
            | "u8"
            | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "usize"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "isize"
            | "f32"
            | "f64"
    )
}

/// 固定的 prelude 名称到定义 crate 的映射。
///
/// 只覆盖 Rust 标准 prelude 中无需显式 `use` 即可使用的名称；映射到实际定义它们的
/// 内置 crate（`core`/`alloc`），而不是笼统归到 `std`。其它通过 `use` 导入的名称由
/// 文件级 import 别名展开处理，不在本表中猜测。
pub(crate) fn prelude_crate_(name: &str) -> Option<&'static str> {
    match name {
        "Box" | "String" | "Vec" | "ToOwned" | "ToString" => Some("alloc"),
        "Option" | "Result" | "Clone" | "Copy" | "Send" | "Sync" | "Sized" | "Unpin"
        | "Drop" | "Fn" | "FnMut" | "FnOnce" | "AsRef" | "AsMut" | "Into" | "From"
        | "Default" | "Iterator" | "Extend" | "IntoIterator" | "DoubleEndedIterator"
        | "ExactSizeIterator" | "Ord" | "PartialOrd" | "Eq" | "PartialEq"
        | "FromIterator" | "TryFrom" | "TryInto" => Some("core"),
        _ => None,
    }
}

/// 判断类型路径是否属于泛型参数、`Self` 或原始类型，因而不产生语义边。
pub(crate) fn is_excluded_type_path_<A: Allocator>(
    path: &str,
    generics: &[AbsString<A>],
) -> bool {
    if path == "Self" || path.starts_with("Self::") {
        return true;
    }
    let first = path.split("::").next().unwrap_or(path);
    if generics.iter().any(|name| name.as_str() == first) {
        return true;
    }
    !path.contains("::") && is_primitive_name_(path)
}

/// 判断调用路径是否指向泛型参数、`Self` 或原始类型，因而不产生调用边。
pub(crate) fn is_excluded_call_path_<A: Allocator>(
    path: &str,
    generics: &[AbsString<A>],
) -> bool {
    if path == "Self" || path.starts_with("Self::") {
        return true;
    }
    let first = path.split("::").next().unwrap_or(path);
    generics.iter().any(|name| name.as_str() == first) || is_primitive_name_(first)
}

/// 收集泛型声明中的类型参数名。
pub(crate) fn generic_names_<A: Allocator + Clone>(
    generics: &syn::Generics,
    out: &mut Vec<AbsString<A>, A>,
    alloc: &A,
) {
    for param in &generics.params {
        if let syn::GenericParam::Type(type_param) = param {
            out.push(AbsString::from_str_in(
                &type_param.ident.to_string(),
                A::clone(alloc),
            ));
        }
    }
}

/// 未解析目标的分类结果。
///
/// @ability analyze
/// @domain relation
/// @layer semantic_layer
pub(crate) enum TargetClass_<A: Allocator = alloc::alloc::Global> {
    /// 已确认属于外部 crate，值为归一化后的 crate 根名。
    External(AbsString<A>),
    /// 无法确认属于外部 crate，保持 unresolved 诊断。
    Unresolved,
}

/// 把未能解析到项目符号的外部路径分类为外部 crate 根或保持 unresolved。
///
/// 规则：
/// - `crate`/`self`/`super`/`Self`、原始类型以及任一本地已知根名称（crate、模块、
///   类型、函数等）开头的路径保持 unresolved；
/// - prelude 名称按固定表映射；
/// - 其它含 `::` 的路径取首段作为 crate 根，单段路径只接受内置 crate 名。
pub(crate) fn classify_unresolved_target_<A: AllocatorClone>(
    path: &str,
    local_roots: &BTreeSet<AbsString<A>, A>,
    alloc: &A,
) -> TargetClass_<A> {
    let first = path.split("::").next().unwrap_or(path);
    if path.is_empty()
        || first.is_empty()
        || matches!(first, "crate" | "self" | "super" | "Self")
        || is_primitive_name_(first)
        || local_roots.contains(first)
    {
        return TargetClass_::Unresolved;
    }
    if let Some(crate_name) = prelude_crate_(path) {
        return TargetClass_::External(AbsString::from_str_in(crate_name, A::clone(alloc)));
    }
    if path.contains("::") || matches!(first, "std" | "core" | "alloc" | "proc_macro") {
        return TargetClass_::External(AbsString::from_str_in(first, A::clone(alloc)));
    }
    TargetClass_::Unresolved
}

#[cfg(test)]
mod tests_ {
    use cqb_core::indexing::{DeclKind, RelationKind};

    use super::*;

    /// 测试目标：关系种类只匹配对应的目标符号种类，并排除同名 impl 合成符号。
    /// Test goal: relation kinds only match their target symbol kinds and exclude
    /// synthetic impl symbols with the same name.
    ///
    /// - 手段：分别对 TypeRef/Calls/Impl 传入类型/函数/trait/impl 种类；构造泛型与原始类型
    ///   排除判断。
    /// - 判定：TypeRef 命中类型且拒绝函数与 impl；Calls 命中函数；Impl 命中 trait；
    ///   泛型参数与原始类型被排除。
    /// - Method: pass type/function/trait/impl kinds to TypeRef/Calls/Impl and exercise
    ///   generic/primitive exclusion.
    /// - Verdict: TypeRef matches types but rejects functions/impls; Calls matches
    ///   functions; Impl matches traits; generics and primitives are excluded.
    #[test]
    fn kind_and_type_filters_() {
        assert!(kind_allows_relation_(
            RelationKind::TypeRef,
            DeclKind::Struct
        ));
        assert!(!kind_allows_relation_(
            RelationKind::TypeRef,
            DeclKind::Function
        ));
        assert!(!kind_allows_relation_(
            RelationKind::TypeRef,
            DeclKind::Impl
        ));
        assert!(kind_allows_relation_(RelationKind::Calls, DeclKind::Function));
        assert!(!kind_allows_relation_(
            RelationKind::Calls,
            DeclKind::Impl
        ));
        assert!(kind_allows_relation_(RelationKind::Impl, DeclKind::Trait));
        assert!(!kind_allows_relation_(
            RelationKind::Impl,
            DeclKind::Struct
        ));
        let generics = [AbsString::from_str_in("T", alloc::alloc::Global)];
        assert!(is_excluded_type_path_("T", &generics));
        assert!(is_excluded_type_path_("T::Assoc", &generics));
        assert!(is_excluded_type_path_("u32", &generics));
        assert!(is_excluded_type_path_("Self", &generics));
        assert!(!is_excluded_type_path_("Vec", &generics));
    }

    /// 测试目标：未解析路径按固定 prelude 表与本地根名称区分外部 crate 和诊断。
    /// Test goal: unresolved paths separate external crates from diagnostics via the
    /// fixed prelude table and local root names.
    ///
    /// - 手段：对 `String`、`Result`、`std::path::Path`、`serde::Serialize`、本地已知名称
    ///   `Local`、未知单段名 `Unknown` 与 `crate::x` 调用分类函数。
    /// - 判定：prelude 映射到 alloc/core，外部路径取 crate 根，本地/未知/相对路径保持
    ///   unresolved。
    /// - Method: classify `String`, `Result`, `std::path::Path`, `serde::Serialize`, a known
    ///   local name, an unknown single name and `crate::x`.
    /// - Verdict: prelude names map to alloc/core, external paths take the crate root, and
    ///   local/unknown/relative paths stay unresolved.
    #[test]
    fn external_target_classification_() {
        let mut roots = BTreeSet::new();
        roots.insert(AbsString::from_str_in("Local", alloc::alloc::Global));
        let external = |path: &str| match classify_unresolved_target_(
            path,
            &roots,
            &alloc::alloc::Global,
        ) {
            TargetClass_::External(crate_name) => Some(crate_name),
            TargetClass_::Unresolved => None,
        };
        assert_eq!(external("String").as_deref(), Some("alloc"));
        assert_eq!(external("Result").as_deref(), Some("core"));
        assert_eq!(external("std::path::Path").as_deref(), Some("std"));
        assert_eq!(external("serde::Serialize").as_deref(), Some("serde"));
        assert_eq!(external("std").as_deref(), Some("std"));
        assert_eq!(external("Local"), None);
        assert_eq!(external("Local::inner"), None);
        assert_eq!(external("Unknown"), None);
        assert_eq!(external("crate::x"), None);
        assert_eq!(external("u32"), None);
    }
}
