//! cqb 的命令执行与请求构造。

use std::alloc::Global;

use abs_str::String as AbsString;
use cqb_core::indexing::{
    DepsRequest, ErrorResponse, HistoryRequest, QueryRequest, RelationDirection, RelationKind,
};

use crate::{
    cli::{Args, Command_},
    client::{read_json_query_, repo_root_},
};

/// 转义查询值并加上双引号。
pub(super) fn quote_value_(value: &str) -> String {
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
pub(super) fn alias_query_(command: &str, symbol: &str) -> Result<String, String> {
    let field = match command {
        "refs" => "referenced-by",
        "uses" => "references",
        "calls" => "called-by",
        other => return Err(format!("未知别名：{other}")),
    };
    Ok(format!("{field}:{}", quote_value_(symbol)))
}

/// 执行一次 CLI 调用。
pub(super) async fn run_async_(args: Args) -> Result<(), String> {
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
    let socket = match args.socket_.clone() {
        Some(socket) => socket,
        None => {
            let root = match args.root_.clone() {
                Some(root) => root,
                None => repo_root_().await,
            };
            cqb_http::path::uds_path(&root)
        }
    };
    let client = cqb_http::client::UdsClient::new(&socket);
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
            ("/query", cqb_http::wire::encode_json(&request).map_err(|error| error.to_string())?)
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
            ("/query", cqb_http::wire::encode_json(&request).map_err(|error| error.to_string())?)
        }
        Command_::History(symbol) => {
            let request = HistoryRequest::<Global> {
                symbol: AbsString::from_str_in(symbol, Global),
                revision,
            };
            ("/history", cqb_http::wire::encode_json(&request).map_err(|error| error.to_string())?)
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
            ("/deps", cqb_http::wire::encode_json(&request).map_err(|error| error.to_string())?)
        }
        Command_::Schema { .. } => unreachable!(),
    };
    let response = client
        .post(path, &body)
        .await
        .map_err(|error| error.to_string())?;
    let (status, response_body) = (response.status, response.body);
    if !(200u16..300u16).contains(&status) {
        let message = cqb_http::wire::decode_json::<ErrorResponse<Global>>(&response_body, Global)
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
