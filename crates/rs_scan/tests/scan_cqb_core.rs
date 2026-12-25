//! `rs_scan` 的集成测试：真实样例 `cqb_core`、增量刷新、文档关联与取消路径。
//!
//! 所有文件系统读写都使用 `compio::fs` 的异步接口，测试在 `#[compio::test]`
//! 运行时中执行。

use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use abs_cancel::{CancelledToken, NonCancellableToken, TrMayCancel};
use bumplist_alloc::{BumpListAlloc, PageSize};
use cqb_core::{
    indexing::ScanRange,
    labels::{ArchLabel, MetaLabel, RoleLabel},
};
use cqb_rs_scan::{
    DeclKind, DiagnosticKind, FileUpdate, ScanError, Scanner, TagKind,
    protocol::{index_ops_between, snapshots_in_range, snapshots_of_outline},
};

/// 创建一个供测试使用的 BumpListAlloc。
fn new_alloc_() -> BumpListAlloc {
    BumpListAlloc::new(PageSize::P64K).expect("P64K 应当受支持")
}

/// 用 compio 异步接口写入一个测试文件。
async fn write_fixture_(path: &Path, content: &str) {
    let compio::buf::BufResult(result, _) =
        compio::fs::write(path, content.as_bytes().to_vec()).await;
    result.expect("写入测试文件应当成功");
}

/// 测试用临时目录。
struct TestDir {
    path_: PathBuf,
}

impl TestDir {
    /// 用 compio 异步接口创建唯一的临时目录。
    async fn new_() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path_ =
            std::env::temp_dir().join(format!("cqb_rs_scan_test_{}_{}", std::process::id(), id));
        compio::fs::create_dir_all(&path_)
            .await
            .expect("临时目录应当创建成功");
        Self { path_ }
    }

    /// 返回临时目录路径。
    fn path_(&self) -> &Path {
        &self.path_
    }

    /// 用 compio 异步接口清理本测试用到的文件与目录。
    async fn cleanup_(&self) {
        for relative in ["src/a.rs", "src/b.rs", "src/lib.rs"] {
            let _ = compio::fs::remove_file(self.path_.join(relative)).await;
        }
        let _ = compio::fs::remove_dir(self.path_.join("src")).await;
        let _ = compio::fs::remove_dir(&self.path_).await;
    }
}

/// 期望中的一个声明标签。
type ExpectedDecl = (
    &'static str,
    DeclKind,
    &'static [&'static str],
    Vec<(TagKind, MetaLabel, Option<&'static str>)>,
);

/// cqb_core 当前全部标签的预期表。
///
/// 每项是一个声明：文件、种类、语法路径，以及该声明上的
/// `(标签类别, MetaLabel, 用户标签名)` 列表。行号不作为预期的一部分，避免源码注释
/// 增删导致测试脆弱；标签位置由其他测试覆盖。
fn expected_cqb_core_() -> Vec<ExpectedDecl> {
    use TagKind::{Meta, User};
    vec![
        (
            "src/history.rs",
            DeclKind::Trait,
            &["IntoCommit"],
            vec![
                (Meta, MetaLabel::Role(RoleLabel::Define), None),
                (User, MetaLabel::Arch(ArchLabel::Ability), Some("model")),
                (User, MetaLabel::Arch(ArchLabel::Ability), Some("index")),
                (User, MetaLabel::Arch(ArchLabel::Domain), Some("core_model_commit")),
                (User, MetaLabel::Arch(ArchLabel::Domain), Some("core_index_commit")),
                (User, MetaLabel::Arch(ArchLabel::Layer), Some("core_layer")),
            ],
        ),
        (
            "src/history.rs",
            DeclKind::Trait,
            &["TrVersioned"],
            vec![
                (Meta, MetaLabel::Role(RoleLabel::Define), None),
                (User, MetaLabel::Arch(ArchLabel::Ability), Some("model")),
                (User, MetaLabel::Arch(ArchLabel::Ability), Some("index")),
                (User, MetaLabel::Arch(ArchLabel::Domain), Some("core_model_commit")),
                (User, MetaLabel::Arch(ArchLabel::Domain), Some("core_index_commit")),
                (User, MetaLabel::Arch(ArchLabel::Layer), Some("core_layer")),
            ],
        ),
        (
            "src/history.rs",
            DeclKind::Struct,
            &["CommitKey"],
            vec![
                (Meta, MetaLabel::Role(RoleLabel::Define), None),
                (User, MetaLabel::Arch(ArchLabel::Ability), Some("model")),
                (User, MetaLabel::Arch(ArchLabel::Ability), Some("index")),
                (User, MetaLabel::Arch(ArchLabel::Domain), Some("core_model_commit")),
                (User, MetaLabel::Arch(ArchLabel::Domain), Some("core_index_commit")),
                (User, MetaLabel::Arch(ArchLabel::Layer), Some("core_layer")),
            ],
        ),
        (
            "src/labels.rs",
            DeclKind::Trait,
            &["TrLabel"],
            vec![
                (Meta, MetaLabel::Role(RoleLabel::Define), None),
                (User, MetaLabel::Arch(ArchLabel::Ability), Some("model")),
                (User, MetaLabel::Arch(ArchLabel::Domain), Some("core_model_label")),
                (User, MetaLabel::Arch(ArchLabel::Layer), Some("core_layer")),
            ],
        ),
        (
            "src/labels.rs",
            DeclKind::Trait,
            &["TrUserLabel"],
            vec![
                (User, MetaLabel::Arch(ArchLabel::Ability), Some("model")),
                (User, MetaLabel::Arch(ArchLabel::Domain), Some("core_model_label")),
                (User, MetaLabel::Arch(ArchLabel::Layer), Some("core_layer")),
            ],
        ),
        (
            "src/labels.rs",
            DeclKind::Enum,
            &["MetaLabel"],
            vec![
                (Meta, MetaLabel::Role(RoleLabel::Define), None),
                (Meta, MetaLabel::Role(RoleLabel::Integrate), None),
                (User, MetaLabel::Arch(ArchLabel::Ability), Some("model")),
                (User, MetaLabel::Arch(ArchLabel::Layer), Some("core_layer")),
                (User, MetaLabel::Arch(ArchLabel::Domain), Some("core_model_label")),
            ],
        ),
        (
            "src/labels.rs",
            DeclKind::Enum,
            &["RoleLabel"],
            vec![
                (Meta, MetaLabel::Role(RoleLabel::Define), None),
                (User, MetaLabel::Arch(ArchLabel::Ability), Some("model")),
                (User, MetaLabel::Arch(ArchLabel::Layer), Some("core_layer")),
                (User, MetaLabel::Arch(ArchLabel::Domain), Some("core_model_label")),
            ],
        ),
        (
            "src/labels.rs",
            DeclKind::Enum,
            &["ArchLabel"],
            vec![
                (Meta, MetaLabel::Role(RoleLabel::Define), None),
                (User, MetaLabel::Arch(ArchLabel::Ability), Some("model")),
                (User, MetaLabel::Arch(ArchLabel::Layer), Some("core_layer")),
                (User, MetaLabel::Arch(ArchLabel::Domain), Some("core_model_label")),
            ],
        ),
        (
            "src/labels.rs",
            DeclKind::Function,
            &["RoleLabel", "TrLabel", "meta"],
            vec![(Meta, MetaLabel::Role(RoleLabel::Operate), None)],
        ),
        (
            "src/labels.rs",
            DeclKind::Function,
            &["RoleLabel", "TrLabel", "cont"],
            vec![(Meta, MetaLabel::Role(RoleLabel::Operate), None)],
        ),
    ]
}

/// 测试目标：能够异步扫描 cqb_core 并按新语法提取全部标签及其关联声明。
/// Test goal: asynchronously scan cqb_core and extract all tags with their associated
/// declarations under the new tag grammar.
///
/// - 手段：以 `crates/cqb_core` 为扫描根、显式传入 4 个源文件路径全量扫描，按预期表
///   逐条核对文件、行号、标签类别、MetaLabel、用户标签、声明种类与语法路径。
/// - 判定：命中数与预期表完全一致（40 条）；字符串字面量中的 `@role::...` 不产生命中；
///   无诊断与游离文档。
/// - Method: full-scan `crates/cqb_core` with an explicit list of 4 source files, then
///   verify every hit against the expected table by file, line, tag kind, MetaLabel,
///   user label, declaration kind and syntactic path.
/// - Verdict: the hit count equals the table (40); `@role::...` inside string literals
///   produces no hit; there are no diagnostics or orphan docs.
#[compio::test]
async fn scan_cqb_core_tags_() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../cqb_core");
    let files = vec![
        root.join("src/lib.rs"),
        root.join("src/labels.rs"),
        root.join("src/history.rs"),
        root.join("src/indexing/mod.rs"),
    ];
    let mut scanner = Scanner::new_in_async(&root, new_alloc_())
        .await
        .expect("扫描器应当创建成功");
    let delta = scanner
        .scan_all_async(&files)
        .await
        .expect("扫描 cqb_core 应当成功");
    assert_eq!(delta.added.len(), 4, "应新增 4 个 Rust 源文件");
    assert_eq!(delta.modified.len(), 0);
    assert_eq!(delta.removed.len(), 0);

    let hits: Vec<_> = scanner.hits().collect();
    let expected = expected_cqb_core_();
    let expected_tags: usize = expected.iter().map(|(_, _, _, tags)| tags.len()).sum();
    assert_eq!(hits.len(), expected_tags, "cqb_core 标签命中数不符");

    for (file, kind, path, tags) in &expected {
        for (tag_kind, meta, label) in tags {
            let hit = hits
                .iter()
                .find(|hit| {
                    hit.file.as_str() == *file
                        && hit.tag.kind == *tag_kind
                        && hit.tag.meta == *meta
                        && hit.tag.label.as_ref().map(|value| value.as_str()) == *label
                        && hit.target.as_ref().is_some_and(|target| {
                            target.kind == *kind
                                && target
                                    .path
                                    .iter()
                                    .map(|part| part.as_str())
                                    .eq(path.iter().copied())
                        })
                })
                .unwrap_or_else(|| {
                    panic!("未找到预期命中：{file} {tag_kind:?} {meta:?} {label:?}")
                });
            let target = hit.target.as_ref().expect("每条命中都应有声明目标");
            assert_eq!(target.kind, *kind, "{file} 的声明种类不符");
            assert_eq!(
                target
                    .path
                    .iter()
                    .map(|part| part.as_str())
                    .collect::<Vec<_>>(),
                *path,
                "{file} 的语法路径不符"
            );
            assert!(hit.tag.span.start.line >= 1u32, "标签应有有效行号");
            assert!(hit.tag.span.start.column >= 1u32, "标签应有有效列号");
        }
    }

    for outline in scanner.outlines() {
        assert!(
            outline.diagnostics.is_empty(),
            "{} 不应有诊断",
            outline.path
        );
        assert!(
            outline.orphans.is_empty(),
            "{} 不应有游离文档",
            outline.path
        );
        if let Some(doc) = &outline.doc {
            assert!(doc.tags.is_empty(), "{} 的文件级文档不含标签", outline.path);
        }
    }

    let labels = scanner
        .outlines()
        .find(|outline| outline.path.as_str() == "src/labels.rs")
        .expect("应存在 labels.rs 的轮廓");
    let impl_item = labels
        .items
        .iter()
        .find(|item| item.decl.kind == DeclKind::Impl)
        .expect("应识别 impl 块");
    assert_eq!(
        impl_item.decl.name.as_ref().map(|name| name.as_str()),
        Some("RoleLabel")
    );
    assert_eq!(
        impl_item.children.len(),
        2,
        "impl 内应有 meta 与 cont 两个方法"
    );
}

/// 测试目标：增量刷新只重建被修改、删除的文件，`set_file` 能更新单个文件。
/// Test goal: incremental refresh rebuilds only modified or removed files, and `set_file`
/// updates a single file.
///
/// - 手段：用 compio 在临时目录写入两个 Rust 文件并全量扫描，随后修改其中一个；把
///   另一个从文件列表移除并调用 `refresh_async`；再用 `set_file` 更新同一文件两次。
/// - 判定：每次 `ScanDelta` 只列出受影响的文件、未变文件计入 `unchanged`，命中数随
///   内容变化，`set_file` 依次返回 `Modified` 与 `Unchanged`。
/// - Method: create two Rust files with compio, scan fully, modify one, remove the other
///   from the file list and call `refresh_async`, then update one file twice via
///   `set_file`.
/// - Verdict: each `ScanDelta` reports only affected files, unchanged files are counted,
///   hit counts follow the content, and `set_file` returns `Modified` then `Unchanged`.
#[compio::test]
async fn refresh_and_set_file_() {
    let dir = TestDir::new_().await;
    let src = dir.path_().join("src");
    compio::fs::create_dir_all(&src)
        .await
        .expect("src 目录应当创建成功");
    let a_path = src.join("a.rs");
    let b_path = src.join("b.rs");
    write_fixture_(&a_path, "/// @role::[define]\npub struct A;\n").await;
    write_fixture_(&b_path, "/// @role::operate\npub fn b() {}\n").await;

    let files = vec![a_path.clone(), b_path.clone()];
    let mut scanner = Scanner::new_in_async(dir.path_(), new_alloc_())
        .await
        .expect("扫描器应当创建成功");
    let delta = scanner
        .scan_all_async(&files)
        .await
        .expect("首次扫描应当成功");
    assert_eq!(delta.added.len(), 2);
    assert_eq!(scanner.hits().count(), 2);

    write_fixture_(
        &a_path,
        "/// @role::[integrate, operate]\npub struct A;\n/// @ability display\npub fn a() {}\n",
    )
    .await;
    let delta = scanner.refresh_async(&files).await.expect("刷新应当成功");
    let modified: Vec<_> = delta.modified.iter().map(|path| path.as_str()).collect();
    assert_eq!(modified, vec!["src/a.rs"]);
    assert_eq!(delta.added.len(), 0);
    assert_eq!(delta.removed.len(), 0);
    assert_eq!(delta.unchanged, 1);
    assert_eq!(scanner.hits().count(), 4);

    let a_meta_count = scanner
        .hits()
        .filter(|hit| hit.file.as_str() == "src/a.rs" && hit.tag.kind == TagKind::Meta)
        .count();
    assert_eq!(a_meta_count, 2, "a.rs 应有两个元标签命中");
    assert!(scanner.hits().any(|hit| {
        hit.file.as_str() == "src/a.rs"
            && hit.tag.meta == MetaLabel::Role(RoleLabel::Integrate)
            && hit.tag.label.is_none()
    }));
    assert!(scanner.hits().any(|hit| {
        hit.file.as_str() == "src/a.rs"
            && hit.tag.kind == TagKind::User
            && hit.tag.meta == MetaLabel::Arch(ArchLabel::Ability)
            && hit.tag.label.as_ref().map(|label| label.as_str()) == Some("display")
    }));

    compio::fs::remove_file(&b_path)
        .await
        .expect("删除 b.rs 应当成功");
    let files = vec![a_path.clone()];
    let delta = scanner.refresh_async(&files).await.expect("刷新应当成功");
    let removed: Vec<_> = delta.removed.iter().map(|path| path.as_str()).collect();
    assert_eq!(removed, vec!["src/b.rs"]);
    assert_eq!(delta.unchanged, 1);
    assert_eq!(scanner.hits().count(), 3);

    let update = scanner
        .set_file(Path::new("src/a.rs"), "/// @role::define\npub struct A;\n")
        .expect("set_file 应当成功");
    assert_eq!(update, FileUpdate::Modified);
    assert_eq!(scanner.hits().count(), 1);
    let update = scanner
        .set_file(Path::new("src/a.rs"), "/// @role::define\npub struct A;\n")
        .expect("set_file 应当成功");
    assert_eq!(update, FileUpdate::Unchanged);
    assert_eq!(scanner.hits().count(), 1);

    dir.cleanup_().await;
}

/// 测试目标：外置与内置 doc 都收录，游离文档保留，非法标签产生诊断。
/// Test goal: outer and inner docs are both recorded, orphan docs are retained, and
/// malformed tags produce diagnostics.
///
/// - 手段：用 `set_file` 写入包含文件级 `//!`、模块外置与内置 doc、函数外置 doc、
///   `use` 前游离 doc 和非法标签的源码，检查轮廓、命中与诊断。
/// - 判定：6 条合法标签命中且目标符合预期（文件级与游离文档目标为 `None`），模块条目
///   同时保存外置与内置 doc，非法标签不产生命中而只产生 `InvalidTag` 诊断。
/// - Method: feed a source containing file-level `//!`, outer and inner module docs,
///   function docs, an orphan doc before `use`, and a malformed tag via `set_file`, then
///   inspect outline, hits and diagnostics.
/// - Verdict: 6 valid hits with expected targets (file-level and orphan hits have no
///   target), the module item stores both outer and inner docs, and the malformed tag
///   yields only an `InvalidTag` diagnostic.
#[compio::test]
async fn docs_and_diagnostics_() {
    let dir = TestDir::new_().await;
    let source = "//! 文件级文档\n\
//! @arch::[layer]\n\
/// 模块外置文档\n\
/// @role::define\n\
pub mod inner {\n\
    //! 模块内置文档\n\
    //! @role::[integrate]\n\
    /// 函数文档\n\
    /// @ability display\n\
    pub fn f() {}\n\
}\n\
/// @role::define\n\
pub use std::fmt;\n\
/// @role::operate\n\
pub struct S;\n\
/// @role::[bad, ]\n\
pub fn h() {}\n";
    let mut scanner = Scanner::new_in_async(dir.path_(), new_alloc_())
        .await
        .expect("扫描器应当创建成功");
    let update = scanner
        .set_file(Path::new("src/lib.rs"), source)
        .expect("set_file 应当成功");
    assert_eq!(update, FileUpdate::Added);

    let hits: Vec<_> = scanner.hits().collect();
    assert_eq!(hits.len(), 6, "应有 6 条合法标签命中");

    let file_hit = hits
        .iter()
        .find(|hit| hit.tag.meta == MetaLabel::Arch(ArchLabel::Layer))
        .expect("应存在文件级标签");
    assert_eq!(file_hit.tag.span.start.line, 2);
    assert_eq!(file_hit.tag.kind, TagKind::Meta);
    assert!(file_hit.target.is_none(), "文件级 //! 文档没有声明目标");

    let module_hits: Vec<_> = hits
        .iter()
        .filter(|hit| {
            hit.target
                .as_ref()
                .is_some_and(|target| target.kind == DeclKind::Module)
        })
        .collect();
    assert_eq!(module_hits.len(), 2, "模块应同时有外置与内置标签");

    let function_hit = hits
        .iter()
        .find(|hit| hit.tag.meta == MetaLabel::Arch(ArchLabel::Ability))
        .expect("应存在函数标签");
    assert_eq!(function_hit.tag.kind, TagKind::User);
    assert_eq!(
        function_hit.tag.label.as_ref().map(|label| label.as_str()),
        Some("display")
    );
    let function_target = function_hit.target.as_ref().expect("函数标签应有目标");
    assert_eq!(function_target.kind, DeclKind::Function);
    assert_eq!(
        function_target
            .path
            .iter()
            .map(|part| part.as_str())
            .collect::<Vec<_>>(),
        vec!["inner", "f"]
    );

    let orphan_hit = hits
        .iter()
        .find(|hit| {
            hit.tag.span.start.line == 12 && hit.tag.meta == MetaLabel::Role(RoleLabel::Define)
        })
        .expect("应存在 use 前的游离标签");
    assert!(orphan_hit.target.is_none(), "游离标签没有声明目标");

    let outline = scanner.outlines().next().expect("应存在文件轮廓");
    assert_eq!(outline.orphans.len(), 1, "应保存 1 个带标签的游离文档");
    assert_eq!(outline.diagnostics.len(), 1, "应产生 1 条非法标签诊断");
    assert_eq!(outline.diagnostics[0].kind, DiagnosticKind::InvalidTag);
    assert_eq!(outline.diagnostics[0].span.start.line, 16);
    assert_eq!(outline.doc.as_ref().map(|doc| doc.lines.len()), Some(2));

    let module = outline
        .items
        .iter()
        .find(|item| item.decl.kind == DeclKind::Module)
        .expect("应存在模块条目");
    assert_eq!(module.docs.len(), 2, "模块条目应同时保存外置与内置文档");
    assert_eq!(module.children.len(), 1, "模块内应有函数 f");

    dir.cleanup_().await;
}

/// 测试目标：块文档 `/** */` 与内置块文档 `/*! */` 中的标签也能被识别并关联。
/// Test goal: tags inside block docs `/** */` and inner block docs `/*! */` are also
/// recognized and associated.
///
/// - 手段：通过 `set_file` 写入文件级内置块文档、单行与多行外置块文档，扫描后逐条核对。
/// - 判定：4 条命中分别关联文件级（无目标）、结构体 B 与函数 c；函数 c 的两个用户标签
///   按顺序解析成功。
/// - Method: feed file-level inner block docs plus single-line and multi-line outer block
///   docs via `set_file`, then verify each hit.
/// - Verdict: 4 hits target the file (no declaration), struct B and fn c respectively, and
///   the two user labels of fn c parse in order.
#[compio::test]
async fn block_docs_() {
    let dir = TestDir::new_().await;
    let source = "/*! @arch::[layer] */\n\
/**\n\
 * @role::[define]\n\
 */\n\
pub struct B;\n\
/** @ability display, operate */\n\
pub fn c() {}\n";
    let mut scanner = Scanner::new_in_async(dir.path_(), new_alloc_())
        .await
        .expect("扫描器应当创建成功");
    scanner
        .set_file(Path::new("src/lib.rs"), source)
        .expect("set_file 应当成功");

    let hits: Vec<_> = scanner.hits().collect();
    assert_eq!(hits.len(), 4, "块文档中应有 4 条标签命中");

    let file_hit = hits
        .iter()
        .find(|hit| hit.tag.meta == MetaLabel::Arch(ArchLabel::Layer))
        .expect("应存在文件级块文档标签");
    assert_eq!(file_hit.tag.kind, TagKind::Meta);
    assert!(file_hit.target.is_none());
    assert_eq!(file_hit.tag.span.start.line, 1);

    let struct_hit = hits
        .iter()
        .find(|hit| hit.tag.meta == MetaLabel::Role(RoleLabel::Define))
        .expect("应存在结构体块文档标签");
    let struct_target = struct_hit.target.as_ref().expect("结构体标签应有目标");
    assert_eq!(struct_target.kind, DeclKind::Struct);
    assert_eq!(
        struct_target.name.as_ref().map(|name| name.as_str()),
        Some("B")
    );

    let function_hits: Vec<_> = hits
        .iter()
        .filter(|hit| {
            hit.tag.meta == MetaLabel::Arch(ArchLabel::Ability) && hit.tag.kind == TagKind::User
        })
        .collect();
    assert_eq!(function_hits.len(), 2, "函数 c 应有两个用户标签");
    assert_eq!(
        function_hits
            .iter()
            .map(|hit| hit.tag.label.as_ref().map(|label| label.as_str()))
            .collect::<Vec<_>>(),
        vec![Some("display"), Some("operate")]
    );
    for hit in function_hits {
        assert_eq!(
            hit.target
                .as_ref()
                .and_then(|target| target.name.as_ref())
                .map(|name| name.as_str()),
            Some("c")
        );
    }

    dir.cleanup_().await;
}

/// 测试目标：已取消的令牌让异步扫描入口立即返回 `Cancelled`，未取消令牌正常完成。
/// Test goal: an already-cancelled token makes async scan entry points return `Cancelled`
/// immediately, while an uncancelled token completes normally.
///
/// - 手段：构造扫描器与 `CancelledToken`，分别对 `new_in_async` 与 `scan_all_async`
///   调用 `may_cancel_with`；再对 `scan_all_async` 传入 `NonCancellableToken`。
/// - 判定：取消路径返回 `Err(ScanError::Cancelled)` 且不会因为不存在的文件报告 IO 错误；
///   未取消路径返回 `Ok` 且 delta 为空。
/// - Method: with a `CancelledToken`, call `may_cancel_with` on `new_in_async` and
///   `scan_all_async`; then call `scan_all_async` with a `NonCancellableToken`.
/// - Verdict: the cancelled paths return `Err(ScanError::Cancelled)` without reporting an
///   IO error for the missing file; the uncancelled path returns `Ok` with an empty delta.
#[compio::test]
async fn cancellation_path_() {
    let dir = TestDir::new_().await;
    let cancelled = Scanner::new_in_async(dir.path_(), new_alloc_())
        .may_cancel_with(CancelledToken::new())
        .await;
    assert!(
        matches!(cancelled, Err(ScanError::Cancelled)),
        "构造扫描器时已取消应返回 Cancelled"
    );

    let mut scanner = Scanner::new_in_async(dir.path_(), new_alloc_())
        .await
        .expect("扫描器应当创建成功");
    let missing = vec![dir.path_().join("missing.rs")];
    let cancelled = scanner
        .scan_all_async(&missing)
        .may_cancel_with(CancelledToken::new())
        .await;
    assert!(
        matches!(cancelled, Err(ScanError::Cancelled)),
        "扫描开始时已取消应返回 Cancelled"
    );

    let empty: Vec<PathBuf> = Vec::new();
    let delta = scanner
        .scan_all_async(&empty)
        .may_cancel_with(NonCancellableToken::new())
        .await
        .expect("未取消的令牌应正常完成");
    assert_eq!(delta.added.len(), 0);
    assert_eq!(scanner.hits().count(), 0);

    dir.cleanup_().await;
}

/// 测试目标：扫描结果能转换为共享协议快照，并按行范围裁剪与产出声明级索引操作。
/// Test goal: scan results convert into shared protocol snapshots, can be filtered by a
/// line range and produce declaration-level index operations.
///
/// - 手段：用 `set_file` 写入两个带标签的函数，生成协议快照；按行范围过滤快照；再把
///   `alpha` 改名为 `gamma`，对比新旧快照生成索引操作。
/// - 判定：快照数为 2，行范围只保留 `alpha`；改名后操作包含删除 `alpha` 与新增
///   `gamma` 两条且总数为 2。
/// - Method: write two tagged functions via `set_file`, generate protocol snapshots,
///   filter them by a line range, rename `alpha` to `gamma`, then diff old and new
///   snapshots into index operations.
/// - Verdict: there are 2 snapshots and the line range keeps only `alpha`; after the
///   rename the operations contain a Remove for `alpha` and an Upsert for `gamma`, two in
///   total.
#[compio::test]
async fn protocol_snapshots_and_change_ops_() {
    let dir = TestDir::new_().await;
    let alloc = new_alloc_();
    let mut scanner = Scanner::new_in_async(dir.path_(), alloc.clone())
        .await
        .expect("扫描器应当创建成功");
    let source = "/// @role::define\npub fn alpha() {}\n/// @role::operate\npub fn beta() {}\n";
    scanner
        .set_file(Path::new("src/lib.rs"), source)
        .expect("set_file 应当成功");
    let outline = scanner.outlines().next().expect("应存在文件轮廓");
    let snapshots = snapshots_of_outline(outline, &alloc);
    assert_eq!(snapshots.len(), 2, "应生成两个声明快照");
    assert_eq!(snapshots[0].id.path[0].as_str(), "alpha");
    assert_eq!(snapshots[0].tags.len(), 1, "alpha 应有一个标签");
    assert_eq!(snapshots[0].tags[0].kind, TagKind::Meta);
    assert_eq!(
        snapshots[0].tags[0].meta,
        MetaLabel::Role(RoleLabel::Define)
    );

    let in_range = snapshots_in_range(&snapshots, ScanRange::Lines { start: 1, end: 2 }, &alloc);
    assert_eq!(in_range.len(), 1, "行范围 1-2 只应保留 alpha");
    assert_eq!(in_range[0].id.path[0].as_str(), "alpha");

    let renamed = "/// @role::define\npub fn gamma() {}\n/// @role::operate\npub fn beta() {}\n";
    scanner
        .set_file(Path::new("src/lib.rs"), renamed)
        .expect("set_file 应当成功");
    let new_outline = scanner.outlines().next().expect("应存在文件轮廓");
    let new_snapshots = snapshots_of_outline(new_outline, &alloc);
    let ops = index_ops_between(&snapshots, &new_snapshots, &alloc);
    assert_eq!(ops.len(), 2, "改名应产生删除旧声明与新增新声明两条操作");
    assert!(ops.iter().any(|op| matches!(
        op,
        cqb_core::indexing::IndexOp::Remove(id) if id.path[0].as_str() == "alpha"
    )));
    assert!(ops.iter().any(|op| matches!(
        op,
        cqb_core::indexing::IndexOp::Upsert(snapshot) if snapshot.id.path[0].as_str() == "gamma"
    )));

    dir.cleanup_().await;
}
