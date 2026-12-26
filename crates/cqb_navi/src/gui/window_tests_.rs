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

/// 测试目标：工作区切换从历史面板触发后，树加载任务不会随面板卸载而丢失。
/// Test goal: after switching workspaces from the history panel, the tree-load task survives
/// the panel's unmount.
///
/// - 手段：准备两个工作区与历史文件，启动无窗口引擎，等待 A 的文件树，打开 A 的文件，
///   打开最近工作区面板并点击 B，等待 B 的文件树出现。
/// - 判定：A 的文件内容能显示；切换到 B 后出现 `b.rs`，且不再显示 A 的 `a.rs`。
/// - Method: prepare two workspaces and a history file, start the headless engine, wait for
///   A's file tree, open A's file, open the history panel and click B, then wait for B's tree.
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
    app.press("text:最近").expect("应能打开最近工作区面板");
    app.wait_for("text:最近工作区")
        .expect("应显示最近工作区面板");
    app.press("text:ws_b").expect("应能点击工作区 B");
    app.wait_for("text:b.rs")
        .expect("切换后应显示工作区 B 的文件树");
    assert!(!app.shows("a.rs"));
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
