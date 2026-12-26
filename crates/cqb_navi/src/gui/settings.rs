//! GUI 设置与用户数据目录。

use std::{
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

/// 环境变量：在创建 WebView 前禁用它。
pub(super) const WEBKIT_SANDBOX_ENV_: &str = "WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS";

/// 布尔设置的默认值：开启。
fn default_true_() -> bool {
    true
}

/// 持久化的 GUI 设置。
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct Settings_ {
    /// 是否在下次启动时禁用 WebKit 沙箱。
    #[serde(rename = "webkit_disable_sandbox", default)]
    pub(super) webkit_disable_sandbox_: bool,
    /// 点击搜索结果时是否新开标签页；关闭时替换触发搜索的标签页。
    #[serde(rename = "search_results_new_tab", default = "default_true_")]
    pub(super) search_results_new_tab_: bool,
}

impl Default for Settings_ {
    fn default() -> Self {
        Self {
            webkit_disable_sandbox_: false,
            search_results_new_tab_: true,
        }
    }
}

/// cqb_navi 的用户数据目录。
pub(super) fn data_dir_() -> Option<PathBuf> {
    dirs::data_dir().map(|dir| dir.join("cqb_navi"))
}

/// 用户数据目录下的设置文件路径。
pub(super) fn settings_path_(data_dir: &Path) -> PathBuf {
    data_dir.join("settings.json")
}

/// 读取设置；文件不存在时返回默认值。
pub(super) fn load_(data_dir: Option<&Path>) -> Result<Settings_, String> {
    let Some(data_dir) = data_dir else {
        return Ok(Settings_::default());
    };
    let path = settings_path_(data_dir);
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Settings_::default());
        }
        Err(error) => return Err(format!("无法读取设置 {}：{error}", path.display())),
    };
    serde_json::from_slice(&bytes)
        .map_err(|error| format!("无法解析设置 {}：{error}", path.display()))
}

/// 保存设置。
pub(super) fn save_(data_dir: Option<&Path>, settings: &Settings_) -> Result<(), String> {
    let Some(data_dir) = data_dir else {
        return Ok(());
    };
    fs::create_dir_all(data_dir)
        .map_err(|error| format!("无法创建设置目录 {}：{error}", data_dir.display()))?;
    let path = settings_path_(data_dir);
    let bytes =
        serde_json::to_vec_pretty(settings).map_err(|error| format!("无法序列化设置：{error}"))?;
    fs::write(&path, bytes).map_err(|error| format!("无法写入设置 {}：{error}", path.display()))
}

#[cfg(test)]
mod tests_ {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    static NEXT_TEMP_: AtomicU64 = AtomicU64::new(0u64);

    /// 测试目标：设置可在默认关闭与开启之间持久化。
    /// Test goal: settings persist between the default off state and on state.
    ///
    /// - 手段：在临时目录保存开启设置并重新加载，再检查缺失目录返回默认值。
    /// - 判定：重新加载得到开启值；缺失目录得到关闭值。
    /// - Method: save an enabled setting in a temporary directory and load it again, then
    ///   check that a missing directory yields the default.
    /// - Verdict: reloading yields the enabled value; a missing directory yields off.
    #[test]
    fn settings_round_trip_() {
        let id = NEXT_TEMP_.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("cqb_navi_settings_{}_{id}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("临时目录应可创建");
        let settings = Settings_ {
            webkit_disable_sandbox_: true,
            search_results_new_tab_: false,
        };
        save_(Some(&dir), &settings).expect("设置应可保存");
        assert_eq!(load_(Some(&dir)).expect("设置应可加载"), settings);
        let missing = dir.join("missing");
        assert_eq!(
            load_(Some(&missing)).expect("缺失设置应返回默认值"),
            Settings_::default()
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// 测试目标：旧设置文件缺少搜索打开模式字段时默认新开标签页。
    /// Test goal: an old settings file without the search open-mode field defaults to new tabs.
    ///
    /// - 手段：在临时目录写入只含 `webkit_disable_sandbox` 的旧设置文件并加载。
    /// - 判定：搜索打开模式为 `true`（新开标签页），WebKit 开关按文件值读取。
    /// - Method: write an old settings file containing only `webkit_disable_sandbox` and load it.
    /// - Verdict: the search open mode is `true` (new tab) and the WebKit flag follows the file.
    #[test]
    fn settings_defaults_search_open_mode_to_new_tab_() {
        let id = NEXT_TEMP_.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("cqb_navi_settings_old_{}_{id}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("临时目录应可创建");
        fs::write(
            dir.join("settings.json"),
            br#"{"webkit_disable_sandbox":true}"#,
        )
        .expect("旧设置应可写入");
        let settings = load_(Some(&dir)).expect("旧设置应可加载");
        assert!(settings.webkit_disable_sandbox_);
        assert!(settings.search_results_new_tab_);
        let _ = fs::remove_dir_all(&dir);
    }
}
