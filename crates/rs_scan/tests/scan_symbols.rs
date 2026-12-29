//! `rs_scan` 符号、关系与快照集成测试。

extern crate alloc;

use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use alloc::vec::Vec as AllocVec;
use core::alloc::Allocator;

use bumplist_alloc::{BumpListAlloc, PageSize};
use cqb_core::{
    indexing::{
        CheckStatus, DeclKind, RelationKind, RelationResolution, RelationTarget, SymbolSnapshot,
        VersionMeta,
    },
    labels::{ArchLabel, MetaLabel, RoleLabel},
};
use cqb_rs_scan::{
    Scanner,
    protocol::snapshot_of_outlines_ref,
};

/// 创建测试用临时目录。
async fn test_dir_() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "cqb_rs_scan_symbols_test_{}_{}",
        std::process::id(),
        id
    ));
    compio::fs::create_dir_all(&path)
        .await
        .expect("创建临时目录应成功");
    path
}

/// 用 compio 写入测试文件。
async fn write_file_(path: &Path, text: &str) {
    let compio::buf::BufResult(result, _) =
        compio::fs::write(path, text.as_bytes().to_vec()).await;
    result.expect("写入测试文件应成功");
}

/// 构造测试用 snapshot 元数据。
fn meta_<A: Allocator + Clone>(alloc: &A) -> VersionMeta<A> {
    VersionMeta {
        repo: abs_str::String::from_str_in("test", A::clone(alloc)),
        branch: abs_str::String::from_str_in("dev", A::clone(alloc)),
        commit: Some(abs_str::String::from_str_in(
            "0123456789abcdef",
            A::clone(alloc),
        )),
        parent: None,
        created_at: 0,
        workspace: false,
        check: CheckStatus::Skipped,
    }
}

/// 查找指定种类与路径的符号。
fn find_symbol_<'a>(
    symbols: &'a [SymbolSnapshot<BumpListAlloc>],
    kind: DeclKind,
    path: &[&str],
) -> &'a SymbolSnapshot<BumpListAlloc> {
    symbols
        .iter()
        .find(|symbol| {
            symbol.id.kind == kind
                && symbol
                    .id
                    .path
                    .iter()
                    .map(|part| part.as_str())
                    .eq(path.iter().copied())
        })
        .unwrap_or_else(|| panic!("未找到符号：{kind:?} {path:?}"))
}

/// 测试目标：扫描得到模块/结构体/trait/impl/方法符号，以及包含、impl 与调用关系。
/// Test goal: scanning yields module/struct/trait/impl/method symbols plus contains,
/// impl and call relations.
///
/// - 手段：构造临时 crate（`Cargo.toml` 与 `src/lib.rs`），源码包含文件级标签、结构体、
///   trait、两个 impl、调用 helper 的方法以及 helper 函数，扫描后构建版本快照。
/// - 判定：根模块带文件级标签，结构体/trait/impl/方法/函数符号齐全；`impl Show for Demo`
///   产生指向 trait Show 的已解析 impl 边；方法中的 `helper()` 产生已解析调用边。
/// - Method: create a temp crate with `Cargo.toml` and `src/lib.rs` containing file-level
///   tags, a struct, a trait, two impls, methods calling helper and a helper fn; scan and
///   build a version snapshot.
/// - Verdict: the root module carries file-level tags and all symbols exist; `impl Show
///   for Demo` yields a resolved impl edge to trait Show; calls to `helper()` yield
///   resolved call edges.
#[compio::test]
async fn scan_symbols_and_relations_() {
    let root = test_dir_().await;
    compio::fs::create_dir_all(root.join("src"))
        .await
        .expect("创建 src 应成功");
    write_file_(
        &root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .await;
    let source = "//! @arch::layer\n\
/// @role::define\n\
pub struct Demo;\n\
\n\
pub trait Show {\n\
    /// @ability display\n\
    fn show(&self);\n\
}\n\
\n\
impl Show for Demo {\n\
    fn show(&self) {\n\
        helper();\n\
    }\n\
}\n\
\n\
impl Demo {\n\
    /// @role::operate\n\
    pub fn run(&self) {\n\
        helper();\n\
    }\n\
}\n\
\n\
fn helper() {}\n";
    write_file_(&root.join("src/lib.rs"), source).await;
    let files = vec![root.join("src/lib.rs")];
    let alloc = BumpListAlloc::new(PageSize::P64K).expect("P64K 应受支持");
    let mut scanner = Scanner::new_in_async(&root, alloc.clone())
        .await
        .expect("创建扫描器应成功");
    scanner
        .scan_all_async(&files)
        .await
        .expect("扫描应成功");
    let outline = scanner.outlines().next().expect("应存在文件轮廓");
    let root_symbol = find_symbol_(&outline.symbols, DeclKind::Module, &[]);
    assert_eq!(root_symbol.name.as_str(), "demo");
    assert_eq!(root_symbol.full_path.as_str(), "demo");
    assert!(root_symbol.tags.iter().any(|tag| {
        tag.kind == cqb_rs_scan::TagKind::Meta
            && tag.meta == MetaLabel::Arch(ArchLabel::Layer)
    }));

    let demo = find_symbol_(&outline.symbols, DeclKind::Struct, &["Demo"]);
    assert_eq!(demo.full_path.as_str(), "demo::Demo");
    assert!(demo.tags.iter().any(|tag| {
        tag.kind == cqb_rs_scan::TagKind::Meta
            && tag.meta == MetaLabel::Role(RoleLabel::Define)
    }));
    find_symbol_(&outline.symbols, DeclKind::Trait, &["Show"]);
    find_symbol_(&outline.symbols, DeclKind::Impl, &["Demo", "Show"]);
    find_symbol_(&outline.symbols, DeclKind::Impl, &["Demo"]);
    find_symbol_(&outline.symbols, DeclKind::Function, &["Demo", "run"]);
    find_symbol_(&outline.symbols, DeclKind::Function, &["helper"]);
    let trait_show = find_symbol_(&outline.symbols, DeclKind::Trait, &["Show"]);
    let show_fn = find_symbol_(&outline.symbols, DeclKind::Function, &["Show", "show"]);
    assert_eq!(show_fn.full_path.as_str(), "demo::Show::show");

    let impl_relation = outline
        .relations
        .iter()
        .find(|relation| {
            relation.kind == RelationKind::Impl
                && relation
                    .source
                    .path
                    .iter()
                    .map(|part| part.as_str())
                    .eq(["Demo", "Show"])
        })
        .expect("应存在 impl 关系");
    assert_eq!(impl_relation.resolution, RelationResolution::Resolved);
    assert!(
        matches!(
            &impl_relation.target,
            RelationTarget::Symbol(id) if id.eq_id(&trait_show.id)
        ),
        "impl 边应解析到 trait Show"
    );

    let calls = outline
        .relations
        .iter()
        .filter(|relation| {
            relation.kind == RelationKind::Calls
                && relation.resolution == RelationResolution::Resolved
        })
        .count();
    assert!(calls >= 2usize, "两个方法都应产生已解析调用边：{calls}");

    let snapshot = snapshot_of_outlines_ref(
        scanner.outlines(),
        meta_(&alloc),
        AllocVec::new_in(alloc.clone()),
        &alloc,
    );
    assert!(snapshot.symbols.len() >= 8usize);
    assert!(snapshot.relations.iter().any(|relation| {
        relation.kind == RelationKind::Contains
            && relation.source.eq_id(&root_symbol.id)
            && matches!(
                &relation.target,
                RelationTarget::Symbol(id) if id.eq_id(&demo.id)
            )
    }));
    let _ = std::fs::remove_dir_all(&root);
}

/// 测试目标：`mod inner;` 的模块符号与 `src/inner.rs` 根模块建立跨文件包含关系。
/// Test goal: the module symbol for `mod inner;` gets a cross-file contains relation to
/// the root module of `src/inner.rs`.
///
/// - 手段：构造含 `pub mod inner;` 的 `src/lib.rs` 与含 `pub fn f` 的 `src/inner.rs`，
///   扫描两个文件并构建版本快照。
/// - 判定：存在从 `inner` 模块符号（文件 `src/lib.rs`）指向 `src/inner.rs` 根模块符号
///   的已解析 contains 边。
/// - Method: create `src/lib.rs` with `pub mod inner;` and `src/inner.rs` with `pub fn
///   f`, scan both and build a snapshot.
/// - Verdict: a resolved contains edge runs from the `inner` module symbol in
///   `src/lib.rs` to the root module symbol of `src/inner.rs`.
#[compio::test]
async fn cross_file_module_contains_() {
    let root = test_dir_().await;
    compio::fs::create_dir_all(root.join("src"))
        .await
        .expect("创建 src 应成功");
    write_file_(
        &root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .await;
    write_file_(&root.join("src/lib.rs"), "pub mod inner;\n").await;
    write_file_(&root.join("src/inner.rs"), "pub fn f() {}\n").await;
    let files = vec![root.join("src/lib.rs"), root.join("src/inner.rs")];
    let alloc = BumpListAlloc::new(PageSize::P64K).expect("P64K 应受支持");
    let mut scanner = Scanner::new_in_async(&root, alloc.clone())
        .await
        .expect("创建扫描器应成功");
    scanner
        .scan_all_async(&files)
        .await
        .expect("扫描应成功");
    let snapshot = snapshot_of_outlines_ref(
        scanner.outlines(),
        meta_(&alloc),
        AllocVec::new_in(alloc.clone()),
        &alloc,
    );
    let relation = snapshot
        .relations
        .iter()
        .find(|relation| {
            relation.kind == RelationKind::Contains
                && relation.resolution == RelationResolution::Resolved
                && relation.source.file.as_str() == "src/lib.rs"
                && relation
                    .source
                    .path
                    .iter()
                    .map(|part| part.as_str())
                    .eq(["inner"])
                && matches!(
                    &relation.target,
                    RelationTarget::Symbol(id)
                        if id.file.as_str() == "src/inner.rs"
                            && id.kind == DeclKind::Module
                            && id.path.is_empty()
                )
        })
        .expect("应存在跨文件模块包含关系");
    assert_eq!(relation.resolution, RelationResolution::Resolved);
    let _ = std::fs::remove_dir_all(&root);
}

/// 测试目标：同一类型的多个 inherent impl 块产生唯一符号身份，不导致索引键冲突。
/// Test goal: multiple inherent impl blocks for one type get unique symbol identities and
/// do not collide on index keys.
///
/// - 手段：构造含两个 `impl Dup` 块（分别有方法 a、b）的临时 crate，扫描并检查符号表。
/// - 判定：两个 Impl 符号的路径不同且都包含各自方法；所有符号的 (file, kind, path) 键唯一。
/// - Method: create a temp crate containing two `impl Dup` blocks (methods a and b), scan
///   it and inspect the symbol table.
/// - Verdict: the two Impl symbols have different paths and each contains its method; all
///   (file, kind, path) symbol keys are unique.
#[compio::test]
async fn duplicate_impl_blocks_get_unique_keys_() {
    let root = test_dir_().await;
    compio::fs::create_dir_all(root.join("src"))
        .await
        .expect("创建 src 应成功");
    write_file_(
        &root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .await;
    let source = "pub struct Dup;\n\
impl Dup {\n\
    pub fn a(&self) {}\n\
}\n\
impl Dup {\n\
    pub fn b(&self) {}\n\
}\n";
    write_file_(&root.join("src/lib.rs"), source).await;
    let files = vec![root.join("src/lib.rs")];
    let alloc = BumpListAlloc::new(PageSize::P64K).expect("P64K 应受支持");
    let mut scanner = Scanner::new_in_async(&root, alloc.clone())
        .await
        .expect("创建扫描器应成功");
    scanner
        .scan_all_async(&files)
        .await
        .expect("扫描应成功");
    let outline = scanner.outlines().next().expect("应存在文件轮廓");
    let impls: Vec<_> = outline
        .symbols
        .iter()
        .filter(|symbol| symbol.id.kind == DeclKind::Impl)
        .collect();
    assert_eq!(impls.len(), 2usize, "应有两个 Impl 符号");
    assert_ne!(impls[0].id.path, impls[1].id.path, "Impl 路径应不同");
    for method in ["a", "b"] {
        find_symbol_(&outline.symbols, DeclKind::Function, &["Dup", method]);
    }
    for (index, left) in outline.symbols.iter().enumerate() {
        for right in &outline.symbols[index + 1usize..] {
            assert!(
                !left.id.eq_id(&right.id),
                "符号键应唯一：{:?}",
                left.id.path
            );
        }
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// 测试目标：本地类型引用不会被同名 impl 符号干扰，始终解析到类型符号。
/// Test goal: local type references are not shadowed by same-name impl symbols and
/// always resolve to type symbols.
///
/// - 手段：构造含 `MetaLabel` 枚举（变体引用 `RoleLabel`/`ArchLabel`）、`SymbolId`
///   结构体（字段引用 `DeclKind`）以及同名的 `impl RoleLabel`/`impl DeclKind` 的临时
///   crate，扫描后构建版本快照。
/// - 判定：从 `MetaLabel` 到 `RoleLabel`/`ArchLabel`、从 `SymbolId` 到 `DeclKind` 的
///   `TypeRef` 均为 resolved 且目标为对应类型符号，而不是 unresolved External 或 impl。
/// - Method: create a temp crate with a `MetaLabel` enum referencing `RoleLabel`/`ArchLabel`,
///   a `SymbolId` struct referencing `DeclKind`, plus same-name `impl RoleLabel`/`impl
///   DeclKind` blocks; scan and build a snapshot.
/// - Verdict: the TypeRef edges from `MetaLabel` to `RoleLabel`/`ArchLabel` and from
///   `SymbolId` to `DeclKind` are resolved to the matching type symbols, not unresolved
///   externals or impls.
#[compio::test]
async fn local_type_refs_ignore_same_name_impls_() {
    let root = test_dir_().await;
    compio::fs::create_dir_all(root.join("src"))
        .await
        .expect("创建 src 应成功");
    write_file_(
        &root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .await;
    let source = "pub enum DeclKind { Struct }\n\
pub struct SymbolId { pub kind: DeclKind }\n\
pub enum RoleLabel { Define }\n\
pub enum ArchLabel { Layer }\n\
pub enum MetaLabel { Role(RoleLabel), Arch(ArchLabel) }\n\
impl DeclKind { pub fn helper(&self) {} }\n\
impl RoleLabel { pub fn helper(&self) {} }\n";
    write_file_(&root.join("src/lib.rs"), source).await;
    let files = vec![root.join("src/lib.rs")];
    let alloc = BumpListAlloc::new(PageSize::P64K).expect("P64K 应受支持");
    let mut scanner = Scanner::new_in_async(&root, alloc.clone())
        .await
        .expect("创建扫描器应成功");
    scanner
        .scan_all_async(&files)
        .await
        .expect("扫描应成功");
    let snapshot = snapshot_of_outlines_ref(
        scanner.outlines(),
        meta_(&alloc),
        AllocVec::new_in(alloc.clone()),
        &alloc,
    );
    let meta_label = find_symbol_(&snapshot.symbols, DeclKind::Enum, &["MetaLabel"]);
    let role_label = find_symbol_(&snapshot.symbols, DeclKind::Enum, &["RoleLabel"]);
    let arch_label = find_symbol_(&snapshot.symbols, DeclKind::Enum, &["ArchLabel"]);
    let symbol_id = find_symbol_(&snapshot.symbols, DeclKind::Struct, &["SymbolId"]);
    let decl_kind = find_symbol_(&snapshot.symbols, DeclKind::Enum, &["DeclKind"]);
    assert!(
        snapshot.relations.iter().any(|relation| {
            relation.kind == RelationKind::TypeRef
                && relation.source.eq_id(&meta_label.id)
                && relation.resolution == RelationResolution::Resolved
                && matches!(
                    &relation.target,
                    RelationTarget::Symbol(id) if id.eq_id(&role_label.id)
                )
        }),
        "MetaLabel 应解析到 RoleLabel 枚举"
    );
    assert!(
        snapshot.relations.iter().any(|relation| {
            relation.kind == RelationKind::TypeRef
                && relation.source.eq_id(&meta_label.id)
                && relation.resolution == RelationResolution::Resolved
                && matches!(
                    &relation.target,
                    RelationTarget::Symbol(id) if id.eq_id(&arch_label.id)
                )
        }),
        "MetaLabel 应解析到 ArchLabel 枚举"
    );
    assert!(
        snapshot.relations.iter().any(|relation| {
            relation.kind == RelationKind::TypeRef
                && relation.source.eq_id(&symbol_id.id)
                && relation.resolution == RelationResolution::Resolved
                && matches!(
                    &relation.target,
                    RelationTarget::Symbol(id) if id.eq_id(&decl_kind.id)
                )
        }),
        "SymbolId 应解析到 DeclKind 枚举"
    );
    assert!(
        !snapshot.relations.iter().any(|relation| {
            (relation.source.eq_id(&meta_label.id)
                || relation.source.eq_id(&symbol_id.id))
                && matches!(
                    &relation.target,
                    RelationTarget::External(path)
                        if matches!(path.as_str(), "RoleLabel" | "ArchLabel" | "DeclKind")
                )
        }),
        "本地类型目标不应保留为 unresolved External"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// 测试目标：泛型参数与原始类型不产生外部边，外部路径归一化为 crate 根，未知本地名称保持 unresolved。
/// Test goal: generic parameters and primitives produce no external edges, external paths
/// normalize to crate roots, and unknown local names stay unresolved.
///
/// - 手段：构造含泛型结构体（字段为 `T`、`u32`、`bool`、`String`、`Option<T>`、
///   `std::path::PathBuf`、`serde::Serialize`、未知本地类型）与泛型函数的临时 crate，
///   扫描后检查类型引用关系的目标与解析状态。
/// - 判定：`T`/原始类型没有 TypeRef；`String` 归一到 `alloc`、`Option` 归一到 `core`、
///   `std::...` 归一到 `std`、`serde::...` 归一到 `serde` 且状态为 External；未知本地名称
///   保持 Unresolved 且仍使用原名称；所有 External 目标都是不含 `::` 的 crate 根。
/// - Method: create a temp crate with a generic struct (fields `T`, `u32`, `bool`, `String`,
///   `Option<T>`, `std::path::PathBuf`, `serde::Serialize`, an unknown local type) and a
///   generic function, scan it and inspect TypeRef targets and resolutions.
/// - Verdict: no TypeRef targets `T` or primitives; `String` maps to `alloc`, `Option` to
///   `core`, `std::...` to `std`, `serde::...` to `serde` with External status; the unknown
///   local name stays Unresolved with its original text; every External target is a crate
///   root without `::`.
#[compio::test]
async fn generic_primitive_and_external_resolution_() {
    let root = test_dir_().await;
    compio::fs::create_dir_all(root.join("src"))
        .await
        .expect("创建 src 应成功");
    write_file_(
        &root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .await;
    let source = "pub struct Wrapper<T> {\n\
    pub inner: T,\n\
    pub count: u32,\n\
    pub flag: bool,\n\
    pub text: String,\n\
    pub maybe: Option<T>,\n\
    pub path: std::path::PathBuf,\n\
    pub ext: serde::Serialize,\n\
    pub unknown: MissingType,\n\
}\n\
pub fn convert<T>(input: T, n: u32) -> Result<T, core::fmt::Error> { todo!() }\n";
    write_file_(&root.join("src/lib.rs"), source).await;
    let files = vec![root.join("src/lib.rs")];
    let alloc = BumpListAlloc::new(PageSize::P64K).expect("P64K 应受支持");
    let mut scanner = Scanner::new_in_async(&root, alloc.clone())
        .await
        .expect("创建扫描器应成功");
    scanner
        .scan_all_async(&files)
        .await
        .expect("扫描应成功");
    let snapshot = snapshot_of_outlines_ref(
        scanner.outlines(),
        meta_(&alloc),
        AllocVec::new_in(alloc.clone()),
        &alloc,
    );
    let wrapper = find_symbol_(&snapshot.symbols, DeclKind::Struct, &["Wrapper"]);
    let wrapper_refs: Vec<_> = snapshot
        .relations
        .iter()
        .filter(|relation| {
            relation.kind == RelationKind::TypeRef
                && relation.source.eq_id(&wrapper.id)
        })
        .collect();
    assert!(
        wrapper_refs.iter().all(|relation| !matches!(
            &relation.target,
            RelationTarget::External(path)
                if matches!(path.as_str(), "T" | "u32" | "bool")
        )),
        "泛型参数与原始类型不应产生关系边"
    );
    for crate_name in ["alloc", "core", "std", "serde"] {
        assert!(
            wrapper_refs.iter().any(|relation| {
                relation.resolution == RelationResolution::External
                    && matches!(
                        &relation.target,
                        RelationTarget::External(path) if path.as_str() == crate_name
                    )
            }),
            "Wrapper 应产生指向 {crate_name} 的外部边"
        );
    }
    assert!(
        wrapper_refs.iter().any(|relation| {
            relation.resolution == RelationResolution::Unresolved
                && matches!(
                    &relation.target,
                    RelationTarget::External(path) if path.as_str() == "MissingType"
                )
        }),
        "未知本地名称应保持 unresolved 原路径"
    );
    assert!(
        wrapper_refs
            .iter()
            .filter(|relation| relation.resolution == RelationResolution::External)
            .all(|relation| matches!(
                &relation.target,
                RelationTarget::External(path) if !path.as_str().contains("::")
            )),
        "External 目标只能是 crate 根名"
    );
    let convert = find_symbol_(&snapshot.symbols, DeclKind::Function, &["convert"]);
    let convert_refs: Vec<_> = snapshot
        .relations
        .iter()
        .filter(|relation| {
            relation.kind == RelationKind::TypeRef
                && relation.source.eq_id(&convert.id)
        })
        .collect();
    assert!(
        convert_refs
            .iter()
            .all(|relation| !matches!(
                &relation.target,
                RelationTarget::External(path) if matches!(path.as_str(), "T" | "u32")
            )),
        "函数签名中的泛型参数与原始类型不应产生关系边"
    );
    assert!(
        convert_refs.iter().any(|relation| {
            relation.resolution == RelationResolution::External
                && matches!(
                    &relation.target,
                    RelationTarget::External(path) if path.as_str() == "core"
                )
        }),
        "convert 的返回类型应归一到 core"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// 测试目标：字段/变体包含、函数签名依赖、关联函数向 owner 类型提升与外部 crate 依赖均被显式提取。
/// Test goal: field/variant containment, function signature dependencies, associated
/// function promotion to owner types and external crate dependencies are all explicit.
///
/// - 手段：构造含 `use std::path::Path`/`use serde::Serialize`、结构体/枚举字段与变体、
///   泛型结构体、inherent impl、trait 声明与 trait impl、自由函数的临时 crate，扫描后检查
///   快照关系。
/// - 判定：`TypeContains` 覆盖字段、泛型实参与枚举变体；`SignatureDepends` 覆盖三类函数；
///   `TypeDepends` 分别把它们提升到 inherent/trait impl 的实现类型与 trait；外部类型归一到
///   `std`/`serde`/`alloc` 并派生 `ExternalDepends`；泛型参数/primitive 无边；未解析本地名保持
///   unresolved；任何 External 目标都不含 `::`。
/// - Method: create a temp crate with `use std::path::Path`/`use serde::Serialize`, struct/enum
///   fields and variants, a generic struct, an inherent impl, a trait declaration, a trait impl
///   and a free function, then inspect the snapshot relations.
/// - Verdict: TypeContains covers fields, generic arguments and enum variants; SignatureDepends
///   covers all three function forms; TypeDepends promotes them to the implementing type or
///   trait as appropriate; external types normalize to std/serde/alloc and derive
///   ExternalDepends; generic parameters/primitives have no edges; unresolved local names stay
///   unresolved; no External target contains `::`.
#[compio::test]
async fn semantic_relations_and_external_depends_() {
    let root = test_dir_().await;
    compio::fs::create_dir_all(root.join("src"))
        .await
        .expect("创建 src 应成功");
    write_file_(
        &root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .await;
    let source = "use std::path::Path;\n\
use serde::Serialize;\n\
\n\
pub struct Leaf;\n\
pub struct InherentTarget;\n\
pub struct TraitImplTarget;\n\
pub struct TraitDeclTarget;\n\
pub struct FreeTarget;\n\
\n\
pub struct Holder {\n\
    pub leaf: Leaf,\n\
    pub list: Vec<Leaf>,\n\
    pub path: Path,\n\
    pub ext: Serialize,\n\
    pub missing: MissingType,\n\
}\n\
\n\
pub enum Choice {\n\
    Leaf(Leaf),\n\
    Other { leaf: Leaf },\n\
}\n\
\n\
pub struct Generic<T> {\n\
    pub inner: T,\n\
    pub count: u32,\n\
}\n\
\n\
pub trait Provider {\n\
    fn provide(&self) -> TraitDeclTarget;\n\
}\n\
\n\
pub struct Service;\n\
\n\
impl Service {\n\
    pub fn make(&self, target: InherentTarget) -> InherentTarget { target }\n\
}\n\
\n\
impl Provider for Service {\n\
    fn provide(&self) -> TraitImplTarget { TraitImplTarget }\n\
}\n\
\n\
pub fn free(target: FreeTarget, n: u32) -> FreeTarget { let _ = n; target }\n";
    write_file_(&root.join("src/lib.rs"), source).await;
    let files = vec![root.join("src/lib.rs")];
    let alloc = BumpListAlloc::new(PageSize::P64K).expect("P64K 应受支持");
    let mut scanner = Scanner::new_in_async(&root, alloc.clone())
        .await
        .expect("创建扫描器应成功");
    scanner
        .scan_all_async(&files)
        .await
        .expect("扫描应成功");
    let snapshot = snapshot_of_outlines_ref(
        scanner.outlines(),
        meta_(&alloc),
        AllocVec::new_in(alloc.clone()),
        &alloc,
    );
    let leaf = find_symbol_(&snapshot.symbols, DeclKind::Struct, &["Leaf"]);
    let holder = find_symbol_(&snapshot.symbols, DeclKind::Struct, &["Holder"]);
    let choice = find_symbol_(&snapshot.symbols, DeclKind::Enum, &["Choice"]);
    let generic = find_symbol_(&snapshot.symbols, DeclKind::Struct, &["Generic"]);
    let provider = find_symbol_(&snapshot.symbols, DeclKind::Trait, &["Provider"]);
    let service = find_symbol_(&snapshot.symbols, DeclKind::Struct, &["Service"]);
    let inherent_target = find_symbol_(&snapshot.symbols, DeclKind::Struct, &["InherentTarget"]);
    let trait_impl_target =
        find_symbol_(&snapshot.symbols, DeclKind::Struct, &["TraitImplTarget"]);
    let trait_decl_target =
        find_symbol_(&snapshot.symbols, DeclKind::Struct, &["TraitDeclTarget"]);
    let free_target = find_symbol_(&snapshot.symbols, DeclKind::Struct, &["FreeTarget"]);
    let has_resolved = |kind: RelationKind, source: &SymbolSnapshot<BumpListAlloc>, target: &SymbolSnapshot<BumpListAlloc>| {
        snapshot.relations.iter().any(|relation| {
            relation.kind == kind
                && relation.source.eq_id(&source.id)
                && relation.resolution == RelationResolution::Resolved
                && matches!(
                    &relation.target,
                    RelationTarget::Symbol(id) if id.eq_id(&target.id)
                )
        })
    };
    assert!(
        has_resolved(RelationKind::TypeContains, holder, leaf),
        "Holder 字段/泛型实参应产生 TypeContains -> Leaf"
    );
    assert!(
        has_resolved(RelationKind::TypeContains, choice, leaf),
        "Choice 变体应产生 TypeContains -> Leaf"
    );
    assert!(
        has_resolved(RelationKind::TypeDepends, service, inherent_target),
        "inherent impl 方法签名应提升为 Service TypeDepends -> InherentTarget"
    );
    assert!(
        has_resolved(RelationKind::TypeDepends, service, trait_impl_target),
        "trait impl 方法签名应提升为 Service TypeDepends -> TraitImplTarget"
    );
    assert!(
        has_resolved(RelationKind::TypeDepends, provider, trait_decl_target),
        "trait 声明方法签名应提升为 Provider TypeDepends -> TraitDeclTarget"
    );
    assert!(
        !snapshot.relations.iter().any(|relation| {
            relation.kind == RelationKind::TypeDepends
                && relation.source.eq_id(&provider.id)
                && matches!(
                    &relation.target,
                    RelationTarget::Symbol(id) if id.eq_id(&trait_impl_target.id)
                )
        }),
        "trait impl 方法不应提升到 trait 声明"
    );
    let make = find_symbol_(&snapshot.symbols, DeclKind::Function, &["Service", "make"]);
    let trait_impl_fn = find_symbol_(
        &snapshot.symbols,
        DeclKind::Function,
        &["Service", "Provider", "provide"],
    );
    let trait_decl_fn =
        find_symbol_(&snapshot.symbols, DeclKind::Function, &["Provider", "provide"]);
    let free_fn = find_symbol_(&snapshot.symbols, DeclKind::Function, &["free"]);
    assert!(
        has_resolved(RelationKind::SignatureDepends, make, inherent_target),
        "inherent impl 方法应有 SignatureDepends"
    );
    assert!(
        has_resolved(RelationKind::SignatureDepends, trait_impl_fn, trait_impl_target),
        "trait impl 方法应有 SignatureDepends"
    );
    assert!(
        has_resolved(RelationKind::SignatureDepends, trait_decl_fn, trait_decl_target),
        "trait 声明方法应有 SignatureDepends"
    );
    assert!(
        has_resolved(RelationKind::SignatureDepends, free_fn, free_target),
        "自由函数应有 SignatureDepends"
    );
    assert!(
        !snapshot.relations.iter().any(|relation| {
            (relation.kind == RelationKind::TypeDepends
                || relation.kind == RelationKind::TypeContains)
                && relation.source.eq_id(&free_fn.id)
        }),
        "自由函数不应产生 TypeDepends/TypeContains"
    );
    assert!(
        snapshot.relations.iter().all(|relation| {
            !(relation.kind == RelationKind::TypeContains
                && relation.source.eq_id(&generic.id)
                && matches!(
                    &relation.target,
                    RelationTarget::External(path)
                        if matches!(path.as_str(), "T" | "u32")
                ))
        }),
        "泛型结构体字段中的泛型参数/primitive 不应产生 TypeContains"
    );
    for crate_name in ["alloc", "std", "serde"] {
        assert!(
            snapshot.relations.iter().any(|relation| {
                relation.kind == RelationKind::TypeContains
                    && relation.source.eq_id(&holder.id)
                    && relation.resolution == RelationResolution::External
                    && matches!(
                        &relation.target,
                        RelationTarget::External(path) if path.as_str() == crate_name
                    )
            }),
            "Holder 应产生 TypeContains 到外部 crate {crate_name}"
        );
        assert!(
            snapshot.relations.iter().any(|relation| {
                relation.kind == RelationKind::ExternalDepends
                    && relation.source.eq_id(&holder.id)
                    && relation.resolution == RelationResolution::External
                    && matches!(
                        &relation.target,
                        RelationTarget::External(path) if path.as_str() == crate_name
                    )
            }),
            "Holder 应派生 ExternalDepends 到 {crate_name}"
        );
    }
    assert!(
        snapshot.relations.iter().any(|relation| {
            relation.kind == RelationKind::TypeContains
                && relation.source.eq_id(&holder.id)
                && relation.resolution == RelationResolution::Unresolved
                && matches!(
                    &relation.target,
                    RelationTarget::External(path) if path.as_str() == "MissingType"
                )
        }),
        "未解析本地类型应保留 unresolved 语义关系诊断"
    );
    assert!(
        snapshot.relations.iter().all(|relation| {
            relation.resolution != RelationResolution::External
                || matches!(
                    &relation.target,
                    RelationTarget::External(path) if !path.as_str().contains("::")
                )
        }),
        "External 关系目标只能是 crate 根名"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// 测试目标：`#[cfg(test)]`、`#[test]` 与 feature cfg 归属在模块/函数继承上正确记录。
/// Test goal: `#[cfg(test)]`, `#[test]` and feature cfg ownership are inherited and
/// recorded on modules/functions.
///
/// - 手段：构造含 `#[cfg(test)] mod tests_`（内含 helper、`#[test]` 入口与 feature cfg
///   函数）和顶层 `#[cfg(feature = "x")]` 函数的源文件，扫描后检查符号 `cfg`。
/// - 判定：tests_ 与 helper 带 `test` 条件且不是 test_entry；entry 带 `test` 且
///   `test_entry=true`；feature_only 同时带 test 与 feature 条件、顶层 x 只带 feature；
///   prod 为 `None`。
/// - Method: scan a source with `#[cfg(test)] mod tests_` containing helper, a `#[test]`
///   entry and a feature-gated function plus a top-level feature-gated function, then
///   inspect symbol `cfg`.
/// - Verdict: tests_/helper carry the `test` condition without test_entry; entry carries
///   `test` with test_entry=true; feature_only carries both test and feature conditions
///   while top-level x carries only feature; prod has `None`.
#[compio::test]
async fn cfg_and_test_entry_are_inherited_() {
    let root = test_dir_().await;
    compio::fs::create_dir_all(root.join("src"))
        .await
        .expect("创建 src 应成功");
    write_file_(
        &root.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .await;
    let source = "pub fn prod() {}\n\
\n\
#[cfg(test)]\n\
mod tests_ {\n\
    fn helper() {}\n\
\n\
    #[test]\n\
    fn entry() {\n\
        helper();\n\
        prod();\n\
    }\n\
\n\
    #[cfg(feature = \"x\")]\n\
    fn feature_only() {}\n\
}\n\
\n\
#[cfg(feature = \"x\")]\n\
pub fn x() {}\n";
    write_file_(&root.join("src/lib.rs"), source).await;
    let files = vec![root.join("src/lib.rs")];
    let alloc = BumpListAlloc::new(PageSize::P64K).expect("P64K 应受支持");
    let mut scanner = Scanner::new_in_async(&root, alloc.clone())
        .await
        .expect("创建扫描器应成功");
    scanner
        .scan_all_async(&files)
        .await
        .expect("扫描应成功");
    let outline = scanner.outlines().next().expect("应存在文件轮廓");
    let find_ = |name: &str| {
        outline
            .symbols
            .iter()
            .find(|symbol| symbol.name.as_str() == name)
            .unwrap_or_else(|| panic!("未找到符号 {name}"))
    };
    let condition_has_ = |symbol: &SymbolSnapshot<BumpListAlloc>, needle: &str| {
        symbol
            .cfg
            .as_ref()
            .is_some_and(|cfg| cfg.conditions.iter().any(|c| c.as_str().contains(needle)))
    };

    let prod = find_("prod");
    assert!(prod.cfg.is_none(), "prod 应无 cfg 条件");
    let module = find_("tests_");
    assert!(condition_has_(module, "test"), "tests_ 模块应继承 test 条件");
    assert!(!module.cfg.as_ref().expect("模块应有 cfg").test_entry);
    let helper = find_("helper");
    assert!(condition_has_(helper, "test"), "helper 应继承 test 条件");
    assert!(!helper.cfg.as_ref().expect("helper 应有 cfg").test_entry);
    let entry = find_("entry");
    assert!(condition_has_(entry, "test"), "测试入口应有 test 条件");
    assert!(entry.cfg.as_ref().expect("entry 应有 cfg").test_entry);
    let feature_only = find_("feature_only");
    assert!(condition_has_(feature_only, "feature"));
    assert!(condition_has_(feature_only, "test"));
    assert!(!feature_only.cfg.as_ref().expect("feature 应有 cfg").test_entry);
    let top_level = find_("x");
    assert!(condition_has_(top_level, "feature"));
    assert!(!condition_has_(top_level, "test"));
    let _ = std::fs::remove_dir_all(&root);
}
