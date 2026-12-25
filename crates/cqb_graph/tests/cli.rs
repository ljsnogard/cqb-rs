//! `cqb_graph` 命令行集成测试。

use std::process::Command;

/// 测试目标：`cqb_graph --help` 可执行并输出包含分析参数的用法。
/// Test goal: `cqb_graph --help` runs and prints usage including analysis options.
///
/// - 手段：执行 `env!("CARGO_BIN_EXE_cqb_graph") --help` 并读取标准错误/输出。
/// - 判定：退出码为成功，输出包含 `用法:`、`--layout`、`--report`、`--params` 与
///   `--async`。
/// - Method: run `env!("CARGO_BIN_EXE_cqb_graph") --help` and read its output.
/// - Verdict: exit status is success and the output contains `用法:`, `--layout`,
///   `--report`, `--params` and `--async`.
#[test]
fn cli_help_lists_analysis_options_() {
    let output = Command::new(env!("CARGO_BIN_EXE_cqb_graph"))
        .arg("--help")
        .output()
        .expect("cqb_graph 应可执行");
    assert!(output.status.success(), "help 应成功退出");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    for hint in ["用法:", "--layout", "--report", "--params", "--async"] {
        assert!(text.contains(hint), "help 应包含 {hint}：{text}");
    }
}
