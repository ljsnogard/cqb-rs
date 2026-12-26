//! cqb 的命令行参数解析与帮助文本。

use std::path::PathBuf;

/// 子命令。
///
/// @ability search
/// @domain command
/// @layer client_layer
pub(super) enum Command_ {
    /// 通用查询。
    Query {
        /// 文本查询表达式。
        expr_: Option<String>,
        /// `--json-query` 指定的 QuerySpec 文件路径或 `-`。
        json_query_: Option<String>,
    },
    /// 查找引用了某符号的位置。
    Refs(String),
    /// 查看某符号使用了什么。
    Uses(String),
    /// 查找调用了某符号的位置。
    Calls(String),
    /// 查看符号历史。
    History(String),
    /// 查询任意度数的依赖路径。
    Deps(String),
    /// 输出查询字段 schema。
    Schema {
        /// 是否输出 JSON。
        json_: bool,
        /// 是否输出帮助文本。
        help_: bool,
    },
}

/// 解析后的命令行参数。
///
/// @ability search
/// @domain command
/// @layer client_layer
pub(super) struct Args {
    /// 子命令。
    pub(super) command_: Command_,
    /// 显式 UDS 路径。
    pub(super) socket_: Option<PathBuf>,
    /// 显式仓库根目录。
    pub(super) root_: Option<PathBuf>,
    /// 是否格式化输出 JSON。
    pub(super) pretty_: bool,
    /// 结果数上限。
    pub(super) limit_: Option<u64>,
    /// 跳过结果数。
    pub(super) offset_: Option<u64>,
    /// 目标版本。
    pub(super) rev_: Option<String>,
    /// deps 最大深度。
    pub(super) deps_depth_: Option<u32>,
    /// deps 关系种类过滤。
    pub(super) deps_kinds_: Vec<String>,
    /// deps 遍历方向。
    pub(super) deps_direction_: Option<String>,
    /// deps 是否包含外部 crate。
    pub(super) include_external_: bool,
}

/// 解析结果。
///
/// @ability search
/// @domain command
/// @layer client_layer
// CLI 参数规模较小且仅在启动期使用一次；保留内联 Args 避免调用处与测试解引用改动。
#[allow(clippy::large_enum_variant)]
pub(super) enum Cli_ {
    /// 打印总帮助。
    Help,
    /// 执行命令。
    Run(Args),
}

/// 总帮助文本。
pub(super) fn usage_() -> &'static str {
    "用法: cqb <query <expr> | refs <symbol> | uses <symbol> | calls <symbol> | history <symbol> | deps <symbol> | schema> [选项]\n\
     选项: --pretty --limit <n> --offset <n> --rev <commit|vN> --socket <uds> --root <dir>\n\
     query 专用: --json-query <file|->（提交 QuerySpec JSON）\n\
     deps 专用: --depth <n> --kind <relation-kind>（可重复） --direction outgoing|incoming --include-external\n\
     别名: refs=referenced-by, uses=references, calls=called-by\n\
     示例: cqb query 'kind:function domain label' --limit 10 --pretty\n\
           cqb query 'contains:\"cqb_core::labels::MetaLabel\"' --pretty\n\
           cqb query 'depends:\"cqb_core::indexing::symbol::SymbolId\"' --pretty\n\
           cqb deps 'cqb_core::labels::MetaLabel' --depth 2 --kind type_contains --include-external --pretty\n\
           cqb schema --json"
}

/// 解析命令行参数列表。
pub(super) fn parse_cli_(mut args: impl Iterator<Item = String>) -> Result<Cli_, String> {
    let Some(command) = args.next() else {
        return Ok(Cli_::Help);
    };
    if command == "--help" || command == "-h" {
        return Ok(Cli_::Help);
    }
    let mut socket = None;
    let mut root = None;
    let mut pretty = false;
    let mut limit = None;
    let mut offset = None;
    let mut rev = None;
    let mut json_query = None;
    let mut schema_json = false;
    let mut schema_help = false;
    let mut deps_depth = None;
    let mut deps_kinds = Vec::new();
    let mut deps_direction = None;
    let mut include_external = false;
    let mut positional = Vec::new();
    let mut iter = args;
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--socket" => {
                socket = Some(PathBuf::from(
                    iter.next()
                        .ok_or_else(|| "选项 --socket 缺少参数".to_string())?,
                ));
            }
            "--root" => {
                root = Some(PathBuf::from(
                    iter.next()
                        .ok_or_else(|| "选项 --root 缺少参数".to_string())?,
                ));
            }
            "--pretty" => pretty = true,
            "--limit" => {
                let value = iter
                    .next()
                    .ok_or_else(|| "选项 --limit 缺少参数".to_string())?;
                limit = Some(
                    value
                        .parse::<u64>()
                        .map_err(|error| format!("--limit 非法：{error}"))?,
                );
            }
            "--offset" => {
                let value = iter
                    .next()
                    .ok_or_else(|| "选项 --offset 缺少参数".to_string())?;
                offset = Some(
                    value
                        .parse::<u64>()
                        .map_err(|error| format!("--offset 非法：{error}"))?,
                );
            }
            "--rev" => {
                rev = Some(
                    iter.next()
                        .ok_or_else(|| "选项 --rev 缺少参数".to_string())?,
                );
            }
            "--json-query" => {
                json_query = Some(
                    iter.next()
                        .ok_or_else(|| "选项 --json-query 缺少参数".to_string())?,
                );
            }
            "--depth" | "--max-depth" => {
                let value = iter
                    .next()
                    .ok_or_else(|| "选项 --depth 缺少参数".to_string())?;
                deps_depth = Some(
                    value
                        .parse::<u32>()
                        .map_err(|error| format!("--depth 非法：{error}"))?,
                );
            }
            "--kind" => {
                deps_kinds.push(
                    iter.next()
                        .ok_or_else(|| "选项 --kind 缺少参数".to_string())?,
                );
            }
            "--direction" => {
                deps_direction = Some(
                    iter.next()
                        .ok_or_else(|| "选项 --direction 缺少参数".to_string())?,
                );
            }
            "--include-external" => include_external = true,
            "--json" => schema_json = true,
            "--help" | "-h" => {
                if command == "schema" {
                    schema_help = true;
                } else {
                    return Ok(Cli_::Help);
                }
            }
            other if other.starts_with('-') => {
                return Err(format!("未知选项：{other}"));
            }
            other => positional.push(other.to_string()),
        }
    }
    let command_ = match command.as_str() {
        "query" => {
            let expr = positional.into_iter().next();
            if expr.is_some() && json_query.is_some() {
                return Err("query 的文本表达式与 --json-query 不能同时提供".into());
            }
            if expr.is_none() && json_query.is_none() {
                return Err("query 需要文本表达式或 --json-query".into());
            }
            Command_::Query {
                expr_: expr,
                json_query_: json_query,
            }
        }
        "refs" | "uses" | "calls" | "history" => {
            if json_query.is_some() {
                return Err("--json-query 只能用于 query 子命令".into());
            }
            if positional.len() != 1usize {
                return Err(format!("{command} 需要且只能提供一个符号参数"));
            }
            let symbol = positional.into_iter().next().expect("长度已校验");
            match command.as_str() {
                "refs" => Command_::Refs(symbol),
                "uses" => Command_::Uses(symbol),
                "calls" => Command_::Calls(symbol),
                _ => Command_::History(symbol),
            }
        }
        "deps" => {
            if json_query.is_some() {
                return Err("--json-query 只能用于 query 子命令".into());
            }
            if positional.len() != 1usize {
                return Err("deps 需要且只能提供一个符号参数".into());
            }
            let symbol = positional.into_iter().next().expect("长度已校验");
            Command_::Deps(symbol)
        }
        "schema" => {
            if !positional.is_empty() || json_query.is_some() {
                return Err("schema 不接受位置参数或 --json-query".into());
            }
            Command_::Schema {
                json_: schema_json,
                help_: schema_help,
            }
        }
        other => return Err(format!("未知子命令：{other}")),
    };
    Ok(Cli_::Run(Args {
        command_,
        socket_: socket,
        root_: root,
        pretty_: pretty,
        limit_: limit,
        offset_: offset,
        rev_: rev,
        deps_depth_: deps_depth,
        deps_kinds_: deps_kinds,
        deps_direction_: deps_direction,
        include_external_: include_external,
    }))
}

#[cfg(test)]
mod tests_ {
    use super::*;

    /// 测试目标：帮助文本包含全部子命令与常用选项。
    /// Test goal: the help text includes every subcommand and common options.
    ///
    /// - 手段：调用 `usage_`。
    /// - 判定：文本包含 query/refs/uses/calls/history/deps/schema 与 `--pretty`/`--socket`。
    /// - Method: call `usage_`.
    /// - Verdict: the text contains query/refs/uses/calls/history/deps/schema and
    ///   `--pretty`/`--socket`.
    #[test]
    fn usage_lists_subcommands_and_options_() {
        let text = usage_();
        for name in ["query", "refs", "uses", "calls", "history", "deps", "schema"] {
            assert!(text.contains(name), "帮助应包含 {name}");
        }
        assert!(text.contains("--pretty"));
        assert!(text.contains("--socket"));
    }
}
