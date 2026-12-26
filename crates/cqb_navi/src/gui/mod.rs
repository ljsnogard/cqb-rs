//! cqb_navi 的 nsh 图形界面。
//!
//! 当前模块只包含 GUI 入口与首版骨架，后续的界面与状态实现继续在此模块下拆分。

use std::{path::PathBuf, process::ExitCode, sync::OnceLock};

use nsh_core::prelude::*;

mod app;
mod document;
mod process;
mod search;
mod settings;
mod svg;
mod tabs;
mod tags;
mod tree;
mod workspace;

/// 启动 GUI 时通过命令行指定的初始工作区。
static INITIAL_WORKSPACE_: OnceLock<Option<PathBuf>> = OnceLock::new();

/// 命令行指定的初始工作区。
pub(super) fn initial_workspace_() -> Option<PathBuf> {
    INITIAL_WORKSPACE_.get().cloned().flatten()
}

/// GUI 模式命令行解析结果。
enum GuiArgs_ {
    /// 打开 GUI，并可带一个初始工作区。
    Open(Option<PathBuf>),
    /// 打印用法并成功退出。
    Help,
}

/// 解析 `--gui [DIR]`；其他选项一律视为不可在 GUI 模式使用。
fn parse_gui_args_(args: Vec<String>) -> std::result::Result<GuiArgs_, String> {
    let mut open = false;
    let mut workspace = None;
    for arg in args {
        match arg.as_str() {
            "--gui" => open = true,
            "--help" | "-h" => return Ok(GuiArgs_::Help),
            value if value.starts_with('-') => {
                return Err(format!("GUI 模式不支持参数：{value}"));
            }
            value => {
                if workspace.is_some() {
                    return Err("GUI 模式最多接受一个工作区目录".into());
                }
                workspace = Some(PathBuf::from(value));
            }
        }
    }
    if !open {
        return Err("缺少 --gui".into());
    }
    Ok(GuiArgs_::Open(workspace))
}

/// 进入 GUI 模式并运行 nsh 窗口。
pub(crate) fn run_(args: Vec<String>) -> ExitCode {
    match parse_gui_args_(args) {
        Ok(GuiArgs_::Help) => {
            println!("用法: cqb_navi --gui [DIR]");
            ExitCode::SUCCESS
        }
        Ok(GuiArgs_::Open(workspace)) => {
            let _ = INITIAL_WORKSPACE_.set(workspace);
            env_logger::init();
            let data_dir = settings::data_dir_();
            if let Ok(settings) = settings::load_(data_dir.as_deref())
                && settings.webkit_disable_sandbox_
            {
                // SAFETY: run_ 在创建任何 nsh 窗口或 WebKit 线程之前设置
                // 进程级环境变量，此时没有其他线程并发访问环境变量。
                unsafe {
                    std::env::set_var(settings::WEBKIT_SANDBOX_ENV_, "1");
                }
            }
            let exit_code: ExitCode = nsh_platform_linux::run_app(
                nsh_platform_linux::AppSource::Rust(nsh_platform_linux::Root::of::<App>()),
                nsh_platform_linux::AppOptions {
                    title: "CQB Navi".to_owned(),
                    app_id: "dev.cqb.navi".to_owned(),
                    size: (1280, 800),
                    data_dir,
                    ..Default::default()
                },
            )
            .into();
            process::cleanup_(process::processes_());
            exit_code
        }
        Err(message) => {
            eprintln!("cqb_navi: {message}");
            ExitCode::FAILURE
        }
    }
}

/// GUI 根组件。
#[component]
pub(crate) fn App() -> impl IntoElement {
    app::root_()
}

#[cfg(test)]
mod tests_ {
    use super::*;

    /// 测试目标：GUI 参数接受可选工作区与帮助，并区分目录与其他参数。
    /// Test goal: GUI arguments accept an optional workspace and help and distinguish
    /// directories from other arguments.
    ///
    /// - 手段：分别用 `--gui`、`--gui DIR` 与 `--gui --help` 调用参数解析器。
    /// - 判定：无目录得到 `Open(None)`；单目录得到 `Open(Some(DIR))`；帮助得到 `Help`。
    /// - Method: call the parser with `--gui`, `--gui DIR`, and `--gui --help`.
    /// - Verdict: no directory yields `Open(None)`; one directory yields `Open(Some(DIR))`;
    ///   help yields `Help`.
    #[test]
    fn parse_gui_args_accepts_optional_dir_and_help_() {
        assert!(matches!(
            parse_gui_args_(vec!["--gui".to_owned()]).expect("`--gui` 应可解析"),
            GuiArgs_::Open(None)
        ));
        let parsed = parse_gui_args_(vec!["--gui".to_owned(), "/tmp/workspace".to_owned()])
            .expect("带目录的 `--gui` 应可解析");
        match parsed {
            GuiArgs_::Open(Some(path)) => {
                assert_eq!(path, PathBuf::from("/tmp/workspace"));
            }
            _ => panic!("应解析为带目录的 Open"),
        }
        assert!(matches!(
            parse_gui_args_(vec!["--gui".to_owned(), "--help".to_owned()])
                .expect("`--gui --help` 应可解析"),
            GuiArgs_::Help
        ));
    }

    /// 测试目标：GUI 参数拒绝 CLI-only 选项、多余目录与缺少 `--gui` 的输入。
    /// Test goal: GUI arguments reject CLI-only options, extra directories and input missing
    /// `--gui`.
    ///
    /// - 手段：传入 `--socket`、两个目录和空参数调用解析器。
    /// - 判定：三种情况都返回错误。
    /// - Method: call the parser with `--socket`, with two directories, and with no arguments.
    /// - Verdict: all three inputs return an error.
    #[test]
    fn parse_gui_args_rejects_mixed_options_and_extra_dirs_() {
        assert!(
            parse_gui_args_(vec![
                "--gui".to_owned(),
                "--socket".to_owned(),
                "socket".to_owned(),
            ])
            .is_err()
        );
        assert!(
            parse_gui_args_(vec![
                "--gui".to_owned(),
                "first".to_owned(),
                "second".to_owned(),
            ])
            .is_err()
        );
        assert!(parse_gui_args_(Vec::new()).is_err());
    }
}

#[cfg(test)]
mod window_tests_;
