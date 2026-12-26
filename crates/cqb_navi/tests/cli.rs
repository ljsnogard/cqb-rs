//! `cqb_navi` 无头命令行集成测试。

use std::process::Command;

/// 测试目标：`cqb_navi --help` 可执行并列出全部无头参数。
/// Test goal: `cqb_navi --help` runs and lists all headless options.
///
/// - 手段：执行 `env!("CARGO_BIN_EXE_cqb_navi") --help` 并读取标准输出/错误。
/// - 判定：退出码为成功，输出包含 `用法:` 与全部 12 个无头选项。
/// - Method: run `env!("CARGO_BIN_EXE_cqb_navi") --help` and read stdout/stderr.
/// - Verdict: the exit status is successful and the output contains `用法:` and all 12
///   headless options.
#[test]
fn cli_help_lists_all_headless_options_() {
    let output = Command::new(env!("CARGO_BIN_EXE_cqb_navi"))
        .arg("--help")
        .output()
        .expect("cqb_navi 应可执行");
    assert!(output.status.success(), "help 应成功退出");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    for hint in [
        "用法:",
        "--socket",
        "--output",
        "--layout",
        "--color-by",
        "--report",
        "--format",
        "--cluster",
        "--contract",
        "--params",
        "--rev",
        "--no-svg",
        "--async",
    ] {
        assert!(text.contains(hint), "help 应包含 {hint}：{text}");
    }
}

/// 测试目标：非法选项在连接服务前以非零退出码失败并给出原因。
/// Test goal: invalid options fail with a non-zero exit code and a reason before contacting
/// the service.
///
/// - 手段：分别以 `--layout invalid` 与未知参数 `--unknown-option` 执行二进制。
/// - 判定：两次都返回失败，输出分别包含参数名与“未知参数”。
/// - Method: run the binary with `--layout invalid` and with an unknown `--unknown-option`.
/// - Verdict: both runs fail, and their output mentions the layout flag and the unknown
///   option respectively.
#[test]
fn cli_rejects_invalid_options_before_contacting_service_() {
    let bad_layout = Command::new(env!("CARGO_BIN_EXE_cqb_navi"))
        .args(["--layout", "invalid"])
        .output()
        .expect("cqb_navi 应可执行");
    assert!(!bad_layout.status.success(), "非法 layout 应失败");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&bad_layout.stdout),
        String::from_utf8_lossy(&bad_layout.stderr)
    );
    assert!(text.contains("--layout"), "错误应指出 --layout：{text}");

    let unknown = Command::new(env!("CARGO_BIN_EXE_cqb_navi"))
        .arg("--unknown-option")
        .output()
        .expect("cqb_navi 应可执行");
    assert!(!unknown.status.success(), "未知参数应失败");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&unknown.stdout),
        String::from_utf8_lossy(&unknown.stderr)
    );
    assert!(text.contains("未知参数"), "错误应指出未知参数：{text}");
}
