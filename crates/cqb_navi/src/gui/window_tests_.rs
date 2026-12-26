//! 无窗口 GUI 验收测试。

use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use nsh_core::{
    element::Root,
    prelude::{Size, px},
};
use nsh_engine::EngineConfig;
use nsh_testing::Headless;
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
///   检查“Open Folder…”“Recent Workspaces”“Quit”入口与无工作区时的禁用状态。
/// - 判定：四个顶层分类与三个 File 子项均出现；没有工作区时 Recent Workspaces 复选框禁用。
/// - Method: start the headless engine with an empty data directory, press the main menu,
///   wait for the four top-level categories, open the File submenu and check Open Folder…,
///   Recent Workspaces, Quit and the disabled state without a workspace.
/// - Verdict: the four categories and three File actions appear; Recent Workspaces is a
///   disabled checkbox while no workspace is open.
#[test]
fn headless_top_menu_exposes_file_edit_view_help_() {
    let temp = temp_dir_("menu");
    let data_dir = temp.path_().join("data").join("cqb_navi");
    fs::create_dir_all(&data_dir).expect("应创建数据目录");
    let mut app = start_app_(data_dir);
    app.wait_for("text:最近工作区").expect("应显示空历史面板");
    app.press("id:main-menu").expect("应能打开主菜单");
    for label in ["File", "Edit", "View", "Help"] {
        app.wait_for(&format!("text:{label}"))
            .unwrap_or_else(|_| panic!("主菜单应显示 {label}"));
    }
    app.press("text:File").expect("应能打开 File 子菜单");
    app.wait_for("text:Open Folder…")
        .expect("File 子菜单应显示打开目录入口");
    app.wait_for("text:Recent Workspaces")
        .expect("File 子菜单应显示最近工作区入口");
    app.wait_for("text:Quit")
        .expect("File 子菜单应显示退出入口");
    assert_eq!(
        app.screen()
            .enabled("role:menuitemcheckbox[Recent Workspaces]"),
        Ok(false),
        "无工作区时最近工作区入口应禁用"
    );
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
    app.press("id:main-menu").expect("应能打开主菜单");
    app.wait_for("text:Edit").expect("主菜单应显示 Edit");
    app.press("text:Edit").expect("应能打开 Edit 子菜单");
    app.wait_for("text:Select All")
        .expect("Edit 子菜单应显示 Select All");
    app.press("text:Select All")
        .expect("应能对编辑器执行 Select All");
    app.press("id:main-menu").expect("应能再次打开主菜单");
    app.wait_for("text:Edit").expect("主菜单应显示 Edit");
    app.press("text:Edit").expect("应能再次打开 Edit 子菜单");
    app.wait_for("text:Copy").expect("Edit 子菜单应显示 Copy");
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
    app.wait_for("text:Tag Review")
        .expect("View 子菜单应显示 Tag Review");
    app.press("text:Tag Review")
        .expect("应能打开标签审查面板");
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
