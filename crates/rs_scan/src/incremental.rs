//! 增量扫描辅助：git 脏文件/版本信息与 `cargo check` 诊断收集。
//!
//! 这里的函数都是同步的，CLI 在 compio 运行时中通过 `spawn_blocking` 调用。

use alloc::{alloc::Global, vec::Vec};
use core::{
    alloc::{Allocator, AllocatorClone},
    fmt,
};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use abs_denco::{
    driver::sync::XtReadDecode,
    message::{DecodeCtx, TrDecode, UnknownPolicy},
};
use abs_str::String as AbsString;
use cqb_core::indexing::{
    CheckDiagnostic, CheckStatus, DiagnosticLevel, SourcePos, SourceSpan, TextRange,
};
use denco_macro::Decode;
use json_denco::message::{JsonDecoder, JsonFormatConfig};

/// 当前 git 版本信息。
///
/// @ability report
/// @domain git
/// @layer reporting_layer
pub struct GitInfo<A: AllocatorClone = Global> {
    /// HEAD 提交号。
    pub commit: Option<AbsString<A>>,
    /// 当前分支名。
    pub branch: AbsString<A>,
    /// 父提交号。
    pub parent: Option<AbsString<A>>,
    /// 工作区是否存在未提交修改。
    pub dirty: bool,
}

impl<A: AllocatorClone> Clone for GitInfo<A> {
    fn clone(&self) -> Self {
        Self {
            commit: self.commit.clone(),
            branch: self.branch.clone(),
            parent: self.parent.clone(),
            dirty: self.dirty,
        }
    }
}

impl<A: AllocatorClone> fmt::Debug for GitInfo<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GitInfo")
            .field("commit", &self.commit)
            .field("branch", &self.branch)
            .field("parent", &self.parent)
            .field("dirty", &self.dirty)
            .finish()
    }
}

impl<A: AllocatorClone> PartialEq for GitInfo<A> {
    fn eq(&self, other: &Self) -> bool {
        self.commit.as_deref() == other.commit.as_deref()
            && self.branch.as_str() == other.branch.as_str()
            && self.parent.as_deref() == other.parent.as_deref()
            && self.dirty == other.dirty
    }
}

impl<A: AllocatorClone> Eq for GitInfo<A> {}

/// 一次 `cargo check` 的结果。
///
/// @ability report
/// @domain cargo
/// @layer reporting_layer
pub struct CheckRun<A: Allocator = Global> {
    /// 检查状态。
    pub status: CheckStatus,
    /// 收集到的错误/警告诊断。
    pub diagnostics: Vec<CheckDiagnostic<A>, A>,
}

/// 执行 git 命令并返回是否成功与 stdout 文本。
/// `git` 命令行输出与错误文本属于外部命令边界，中间结果保留 std `String`。
fn run_git_(dir: &Path, args: &[&str]) -> Result<(bool, String), String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .map_err(|error| format!("执行 git 失败：{error}"))?;
    Ok((
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).to_string(),
    ))
}

/// 取得仓库根目录。
/// 返回值为 OS 路径，保留 std `PathBuf` 边界。
pub fn git_repo_root(root: &Path) -> Result<PathBuf, String> {
    let (ok, text) = run_git_(root, &["rev-parse", "--show-toplevel"])?;
    if !ok {
        return Err(format!("{} 不是 git 仓库", root.display()));
    }
    let line = text.lines().next().unwrap_or("").trim();
    if line.is_empty() {
        return Err("git 未返回仓库根目录".to_string());
    }
    Ok(PathBuf::from(line))
}

/// 把分支名、标签或短提交号解析为完整提交号。
///
/// 兼容入口：使用 `Global` allocator 并以 std `String` 返回（git 命令行文本边界）；
/// 需要自定义 allocator 时使用 [`git_rev_parse_with`]。
pub fn git_rev_parse(root: &Path, revision: &str) -> Result<String, String> {
    git_rev_parse_with(root, revision, Global).map(|value| value.as_str().to_string())
}

/// 把分支名、标签或短提交号解析为完整提交号；结果由 `alloc` 分配。
pub fn git_rev_parse_with<A: AllocatorClone>(
    root: &Path,
    revision: &str,
    alloc: A,
) -> Result<AbsString<A>, String> {
    let repo = git_repo_root(root)?;
    let (ok, text) = run_git_(&repo, &["rev-parse", revision])?;
    if !ok {
        return Err(format!("无法解析 git 版本：{revision}"));
    }
    let value = text.trim();
    if value.is_empty() {
        return Err(format!("git 版本为空：{revision}"));
    }
    Ok(AbsString::from_str_in(value, alloc))
}

/// 读取当前分支、提交与工作区状态（兼容入口，使用 `Global`）。
///
/// 需要自定义 allocator 时使用 [`git_info_with`]。
pub fn git_info(root: &Path) -> Result<GitInfo<Global>, String> {
    git_info_with(root, Global)
}

/// 读取当前分支、提交与工作区状态；结果由 `alloc` 分配。
pub fn git_info_with<A: AllocatorClone>(root: &Path, alloc: A) -> Result<GitInfo<A>, String> {
    let repo = git_repo_root(root)?;
    let (_, commit) = run_git_(&repo, &["rev-parse", "HEAD"])?;
    let (_, branch) = run_git_(&repo, &["rev-parse", "--abbrev-ref", "HEAD"])?;
    let (parent_ok, parent) = run_git_(&repo, &["rev-parse", "HEAD^"])?;
    let (_, status) = run_git_(&repo, &["status", "--porcelain"])?;
    let commit_text = commit.trim();
    let parent_text = parent.trim();
    Ok(GitInfo {
        commit: if commit_text.is_empty() {
            None
        } else {
            Some(AbsString::from_str_in(commit_text, A::clone(&alloc)))
        },
        branch: AbsString::from_str_in(branch.trim(), A::clone(&alloc)),
        parent: if parent_ok && !parent_text.is_empty() {
            Some(AbsString::from_str_in(parent_text, A::clone(&alloc)))
        } else {
            None
        },
        dirty: status.lines().any(|line| {
            let path = line.get(3usize..).unwrap_or("");
            !path.trim().is_empty() && !is_internal_path_(path.trim())
        }),
    })
}

/// 判断路径是否属于 CQB 自身的工作目录。
fn is_internal_path_(path: &str) -> bool {
    path == ".cqb"
        || path.starts_with(".cqb/")
        || path == ".tmp"
        || path.starts_with(".tmp/")
}

/// 把仓库相对路径转换为扫描根相对路径。
fn root_relative_<A: AllocatorClone>(
    repo_root: &Path,
    root: &Path,
    repo_relative: &str,
    alloc: &A,
) -> Option<AbsString<A>> {
    let root_abs = fs::canonicalize(root).ok()?;
    let repo_abs = fs::canonicalize(repo_root).ok()?;
    let full = repo_abs.join(repo_relative);
    let relative = full.strip_prefix(&root_abs).ok()?;
    let mut parts = Vec::new_in(A::clone(alloc));
    for component in relative.components() {
        parts.push(AbsString::from_str_in(
            component.as_os_str().to_str()?,
            A::clone(alloc),
        ));
    }
    if parts.is_empty() {
        None
    } else {
        let mut out = AbsString::new_in(A::clone(alloc));
        for (index, part) in parts.iter().enumerate() {
            if index > 0usize {
                out.push('/');
            }
            out.push_str(part.as_str());
        }
        Some(out)
    }
}

/// 列出相对 base（缺省为 HEAD）修改/删除的已跟踪文件，以及未跟踪文件。
///
/// 路径相对 `root`，并按字典序去重。
///
/// 兼容入口：使用 `Global` allocator 并以 std `String` 返回（git 命令行文本边界）；
/// 需要自定义 allocator 时使用 [`git_changed_files_with`]。
pub fn git_changed_files(root: &Path, base: Option<&str>) -> Result<Vec<String>, String> {
    git_changed_files_with(root, base, Global).map(|paths| {
        let mut out = Vec::new();
        for path in paths {
            out.push(path.as_str().to_string());
        }
        out
    })
}

/// 列出相对 base（缺省为 HEAD）修改/删除的已跟踪文件，以及未跟踪文件。
///
/// 路径相对 `root`，按字典序去重并由 `alloc` 分配。
pub fn git_changed_files_with<A: AllocatorClone>(
    root: &Path,
    base: Option<&str>,
    alloc: A,
) -> Result<Vec<AbsString<A>, A>, String> {
    let repo = git_repo_root(root)?;
    let base = base.unwrap_or("HEAD");
    let mut changed = BTreeSet::new_in(A::clone(&alloc));
    let (ok, diff) = run_git_(
        &repo,
        &["diff", "--name-only", "--no-renames", base, "--"],
    )?;
    if !ok {
        return Err(format!("git diff 失败（base={base}）"));
    }
    for line in diff.lines() {
        if let Some(path) = root_relative_(&repo, root, line.trim(), &alloc)
            && !is_internal_path_(path.as_str())
        {
            changed.insert(path);
        }
    }
    let (ok, untracked) = run_git_(
        &repo,
        &["ls-files", "--others", "--exclude-standard"],
    )?;
    if !ok {
        return Err("git ls-files 失败".to_string());
    }
    for line in untracked.lines() {
        if let Some(path) = root_relative_(&repo, root, line.trim(), &alloc)
            && !is_internal_path_(path.as_str())
        {
            changed.insert(path);
        }
    }
    let mut out = Vec::new_in(A::clone(&alloc));
    for path in changed {
        out.push(path);
    }
    Ok(out)
}

/// 读取某个版本中的文件内容；文件在该版本不存在时返回 `None`。
///
/// 兼容入口：使用 `Global` allocator 并以 std `String` 返回（git 命令行文本边界）；
/// 需要自定义 allocator 时使用 [`git_show_file_with`]。
pub fn git_show_file(
    root: &Path,
    revision: &str,
    path: &str,
) -> Result<Option<String>, String> {
    git_show_file_with(root, revision, path, Global)
        .map(|content| content.map(|text| text.as_str().to_string()))
}

/// 读取某个版本中的文件内容；文件在该版本不存在时返回 `None`。
/// 结果文本由 `alloc` 分配。
pub fn git_show_file_with<A: AllocatorClone>(
    root: &Path,
    revision: &str,
    path: &str,
    alloc: A,
) -> Result<Option<AbsString<A>>, String> {
    let repo = git_repo_root(root)?;
    let repo_relative = {
        // 仓库相对路径拼接与 `git show` 的 `rev:path` 规格属于 OS 路径 / git CLI
        // 边界，中间文本保留 std `String`。
        let root_abs = fs::canonicalize(root)
            .map_err(|error| format!("规范化扫描根失败：{error}"))?;
        let repo_abs = fs::canonicalize(&repo)
            .map_err(|error| format!("规范化仓库根失败：{error}"))?;
        let relative = root_abs
            .strip_prefix(&repo_abs)
            .map_err(|_| "扫描根不在 git 仓库内".to_string())?;
        let mut parts = Vec::new();
        for component in relative.components() {
            parts.push(component.as_os_str().to_string_lossy().to_string());
        }
        if parts.is_empty() {
            path.to_string()
        } else {
            format!("{}/{}", parts.join("/"), path)
        }
    };
    let spec = format!("{revision}:{repo_relative}");
    let output = Command::new("git")
        .arg("-C")
        .arg(&repo)
        .arg("show")
        .arg(&spec)
        .output()
        .map_err(|error| format!("执行 git show 失败：{error}"))?;
    if !output.status.success() {
        return Ok(None);
    }
    let text = String::from_utf8(output.stdout)
        .map_err(|error| format!("版本文件不是有效 UTF-8：{error}"))?;
    Ok(Some(AbsString::from_str_in(&text, alloc)))
}

/// `cargo check` JSON 输出的顶层行。
///
/// @ability report
/// @domain cargo
/// @layer reporting_layer
#[derive(Decode)]
struct CargoLine_<A: Allocator = Global> {
    /// 行类型。
    #[denco(rename = "reason")]
    reason_: Option<abs_str::String<A>>,
    /// 编译器消息。
    #[denco(rename = "message")]
    message_: Option<CompilerMessage_<A>>,
}

/// 编译器消息。
///
/// @ability report
/// @domain cargo
/// @layer reporting_layer
#[derive(Decode)]
struct CompilerMessage_<A: Allocator = Global> {
    /// 级别。
    #[denco(rename = "level")]
    level_: abs_str::String<A>,
    /// 文本。
    #[denco(rename = "message")]
    message_: abs_str::String<A>,
    /// 位置列表。
    #[denco(rename = "spans")]
    spans_: Option<Vec<MessageSpan_<A>, A>>,
}

/// 编译器消息的位置。
///
/// @ability report
/// @domain cargo
/// @layer reporting_layer
#[derive(Decode)]
struct MessageSpan_<A: Allocator = Global> {
    /// 文件路径（相对 workspace 根）。
    #[denco(rename = "file_name")]
    file_name_: abs_str::String<A>,
    /// 起始行（1-based）。
    #[denco(rename = "line_start")]
    line_start_: u32,
    /// 结束行（1-based）。
    #[denco(rename = "line_end")]
    line_end_: u32,
    /// 起始列（1-based）。
    #[denco(rename = "column_start")]
    column_start_: u32,
    /// 结束列（1-based）。
    #[denco(rename = "column_end")]
    column_end_: u32,
    /// 是否为主位置。
    #[denco(rename = "is_primary", default)]
    is_primary_: bool,
}

/// 解析一行 cargo check JSON；未知字段跳过以兼容 cargo 输出的扩展字段。
fn decode_cargo_line_<A: Allocator + Clone>(line: &str, alloc: &A) -> Option<CargoLine_<A>> {
    let mut config = JsonFormatConfig::compact_default();
    config.message.unknown = UnknownPolicy::Skip;
    let parser = CargoLine_::<A>::decoder_with_ctx(DecodeCtx::value(
        config.message,
        A::clone(alloc),
    ));
    let decoder = JsonDecoder::new(parser, config);
    let mut cursor = line.as_bytes();
    let mut window = [0u8; 8192usize];
    cursor.decode(decoder, &mut window).ok()
}

/// 解析 `cargo check --message-format=json` 的输出。
pub fn parse_cargo_check_output<A: Allocator + Clone>(
    stdout: &[u8],
    exit_success: bool,
    alloc: &A,
) -> CheckRun<A> {
    let mut diagnostics = Vec::new_in(A::clone(alloc));
    // cargo JSON 输出文本属于外部命令输出边界，读取时先保留 std &str。
    let text = String::from_utf8_lossy(stdout);
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some(parsed) = decode_cargo_line_(line, alloc) else {
            continue;
        };
        if parsed.reason_.as_deref() != Some("compiler-message") {
            continue;
        }
        let Some(message) = parsed.message_ else {
            continue;
        };
        let level = match message.level_.as_str() {
            "error" => DiagnosticLevel::Error,
            "warning" => DiagnosticLevel::Warning,
            _ => continue,
        };
        let span = {
            let spans = message.spans_.as_deref().unwrap_or(&[]);
            spans
                .iter()
                .find(|span| span.is_primary_)
                .or_else(|| spans.first())
                .map(|span| SourceSpan {
                    file: span.file_name_.clone(),
                    range: TextRange { start: 0, end: 0 },
                    start: SourcePos {
                        line: span.line_start_,
                        column: span.column_start_,
                    },
                    end: SourcePos {
                        line: span.line_end_,
                        column: span.column_end_,
                    },
                })
        };
        diagnostics.push(CheckDiagnostic {
            level,
            message: message.message_,
            span,
        });
    }
    let has_error = diagnostics
        .iter()
        .any(|diagnostic| diagnostic.level == DiagnosticLevel::Error);
    let status = if exit_success && !has_error {
        CheckStatus::Passed
    } else {
        CheckStatus::Failed
    };
    CheckRun {
        status,
        diagnostics,
    }
}

/// 在给定 Cargo 清单目录运行 `cargo check --workspace --message-format=json`。
///
/// 目录下不存在 `Cargo.toml` 时返回 [`CheckStatus::Skipped`]。
pub fn run_cargo_check<A: Allocator + Clone>(
    manifest_dir: &Path,
    alloc: &A,
) -> Result<CheckRun<A>, String> {
    let manifest = manifest_dir.join("Cargo.toml");
    if !manifest.is_file() {
        return Ok(CheckRun {
            status: CheckStatus::Skipped,
            diagnostics: Vec::new_in(A::clone(alloc)),
        });
    }
    // 错误文本来自外部 cargo 命令输出边界，保留 std `String`。
    let output = Command::new("cargo")
        .arg("check")
        .arg("--workspace")
        .arg("--message-format=json")
        .arg("--manifest-path")
        .arg(&manifest)
        .output()
        .map_err(|error| format!("执行 cargo check 失败：{error}"))?;
    Ok(parse_cargo_check_output(
        &output.stdout,
        output.status.success(),
        alloc,
    ))
}

#[cfg(test)]
mod tests_ {
    use alloc::alloc::Global;
    use std::{
        sync::atomic::{AtomicU64, Ordering},
        time::UNIX_EPOCH,
    };

    use bumplist_alloc::{BumpListAlloc, PageSize};

    use super::*;

    /// 创建唯一临时目录。
    fn temp_dir_() -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let stamp = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "cqb_scan_inc_test_{}_{}_{}",
            std::process::id(),
            id,
            stamp
        ));
        fs::create_dir_all(&path).expect("创建临时目录应成功");
        path
    }

    /// 测试目标：git 脏文件列表包含已修改与未跟踪文件，并能读取 base 版本内容。
    /// Test goal: the git dirty-file list includes modified and untracked files and base
    /// content can be read.
    ///
    /// - 手段：在临时目录初始化 git 仓库，提交 `src/a.rs`，修改它并增加未跟踪文件
    ///   `src/b.rs`，再调用 `git_changed_files` 与 `git_show_file`。
    /// - 判定：脏文件列表包含两个文件；`git_show_file("HEAD", "src/a.rs")` 返回旧内容，
    ///   不存在的文件返回 `None`。
    /// - Method: initialize a git repo in a temp dir, commit `src/a.rs`, modify it, add
    ///   untracked `src/b.rs`, then call `git_changed_files` and `git_show_file`.
    /// - Verdict: the dirty list contains both files; `git_show_file("HEAD", "src/a.rs")`
    ///   returns old content and a missing file returns `None`.
    #[test]
    fn git_changed_files_and_show_() {
        let root = temp_dir_();
        fs::create_dir_all(root.join("src")).expect("创建 src 应成功");
        fs::write(root.join("src/a.rs"), "pub fn a() {}\n").expect("写文件应成功");
        let git = |args: &[&str]| {
            let status = Command::new("git")
                .arg("-C")
                .arg(&root)
                .args(args)
                .status()
                .expect("git 应可执行");
            assert!(status.success(), "git {args:?} 应成功");
        };
        git(&["init", "-q"]);
        git(&["add", "src/a.rs"]);
        git(&[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-q",
            "-m",
            "init",
        ]);
        fs::write(root.join("src/a.rs"), "pub fn a() { 1; }\n").expect("写文件应成功");
        fs::write(root.join("src/b.rs"), "pub fn b() {}\n").expect("写文件应成功");

        let changed = git_changed_files(&root, None).expect("读取脏文件应成功");
        assert_eq!(changed, vec!["src/a.rs".to_string(), "src/b.rs".to_string()]);
        let old = git_show_file(&root, "HEAD", "src/a.rs")
            .expect("读取旧版本应成功")
            .expect("旧文件应存在");
        assert_eq!(old, "pub fn a() {}\n");
        assert!(
            git_show_file(&root, "HEAD", "src/b.rs")
                .expect("读取不存在文件应成功")
                .is_none()
        );
        let info = git_info(&root).expect("读取版本信息应成功");
        assert!(info.commit.is_some());
        assert!(info.dirty);
        let _ = fs::remove_dir_all(&root);
    }

    /// 测试目标：cargo JSON 输出解析为错误/警告诊断与检查状态。
    /// Test goal: cargo JSON output parses into error/warning diagnostics and check status.
    ///
    /// - 手段：构造包含一条 warning 与一条 error 诊断的 JSON 行，分别按成功与失败
    ///   退出状态调用 `parse_cargo_check_output`。
    /// - 判定：诊断数量、级别、消息与起始行列正确；有 error 或退出失败时为 Failed。
    /// - Method: build JSON lines with one warning and one error, then call
    ///   `parse_cargo_check_output` with success and failure exit states.
    /// - Verdict: diagnostic counts, levels, messages and positions are correct; status is
    ///   Failed when an error exists or the process failed.
    #[test]
    fn parse_cargo_json_diagnostics_() {
        let warning = r#"{"reason":"compiler-message","message":{"level":"warning","message":"unused","spans":[{"file_name":"src/lib.rs","line_start":3,"line_end":3,"column_start":5,"column_end":9,"is_primary":true}]}}"#;
        let error = r#"{"reason":"compiler-message","message":{"level":"error","message":"mismatch","spans":[{"file_name":"src/lib.rs","line_start":7,"line_end":7,"column_start":1,"column_end":4,"is_primary":true}]}}"#;
        let text = format!("{warning}\n{error}\n");
        let run = parse_cargo_check_output(text.as_bytes(), false, &Global);
        assert_eq!(run.status, CheckStatus::Failed);
        assert_eq!(run.diagnostics.len(), 2usize);
        assert_eq!(run.diagnostics[0].level, DiagnosticLevel::Warning);
        assert_eq!(run.diagnostics[0].message.as_str(), "unused");
        let span = run.diagnostics[1].span.as_ref().expect("error 应有位置");
        assert_eq!(span.start.line, 7);
        assert_eq!(span.start.column, 1);

        let run = parse_cargo_check_output(
            format!("{warning}\n").as_bytes(),
            true,
            &Global,
        );
        assert_eq!(run.status, CheckStatus::Passed);
    }

    /// 测试目标：cargo check JSON 的未知字段可被跳过，缺省字段使用默认值。
    /// Test goal: unknown fields in cargo check JSON are skipped and missing optional fields
    /// use defaults.
    ///
    /// - 手段：构造含未知顶层/嵌套字段与缺省 `is_primary` 的 compiler-message 行并解析。
    /// - 判定：诊断仍被识别，消息与位置正确，缺省 `is_primary` 不阻止解析。
    /// - Method: parse a compiler-message line with unknown top-level/nested fields and a
    ///   missing `is_primary`.
    /// - Verdict: the diagnostic is still recognized with the right message and location,
    ///   and the missing `is_primary` does not block parsing.
    #[test]
    fn parse_cargo_json_skips_unknown_fields_() {
        let line = r#"{"reason":"compiler-message","extra":123,"message":{"level":"warning","message":"unused","children":[],"rendered":"...","spans":[{"file_name":"src/lib.rs","line_start":1,"line_end":2,"column_start":3,"column_end":4,"extra_span":true}]}}"#;
        let run = parse_cargo_check_output(
            format!("{line}\n").as_bytes(),
            true,
            &Global,
        );
        assert_eq!(run.diagnostics.len(), 1usize);
        assert_eq!(run.diagnostics[0].message.as_str(), "unused");
        let span = run.diagnostics[0].span.as_ref().expect("warning 应有位置");
        assert_eq!(span.start.line, 1);
        assert_eq!(span.start.column, 3);
    }

    /// 测试目标：`git_info_with`、git 辅助与 `parse_cargo_check_output` 按调用者传入的
    /// `BumpListAlloc` 分配结果。
    /// Test goal: `git_info_with`, the git helpers and `parse_cargo_check_output` allocate
    /// their results from the caller-provided `BumpListAlloc`.
    ///
    /// - 手段：在临时 git 仓库中提交一个文件并修改它，然后用 `BumpListAlloc` 调用
    ///   `git_info_with`、`git_changed_files_with`、`git_show_file_with`、
    ///   `git_rev_parse_with`，并用同一 allocator 解析一条 cargo JSON 诊断。
    /// - 判定：版本信息已填充且 dirty 为真，脏文件包含被修改文件，旧版本内容正确，
    ///   HEAD 提交号与版本信息一致，诊断消息与位置正确。
    /// - Method: commit a file in a temp git repo, modify it, then call `git_info_with`,
    ///   `git_changed_files_with`, `git_show_file_with` and `git_rev_parse_with` with a
    ///   `BumpListAlloc`, and parse one cargo JSON diagnostic with the same allocator.
    /// - Verdict: git info is populated and dirty, the changed list contains the modified
    ///   file, the old content matches, the HEAD revision equals the reported commit, and
    ///   the diagnostic message and span are correct.
    #[test]
    fn custom_allocator_git_info_and_cargo_output_() {
        let root = temp_dir_();
        fs::create_dir_all(root.join("src")).expect("创建 src 应成功");
        fs::write(root.join("src/a.rs"), "pub fn a() {}\n").expect("写文件应成功");
        let git = |args: &[&str]| {
            let status = Command::new("git")
                .arg("-C")
                .arg(&root)
                .args(args)
                .status()
                .expect("git 应可执行");
            assert!(status.success(), "git {args:?} 应成功");
        };
        git(&["init", "-q"]);
        git(&["add", "src/a.rs"]);
        git(&[
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "-q",
            "-m",
            "init",
        ]);
        fs::write(root.join("src/a.rs"), "pub fn a() { 1; }\n").expect("写文件应成功");
        let alloc = BumpListAlloc::new(PageSize::P64K).expect("P64K 应受支持");
        let info = git_info_with(&root, alloc.clone()).expect("读取版本信息应成功");
        assert!(info.commit.as_deref().is_some());
        assert!(!info.branch.as_str().is_empty());
        assert!(info.dirty);
        let changed =
            git_changed_files_with(&root, None, alloc.clone()).expect("读取脏文件应成功");
        assert!(changed.iter().any(|path| path.as_str() == "src/a.rs"));
        let old = git_show_file_with(&root, "HEAD", "src/a.rs", alloc.clone())
            .expect("读取旧版本应成功")
            .expect("旧文件应存在");
        assert_eq!(old.as_str(), "pub fn a() {}\n");
        let revision =
            git_rev_parse_with(&root, "HEAD", alloc.clone()).expect("解析版本应成功");
        assert_eq!(revision.as_str(), info.commit.as_deref().unwrap_or(""));
        let line = r#"{"reason":"compiler-message","message":{"level":"error","message":"boom","spans":[{"file_name":"src/a.rs","line_start":2,"line_end":2,"column_start":1,"column_end":3,"is_primary":true}]}}"#;
        let run = parse_cargo_check_output(format!("{line}\n").as_bytes(), false, &alloc);
        assert_eq!(run.status, CheckStatus::Failed);
        assert_eq!(run.diagnostics.len(), 1usize);
        assert_eq!(run.diagnostics[0].message.as_str(), "boom");
        let span = run.diagnostics[0].span.as_ref().expect("error 应有位置");
        assert_eq!(span.start.line, 2);
        assert_eq!(span.start.column, 1);
        let _ = fs::remove_dir_all(&root);
    }
}
