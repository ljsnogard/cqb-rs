//! `cqb` 查询小工具：只作为 `cqb_core` UDS HTTP 客户端，不依赖 cidb 或 Turso。
//!
//! 支持 `query`、`refs`、`uses`、`calls`、`history` 与 `schema` 子命令。默认输出服务端
//! 返回的 JSON；`--pretty` 会格式化输出，`--json-query` 可提交类型化 `QuerySpec`。

mod cli;
mod client;
mod run;

use std::process::ExitCode;

use crate::{
    cli::{Cli_, parse_cli_, usage_},
    run::run_async_,
};

/// 程序入口。
fn main() -> ExitCode {
    let cli = match parse_cli_(std::env::args().skip(1usize)) {
        Ok(cli) => cli,
        Err(error) => {
            eprintln!("cqb: {error}");
            return ExitCode::FAILURE;
        }
    };
    let args = match cli {
        Cli_::Help => {
            println!("{}", usage_());
            return ExitCode::SUCCESS;
        }
        Cli_::Run(args) => args,
    };
    let runtime = match compio::runtime::Runtime::new() {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("cqb: 创建 compio 运行时失败：{error}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run_async_(args)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cqb: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests_ {
    use crate::{
        cli::{Cli_, Command_, parse_cli_},
        run::{alias_query_, quote_value_},
    };

    /// 测试目标：命令行解析能识别子命令、别名、分页/版本选项与 schema 标志。
    /// Test goal: CLI parsing recognizes subcommands, aliases, pagination/revision options
    /// and schema flags.
    ///
    /// - 手段：分别解析含 `query`、`refs`、`--json-query` 与 `schema --json` 的参数列表。
    /// - 判定：各命令与选项字段符合预期，未知选项与互斥参数返回错误。
    /// - Method: parse argument lists for `query`, `refs`, `--json-query` and
    ///   `schema --json`.
    /// - Verdict: command and option fields match expectations; unknown options and
    ///   mutually exclusive arguments return errors.
    #[test]
    fn parse_cli_handles_commands_() {
        let cli = parse_cli_(
            [
                "query",
                "kind:struct",
                "--limit",
                "5",
                "--rev",
                "aaaa",
                "--pretty",
            ]
            .into_iter()
            .map(str::to_string),
        )
        .expect("解析应成功");
        let Cli_::Run(args) = cli else {
            panic!("应得到 Run");
        };
        assert!(matches!(
            args.command_,
            Command_::Query {
                expr_: Some(_),
                json_query_: None
            }
        ));
        assert_eq!(args.limit_, Some(5u64));
        assert_eq!(args.rev_.as_deref(), Some("aaaa"));
        assert!(args.pretty_);

        let cli = parse_cli_(
            ["refs", "foo::Bar"]
                .into_iter()
                .map(str::to_string),
        )
        .expect("解析应成功");
        let Cli_::Run(args) = cli else {
            panic!("应得到 Run");
        };
        assert!(matches!(args.command_, Command_::Refs(symbol) if symbol == "foo::Bar"));

        let cli = parse_cli_(
            ["query", "--json-query", "spec.json"]
                .into_iter()
                .map(str::to_string),
        )
        .expect("解析应成功");
        let Cli_::Run(args) = cli else {
            panic!("应得到 Run");
        };
        assert!(matches!(
            args.command_,
            Command_::Query {
                expr_: None,
                json_query_: Some(_)
            }
        ));

        let cli = parse_cli_(
            ["schema", "--json"]
                .into_iter()
                .map(str::to_string),
        )
        .expect("解析应成功");
        let Cli_::Run(args) = cli else {
            panic!("应得到 Run");
        };
        assert!(matches!(
            args.command_,
            Command_::Schema {
                json_: true,
                help_: false
            }
        ));
        assert!(parse_cli_(
            ["query", "a", "--json-query", "x"]
                .into_iter()
                .map(str::to_string)
        )
        .is_err());
        assert!(parse_cli_(
            ["query", "a", "--unknown"]
                .into_iter()
                .map(str::to_string)
        )
        .is_err());
    }

    /// 测试目标：常用别名会生成带引号的字段查询，特殊字符被转义。
    /// Test goal: aliases generate quoted field queries with special characters escaped.
    ///
    /// - 手段：对 `refs`、`uses`、`calls` 及含 `"`/`\\` 的符号调用别名构造与转义函数。
    /// - 判定：生成的表达式包含正确字段并以引号包裹转义后的符号。
    /// - Method: call the alias builder and quoting helper for `refs`, `uses`, `calls`
    ///   and symbols containing `"`/`\\`.
    /// - Verdict: generated expressions use the right field and quote the escaped symbol.
    #[test]
    fn alias_queries_quote_symbols_() {
        assert_eq!(
            alias_query_("refs", "foo::Bar").expect("别名应成功"),
            "referenced-by:\"foo::Bar\""
        );
        assert_eq!(
            alias_query_("uses", "foo::Bar").expect("别名应成功"),
            "references:\"foo::Bar\""
        );
        assert_eq!(
            alias_query_("calls", "show").expect("别名应成功"),
            "called-by:\"show\""
        );
        assert_eq!(
            quote_value_("a\"b\\c"),
            "\"a\\\"b\\\\c\""
        );
    }

    /// 测试目标：命令行解析能识别 deps 子命令、深度、关系种类、方向与外部 crate 选项。
    /// Test goal: CLI parsing recognizes the deps subcommand, depth, relation kinds,
    /// direction and include-external options.
    ///
    /// - 手段：解析 `deps demo::A --depth 3 --kind type_contains --kind signature_depends
    ///   --direction incoming --include-external --rev aaaa`，并检查缺少符号或非法深度/方向参数。
    /// - 判定：命令为 Deps 且符号/选项字段符合预期；非法输入返回 Err。
    /// - Method: parse `deps demo::A --depth 3 --kind type_contains --kind signature_depends
    ///   --direction incoming --include-external --rev aaaa`, and check missing symbol or
    ///   invalid depth/direction arguments.
    /// - Verdict: the command is Deps with the expected symbol/options; invalid input returns
    ///   Err.
    #[test]
    fn parse_cli_handles_deps_() {
        let cli = parse_cli_(
            [
                "deps",
                "demo::A",
                "--depth",
                "3",
                "--kind",
                "type_contains",
                "--kind",
                "signature_depends",
                "--direction",
                "incoming",
                "--include-external",
                "--rev",
                "aaaa",
            ]
            .into_iter()
            .map(str::to_string),
        )
        .expect("deps 解析应成功");
        let Cli_::Run(args) = cli else {
            panic!("应得到 Run");
        };
        assert!(matches!(args.command_, Command_::Deps(symbol) if symbol == "demo::A"));
        assert_eq!(args.deps_depth_, Some(3u32));
        assert_eq!(
            args.deps_kinds_,
            vec!["type_contains".to_string(), "signature_depends".to_string()]
        );
        assert_eq!(args.deps_direction_.as_deref(), Some("incoming"));
        assert!(args.include_external_);
        assert_eq!(args.rev_.as_deref(), Some("aaaa"));

        assert!(parse_cli_(["deps"].into_iter().map(str::to_string)).is_err());
        assert!(
            parse_cli_(
                ["deps", "demo::A", "--depth", "nope"]
                    .into_iter()
                    .map(str::to_string)
            )
            .is_err()
        );
    }
}
