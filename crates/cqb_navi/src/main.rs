//! cqb_navi 命令入口。

use std::process::ExitCode;

/// 程序入口；实际模式选择与运行由库的 [`cqb_navi::run`] 负责。
fn main() -> ExitCode {
    cqb_navi::run()
}
