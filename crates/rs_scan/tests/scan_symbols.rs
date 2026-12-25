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
