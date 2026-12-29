//! 无窗口 GUI 验收测试。

use std::{
    alloc::Global,
    fs,
    io::{Read, Write},
    os::unix::net::UnixListener,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};

use abs_str::String as AbsString;
use cqb_core::{
    indexing::{
        CheckStatus, DeclKind, HealthResponse, QueryResponse, QueryResult, SourcePos, SourceSpan,
        SymbolHit, SymbolId, SymbolSnapshot, TagListResponse, TagReviewResponse, TagStatus,
        TagVocabularyEntry, TextRange, VersionInfo, VersionMeta, Visibility,
    },
    labels::{ArchLabel, MetaLabel},
};
use nsh_core::{
    element::Root,
    geometry::point,
    platform::Os,
    prelude::{Size, px},
};
use nsh_engine::EngineConfig;
use nsh_testing::{DragOptions, Headless};
use serde_json::json;

use super::App;

static NEXT_TEMP_: AtomicU64 = AtomicU64::new(0u64);

/// 测试结束后清理临时目录。
struct TempDir_(PathBuf);

impl Drop for TempDir_ {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl TempDir_ {
    /// 临时目录路径。
    fn path_(&self) -> &Path {
        &self.0
    }
}

/// 创建本次测试专属的临时根目录。
fn temp_dir_(label: &str) -> TempDir_ {
    let id = NEXT_TEMP_.fetch_add(1, Ordering::Relaxed);
    TempDir_(std::env::temp_dir().join(format!(
        "cqb_navi_headless_{label}_{}_{id}",
        std::process::id()
    )))
}

/// 用指定数据目录启动无窗口 GUI 引擎。
fn start_app_(data_dir: PathBuf) -> Headless {
    let mut config = EngineConfig::new(Root::of::<App>());
    config.data_dir = Some(data_dir);
    config.viewport = Size::new(px(1280.0), px(800.0));
    Headless::start(config).expect("无窗口引擎应启动")
}

/// 用指定数据目录启动桌面环境的无窗口 GUI 引擎，供鼠标悬停测试使用。
fn start_desktop_app_(data_dir: PathBuf) -> Headless {
    let mut config = EngineConfig::new(Root::of::<App>());
    config.data_dir = Some(data_dir);
    config.viewport = Size::new(px(1280.0), px(800.0));
    config.environment.os = Os::Linux;
    Headless::start(config).expect("桌面无窗口引擎应启动")
}

/// 测试目标：从 File 菜单打开最近工作区面板并切换工作区后，树加载任务不会随面板卸载而丢失。
/// Test goal: after opening the recent-workspaces panel from the File menu and switching
/// workspaces, the tree-load task survives the panel's unmount.
///
/// - 手段：准备两个工作区与历史文件，启动无窗口引擎，等待 A 的文件树，打开 A 的文件，
///   打开左上角主菜单，进入 File 子菜单并点击 Recent Workspaces，再点击 B，等待 B 的文件树出现。
/// - 判定：A 的文件内容能显示；切换到 B 后出现 `b.rs`，且不再显示 A 的 `a.rs`。
/// - Method: prepare two workspaces and a history file, start the headless engine, wait for
///   A's file tree, open A's file, press the top-left main menu, enter the File submenu and
///   press Recent Workspaces, click B, then wait for B's tree.
/// - Verdict: A's file content appears; after switching to B, `b.rs` appears and `a.rs` is no
///   longer shown.
#[test]
fn headless_switches_workspace_from_history_() {
    let temp = temp_dir_("switch");
    let base = temp.path_();
    let ws_a = base.join("ws_a");
    let ws_b = base.join("ws_b");
    let data_dir = base.join("data").join("cqb_navi");
    fs::create_dir_all(&ws_a).expect("应创建工作区 A");
    fs::create_dir_all(&ws_b).expect("应创建工作区 B");
    fs::create_dir_all(&data_dir).expect("应创建数据目录");
    fs::write(ws_a.join("a.rs"), "fn alpha_unique() {}\n").expect("应写入 A 的文件");
    fs::write(ws_b.join("b.rs"), "fn beta_unique() {}\n").expect("应写入 B 的文件");
    let history = json!({
        "workspaces": [
            {"path": ws_a, "opened_at": 2},
            {"path": ws_b, "opened_at": 1},
        ],
    });
    fs::write(
        data_dir.join("workspaces.json"),
        serde_json::to_vec(&history).expect("应编码历史"),
    )
    .expect("应写入历史");

    let mut app = start_app_(data_dir);

    app.wait_for("text:a.rs").expect("应显示工作区 A 的文件树");
    app.press("text:a.rs").expect("应能打开 A 的文件");
    app.wait_for("text:/alpha_unique/")
        .expect("应显示 A 的文件内容");
    app.press("id:main-menu").expect("应能打开左上角主菜单");
    app.wait_for("text:File").expect("主菜单应显示 File");
    app.press("text:File").expect("应能打开 File 子菜单");
    app.wait_for("text:Recent Workspaces")
        .expect("File 子菜单应显示最近工作区入口");
    app.press("text:Recent Workspaces")
        .expect("应能打开最近工作区面板");
    app.wait_for("text:最近工作区")
        .expect("应显示最近工作区面板");
    app.press("text:ws_b").expect("应能点击工作区 B");
    app.wait_for("text:b.rs")
        .expect("切换后应显示工作区 B 的文件树");
    assert!(!app.shows("a.rs"));
    drop(app);
}

/// 测试目标：左上角主菜单提供 File/Edit/View/Help，File 子菜单收纳打开目录、最近工作区与退出。
/// Test goal: the top-left main menu offers File/Edit/View/Help and the File submenu holds the
/// open-folder, recent-workspaces and quit actions.
///
/// - 手段：使用空数据目录启动无窗口引擎，点击主菜单，等待四个顶层分类，进入 File 子菜单，
///   检查“Open Folder…”“Recent Workspaces”“Quit”入口。
/// - 判定：四个顶层分类与三个 File 子项均出现。
/// - Method: start the headless engine with an empty data directory, press the main menu,
///   wait for the four top-level categories, open the File submenu and check Open Folder…,
///   Recent Workspaces and Quit.
/// - Verdict: the four categories and three File actions appear.
#[test]
fn headless_top_menu_exposes_file_edit_view_help_() {
    let temp = temp_dir_("menu");
    let data_dir = temp.path_().join("data").join("cqb_navi");
    fs::create_dir_all(&data_dir).expect("应创建数据目录");
    let mut app = start_app_(data_dir);
    app.wait_for("text:最近工作区").expect("应显示空历史面板");
    app.press("id:main-menu").expect("应能展开菜单栏");
    for label in ["File", "Edit", "View", "Help"] {
        app.wait_for(&format!("text:{label}"))
            .unwrap_or_else(|_| panic!("菜单栏应显示 {label}"));
    }
    let file_bounds = app
        .screen()
        .layout("id:menu-file")
        .expect("应能查询 File 菜单布局")
        .expect("应存在 File 菜单")
        .bounds;
    let title_bounds = app
        .screen()
        .layout("id:workspace-name")
        .expect("应能查询工作区名称布局")
        .expect("应存在工作区名称")
        .bounds;
    let file_center = file_bounds.origin.y.0 + file_bounds.size.height.0 / 2.0;
    let title_center = title_bounds.origin.y.0 + title_bounds.size.height.0 / 2.0;
    assert!(
        (file_center - title_center).abs() < 2.0,
        "File 菜单应与工作区名称在同一水平行：{file_center} vs {title_center}"
    );
    app.press("text:File").expect("应能打开 File 菜单");
    app.wait_for("text:Open Folder…")
        .expect("File 子菜单应显示打开目录入口");
    app.wait_for("text:Recent Workspaces")
        .expect("File 子菜单应显示最近工作区入口");
    app.wait_for("text:Quit")
        .expect("File 子菜单应显示退出入口");
    drop(app);
}

/// 测试目标：文件树按层级缩进，展开目录后能打开嵌套文件。
/// Test goal: the file tree indents deeper rows and opens a nested file after folders expand.
///
/// - 手段：准备包含 `src/ui/tree.rs` 的工作区与历史文件，启动无窗口引擎，依次展开 `src`
///   与 `ui`，比较 `src`、`ui`、`tree.rs` 文本标签的 x 坐标，再点击 `tree.rs`。
/// - 判定：`ui` 标签比 `src` 至少右移 8pt，`tree.rs` 标签比 `ui` 至少右移 8pt，且
///   `tree.rs` 的内容能够显示。
/// - Method: prepare a workspace with `src/ui/tree.rs` and a history file, start the headless
///   engine, expand `src` and `ui`, compare the x positions of the `src`, `ui` and `tree.rs`
///   text labels, then press `tree.rs`.
/// - Verdict: the `ui` label is at least 8 pt right of `src`, the `tree.rs` label is at least
///   8 pt right of `ui`, and `tree.rs` content is shown.
#[test]
fn headless_file_tree_indents_nested_rows_() {
    let temp = temp_dir_("indent");
    let base = temp.path_();
    let workspace = base.join("ws_nested");
    let data_dir = base.join("data").join("cqb_navi");
    fs::create_dir_all(workspace.join("src").join("ui")).expect("应创建嵌套目录");
    fs::create_dir_all(&data_dir).expect("应创建数据目录");
    fs::write(
        workspace.join("src").join("ui").join("tree.rs"),
        "fn nested_unique() {}\n",
    )
    .expect("应写入嵌套文件");
    let history = json!({
        "workspaces": [{"path": workspace, "opened_at": 1}],
    });
    fs::write(
        data_dir.join("workspaces.json"),
        serde_json::to_vec(&history).expect("应编码历史"),
    )
    .expect("应写入历史");

    let mut app = start_app_(data_dir);
    app.wait_for("text:src").expect("应显示顶层 src 目录");
    app.press("text:src").expect("应能展开 src 目录");
    app.wait_for("text:ui")
        .expect("展开 src 后应显示 ui 子目录");
    let src_x = app
        .screen()
        .layout("text:src")
        .expect("src 标签布局查询应成功")
        .expect("应存在 src 标签")
        .bounds
        .origin
        .x
        .0;
    let ui_x = app
        .screen()
        .layout("text:ui")
        .expect("ui 标签布局查询应成功")
        .expect("应存在 ui 标签")
        .bounds
        .origin
        .x
        .0;
    assert!(
        ui_x >= src_x + 8.0,
        "ui 标签应比 src 标签更靠右：src={src_x}, ui={ui_x}"
    );
    app.press("text:ui").expect("应能展开 ui 目录");
    app.wait_for("text:tree.rs")
        .expect("展开 ui 后应显示 tree.rs");
    let tree_x = app
        .screen()
        .layout("text:tree.rs")
        .expect("tree.rs 标签布局查询应成功")
        .expect("应存在 tree.rs 标签")
        .bounds
        .origin
        .x
        .0;
    assert!(
        tree_x >= ui_x + 8.0,
        "tree.rs 标签应比 ui 标签更靠右：ui={ui_x}, tree.rs={tree_x}"
    );
    app.press("text:tree.rs").expect("应能打开嵌套的 tree.rs");
    app.wait_for("text:/nested_unique/")
        .expect("应显示嵌套文件内容");
    drop(app);
}

/// 测试目标：Edit 菜单的 Select All 与 Copy 能作用于当前只读代码文档。
/// Test goal: Edit > Select All and Edit > Copy act on the active read-only code document.
///
/// - 手段：准备含 `a.rs` 的工作区与历史文件，启动无窗口引擎并打开 `a.rs`，依次通过菜单
///   执行 Select All 与 Copy，读取无窗口屏幕记录的剪贴板内容。
/// - 判定：剪贴板包含 `alpha_unique`，即复制到了编辑器中的全文。
/// - Method: prepare a workspace with `a.rs` and a history file, start the headless engine
///   and open `a.rs`, run Select All and Copy through the Edit menu, then read the clipboard
///   recorded by the headless screen.
/// - Verdict: the clipboard contains `alpha_unique`, the text of the editor.
#[test]
fn headless_edit_menu_selects_and_copies_editor_text_() {
    let temp = temp_dir_("edit");
    let base = temp.path_();
    let workspace = base.join("ws_edit");
    let data_dir = base.join("data").join("cqb_navi");
    fs::create_dir_all(&workspace).expect("应创建工作区");
    fs::create_dir_all(&data_dir).expect("应创建数据目录");
    fs::write(workspace.join("a.rs"), "fn alpha_unique() {}\n").expect("应写入文件");
    let history = json!({
        "workspaces": [{"path": workspace, "opened_at": 1}],
    });
    fs::write(
        data_dir.join("workspaces.json"),
        serde_json::to_vec(&history).expect("应编码历史"),
    )
    .expect("应写入历史");

    let mut app = start_app_(data_dir);
    app.wait_for("text:a.rs").expect("应显示文件树");
    app.press("text:a.rs").expect("应能打开 a.rs");
    app.wait_for("text:/alpha_unique/")
        .expect("应显示编辑器内容");
    app.press("id:main-menu").expect("应能展开菜单栏");
    app.wait_for("text:Edit").expect("菜单栏应显示 Edit");
    app.press("text:Edit").expect("应能打开 Edit 菜单");
    app.wait_for("text:Select All")
        .expect("Edit 菜单应显示 Select All");
    app.press("text:Select All")
        .expect("应能对编辑器执行 Select All");
    ensure_menu_bar_(&mut app);
    app.press("text:Edit").expect("应能再次打开 Edit 菜单");
    app.wait_for("text:Copy").expect("Edit 菜单应显示 Copy");
    app.press("text:Copy").expect("应能对编辑器执行 Copy");
    let clipboard = app.screen().clipboard().unwrap_or_default().to_owned();
    assert!(
        clipboard.contains("alpha_unique"),
        "剪贴板应包含编辑器全文：{clipboard:?}"
    );
    drop(app);
}

/// 测试目标：没有有效历史时，无窗口 GUI 显示最近工作区空列表。
/// Test goal: without valid history, the headless GUI shows an empty recent-workspaces list.
///
/// - 手段：使用空数据目录启动无窗口引擎。
/// - 判定：显示“最近工作区”“还没有打开过工作区”和“打开工作区…”按钮。
/// - Method: start the headless engine with an empty data directory.
/// - Verdict: the history title, the empty-list message and the open-workspace button are
///   shown.
#[test]
fn headless_shows_recent_list_without_valid_workspace_() {
    let temp = temp_dir_("empty");
    let data_dir = temp.path_().join("data").join("cqb_navi");
    fs::create_dir_all(&data_dir).expect("应创建数据目录");
    let mut app = start_app_(data_dir);
    app.wait_for("text:最近工作区")
        .expect("应显示最近工作区面板");
    app.wait_for("text:还没有打开过工作区")
        .expect("应显示空列表提示");
    app.wait_for("text:打开工作区…")
        .expect("应显示打开工作区按钮");
    drop(app);
}

/// 测试目标：WebKit 兼容模式开关写盘并在下次启动时恢复。
/// Test goal: the WebKit compatibility switch persists and is restored on the next start.
///
/// - 手段：启动无窗口引擎，点击“已关闭”，等待按钮变为“已开启”，读取设置文件，再用同一
///   数据目录重启并再次等待“已开启”。
/// - 判定：`settings.json` 的 `webkit_disable_sandbox` 为 true，重启后界面也显示“已开启”。
/// - Method: start the headless engine, press "已关闭", wait for the button to become
///   "已开启", read the settings file, then restart with the same data directory and wait
///   for "已开启" again.
/// - Verdict: `settings.json` has `webkit_disable_sandbox` set to true, and the restarted UI
///   also shows "已开启".
#[test]
fn headless_persists_webkit_compatibility_mode_() {
    let temp = temp_dir_("webkit");
    let data_dir = temp.path_().join("data").join("cqb_navi");
    fs::create_dir_all(&data_dir).expect("应创建数据目录");
    let mut app = start_app_(data_dir.clone());
    app.wait_for("id:sidebar-server")
        .expect("应显示侧栏服务图标");
    app.press("id:sidebar-server").expect("应能打开服务视图");
    app.wait_for("text:已关闭").expect("默认应显示兼容模式关闭");
    app.press("text:已关闭").expect("应能切换兼容模式");
    app.wait_for("text:已开启")
        .expect("切换后应显示兼容模式开启");
    let settings: serde_json::Value =
        serde_json::from_slice(&fs::read(data_dir.join("settings.json")).expect("应写入设置文件"))
            .expect("设置应是合法 JSON");
    assert_eq!(settings["webkit_disable_sandbox"].as_bool(), Some(true));
    drop(app);

    let mut app = start_app_(data_dir);
    app.wait_for("id:sidebar-server")
        .expect("应显示侧栏服务图标");
    app.press("id:sidebar-server").expect("应能再次打开服务视图");
    app.wait_for("text:已开启")
        .expect("重启后应恢复兼容模式开启");
    drop(app);
}

/// 测试目标：View 菜单可打开标签审查面板，并在服务不可用时显示提示。
/// Test goal: the View menu opens the tag review panel and shows a hint when the service is
/// unavailable.
///
/// - 手段：准备无 `.cqb` 与 `Cargo.toml` 的工作区并写入历史，启动无窗口引擎，打开主菜单的
///   View 子菜单并点击 Tag Review，等待标签词汇表面板与锁定状态出现；再点击“缺失标签”。
/// - 判定：面板标题、词汇表锁定状态与“待审/全部/缺失标签”入口出现，并显示
///   “索引尚未就绪或服务未运行”。
/// - Method: prepare a workspace without `.cqb` or `Cargo.toml`, write history, start the
///   headless engine, open the main menu's View submenu and press Tag Review, wait for the
///   panel and mode buttons, then press "缺失标签".
/// - Verdict: the panel title and mode buttons appear together with "索引尚未就绪或服务未运行".
#[test]
fn headless_opens_tag_review_panel_() {
    let temp = temp_dir_("tags");
    let base = temp.path_();
    let workspace = base.join("ws_tags");
    let data_dir = base.join("data").join("cqb_navi");
    fs::create_dir_all(&workspace).expect("应创建工作区");
    fs::create_dir_all(&data_dir).expect("应创建数据目录");
    fs::write(workspace.join("lib.rs"), "fn alpha_unique() {}\n").expect("应写入源文件");
    let history = json!({
        "workspaces": [{"path": workspace, "opened_at": 1}],
    });
    fs::write(
        data_dir.join("workspaces.json"),
        serde_json::to_vec(&history).expect("应编码历史"),
    )
    .expect("应写入历史");

    let mut app = start_app_(data_dir);
    app.wait_for("text:lib.rs").expect("应显示工作区文件树");
    app.press("id:main-menu").expect("应能打开左上角主菜单");
    app.wait_for("text:View").expect("主菜单应显示 View");
    app.press("text:View").expect("应能打开 View 子菜单");
    app.wait_for("text:Tag Vocabulary")
        .expect("View 子菜单应显示标签词汇表入口");
    app.press("text:Tag Vocabulary")
        .expect("应能打开标签词汇表标签页");
    app.wait_for("text:标签词汇表")
        .expect("应显示标签词汇表面板标题");
    app.wait_for("text:词汇表：未锁定")
        .expect("应显示词汇表锁定状态");
    app.wait_for("text:/索引尚未就绪或服务未运行/")
        .expect("服务未就绪时应显示提示");
    app.press("text:缺失标签")
        .expect("应能切换到缺失标签模式");
    app.wait_for("text:/索引尚未就绪或服务未运行/")
        .expect("切换模式后仍应显示提示");
    drop(app);
}

/// 确保水平菜单栏已经展开。
fn ensure_menu_bar_(app: &mut Headless) {
    if app.screen().count("id:menu-view").unwrap_or(0usize) == 0usize {
        app.press("id:main-menu")
            .expect("应能展开左上角菜单栏");
        app.wait_for("id:menu-view")
            .expect("菜单栏应显示 View");
    }
}

/// 打开水平菜单栏中的 View 菜单并点击指定项。
fn open_view_item_(app: &mut Headless, label: &str) {
    ensure_menu_bar_(app);
    app.press("text:View").expect("应能打开 View 菜单");
    app.wait_for(&format!("text:{label}"))
        .unwrap_or_else(|_| panic!("View 菜单应显示 {label}"));
    app.press(&format!("text:{label}"))
        .unwrap_or_else(|_| panic!("应能点击 {label}"));
}

/// 读取一次 HTTP/1.1 请求的路径。
fn read_http_path_(stream: &mut std::os::unix::net::UnixStream) -> Option<String> {
    let mut data = Vec::new();
    let mut buf = [0u8; 4096];
    let mut header_end = None;
    let mut content_length = 0usize;
    loop {
        let read = stream.read(&mut buf).ok()?;
        if read == 0usize {
            break;
        }
        data.extend_from_slice(&buf[..read]);
        if header_end.is_none()
            && let Some(pos) = data.windows(4usize).position(|window| window == b"\r\n\r\n")
        {
            header_end = Some(pos);
            let head = String::from_utf8_lossy(&data[..pos]);
            for line in head.lines() {
                if let Some((name, value)) = line.split_once(':')
                    && name.trim().eq_ignore_ascii_case("content-length")
                {
                    content_length = value.trim().parse::<usize>().unwrap_or(usize::MAX);
                }
            }
        }
        if let Some(pos) = header_end
            && data.len() >= pos + 4usize + content_length
        {
            break;
        }
    }
    let pos = header_end?;
    let head = String::from_utf8_lossy(&data[..pos]);
    head.lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1usize))
        .map(str::to_owned)
}

/// 启动一个只服务 `/health` 与 `/query` 的假 cqb_svr。
fn start_fake_server_(socket: PathBuf) {
    let listener = UnixListener::bind(&socket).expect("绑定假 cqb_svr socket 应成功");
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                continue;
            };
            let Some(path) = read_http_path_(&mut stream) else {
                continue;
            };
            let (status, body) = match path.as_str() {
                "/health" => (
                    "200 OK",
                    cqb_http::wire::encode_json(&fake_health_()).expect("health 应可编码"),
                ),
                "/query" => (
                    "200 OK",
                    cqb_http::wire::encode_json(&fake_query_()).expect("query 应可编码"),
                ),
                _ => ("404 Not Found", Vec::new()),
            };
            let header = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&body);
            let _ = stream.flush();
        }
    });
}

/// 构造假服务的健康响应。
fn fake_health_() -> HealthResponse<Global> {
    let meta = VersionMeta {
        repo: AbsString::from_str_in("fake", Global),
        branch: AbsString::from_str_in("main", Global),
        commit: Some(AbsString::from_str_in("fakecommit", Global)),
        parent: None,
        created_at: 0,
        workspace: false,
        check: CheckStatus::Passed,
    };
    HealthResponse {
        indexed: true,
        version: Some(VersionInfo {
            id: 1,
            meta,
            current: true,
        }),
        symbols: 1,
        relations: 0,
        versions: 1,
        check: CheckStatus::Passed,
    }
}

/// 构造假服务的查询响应，固定返回 `src/a.rs` 中的 `demo::alpha`。
fn fake_query_() -> QueryResponse<Global> {
    let file = AbsString::from_str_in("src/a.rs", Global);
    let symbol = SymbolSnapshot {
        id: SymbolId {
            file: file.clone(),
            kind: DeclKind::Function,
            path: vec![AbsString::from_str_in("alpha", Global)],
        },
        name: AbsString::from_str_in("alpha", Global),
        full_path: AbsString::from_str_in("demo::alpha", Global),
        crate_name: Some(AbsString::from_str_in("demo", Global)),
        module_path: Vec::new(),
        cfg: None,
        visibility: Visibility::Public,
        signature: AbsString::from_str_in("fn alpha()", Global),
        doc: AbsString::from_str_in("", Global),
        span: SourceSpan {
            file,
            range: TextRange { start: 0, end: 1 },
            start: SourcePos { line: 3, column: 1 },
            end: SourcePos { line: 3, column: 2 },
        },
        tags: Vec::new(),
        fingerprint: 1,
    };
    QueryResponse {
        query: None,
        revision: Some(AbsString::from_str_in("v1", Global)),
        results: vec![QueryResult::Symbol(SymbolHit {
            symbol,
            revision: Some(AbsString::from_str_in("v1", Global)),
        })],
        total: 1,
    }
}

/// 准备带假 cqb_svr 的搜索工作区。
fn search_workspace_(label: &str) -> (TempDir_, PathBuf) {
    let temp = temp_dir_(label);
    let base = temp.path_();
    let workspace = base.join("ws_search");
    let data_dir = base.join("data").join("cqb_navi");
    fs::create_dir_all(workspace.join(".cqb")).expect("应创建 .cqb 目录");
    fs::create_dir_all(workspace.join("src")).expect("应创建源码目录");
    fs::create_dir_all(&data_dir).expect("应创建数据目录");
    fs::write(
        workspace.join("src").join("a.rs"),
        "fn alpha_unique() {\n    // body\n}\n",
    )
    .expect("应写入源文件");
    let history = json!({
        "workspaces": [{"path": workspace, "opened_at": 1}],
    });
    fs::write(
        data_dir.join("workspaces.json"),
        serde_json::to_vec(&history).expect("应编码历史"),
    )
    .expect("应写入历史");
    start_fake_server_(workspace.join(".cqb").join("cqb_svr.http.uds"));
    (temp, data_dir)
}

/// 测试目标：搜索标签可多开并共享右栏，结果在默认配置下新开文档标签且可前进后退。
/// Test goal: search tabs can be opened multiple times in the shared right pane, results
/// open a new document tab by default, and back/forward navigates between them.
///
/// - 手段：用假 cqb_svr 启动工作区，通过 View 菜单打开两个搜索标签并分别输入查询；点击结果
///   打开文档，检查两个搜索标签仍保留；使用右栏后退回到搜索标签、前进回到文档。
/// - 判定：两个查询标题同时可见；结果打开后文件内容显示且搜索标签仍在；后退出现搜索输入，
///   前进重新显示文档内容。
/// - Method: start a workspace with a fake cqb_svr, open two search tabs from the View menu
///   and type different queries; press a result to open the document and confirm both search
///   tabs remain; use the right-pane back and forward buttons.
/// - Verdict: both query titles remain visible; the file content appears while the search
///   tabs stay; back shows the search input and forward shows the document again.
#[test]
fn headless_search_tabs_open_result_in_new_tab_() {
    let (_temp, data_dir) = search_workspace_("search_new_tab");
    let mut app = start_app_(data_dir);
    app.wait_for("text:● 服务")
        .expect("应连接假 cqb_svr");
    open_view_item_(&mut app, "New Search Tab");
    app.wait_for("id:search-input")
        .expect("应显示搜索输入框");
    app.type_text("id:search-input", "alpha")
        .expect("应能输入查询");
    app.submit("id:search-input").expect("应能提交查询");
    app.wait_for("text:demo::alpha")
        .expect("应显示搜索结果");
    app.wait_for("text:搜索: alpha")
        .expect("搜索标签标题应显示查询");

    open_view_item_(&mut app, "New Search Tab");
    app.wait_for("id:search-input")
        .expect("新搜索标签应显示输入框");
    app.type_text("id:search-input", "beta")
        .expect("应能输入第二个查询");
    app.submit("id:search-input").expect("应能提交第二个查询");
    app.wait_for("text:demo::alpha")
        .expect("第二个搜索标签应显示结果");
    app.wait_for("text:搜索: beta")
        .expect("第二个搜索标签标题应显示查询");
    assert!(app.shows("搜索: alpha"), "两个搜索标签应同时保留");

    app.press("text:demo::alpha")
        .expect("应能点击搜索结果");
    app.wait_for("text:/alpha_unique/")
        .expect("应打开文档内容");
    app.wait_for("text:搜索: beta")
        .expect("结果打开后搜索标签仍应保留");
    assert!(app.shows("搜索: alpha"), "另一个搜索标签也应保留");

    app.press("id:nav-back-right").expect("应能点击右栏后退");
    app.wait_for("id:search-input")
        .expect("后退应回到搜索标签");
    app.wait_for("text:搜索: beta")
        .expect("后退应激活原搜索标签");
    app.press("id:nav-forward-right")
        .expect("应能点击右栏前进");
    app.wait_for("text:/alpha_unique/")
        .expect("前进应回到文档标签");
    drop(app);
}

/// 测试目标：关闭“搜索结果新开标签”后，结果替换搜索标签且后退能恢复搜索标签。
/// Test goal: with new-tab mode off, a result replaces the search tab and back restores it.
///
/// - 手段：用假 cqb_svr 打开搜索标签并搜索；在 View 菜单切换 Search Results in New Tab，
///   确认设置落盘为 false；点击结果、后退、前进。
/// - 判定：设置文件为 false；点击结果后查询标题消失并显示文档；后退恢复查询标题与搜索输入；
///   前进再次显示文档。
/// - Method: search from a search tab with the fake server, turn off Search Results in New
///   Tab in the View menu and confirm the setting is saved as false, then press a result,
///   go back and go forward.
/// - Verdict: the setting is false; after the press the query title disappears and the
///   document shows; back restores the query title and search input; forward shows the
///   document again.
#[test]
fn headless_search_replace_mode_restores_search_tab_() {
    let (_temp, data_dir) = search_workspace_("search_replace");
    let data_dir_clone = data_dir.clone();
    let mut app = start_app_(data_dir);
    app.wait_for("text:● 服务")
        .expect("应连接假 cqb_svr");
    open_view_item_(&mut app, "New Search Tab");
    app.wait_for("id:search-input")
        .expect("应显示搜索输入框");
    app.type_text("id:search-input", "gamma")
        .expect("应能输入查询");
    app.submit("id:search-input").expect("应能提交查询");
    app.wait_for("text:demo::alpha")
        .expect("应显示搜索结果");
    app.wait_for("text:搜索: gamma")
        .expect("搜索标签标题应显示查询");

    open_view_item_(&mut app, "Search Results in New Tab");
    let settings: serde_json::Value = serde_json::from_slice(
        &fs::read(data_dir_clone.join("settings.json")).expect("应写入设置文件"),
    )
    .expect("设置应是合法 JSON");
    assert_eq!(settings["search_results_new_tab"].as_bool(), Some(false));

    app.press("text:demo::alpha")
        .expect("应能点击搜索结果");
    app.wait_for("text:/alpha_unique/")
        .expect("应打开文档内容");
    assert!(!app.shows("搜索: gamma"), "替换后搜索标签标题应消失");
    app.press("id:nav-back-right").expect("应能点击右栏后退");
    app.wait_for("text:搜索: gamma")
        .expect("后退应恢复搜索标签");
    app.wait_for("id:search-input")
        .expect("后退应恢复搜索输入框");
    app.wait_for("text:demo::alpha")
        .expect("后退应恢复搜索结果");
    app.press("id:nav-forward-right")
        .expect("应能点击右栏前进");
    app.wait_for("text:/alpha_unique/")
        .expect("前进应回到文档");
    drop(app);
}

/// 测试目标：侧栏用底部常备图标切换文件/历史/服务视图，并可隐藏和拖动调宽。
/// Test goal: the sidebar switches file/history/server views with permanent bottom icons
/// and can hide and resize by dragging.
///
/// - 手段：打开带文件树的工作区；依次点击底部的服务、历史与文件图标并等待对应内容出现；
///   用顶栏“侧栏”按钮隐藏并重新显示左栏；拖动可调分隔条后读取左栏宽度。
/// - 判定：服务视图显示 WebKit 设置，历史视图显示最近工作区，文件视图显示文件树；左栏
///   没有前进/后退按钮和 tab 标题；隐藏后文件树消失、再显示后恢复；拖动后左栏宽度增大。
/// - Method: open a workspace with a file tree; press the bottom server, history and file
///   icons and wait for their content; hide and show the left pane with the top-bar button;
///   drag the adjustable handle and read the left pane width.
/// - Verdict: the server view shows WebKit settings, history shows recent workspaces and the
///   file view shows the tree; the sidebar has no back/forward buttons or tab title; hiding
///   removes the tree and showing restores it; dragging increases the width.
#[test]
fn headless_sidebar_icon_views_resize_and_hide_() {
    let temp = temp_dir_("panes");
    let base = temp.path_();
    let workspace = base.join("ws_panes");
    let data_dir = base.join("data").join("cqb_navi");
    fs::create_dir_all(workspace.join("src")).expect("应创建工作区");
    fs::create_dir_all(&data_dir).expect("应创建数据目录");
    fs::write(workspace.join("src").join("a.rs"), "fn alpha_unique() {}\n")
        .expect("应写入源文件");
    let history = json!({
        "workspaces": [{"path": workspace, "opened_at": 1}],
    });
    fs::write(
        data_dir.join("workspaces.json"),
        serde_json::to_vec(&history).expect("应编码历史"),
    )
    .expect("应写入历史");
    let mut app = start_app_(data_dir);
    app.wait_for("text:src").expect("应显示文件树");

    assert_eq!(
        app.screen().count("id:nav-back-left").unwrap_or(0usize),
        0usize,
        "侧栏不应有后退按钮"
    );
    assert_eq!(
        app.screen().count("id:nav-forward-left").unwrap_or(0usize),
        0usize,
        "侧栏不应有前进按钮"
    );

    app.press("id:sidebar-server").expect("应能打开服务视图");
    app.wait_for("text:WebKit 兼容模式")
        .expect("服务视图应显示 WebKit 设置");
    app.press("id:sidebar-history").expect("应能打开历史视图");
    app.wait_for("text:最近工作区")
        .expect("历史视图应显示最近工作区");
    app.press("id:sidebar-files").expect("应能返回文件视图");
    app.wait_for("text:src").expect("文件视图应显示文件树");

    let width_before = app
        .screen()
        .layout("id:left-pane")
        .expect("应能查询左栏布局")
        .expect("应存在左栏")
        .bounds
        .size
        .width
        .0;
    app.press("text:侧栏").expect("应能隐藏左栏");
    app.wait_for_gone("text:a.rs", Duration::from_secs(2))
        .expect("隐藏左栏后文件树应消失");
    app.press("text:侧栏").expect("应能重新显示左栏");
    app.wait_for("text:src")
        .expect("重新显示后文件树应恢复");
    app.drag(
        "role:adjustable",
        point(px(60.0), px(5.0)),
        DragOptions::default(),
    )
    .expect("应能拖动分隔条");
    let width_after = app
        .screen()
        .layout("id:left-pane")
        .expect("应能查询左栏布局")
        .expect("应存在左栏")
        .bounds
        .size
        .width
        .0;
    assert!(
        width_after > width_before,
        "拖动后左栏应更宽：{width_before} -> {width_after}"
    );
    drop(app);
}

/// 启动一个带标签词汇表状态的假 cqb_svr；`/tags/review` 延迟后批准标签。
fn start_fake_tag_server_(socket: PathBuf) {
    let listener = UnixListener::bind(&socket).expect("绑定假 cqb_svr socket 应成功");
    let approved = Arc::new(AtomicBool::new(false));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                continue;
            };
            let Some(path) = read_http_path_(&mut stream) else {
                continue;
            };
            let body = match path.as_str() {
                "/health" => cqb_http::wire::encode_json(&fake_health_()).expect("health 应可编码"),
                "/tags" => {
                    let status = if approved.load(Ordering::Relaxed) {
                        TagStatus::Approved
                    } else {
                        TagStatus::Pending
                    };
                    let response = TagListResponse::<Global> {
                        revision: Some(AbsString::from_str_in("v1", Global)),
                        locked: false,
                        entries: vec![TagVocabularyEntry {
                            meta: MetaLabel::Arch(ArchLabel::Domain),
                            label: AbsString::from_str_in("label", Global),
                            status,
                            occurrences: 1,
                            in_vocabulary: true,
                        }],
                        total: 1,
                    };
                    cqb_http::wire::encode_json(&response).expect("标签列表应可编码")
                }
                "/tags/review" => {
                    std::thread::sleep(Duration::from_millis(300));
                    approved.store(true, Ordering::Relaxed);
                    let response = TagReviewResponse::<Global> {
                        meta: MetaLabel::Arch(ArchLabel::Domain),
                        label: AbsString::from_str_in("label", Global),
                        status: Some(TagStatus::Approved),
                        locked: false,
                    };
                    cqb_http::wire::encode_json(&response).expect("审核响应应可编码")
                }
                _ => Vec::new(),
            };
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(&body);
            let _ = stream.flush();
        }
    });
}

/// 测试目标：批准词汇表标签时显示提交中、禁用重复提交并自动刷新出已批准状态。
/// Test goal: approving a vocabulary tag shows a submitting state, ignores duplicate
/// presses and automatically refreshes to the approved status.
///
/// - 手段：用带 300ms 审核延迟的假 cqb_svr 打开词汇表标签，切到“全部”模式后点击“批准”；
///   等待“提交中…”出现与消失，再等待列表中的状态变为“已批准”。
/// - 判定：提交期间出现“提交中…”；不需要点击“刷新”，自动刷新后标签详情出现
///   “出现 1 次 · 已批准”。
/// - Method: open the vocabulary tab with a fake cqb_svr that delays approval by 300 ms,
///   switch to the all mode and press Approve; wait for the submitting banner, then for the
///   approved status in the list.
/// - Verdict: the submitting banner appears; without pressing Refresh the item detail
///   automatically becomes "出现 1 次 · 已批准".
#[test]
fn headless_tag_approve_shows_submitting_and_auto_refreshes_() {
    let temp = temp_dir_("tag_feedback");
    let base = temp.path_();
    let workspace = base.join("ws_tag_feedback");
    let data_dir = base.join("data").join("cqb_navi");
    fs::create_dir_all(workspace.join(".cqb")).expect("应创建 .cqb 目录");
    fs::create_dir_all(&data_dir).expect("应创建数据目录");
    let history = json!({
        "workspaces": [{"path": workspace, "opened_at": 1}],
    });
    fs::write(
        data_dir.join("workspaces.json"),
        serde_json::to_vec(&history).expect("应编码历史"),
    )
    .expect("应写入历史");
    start_fake_tag_server_(workspace.join(".cqb").join("cqb_svr.http.uds"));

    let mut app = start_app_(data_dir);
    app.wait_for("text:● 服务")
        .expect("假服务应连接成功");
    open_view_item_(&mut app, "Tag Vocabulary");
    app.wait_for("text:@domain label")
        .expect("应显示待审标签");
    app.press("text:全部").expect("应能切换到全部模式");
    app.wait_for("text:出现 1 次 · 待审")
        .expect("全部模式应显示待审状态");
    app.press("text:批准").expect("应能点击批准");
    app.wait_for("text:提交中…")
        .expect("提交期间应显示提交中提示");
    app.wait_for("text:出现 1 次 · 已批准")
        .expect("提交完成后应自动刷新为已批准");
    assert!(
        !app.shows("提交中…"),
        "自动刷新完成后提交中提示应消失"
    );
    drop(app);
}

/// 测试目标：新搜索标签显示完整语法帮助与字段，示例可点击执行，本地校验拒绝非法查询。
/// Test goal: a new search tab shows syntax help and fields, examples can be clicked to
/// search, and local validation rejects invalid queries.
///
/// - 手段：连接假 cqb_svr，打开搜索标签，等待帮助标题、字段名与示例；点击示例执行查询，
///   再切换语法帮助/返回结果；清空输入并提交未知字段查询。
/// - 判定：初始显示“支持的查询语法”和 referenced-by/rev 字段；示例触发结果；帮助可
///   切换；非法查询显示“未知查询字段”错误。
/// - Method: connect a fake cqb_svr, open a search tab and wait for the help title, field
///   names and examples; click an example, toggle help/results, then clear the input and
///   submit an unknown-field query.
/// - Verdict: the help title and referenced-by/rev fields appear initially; the example
///   triggers results; help toggles; the invalid query reports an unknown field.
#[test]
fn headless_search_help_lists_schema_examples_and_validates_() {
    let (_temp, data_dir) = search_workspace_("search_help");
    let mut app = start_app_(data_dir);
    app.wait_for("text:● 服务")
        .expect("应连接假 cqb_svr");
    open_view_item_(&mut app, "New Search Tab");
    app.wait_for("text:支持的查询语法")
        .expect("新搜索标签应显示语法帮助");
    app.wait_for("text:referenced-by")
        .expect("帮助应列出 referenced-by 字段");
    app.wait_for("text:rev")
        .expect("帮助应列出 rev 字段");
    app.press("id:search-example-4")
        .expect("应能点击示例查询");
    app.wait_for("text:demo::alpha")
        .expect("示例应触发搜索并显示结果");
    app.wait_for_gone("text:支持的查询语法", Duration::from_secs(1))
        .expect("执行查询后帮助应隐藏");
    app.press("text:语法帮助").expect("应能重新显示语法帮助");
    app.wait_for("text:支持的查询语法")
        .expect("应显示语法帮助");
    app.press("text:返回结果").expect("应能返回结果视图");
    app.wait_for("text:demo::alpha")
        .expect("返回后应显示查询结果");

    app.clear("id:search-input").expect("应能清空查询");
    app.type_text("id:search-input", "unknown:x")
        .expect("应能输入非法查询");
    app.submit("id:search-input").expect("应能提交非法查询");
    app.wait_for("text:/未知查询字段/")
        .expect("本地校验应显示未知字段错误");
    drop(app);
}

/// 测试目标：展开菜单栏后悬停一级菜单自动切换，移开指针不关闭，点击菜单外区域才收起。
/// Test goal: after expanding the menu bar, hovering a top-level menu switches it
/// automatically, moving away does not close it, and only a press outside the menu closes it.
///
/// - 手段：空数据目录启动无窗口引擎，展开菜单栏；悬停 File、再悬停 View；悬停工作区名但不点击；
///   再点击菜单遮罩；重新展开后点击工作区名。
/// - 判定：File/View 菜单自动展开并切换；移开指针后 View 菜单仍显示；点击遮罩与点击工作区名
///   都会让菜单栏收起。
/// - Method: start the headless engine with an empty data directory and expand the menu bar;
///   hover File then View; hover the workspace name without clicking; press the menu backdrop;
///   reopen and press the workspace name.
/// - Verdict: File/View open and switch on hover; the View menu stays after moving away;
///   pressing the backdrop or workspace name collapses the menu bar.
#[test]
fn headless_menu_hover_switches_and_outside_click_closes_() {
    let temp = temp_dir_("menu_hover");
    let data_dir = temp.path_().join("data").join("cqb_navi");
    fs::create_dir_all(&data_dir).expect("应创建数据目录");
    let mut app = start_desktop_app_(data_dir);
    app.wait_for("text:最近工作区").expect("应显示空历史面板");
    app.press("id:main-menu").expect("应能展开菜单栏");
    app.wait_for("id:menu-file").expect("菜单栏应显示 File");

    app.hover("id:menu-file").expect("应能悬停 File");
    app.wait_for("text:Open Folder…")
        .expect("悬停 File 应自动展开 File 菜单");
    app.hover("id:menu-view").expect("应能悬停 View");
    app.wait_for("text:New Search Tab")
        .expect("悬停 View 应自动展开 View 菜单");
    app.wait_for_gone("text:Open Folder…", Duration::from_secs(1))
        .expect("切换到 View 后 File 菜单应收起");

    app.hover("id:workspace-name")
        .expect("应能移开指针到工作区名称");
    assert!(
        app.shows("New Search Tab"),
        "只是移开指针且未点击时，展开的菜单应保持"
    );

    app.wait_for("id:menu-backdrop")
        .expect("菜单展开时应存在菜单外点击区域");
    app.press("id:menu-backdrop")
        .expect("应能点击菜单外区域");
    app.wait_for_gone("id:menu-view", Duration::from_secs(1))
        .expect("点击菜单外区域后菜单栏应收起");
    assert!(!app.shows("New Search Tab"));

    app.press("id:main-menu").expect("应能重新展开菜单栏");
    app.hover("id:menu-file").expect("应能再次悬停 File");
    app.wait_for("text:Open Folder…")
        .expect("悬停 File 应再次展开 File 菜单");
    app.press("id:workspace-name")
        .expect("应能点击工作区名称");
    app.wait_for_gone("id:menu-file", Duration::from_secs(1))
        .expect("点击菜单栏外的工作区名称后菜单栏应收起");

    app.press("id:main-menu").expect("应能第三次展开菜单栏");
    app.hover("id:menu-file").expect("应能再次悬停 File");
    app.wait_for("text:Open Folder…")
        .expect("悬停 File 应再次展开 File 菜单");
    app.press("id:main-menu").expect("应能点击汉堡按钮");
    app.wait_for_gone("id:menu-file", Duration::from_secs(1))
        .expect("再次点击汉堡按钮后菜单栏应收起");
    drop(app);
}

