//! `cqb` 查询小工具：只作为 `cqb_core` UDS HTTP 客户端，不依赖 cidb 或 Turso。
//!
//! 支持 `query`、`refs`、`uses`、`calls`、`history` 与 `schema` 子命令。默认输出服务端
//! 返回的 JSON；`--pretty` 会格式化输出，`--json-query` 可提交类型化 `QuerySpec`。

use std::{
    alloc::Global,
    path::{Path, PathBuf},
    process::ExitCode,
};

use abs_denco::{
    driver::sync::{XtReadDecode, XtWriteEncode},
    message::{DecodeCtx, TrDecode, TrEncode},
};
use abs_str::String as AbsString;
use compio::{
    buf::BufResult,
    io::{AsyncRead, AsyncWriteExt},
    net::UnixStream,
};
use cqb_core::indexing::{
    DepsRequest, ErrorResponse, HistoryRequest, QueryRequest, QuerySpec, RelationDirection,
    RelationKind,
};
use json_denco::message::{JsonDecoder, JsonEncoder, JsonFormatConfig};

/// 子命令。
///
/// @ability search
/// @domain command
/// @layer client_layer
enum Command_ {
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
struct Args {
    /// 子命令。
    command_: Command_,
    /// 显式 UDS 路径。
    socket_: Option<PathBuf>,
    /// 显式仓库根目录。
    root_: Option<PathBuf>,
    /// 是否格式化输出 JSON。
    pretty_: bool,
    /// 结果数上限。
    limit_: Option<u64>,
    /// 跳过结果数。
    offset_: Option<u64>,
    /// 目标版本。
    rev_: Option<String>,
    /// deps 最大深度。
    deps_depth_: Option<u32>,
    /// deps 关系种类过滤。
    deps_kinds_: Vec<String>,
    /// deps 遍历方向。
    deps_direction_: Option<String>,
    /// deps 是否包含外部 crate。
    include_external_: bool,
}

/// 解析结果。
///
/// @ability search
/// @domain command
/// @layer client_layer
// CLI 参数规模较小且仅在启动期使用一次；保留内联 Args 避免调用处与测试解引用改动。
#[allow(clippy::large_enum_variant)]
enum Cli_ {
    /// 打印总帮助。
    Help,
    /// 执行命令。
    Run(Args),
}

/// 总帮助文本。
fn usage_() -> &'static str {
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
fn parse_cli_(mut args: impl Iterator<Item = String>) -> Result<Cli_, String> {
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

/// 用 json_denco 编码协议值为 JSON 字节。
fn encode_json_<T: TrEncode>(value: &T) -> Result<Vec<u8>, String> {
    let config = JsonFormatConfig::compact_default();
    let generator = value.encoder_with_ctx(config.message);
    let mut encoder = JsonEncoder::new(generator, config);
    let mut out = Vec::new();
    let mut window = [0u8; 8192usize];
    out.encode::<T, _>(&mut encoder, &mut window)
        .map_err(|error| format!("JSON 编码失败：{error}"))?;
    Ok(out)
}

/// 用 json_denco 解码协议值。
fn decode_json_<T>(bytes: &[u8], alloc: T::Alloc) -> Result<T, String>
where
    T: TrDecode,
    T::Alloc: core::alloc::Allocator + Clone,
{
    let config = JsonFormatConfig::compact_default();
    let parser = T::decoder_with_ctx(DecodeCtx::value(config.message, alloc));
    let decoder = JsonDecoder::new(parser, config);
    let mut cursor: &[u8] = bytes;
    let mut window = [0u8; 8192usize];
    cursor
        .decode(decoder, &mut window)
        .map_err(|error| format!("JSON 解码失败：{error}"))
}

/// 在缓冲区中查找 HTTP 头结束位置。
fn header_end_(buf: &[u8]) -> Option<usize> {
    buf.windows(4usize).position(|window| window == b"\r\n\r\n")
}

/// 从 HTTP 头中解析 Content-Length。
fn content_length_(head: &str) -> Result<usize, String> {
    let mut content_length = 0usize;
    for line in head.split("\r\n").skip(1usize) {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if name.eq_ignore_ascii_case("content-length") {
            content_length = value
                .trim()
                .parse::<usize>()
                .map_err(|error| format!("Content-Length 非法：{error}"))?;
        }
    }
    Ok(content_length)
}

/// 解析完整 HTTP 响应，返回状态码与响应体。
fn parse_response_(buf: &[u8]) -> Result<(u16, Vec<u8>), String> {
    let Some(end) = header_end_(buf) else {
        return Err("HTTP 响应缺少头部结束标记".into());
    };
    let head = std::str::from_utf8(&buf[..end])
        .map_err(|error| format!("HTTP 响应头不是有效 UTF-8：{error}"))?;
    let status_line = head
        .split("\r\n")
        .next()
        .ok_or_else(|| "HTTP 响应缺少状态行".to_string())?;
    let status = status_line
        .split_whitespace()
        .nth(1usize)
        .ok_or_else(|| format!("HTTP 状态行非法：{status_line}"))?
        .parse::<u16>()
        .map_err(|error| format!("HTTP 状态码非法：{error}"))?;
    let content_length = content_length_(head)?;
    let body_start = end + 4usize;
    let body_end = (body_start + content_length).min(buf.len());
    Ok((status, buf[body_start..body_end].to_vec()))
}

/// 向 UDS 上的 cqb_svr 发送一个 POST 请求。
async fn post_http_(socket: &Path, path: &str, body: &[u8]) -> Result<(u16, Vec<u8>), String> {
    let mut stream = UnixStream::connect(socket)
        .await
        .map_err(|error| format!("连接 UDS {} 失败：{error}", socket.display()))?;
    let header = format!(
        "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let mut request = header.into_bytes();
    request.extend_from_slice(body);
    let BufResult(result, _) = stream.write_all(request).await;
    result.map_err(|error| format!("写入 HTTP 请求失败：{error}"))?;

    let mut buf = Vec::new();
    let mut expected_total = None;
    loop {
        let BufResult(result, chunk) = stream.read(vec![0u8; 8192usize]).await;
        let read = result.map_err(|error| format!("读取 HTTP 响应失败：{error}"))?;
        if read > 0usize {
            buf.extend_from_slice(&chunk[..read]);
        }
        if expected_total.is_none()
            && let Some(end) = header_end_(&buf)
        {
            let head = std::str::from_utf8(&buf[..end])
                .map_err(|error| format!("HTTP 响应头不是有效 UTF-8：{error}"))?;
            expected_total = Some(end + 4usize + content_length_(head)?);
        }
        if let Some(total) = expected_total
            && buf.len() >= total
        {
            break;
        }
        if read == 0usize {
            break;
        }
    }
    parse_response_(&buf)
}

/// 转义查询值并加上双引号。
fn quote_value_(value: &str) -> String {
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '"' | '\\' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// 构造常用别名查询。
fn alias_query_(command: &str, symbol: &str) -> Result<String, String> {
    let field = match command {
        "refs" => "referenced-by",
        "uses" => "references",
        "calls" => "called-by",
        other => return Err(format!("未知别名：{other}")),
    };
    Ok(format!("{field}:{}", quote_value_(symbol)))
}

/// 查找包含 `.git` 的仓库根目录；找不到时返回当前目录。
fn find_repo_root_() -> PathBuf {
    let current = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut dir = current.clone();
    loop {
        if dir.join(".git").exists() {
            return dir;
        }
        if !dir.pop() {
            return current;
        }
    }
}

/// 读取 `--json-query` 指定的 QuerySpec。
fn read_json_query_(path: &str) -> Result<QuerySpec<Global>, String> {
    let bytes = if path == "-" {
        let mut buf = Vec::new();
        std::io::Read::read_to_end(&mut std::io::stdin(), &mut buf)
            .map_err(|error| format!("读取 stdin 失败：{error}"))?;
        buf
    } else {
        std::fs::read(path).map_err(|error| format!("读取 {path} 失败：{error}"))?
    };
    decode_json_::<QuerySpec<Global>>(&bytes, Global)
}

/// 执行一次 CLI 调用。
async fn run_async_(args: Args) -> Result<(), String> {
    if let Command_::Schema {
        json_,
        help_,
    } = &args.command_
    {
        if *help_ || !*json_ {
            println!("{}", cqb_query::schema_text());
        } else {
            println!("{}", cqb_query::schema_json_pretty());
        }
        return Ok(());
    }
    let socket = args.socket_.clone().unwrap_or_else(|| {
        args.root_
            .clone()
            .unwrap_or_else(find_repo_root_)
            .join(".cqb")
            .join("cqb_svr.http.uds")
    });
    let revision = args
        .rev_
        .as_deref()
        .map(|value| AbsString::from_str_in(value, Global));
    let (path, body) = match &args.command_ {
        Command_::Query {
            expr_,
            json_query_,
        } => {
            let request = if let Some(file) = json_query_ {
                let spec = read_json_query_(file)?;
                QueryRequest::<Global> {
                    query: None,
                    spec: Some(spec),
                    revision,
                    limit: args.limit_,
                    offset: args.offset_,
                }
            } else {
                let expr = expr_.clone().ok_or_else(|| "缺少查询表达式".to_string())?;
                QueryRequest::<Global> {
                    query: Some(AbsString::from_str_in(&expr, Global)),
                    spec: None,
                    revision,
                    limit: args.limit_,
                    offset: args.offset_,
                }
            };
            ("/query", encode_json_(&request)?)
        }
        Command_::Refs(symbol) | Command_::Uses(symbol) | Command_::Calls(symbol) => {
            let command = match &args.command_ {
                Command_::Refs(_) => "refs",
                Command_::Uses(_) => "uses",
                _ => "calls",
            };
            let expr = alias_query_(command, symbol)?;
            let request = QueryRequest::<Global> {
                query: Some(AbsString::from_str_in(&expr, Global)),
                spec: None,
                revision,
                limit: args.limit_,
                offset: args.offset_,
            };
            ("/query", encode_json_(&request)?)
        }
        Command_::History(symbol) => {
            let request = HistoryRequest::<Global> {
                symbol: AbsString::from_str_in(symbol, Global),
                revision,
            };
            ("/history", encode_json_(&request)?)
        }
        Command_::Deps(symbol) => {
            let mut kinds = Vec::new();
            for kind_text in &args.deps_kinds_ {
                let Some(kind) = RelationKind::parse_name(kind_text) else {
                    return Err(format!("未知关系种类：{kind_text}"));
                };
                kinds.push(kind);
            }
            let direction = match args.deps_direction_.as_deref() {
                None => None,
                Some("outgoing") => Some(RelationDirection::Outgoing),
                Some("incoming") => Some(RelationDirection::Incoming),
                Some(other) => {
                    return Err(format!(
                        "--direction 只支持 outgoing|incoming，收到 {other}"
                    ));
                }
            };
            let request = DepsRequest::<Global> {
                symbol: AbsString::from_str_in(symbol, Global),
                direction,
                kinds: if kinds.is_empty() {
                    None
                } else {
                    Some(kinds)
                },
                max_depth: args.deps_depth_,
                include_external: if args.include_external_ {
                    Some(true)
                } else {
                    None
                },
                revision,
            };
            ("/deps", encode_json_(&request)?)
        }
        Command_::Schema { .. } => unreachable!(),
    };
    let (status, response_body) = post_http_(&socket, path, &body).await?;
    if !(200u16..300u16).contains(&status) {
        let message = decode_json_::<ErrorResponse<Global>>(&response_body, Global)
            .map(|response| response.error.as_str().to_string())
            .unwrap_or_else(|_| String::from_utf8_lossy(&response_body).to_string());
        return Err(message);
    }
    let output = if args.pretty_ {
        match serde_json::from_slice::<serde_json::Value>(&response_body) {
            Ok(value) => serde_json::to_string_pretty(&value)
                .unwrap_or_else(|_| String::from_utf8_lossy(&response_body).to_string()),
            Err(_) => String::from_utf8_lossy(&response_body).to_string(),
        }
    } else {
        String::from_utf8_lossy(&response_body).to_string()
    };
    println!("{output}");
    Ok(())
}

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
    use super::*;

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
