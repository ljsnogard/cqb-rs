//! `rs_scan` 的集成测试：真实样例 `cqb_core`、增量刷新与文档关联。

use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use bumplist_alloc::{BumpListAlloc, PageSize};
use cqb_rs_scan::{DeclKind, DiagnosticKind, FileUpdate, Scanner};

/// 创建一个供测试使用的 BumpListAlloc。
fn new_alloc_() -> BumpListAlloc {
    BumpListAlloc::new(PageSize::P64K).expect("P64K 应当受支持")
}

/// 测试用临时目录；析构时尽力清理。
struct TestDir {
    path_: PathBuf,
}

impl TestDir {
    /// 在系统临时目录下创建唯一目录。
    fn new_() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path_ =
            std::env::temp_dir().join(format!("cqb_rs_scan_test_{}_{}", std::process::id(), id));
        fs::create_dir_all(&path_).expect("临时目录应当创建成功");
        Self { path_ }
    }

    /// 返回临时目录路径。
    fn path_(&self) -> &Path {
        &self.path_
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path_);
    }
}

/// 测试目标：能够扫描 cqb_core 并提取全部 8 处 `@` 标签及其关联声明。
/// Test goal: scan cqb_core and extract all 8 `@` tags together with their associated
/// declarations.
///
/// - 手段：以 `crates/cqb_core` 为扫描根全量扫描，按文件、行号、元标签、用户标签、
///   声明种类与语法路径逐条核对命中。
/// - 判定：恰好 8 条命中且逐条匹配预期；字符串字面量中的 `@role::...` 不产生命中；
///   无诊断与游离文档。
/// - Method: full-scan `crates/cqb_core`, then verify every hit by file, line, meta label,
///   user labels, declaration kind and syntactic path.
/// - Verdict: exactly 8 hits matching the expected table; `@role::...` inside string
///   literals produces no hit; there are no diagnostics or orphan docs.
#[test]
fn scan_cqb_core_tags_() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../cqb_core");
    let mut scanner = Scanner::new_in(&root, new_alloc_()).expect("扫描器应当创建成功");
    let delta = scanner.scan_all().expect("扫描 cqb_core 应当成功");
    assert_eq!(delta.added.len(), 4, "cqb_core 应有 4 个 Rust 源文件");
    assert_eq!(delta.modified.len(), 0);
    assert_eq!(delta.removed.len(), 0);

    let hits: Vec<_> = scanner.hits().collect();
    assert_eq!(hits.len(), 8, "cqb_core 应有 8 处标签命中");

    type ExpectedHit = (
        &'static str,
        u32,
        &'static str,
        &'static [&'static str],
        DeclKind,
        &'static [&'static str],
    );
    let expected: [ExpectedHit; 8] = [
        (
            "src/history.rs",
            18,
            "role",
            &["define"],
            DeclKind::Struct,
            &["CommitKey"],
        ),
        (
            "src/labels.rs",
            5,
            "role",
            &["define"],
            DeclKind::Trait,
            &["TrLabel"],
        ),
        (
            "src/labels.rs",
            23,
            "role",
            &["define"],
            DeclKind::Enum,
            &["MetaLabel"],
        ),
        (
            "src/labels.rs",
            32,
            "role",
            &["define"],
            DeclKind::Enum,
            &["RoleLabel"],
        ),
        (
            "src/labels.rs",
            45,
            "role",
            &["define"],
            DeclKind::Enum,
            &["ArchLabel"],
        ),
        (
            "src/labels.rs",
            58,
            "role",
            &["operate"],
            DeclKind::Function,
            &["RoleLabel", "meta"],
        ),
        (
            "src/labels.rs",
            63,
            "role",
            &["operate"],
            DeclKind::Function,
            &["RoleLabel", "cont"],
        ),
        (
            "src/labels.rs",
            64,
            "ability",
            &["display"],
            DeclKind::Function,
            &["RoleLabel", "cont"],
        ),
    ];

    for (file, line, meta, labels, kind, path) in expected {
        let hit = hits
            .iter()
            .find(|hit| {
                hit.file.as_str() == file
                    && hit.tag.span.start.line == line
                    && hit.tag.meta.as_str() == meta
                    && hit
                        .tag
                        .labels
                        .iter()
                        .map(|label| label.as_str())
                        .eq(labels.iter().copied())
            })
            .unwrap_or_else(|| panic!("未找到预期命中：{file}:{line} @{meta}"));
        let target = hit.target.as_ref().expect("每条命中都应有声明目标");
        assert_eq!(target.kind, kind, "{file}:{line} 的声明种类不符");
        assert_eq!(
            target
                .path
                .iter()
                .map(|part| part.as_str())
                .collect::<Vec<_>>(),
            path,
            "{file}:{line} 的语法路径不符"
        );
        let expected_column = if line >= 58 { 9 } else { 5 };
        assert_eq!(
            hit.tag.span.start.column, expected_column,
            "标签应位于 doc 行首的 @ 处"
        );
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
        assert!(outline.doc.is_none(), "cqb_core 没有文件级 //! 文档");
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
/// - 手段：在临时目录写入两个 Rust 文件并全量扫描，随后修改其中一个、删除另一个并
///   分别调用 `refresh`；再用 `set_file` 更新同一文件两次。
/// - 判定：每次 `ScanDelta` 只列出受影响的文件、未变文件计入 `unchanged`，命中数随
///   内容变化，`set_file` 依次返回 `Modified` 与 `Unchanged`。
/// - Method: create two Rust files in a temp dir, scan fully, modify one and delete the
///   other with `refresh` in between, then update one file twice via `set_file`.
/// - Verdict: each `ScanDelta` reports only affected files, unchanged files are counted,
///   hit counts follow the content, and `set_file` returns `Modified` then `Unchanged`.
#[test]
fn refresh_and_set_file_() {
    let dir = TestDir::new_();
    let src = dir.path_().join("src");
    fs::create_dir_all(&src).expect("src 目录应当创建成功");
    let a_path = src.join("a.rs");
    let b_path = src.join("b.rs");
    fs::write(&a_path, "/// @role::[define]\npub struct A;\n").expect("写入 a.rs 应当成功");
    fs::write(&b_path, "/// @role::[operate]\npub fn b() {}\n").expect("写入 b.rs 应当成功");

    let mut scanner = Scanner::new_in(dir.path_(), new_alloc_()).expect("扫描器应当创建成功");
    let delta = scanner.scan_all().expect("首次扫描应当成功");
    assert_eq!(delta.added.len(), 2);
    assert_eq!(scanner.hits().count(), 2);

    fs::write(
        &a_path,
        "/// @role::[integrate, operate]\npub struct A;\n/// @ability::[display]\npub fn a() {}\n",
    )
    .expect("修改 a.rs 应当成功");
    let delta = scanner.refresh().expect("刷新应当成功");
    let modified: Vec<_> = delta.modified.iter().map(|path| path.as_str()).collect();
    assert_eq!(modified, vec!["src/a.rs"]);
    assert_eq!(delta.added.len(), 0);
    assert_eq!(delta.removed.len(), 0);
    assert_eq!(delta.unchanged, 1);
    assert_eq!(scanner.hits().count(), 3);

    let role_labels: Vec<_> = scanner
        .hits()
        .find(|hit| hit.file.as_str() == "src/a.rs" && hit.tag.meta.as_str() == "role")
        .expect("应找到 a.rs 的 role 标签")
        .tag
        .labels
        .iter()
        .map(|label| label.as_str())
        .collect();
    assert_eq!(role_labels, vec!["integrate", "operate"]);

    fs::remove_file(&b_path).expect("删除 b.rs 应当成功");
    let delta = scanner.refresh().expect("刷新应当成功");
    let removed: Vec<_> = delta.removed.iter().map(|path| path.as_str()).collect();
    assert_eq!(removed, vec!["src/b.rs"]);
    assert_eq!(delta.unchanged, 1);
    assert_eq!(scanner.hits().count(), 2);

    let update = scanner
        .set_file(Path::new("src/a.rs"), "/// @role\npub struct A;\n")
        .expect("set_file 应当成功");
    assert_eq!(update, FileUpdate::Modified);
    assert_eq!(scanner.hits().count(), 1);
    let update = scanner
        .set_file(Path::new("src/a.rs"), "/// @role\npub struct A;\n")
        .expect("set_file 应当成功");
    assert_eq!(update, FileUpdate::Unchanged);
    assert_eq!(scanner.hits().count(), 1);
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
#[test]
fn docs_and_diagnostics_() {
    let dir = TestDir::new_();
    let source = "//! 文件级文档\n\
//! @arch::[layer]\n\
/// 模块外置文档\n\
/// @role::[define]\n\
pub mod inner {\n\
    //! 模块内置文档\n\
    //! @role::[integrate]\n\
    /// 函数文档\n\
    /// @ability::[display]\n\
    pub fn f() {}\n\
}\n\
/// @role::[define]\n\
pub use std::fmt;\n\
/// @role::[operate]\n\
pub struct S;\n\
/// @role::[bad, ]\n\
pub fn h() {}\n";
    let mut scanner = Scanner::new_in(dir.path_(), new_alloc_()).expect("扫描器应当创建成功");
    let update = scanner
        .set_file(Path::new("src/lib.rs"), source)
        .expect("set_file 应当成功");
    assert_eq!(update, FileUpdate::Added);

    let hits: Vec<_> = scanner.hits().collect();
    assert_eq!(hits.len(), 6, "应有 6 条合法标签命中");

    let file_hit = hits
        .iter()
        .find(|hit| hit.tag.meta.as_str() == "arch")
        .expect("应存在文件级标签");
    assert_eq!(file_hit.tag.span.start.line, 2);
    assert!(file_hit.target.is_none(), "文件级 //! 文档没有声明目标");

    let inner_hits: Vec<_> = hits
        .iter()
        .filter(|hit| {
            hit.target
                .as_ref()
                .is_some_and(|target| target.kind == DeclKind::Module)
        })
        .collect();
    assert_eq!(inner_hits.len(), 2, "模块应同时有外置与内置标签");

    let function_hit = hits
        .iter()
        .find(|hit| hit.tag.meta.as_str() == "ability")
        .expect("应存在函数标签");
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
        .find(|hit| hit.tag.span.start.line == 12 && hit.tag.meta.as_str() == "role")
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
}

/// 测试目标：块文档 `/** */` 与内置块文档 `/*! */` 中的标签也能被识别并关联。
/// Test goal: tags inside block docs `/** */` and inner block docs `/*! */` are also
/// recognized and associated.
///
/// - 手段：用 `set_file` 写入文件级内置块文档、单行与多行外置块文档，扫描后逐条核对。
/// - 判定：3 条命中分别关联文件级（无目标）、结构体 B 与函数 c，函数 c 的两个用户标签
///   按顺序解析成功。
/// - Method: feed file-level inner block docs plus single-line and multi-line outer block
///   docs via `set_file`, then verify each hit.
/// - Verdict: 3 hits target the file (no declaration), struct B and fn c respectively, and
///   the two user labels of fn c parse in order.
#[test]
fn block_docs_() {
    let dir = TestDir::new_();
    let source = "/*! @arch::[layer] */\n\
/**\n\
 * @role::[define]\n\
 */\n\
pub struct B;\n\
/** @ability::[display, operate] */\n\
pub fn c() {}\n";
    let mut scanner = Scanner::new_in(dir.path_(), new_alloc_()).expect("扫描器应当创建成功");
    scanner
        .set_file(Path::new("src/lib.rs"), source)
        .expect("set_file 应当成功");

    let hits: Vec<_> = scanner.hits().collect();
    assert_eq!(hits.len(), 3, "块文档中应有 3 条标签命中");

    let file_hit = hits
        .iter()
        .find(|hit| hit.tag.meta.as_str() == "arch")
        .expect("应存在文件级块文档标签");
    assert!(file_hit.target.is_none());
    assert_eq!(file_hit.tag.span.start.line, 1);

    let struct_hit = hits
        .iter()
        .find(|hit| hit.tag.meta.as_str() == "role")
        .expect("应存在结构体块文档标签");
    let struct_target = struct_hit.target.as_ref().expect("结构体标签应有目标");
    assert_eq!(struct_target.kind, DeclKind::Struct);
    assert_eq!(
        struct_target.name.as_ref().map(|name| name.as_str()),
        Some("B")
    );

    let function_hit = hits
        .iter()
        .find(|hit| hit.tag.meta.as_str() == "ability")
        .expect("应存在函数块文档标签");
    assert_eq!(
        function_hit
            .tag
            .labels
            .iter()
            .map(|label| label.as_str())
            .collect::<Vec<_>>(),
        vec!["display", "operate"]
    );
    assert_eq!(
        function_hit
            .target
            .as_ref()
            .and_then(|target| target.name.as_ref())
            .map(|name| name.as_str()),
        Some("c")
    );
}
