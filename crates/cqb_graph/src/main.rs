//! cqb_graph：通过 cqb_svr 查询接口抓取类型与关系并生成径向 SVG 图。
//!
//! 抓取流程分为：按符号种类获取全部符号、按 crate 前缀批量获取关系、把函数/impl
//! 关系投影到所属类型、汇总类型之间的有向边、布局并渲染 SVG。

use std::{
    alloc::Global,
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    f64::consts::PI,
    fmt::Write as _,
    fs,
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    process::ExitCode,
};

use abs_denco::{
    driver::sync::{XtReadDecode, XtWriteEncode},
    message::{DecodeCtx, TrDecode, TrEncode},
};
use abs_str::String as AbsString;
use cqb_core::{
    indexing::{
        DeclKind, ErrorResponse, QueryRequest, QueryResponse, QueryResult, RelationHit,
        RelationKind, RelationResolution, RelationTarget, SymbolSnapshot, TagKind,
    },
    labels::{ArchLabel, MetaLabel},
};
use json_denco::message::{JsonDecoder, JsonEncoder, JsonFormatConfig};
use serde_json::{Value, json};

type Result_<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// 节点着色维度。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ColorBy_ {
    Kind,
    Layer,
    Domain,
}

/// 报告输出格式。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ReportFormat_ {
    Json,
    Sarif,
}

/// 簇/聚类算法。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ClusterBy_ {
    Scc,
    Component,
}

/// 命令行选项。
struct Options_ {
    socket_: PathBuf,
    output_: PathBuf,
    color_by_: ColorBy_,
    report_: Option<PathBuf>,
    format_: ReportFormat_,
    cluster_: ClusterBy_,
    contract_: Option<PathBuf>,
}

/// 一个类型节点。
struct TypeNode_ {
    full_path_: String,
    name_: String,
    kind_: DeclKind,
    external_: bool,
    layer_: Option<String>,
    domain_: Option<String>,
    ability_: Option<String>,
    x_: f64,
    y_: f64,
}

/// 一条聚合后的类型级有向边。
struct EdgeData_ {
    src_: usize,
    dst_: usize,
    kind_: RelationKind,
    count_: u64,
    sample_file_: String,
    sample_line_: u32,
    sample_column_: u32,
}

/// 关系抓取与投影统计。
#[derive(Default)]
struct GraphStats_ {
    total_symbols_: usize,
    type_nodes_: usize,
    external_nodes_: usize,
    relations_fetched_: usize,
    edges_aggregated_: usize,
    skipped_unresolved_target_: usize,
    skipped_source_owner_: usize,
    skipped_target_owner_: usize,
    self_edges_: usize,
    components_: usize,
    isolated_nodes_: usize,
    layout_root_: bool,
    max_depth_: usize,
    mapped_relations_: u64,
    source_skip_kinds_: BTreeMap<String, usize>,
    target_skip_kinds_: BTreeMap<String, usize>,
    layer_internal_: u64,
    layer_cross_: u64,
    layer_unknown_: u64,
    domain_internal_: u64,
    domain_cross_: u64,
    domain_unknown_: u64,
}

/// 径向布局结果。
struct Layout_ {
    positions_: Vec<(f64, f64)>,
    virtual_root_: bool,
    component_roots_: Vec<usize>,
    max_radius_: f64,
}

/// 使用 json_denco 编码协议请求体。
fn encode_json_<T: TrEncode>(value_: &T) -> std::result::Result<Vec<u8>, String> {
    let config = JsonFormatConfig::compact_default();
    let generator = value_.encoder_with_ctx(config.message);
    let mut encoder = JsonEncoder::new(generator, config);
    let mut out = Vec::new();
    let mut window = [0u8; 8192usize];
    out.encode::<T, _>(&mut encoder, &mut window)
        .map_err(|error| format!("JSON 编码失败：{error}"))?;
    Ok(out)
}

/// 使用 json_denco 解码协议响应体。
fn decode_json_<T>(bytes_: &[u8], alloc_: T::Alloc) -> std::result::Result<T, String>
where
    T: TrDecode,
    T::Alloc: core::alloc::Allocator + Clone,
{
    let config = JsonFormatConfig::compact_default();
    let parser = T::decoder_with_ctx(DecodeCtx::value(config.message, alloc_));
    let decoder = JsonDecoder::new(parser, config);
    let mut cursor = bytes_;
    let mut window = [0u8; 8192usize];
    cursor
        .decode(decoder, &mut window)
        .map_err(|error| format!("JSON 解码失败：{error}"))
}

/// 在响应缓冲区中定位 HTTP 头部结束标记。
fn header_end_(buf_: &[u8]) -> Option<usize> {
    buf_.windows(4usize)
        .position(|window| window == b"\r\n\r\n")
}

/// 解析 HTTP 状态码与响应体。
fn parse_response_(raw_: &[u8]) -> std::result::Result<(u16, Vec<u8>), String> {
    let end = header_end_(raw_).ok_or_else(|| "HTTP 响应缺少头部结束标记".to_string())?;
    let head = std::str::from_utf8(&raw_[..end])
        .map_err(|error| format!("HTTP 响应头不是有效 UTF-8：{error}"))?;
    let status = head
        .split("\r\n")
        .next()
        .and_then(|line| line.split_whitespace().nth(1usize))
        .ok_or_else(|| "HTTP 状态行缺少状态码".to_string())?
        .parse::<u16>()
        .map_err(|error| format!("HTTP 状态码非法：{error}"))?;
    let body = &raw_[end + 4usize..];
    let content_length = head
        .split("\r\n")
        .skip(1usize)
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse::<usize>().ok());
    let body = match content_length {
        Some(len) if len <= body.len() => body[..len].to_vec(),
        _ => body.to_vec(),
    };
    Ok((status, body))
}

/// 同步 Unix socket HTTP 客户端。
struct Client_ {
    socket_: PathBuf,
}

impl Client_ {
    /// 创建客户端。
    fn new_(socket_: PathBuf) -> Self {
        Self { socket_ }
    }

    /// 发送一次 JSON POST 请求。
    fn post_(&self, path_: &str, body_: &[u8]) -> Result_<(u16, Vec<u8>)> {
        let mut stream = UnixStream::connect(&self.socket_)?;
        let head = format!(
            "POST {path_} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body_.len()
        );
        stream.write_all(head.as_bytes())?;
        stream.write_all(body_)?;
        let mut raw = Vec::new();
        let mut expected_total = None;
        let mut chunk = [0u8; 8192usize];
        loop {
            let read = stream.read(&mut chunk)?;
            if read > 0usize {
                raw.extend_from_slice(&chunk[..read]);
            }
            if expected_total.is_none()
                && let Some(end) = header_end_(&raw)
            {
                let head = std::str::from_utf8(&raw[..end])
                    .map_err(|error| format!("HTTP 响应头不是有效 UTF-8：{error}"))?;
                let content_length = head
                    .split("\r\n")
                    .skip(1usize)
                    .filter_map(|line| line.split_once(':'))
                    .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                    .and_then(|(_, value)| value.trim().parse::<usize>().ok())
                    .unwrap_or(0usize);
                expected_total = Some(end + 4usize + content_length);
            }
            if let Some(total) = expected_total
                && raw.len() >= total
            {
                break;
            }
            if read == 0usize {
                break;
            }
        }
        parse_response_(&raw).map_err(Into::into)
    }

    /// 执行查询文本。
    fn query_(&self, expr_: &str, limit_: u64, offset_: u64) -> Result_<QueryResponse<Global>> {
        let request = QueryRequest::<Global> {
            query: Some(AbsString::from_str_in(expr_, Global)),
            spec: None,
            revision: None,
            limit: Some(limit_),
            offset: Some(offset_),
        };
        let body = encode_json_(&request)?;
        let (status, response) = self.post_("/query", &body)?;
        if !(200u16..300u16).contains(&status) {
            let message = decode_json_::<ErrorResponse<Global>>(&response, Global)
                .map(|response| response.error.as_str().to_string())
                .unwrap_or_else(|_| String::from_utf8_lossy(&response).to_string());
            return Err(message.into());
        }
        let response = decode_json_::<QueryResponse<Global>>(&response, Global)?;
        Ok(response)
    }
}

/// 判断声明种类是否作为图中类型节点。
fn is_type_kind_(kind_: DeclKind) -> bool {
    matches!(
        kind_,
        DeclKind::Struct | DeclKind::Enum | DeclKind::Union | DeclKind::Trait | DeclKind::TypeAlias
    )
}

/// 抓取全部符号。
fn fetch_symbols_(client_: &Client_) -> Result_<Vec<SymbolSnapshot<Global>>> {
    const KINDS: [&str; 11] = [
        "function",
        "struct",
        "enum",
        "union",
        "trait",
        "type_alias",
        "const",
        "static",
        "module",
        "impl",
        "macro",
    ];
    let mut symbols = Vec::new();
    let mut seen = HashSet::new();
    for kind in KINDS {
        let mut offset = 0u64;
        loop {
            let response = client_.query_(&format!("kind:{kind}"), 1000, offset)?;
            let count = response.results.len();
            for result in response.results {
                if let QueryResult::Symbol(hit) = result {
                    let key = format!("{:?}", hit.symbol.id);
                    if seen.insert(key) {
                        symbols.push(hit.symbol);
                    }
                }
            }
            offset += count as u64;
            if offset >= response.total || count == 0 {
                break;
            }
        }
    }
    Ok(symbols)
}

/// 抓取一个关系查询字段的全部结果页。
fn fetch_relation_field_(
    client_: &Client_,
    expr_: &str,
    relations_: &mut Vec<RelationHit<Global>>,
    seen_: &mut HashSet<String>,
) -> Result_<()> {
    let mut offset = 0u64;
    loop {
        let response = client_.query_(expr_, 1000, offset)?;
        let count = response.results.len();
        for result in response.results {
            if let QueryResult::Relation(hit) = result {
                let key = format!("{:?}", hit.relation);
                if seen_.insert(key) {
                    relations_.push(hit);
                }
            }
        }
        offset += count as u64;
        if offset >= response.total || count == 0 {
            break;
        }
    }
    Ok(())
}

/// 为查询字段值加引号和转义。
fn quote_relation_value_(value_: &str) -> String {
    let escaped = value_.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

/// 抓取全部可查询关系。
fn fetch_relations_(
    client_: &Client_,
    symbols_: &[SymbolSnapshot<Global>],
) -> Result_<Vec<RelationHit<Global>>> {
    let mut relations = Vec::new();
    let mut seen = HashSet::new();
    let prefixes: BTreeSet<String> = symbols_
        .iter()
        .filter_map(|symbol| {
            symbol
                .full_path
                .as_str()
                .split_once("::")
                .map(|(prefix, _)| prefix.to_string())
        })
        .collect();
    for prefix in &prefixes {
        for field in [
            "references",
            "implements",
            "contains",
            "depends",
            "external-depends",
        ] {
            let expr = if prefix
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            {
                format!("{field}:{prefix}*")
            } else {
                format!("{field}:{}*", quote_relation_value_(prefix))
            };
            fetch_relation_field_(client_, &expr, &mut relations, &mut seen)?;
        }
        eprintln!("cqb_graph: 已按 crate 前缀 {prefix} 抓取关系");
    }
    Ok(relations)
}

/// 读取符号上的第一个 ArchLabel 用户标签值。
fn arch_tag_(symbol_: &SymbolSnapshot<Global>, label_: ArchLabel) -> Option<String> {
    symbol_.tags.iter().find_map(|tag| {
        if tag.kind == TagKind::User
            && matches!(tag.meta, MetaLabel::Arch(value) if value == label_)
        {
            tag.label.as_ref().map(|value| value.as_str().to_string())
        } else {
            None
        }
    })
}

/// 通过最长类型全路径前缀把函数/impl/类型映射为所属类型节点。
fn owner_of_(
    symbol_: &SymbolSnapshot<Global>,
    type_paths_: &[(String, usize)],
    type_names_: &HashMap<String, Option<usize>>,
) -> Option<usize> {
    let full = symbol_.full_path.as_str();
    for (path, index) in type_paths_ {
        if full == path.as_str()
            || full
                .strip_prefix(path.as_str())
                .is_some_and(|rest| rest.starts_with("::"))
        {
            return Some(*index);
        }
    }
    // Some impl blocks live in a different module than their type definition, so
    // `Type::method` may not share the type's module prefix. Match a type-name
    // segment before the final function segment when the name is unambiguous.
    let segments: Vec<&str> = full.split("::").collect();
    if segments.len() < 2 {
        return None;
    }
    for segment in &segments[..segments.len() - 1] {
        if let Some(Some(index)) = type_names_.get(*segment) {
            return Some(*index);
        }
    }
    None
}

/// 构建类型节点与聚合后的类型级边。
fn build_graph_(
    symbols_: &[SymbolSnapshot<Global>],
    relations_: &[RelationHit<Global>],
) -> (Vec<TypeNode_>, Vec<EdgeData_>, GraphStats_) {
    let mut nodes = Vec::new();
    for symbol in symbols_
        .iter()
        .filter(|symbol| is_type_kind_(symbol.id.kind))
    {
        nodes.push(TypeNode_ {
            full_path_: symbol.full_path.as_str().to_string(),
            name_: symbol.name.as_str().to_string(),
            kind_: symbol.id.kind,
            external_: false,
            layer_: arch_tag_(symbol, ArchLabel::Layer),
            domain_: arch_tag_(symbol, ArchLabel::Domain),
            ability_: arch_tag_(symbol, ArchLabel::Ability),
            x_: 0.0,
            y_: 0.0,
        });
    }
    nodes.sort_by(|left, right| left.full_path_.cmp(&right.full_path_));
    let mut type_paths: Vec<(String, usize)> = nodes
        .iter()
        .enumerate()
        .map(|(index, node)| (node.full_path_.clone(), index))
        .collect();
    type_paths.sort_by(|left, right| {
        right
            .0
            .len()
            .cmp(&left.0.len())
            .then_with(|| left.0.cmp(&right.0))
    });
    let mut name_counts: HashMap<&str, usize> = HashMap::new();
    for node in &nodes {
        *name_counts.entry(node.name_.as_str()).or_insert(0usize) += 1;
    }
    let mut type_names: HashMap<String, Option<usize>> = HashMap::new();
    for (index, node) in nodes.iter().enumerate() {
        type_names.insert(
            node.name_.clone(),
            if name_counts
                .get(node.name_.as_str())
                .copied()
                .unwrap_or(0usize)
                == 1
            {
                Some(index)
            } else {
                None
            },
        );
    }
    let mut edge_counts: BTreeMap<(usize, usize, RelationKind), (u64, String, u32)> =
        BTreeMap::new();
    let mut stats = GraphStats_ {
        total_symbols_: symbols_.len(),
        type_nodes_: nodes.len(),
        relations_fetched_: relations_.len(),
        ..GraphStats_::default()
    };
    let mut external_nodes: BTreeMap<String, usize> = BTreeMap::new();
    let mut seen_external_hits: HashSet<(usize, usize, String, u64, u64)> = HashSet::new();
    for hit in relations_ {
        let Some(src) = owner_of_(&hit.source, &type_paths, &type_names) else {
            stats.skipped_source_owner_ += 1;
            *stats
                .source_skip_kinds_
                .entry(format!("{:?}", hit.source.id.kind))
                .or_insert(0usize) += 1;
            continue;
        };
        let (dst, edge_kind) = match &hit.relation.target {
            RelationTarget::External(crate_name)
                if hit.relation.resolution == RelationResolution::External =>
            {
                let name = crate_name.as_str().to_string();
                let index = if let Some(&index) = external_nodes.get(&name) {
                    index
                } else {
                    let index = nodes.len();
                    nodes.push(TypeNode_ {
                        full_path_: name.clone(),
                        name_: name.clone(),
                        kind_: DeclKind::Module,
                        external_: true,
                        layer_: None,
                        domain_: None,
                        ability_: None,
                        x_: 0.0,
                        y_: 0.0,
                    });
                    external_nodes.insert(name, index);
                    index
                };
                (index, RelationKind::ExternalDepends)
            }
            RelationTarget::External(_) => {
                stats.skipped_unresolved_target_ += 1;
                continue;
            }
            RelationTarget::Symbol(_) => {
                let Some(target) = hit.target.as_ref() else {
                    stats.skipped_unresolved_target_ += 1;
                    continue;
                };
                let Some(dst) = owner_of_(target, &type_paths, &type_names) else {
                    stats.skipped_target_owner_ += 1;
                    *stats
                        .target_skip_kinds_
                        .entry(format!("{:?}", target.id.kind))
                        .or_insert(0usize) += 1;
                    continue;
                };
                (dst, hit.relation.kind)
            }
        };
        if edge_kind == RelationKind::ExternalDepends {
            let key = (
                src,
                dst,
                hit.relation.span.file.as_str().to_string(),
                hit.relation.span.range.start,
                hit.relation.span.range.end,
            );
            if !seen_external_hits.insert(key) {
                continue;
            }
        }
        if src == dst {
            stats.self_edges_ += 1;
        }
        let entry = edge_counts
            .entry((src, dst, edge_kind))
            .or_insert_with(|| (0u64, String::new(), 0u32));
        if entry.0 == 0u64 {
            entry.1 = hit.relation.span.file.as_str().to_string();
            entry.2 = hit.relation.span.start.line;
        }
        entry.0 += 1u64;
    }
    stats.external_nodes_ = external_nodes.len();
    let edges: Vec<EdgeData_> = edge_counts
        .into_iter()
        .map(|((src, dst, kind), (count, file, line))| EdgeData_ {
            src_: src,
            dst_: dst,
            kind_: kind,
            count_: count,
            sample_file_: file,
            sample_line_: line,
            sample_column_: 1u32,
        })
        .collect();
    stats.edges_aggregated_ = edges.len();
    for edge in &edges {
        stats.mapped_relations_ += edge.count_;
        let src_layer = nodes[edge.src_].layer_.as_deref();
        let dst_layer = nodes[edge.dst_].layer_.as_deref();
        match (src_layer, dst_layer) {
            (Some(left), Some(right)) if left == right => stats.layer_internal_ += edge.count_,
            (Some(_), Some(_)) => stats.layer_cross_ += edge.count_,
            _ => stats.layer_unknown_ += edge.count_,
        }
        let src_domain = nodes[edge.src_].domain_.as_deref();
        let dst_domain = nodes[edge.dst_].domain_.as_deref();
        match (src_domain, dst_domain) {
            (Some(left), Some(right)) if left == right => stats.domain_internal_ += edge.count_,
            (Some(_), Some(_)) => stats.domain_cross_ += edge.count_,
            _ => stats.domain_unknown_ += edge.count_,
        }
    }
    (nodes, edges, stats)
}

/// 递归给 BFS 树节点分配角度区间。
fn assign_angles_(
    node_: usize,
    start_: f64,
    end_: f64,
    children_: &[Vec<usize>],
    subtree_: &[usize],
    angles_: &mut [f64],
) {
    angles_[node_] = (start_ + end_) / 2.0;
    let children = &children_[node_];
    if children.is_empty() {
        return;
    }
    let total: usize = children.iter().map(|child| subtree_[*child]).sum();
    let mut cursor = start_;
    for child in children {
        let span = if total == 0 {
            0.0
        } else {
            (end_ - start_) * subtree_[*child] as f64 / total as f64
        };
        assign_angles_(*child, cursor, cursor + span, children_, subtree_, angles_);
        cursor += span;
    }
}

/// 计算径向树布局：根/组件角区间、深度、半径与节点位置。
fn layout_radial_(nodes_: &[TypeNode_], edges_: &[EdgeData_], stats_: &mut GraphStats_) -> Layout_ {
    let n = nodes_.len();
    let mut adjacency: Vec<Vec<usize>> = vec![Vec::new(); n];
    for edge in edges_ {
        if edge.src_ != edge.dst_ {
            adjacency[edge.src_].push(edge.dst_);
            adjacency[edge.dst_].push(edge.src_);
        }
    }
    for list in &mut adjacency {
        list.sort_unstable();
        list.dedup();
    }
    let mut components: Vec<Vec<usize>> = Vec::new();
    let mut comp_id = vec![usize::MAX; n];
    for start in 0..n {
        if comp_id[start] != usize::MAX {
            continue;
        }
        let id = components.len();
        let mut stack = vec![start];
        comp_id[start] = id;
        let mut component = Vec::new();
        while let Some(node) = stack.pop() {
            component.push(node);
            for &next in &adjacency[node] {
                if comp_id[next] == usize::MAX {
                    comp_id[next] = id;
                    stack.push(next);
                }
            }
        }
        component.sort_unstable();
        components.push(component);
    }
    stats_.components_ = components.len();
    stats_.isolated_nodes_ = (0..n).filter(|&node| adjacency[node].is_empty()).count();
    let isolated: Vec<usize> = (0..n).filter(|&node| adjacency[node].is_empty()).collect();
    let is_isolated: Vec<bool> = {
        let mut flags = vec![false; n];
        for &node in &isolated {
            flags[node] = true;
        }
        flags
    };
    let mut components: Vec<Vec<usize>> = components
        .into_iter()
        .filter(|component| !is_isolated[component[0]])
        .collect();
    components.sort_by(|left, right| {
        right
            .len()
            .cmp(&left.len())
            .then_with(|| nodes_[left[0]].full_path_.cmp(&nodes_[right[0]].full_path_))
    });
    let virtual_root = components.len() > 1;
    let root_offset = usize::from(virtual_root);
    let count_components = components.len().max(1);
    let gap = if components.len() > 1 {
        4.0_f64
    } else {
        0.0_f64
    };
    let usable = (360.0 - gap * count_components as f64).max(1.0);
    let total_weight: f64 = components
        .iter()
        .map(|component| component.len().max(1) as f64)
        .sum();
    let mut cursor = -90.0_f64;
    let mut parent = vec![usize::MAX; n];
    let mut depth = vec![0usize; n];
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut component_roots = Vec::new();
    let mut angles = vec![0.0_f64; n];
    let mut max_depth = 0usize;
    for component in &components {
        let root = *component
            .iter()
            .max_by(|left, right| {
                adjacency[**left]
                    .len()
                    .cmp(&adjacency[**right].len())
                    .then_with(|| nodes_[**right].full_path_.cmp(&nodes_[**left].full_path_))
            })
            .expect("component is nonempty");
        component_roots.push(root);
        let span = usable * component.len().max(1) as f64 / total_weight;
        let start = cursor;
        let end = cursor + span;
        cursor = end + gap;
        // BFS tree for this component.
        let mut queue = VecDeque::new();
        let mut seen = HashSet::new();
        queue.push_back(root);
        seen.insert(root);
        let mut order = Vec::new();
        while let Some(node) = queue.pop_front() {
            order.push(node);
            for &next in &adjacency[node] {
                if seen.insert(next) {
                    parent[next] = node;
                    depth[next] = depth[node] + 1;
                    children[node].push(next);
                    queue.push_back(next);
                }
            }
        }
        for list in &mut children {
            list.clear();
        }
        // Rebuild children for this component in BFS order to keep deterministic order.
        for &node in &order {
            if node != root {
                children[parent[node]].push(node);
            }
        }
        let mut subtree = vec![0usize; n];
        for &node in order.iter().rev() {
            subtree[node] = 1 + children[node]
                .iter()
                .map(|child| subtree[*child])
                .sum::<usize>();
        }
        assign_angles_(root, start, end, &children, &subtree, &mut angles);
        for &node in &order {
            depth[node] += root_offset;
            max_depth = max_depth.max(depth[node]);
        }
    }
    // Reset children/parent arrays for nodes in later components? BFS above cleared children for all,
    // which would wipe previous components; recompute tree is not needed after angles/subtree.
    let mut counts = vec![0usize; max_depth + 1];
    for &node in &depth {
        counts[node] += 1;
    }
    let mut radii = vec![0.0_f64; max_depth + 1];
    let mut previous = 0.0_f64;
    for (level, count) in counts.iter().enumerate().skip(1) {
        let needed = *count as f64 * 40.0 / (2.0 * PI) + 60.0;
        let radius = (previous + 145.0).max(needed).max(120.0);
        radii[level] = radius;
        previous = radius;
    }
    let mut positions: Vec<(f64, f64)> = (0..n).map(|_| (0.0, 0.0)).collect();
    for node in 0..n {
        if !is_isolated[node] {
            let radius = radii[depth[node]];
            let angle = angles[node].to_radians();
            positions[node] = (radius * angle.cos(), radius * angle.sin());
        }
    }
    let isolated_radius = if isolated.is_empty() {
        0.0
    } else {
        let needed = isolated.len() as f64 * 48.0 / (2.0 * PI) + 70.0;
        if components.is_empty() {
            needed.max(140.0)
        } else {
            previous + 150.0
        }
    };
    if !isolated.is_empty() {
        for (index, &node) in isolated.iter().enumerate() {
            let angle = -PI / 2.0 + 2.0 * PI * index as f64 / isolated.len() as f64;
            positions[node] = (isolated_radius * angle.cos(), isolated_radius * angle.sin());
        }
    }
    let max_radius = previous.max(isolated_radius);
    stats_.layout_root_ = virtual_root;
    stats_.max_depth_ = max_depth;
    Layout_ {
        positions_: positions,
        virtual_root_: virtual_root,
        component_roots_: component_roots,
        max_radius_: max_radius,
    }
}

/// XML 文本转义。
fn xml_escape_(text_: &str) -> String {
    text_
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// 关系类型对应的 CSS 类名、显示名与颜色。
fn relation_style_(kind_: RelationKind) -> (&'static str, &'static str, &'static str) {
    match kind_ {
        RelationKind::Calls => ("calls", "函数调用 Calls", "#dc2626"),
        RelationKind::TypeRef => ("type_ref", "类型引用 TypeRef", "#2563eb"),
        RelationKind::Uses => ("uses", "使用/路径 Uses", "#16a34a"),
        RelationKind::Impl => ("impl", "实现 Impl", "#7c3aed"),
        RelationKind::Contains => ("contains", "包含 Contains", "#64748b"),
        RelationKind::Depends => ("depends", "依赖 Depends", "#0891b2"),
        RelationKind::TypeContains => ("type_contains", "类型包含 TypeContains", "#0ea5e9"),
        RelationKind::SignatureDepends => {
            ("signature_depends", "签名依赖 SignatureDepends", "#f97316")
        }
        RelationKind::TypeDepends => ("type_depends", "类型依赖 TypeDepends", "#e11d48"),
        RelationKind::ExternalDepends => {
            ("external_depends", "外部依赖 ExternalDepends", "#475569")
        }
    }
}

/// 类型种类对应的颜色与显示名。
fn kind_style_(kind_: DeclKind) -> (&'static str, &'static str) {
    match kind_ {
        DeclKind::Struct => ("struct", "#3b82f6"),
        DeclKind::Enum => ("enum", "#f59e0b"),
        DeclKind::Union => ("union", "#64748b"),
        DeclKind::Trait => ("trait", "#8b5cf6"),
        DeclKind::TypeAlias => ("type_alias", "#10b981"),
        _ => ("other", "#94a3b8"),
    }
}

/// 节点颜色调色板（layer/domain 着色时使用）。
const PALETTE_: [&str; 20] = [
    "#2563eb", "#dc2626", "#16a34a", "#9333ea", "#ea580c", "#0891b2", "#db2777", "#65a30d",
    "#7c3aed", "#0d9488", "#ca8a04", "#4f46e5", "#be123c", "#15803d", "#c026d3", "#0369a1",
    "#b45309", "#4338ca", "#0f766e", "#9f1239",
];

/// 找出仓库根目录，以便默认定位 `.cqb/cqb_svr.http.uds`。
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

/// 解析命令行选项。
fn parse_options_() -> std::result::Result<Options_, String> {
    let mut socket = find_repo_root_().join(".cqb/cqb_svr.http.uds");
    let mut output = PathBuf::from("type-graph.svg");
    let mut color_by = ColorBy_::Kind;
    let mut report = None;
    let mut format = ReportFormat_::Json;
    let mut cluster = ClusterBy_::Scc;
    let mut contract = None;
    let mut args = std::env::args().skip(1usize);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--socket" => {
                socket = PathBuf::from(args.next().ok_or_else(|| "--socket 缺少数值".to_string())?);
            }
            "--output" => {
                output = PathBuf::from(args.next().ok_or_else(|| "--output 缺少数值".to_string())?);
            }
            "--color-by" => {
                color_by = match args.next().as_deref() {
                    Some("kind") => ColorBy_::Kind,
                    Some("layer") => ColorBy_::Layer,
                    Some("domain") => ColorBy_::Domain,
                    other => {
                        return Err(format!(
                            "--color-by 只支持 kind|layer|domain，收到 {other:?}"
                        ));
                    }
                };
            }
            "--report" => {
                report = Some(PathBuf::from(
                    args.next().ok_or_else(|| "--report 缺少数值".to_string())?,
                ));
            }
            "--format" => {
                format = match args.next().as_deref() {
                    Some("json") => ReportFormat_::Json,
                    Some("sarif") => ReportFormat_::Sarif,
                    other => {
                        return Err(format!("--format 只支持 json|sarif，收到 {other:?}"));
                    }
                };
            }
            "--cluster" => {
                cluster = match args.next().as_deref() {
                    Some("scc") => ClusterBy_::Scc,
                    Some("component") => ClusterBy_::Component,
                    other => {
                        return Err(format!(
                            "--cluster 只支持 scc|component，收到 {other:?}"
                        ));
                    }
                };
            }
            "--contract" => {
                contract = Some(PathBuf::from(
                    args.next()
                        .ok_or_else(|| "--contract 缺少数值".to_string())?,
                ));
            }
            "--help" | "-h" => {
                return Err(
                    "用法: cqb_graph [--socket <uds>] [--output <svg>] [--color-by kind|layer|domain] [--report <path>] [--format json|sarif] [--cluster scc|component] [--contract <json>]"
                        .into(),
                );
            }
            other => return Err(format!("未知参数：{other}")),
        }
    }
    Ok(Options_ {
        socket_: socket,
        output_: output,
        color_by_: color_by,
        report_: report,
        format_: format,
        cluster_: cluster,
        contract_: contract,
    })
}

/// 构造图并在代码中渲染 SVG。
fn render_svg_(
    nodes_: &[TypeNode_],
    edges_: &[EdgeData_],
    stats_: &GraphStats_,
    layout_: &Layout_,
    color_by_: ColorBy_,
) -> String {
    let label_margin = 230.0_f64;
    let chart_radius = (layout_.max_radius_ + label_margin).max(320.0);
    let width = (chart_radius * 2.0).max(1050.0);
    let center_x = width / 2.0;

    // Legend rows.
    let mut node_legend: Vec<(String, String)> = Vec::new();
    let mut tag_colors: BTreeMap<String, String> = BTreeMap::new();
    match color_by_ {
        ColorBy_::Kind => {
            let mut kinds: BTreeSet<&'static str> = BTreeSet::new();
            for node in nodes_ {
                if node.external_ {
                    continue;
                }
                let (kind, color) = kind_style_(node.kind_);
                kinds.insert(kind);
                node_legend.push((kind.to_string(), color.to_string()));
            }
            node_legend.sort_by(|left, right| left.0.cmp(&right.0));
            node_legend.dedup_by(|left, right| left.0 == right.0);
            let _ = kinds;
        }
        ColorBy_::Layer | ColorBy_::Domain => {
            let values: BTreeSet<String> = nodes_
                .iter()
                .filter_map(|node| match color_by_ {
                    ColorBy_::Layer => node.layer_.clone(),
                    ColorBy_::Domain => node.domain_.clone(),
                    ColorBy_::Kind => None,
                })
                .collect();
            for (index, value) in values.into_iter().enumerate() {
                tag_colors.insert(value.clone(), PALETTE_[index % PALETTE_.len()].to_string());
                node_legend.push((value, PALETTE_[index % PALETTE_.len()].to_string()));
            }
        }
    }
    if nodes_.iter().any(|node| node.external_) {
        node_legend.push(("external crate".to_string(), "#334155".to_string()));
    }
    let mut edge_legend: Vec<(String, String)> = Vec::new();
    let mut edge_kinds: BTreeSet<RelationKind> = BTreeSet::new();
    for edge in edges_ {
        edge_kinds.insert(edge.kind_);
    }
    for kind in &edge_kinds {
        let (_, label, color) = relation_style_(*kind);
        edge_legend.push((label.to_string(), color.to_string()));
    }

    // Wrap legend items into rows (max 4 per row).
    let mut legend_rows: Vec<Vec<(String, String)>> = Vec::new();
    for chunk in node_legend.chunks(4) {
        legend_rows.push(chunk.to_vec());
    }
    // Edge legend on one row (4 items max).
    let mut edge_rows = Vec::new();
    for chunk in edge_legend.chunks(4) {
        edge_rows.push(chunk.to_vec());
    }
    let mut legend_line_count = 1usize; // title
    legend_line_count += 1 + legend_rows.len();
    legend_line_count += 1 + edge_rows.len();
    legend_line_count += 3;
    let legend_height = 22.0 + legend_line_count as f64 * 22.0;
    let top_band = legend_height + 28.0;
    let center_y = top_band + chart_radius;
    let height = top_band + chart_radius * 2.0;

    let mut svg = String::new();
    let _ = writeln!(
        svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width:.0}" height="{height:.0}" viewBox="0 0 {width:.0} {height:.0}">"##
    );
    let _ = writeln!(
        svg,
        r##"<style>
  text {{ font-family: ui-sans-serif, system-ui, "Noto Sans CJK SC", sans-serif; }}
  .edge {{ stroke-linecap: round; }}
  .edge:hover {{ stroke-opacity: 1 !important; stroke-width: 2.6 !important; }}
  .node:hover circle {{ stroke: #0f172a; stroke-width: 2.5; }}
  .label {{ font-size: 10px; paint-order: stroke; stroke: #ffffff; stroke-width: 3.5px; stroke-linejoin: round; }}
  .legend {{ font-size: 13px; }}
  .title {{ font-size: 18px; font-weight: 700; }}
</style>"##
    );
    let _ = writeln!(
        svg,
        r##"<rect x="0" y="0" width="{width:.0}" height="{height:.0}" fill="#ffffff"/>"##
    );
    let _ = writeln!(
        svg,
        r##"<text x="{center_x:.1}" y="28" text-anchor="middle" class="title">CQB-rs type relation graph</text>"##
    );

    // Legend background.
    let legend_w = (width - 40.0).min(1100.0);
    let _ = writeln!(
        svg,
        r##"<rect x="20" y="40" width="{legend_w:.1}" height="{legend_height:.1}" rx="8" fill="#f8fafc" stroke="#cbd5e1"/>"##
    );
    let mut ly = 58.0_f64;
    let _ = writeln!(
        svg,
        r##"<text x="32" y="{ly:.1}" class="legend"><tspan font-weight="700">类型节点</tspan>：{n} 个类型 + {x} 个外部 crate（{s} 个符号），{e} 条聚合关系边；{drawn} 条关系已映射</text>"##,
        n = stats_.type_nodes_,
        x = stats_.external_nodes_,
        s = stats_.total_symbols_,
        e = stats_.edges_aggregated_,
        drawn = stats_.relations_fetched_
            - stats_.skipped_source_owner_
            - stats_.skipped_target_owner_
            - stats_.skipped_unresolved_target_,
    );
    ly += 22.0;
    for row in &legend_rows {
        let mut lx = 32.0_f64;
        for (label, color) in row {
            let _ = writeln!(
                svg,
                r##"<circle cx="{lx:.1}" cy="{:.1}" r="5" fill="{color}"/>"##,
                ly - 4.0
            );
            let _ = writeln!(
                svg,
                r##"<text x="{:.1}" y="{ly:.1}" class="legend">{}</text>"##,
                lx + 10.0,
                xml_escape_(label)
            );
            lx += 180.0;
        }
        ly += 22.0;
    }
    for row in &edge_rows {
        let mut lx = 32.0_f64;
        for (label, color) in row {
            let _ = writeln!(
                svg,
                r##"<line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{color}" stroke-width="3"/>"##,
                lx,
                ly - 4.0,
                lx + 16.0,
                ly - 4.0
            );
            let _ = writeln!(
                svg,
                r##"<text x="{:.1}" y="{ly:.1}" class="legend">{}</text>"##,
                lx + 22.0,
                xml_escape_(label)
            );
            lx += 200.0;
        }
        ly += 22.0;
    }
    let _ = writeln!(
        svg,
        r##"<text x="32" y="{ly:.1}" class="legend">跳过：未解析目标 {u}；无类型归属的源 {s}；无类型归属的目标 {t}；自边 {self_e}；布局根 {root}</text>"##,
        u = stats_.skipped_unresolved_target_,
        s = stats_.skipped_source_owner_,
        t = stats_.skipped_target_owner_,
        self_e = stats_.self_edges_,
        root = if layout_.virtual_root_ {
            "ROOT"
        } else {
            "真实类型"
        },
    );
    ly += 22.0;
    let _ = writeln!(
        svg,
        r##"<text x="32" y="{ly:.1}" class="legend">颜色维度：{color_by}；关系边颜色见上；完整路径、标签可在节点 title 中查看</text>"##,
        color_by = match color_by_ {
            ColorBy_::Kind => "声明种类",
            ColorBy_::Layer => "layer 标签",
            ColorBy_::Domain => "domain 标签",
        }
    );

    // Edge arrow markers for present relation kinds.
    let _ = writeln!(svg, "<defs>");
    for kind in &edge_kinds {
        let (class, _, color) = relation_style_(*kind);
        let _ = writeln!(
            svg,
            r##"<marker id="arrow-{class}" markerWidth="7" markerHeight="7" refX="6" refY="3.5" orient="auto"><path d="M0,0 L7,3.5 L0,7 Z" fill="{color}"/></marker>"##
        );
    }
    let _ = writeln!(svg, "</defs>");

    // Node positions in canvas coordinates.
    let mut positions: Vec<(f64, f64)> = Vec::with_capacity(nodes_.len());
    for node in nodes_ {
        positions.push((center_x + node.x_, center_y + node.y_));
    }
    let node_r = 9.0_f64;

    // Virtual ROOT links.
    if layout_.virtual_root_ {
        let _ = writeln!(svg, r##"<g class="layout-root">"##);
        for &root in &layout_.component_roots_ {
            let (x, y) = positions[root];
            let _ = writeln!(
                svg,
                r##"<line x1="{center_x:.1}" y1="{center_y:.1}" x2="{x:.1}" y2="{y:.1}" stroke="#94a3b8" stroke-width="0.7" stroke-dasharray="3 4"><title>layout root connector (not a cidb relation)</title></line>"##
            );
        }
        let _ = writeln!(svg, "</g>");
    }

    // Edges.
    let mut edges_sorted: Vec<&EdgeData_> = edges_.iter().collect();
    edges_sorted.sort_by(|left, right| {
        relation_style_(left.kind_)
            .0
            .cmp(relation_style_(right.kind_).0)
            .then_with(|| left.src_.cmp(&right.src_))
            .then_with(|| left.dst_.cmp(&right.dst_))
    });
    for edge in edges_sorted {
        let (class, _, color) = relation_style_(edge.kind_);
        let (x1, y1) = positions[edge.src_];
        let (x2, y2) = positions[edge.dst_];
        let width = (0.7 + (edge.count_ as f64).ln_1p() * 0.35).min(2.4);
        let title = format!(
            "{} --{}x{}--> {}",
            nodes_[edge.src_].full_path_, class, edge.count_, nodes_[edge.dst_].full_path_
        );
        if edge.src_ == edge.dst_ {
            let r = node_r + 5.0;
            let x_a = x1 + node_r * 0.6;
            let y_a = y1 - node_r * 0.6;
            let x_b = x1 - node_r * 0.6;
            let y_b = y1 - node_r * 0.6;
            let _ = writeln!(
                svg,
                r##"<g class="edge"><title>{}</title><path d="M {x_a:.1} {y_a:.1} C {:.1} {:.1}, {:.1} {:.1}, {x_b:.1} {y_b:.1}" fill="none" stroke="{color}" stroke-width="{width:.2}" stroke-opacity="0.55" marker-end="url(#arrow-{class})"/></g>"##,
                xml_escape_(&title),
                x1 + r * 1.8,
                y1 - r * 2.0,
                x1 - r * 1.8,
                y1 - r * 2.0,
            );
            continue;
        }
        let dx = x2 - x1;
        let dy = y2 - y1;
        let dist = (dx * dx + dy * dy).sqrt();
        if dist < 1.0 {
            continue;
        }
        let ux = dx / dist;
        let uy = dy / dist;
        let sx = x1 + ux * (node_r + 1.0);
        let sy = y1 + uy * (node_r + 1.0);
        let ex = x2 - ux * (node_r + 2.0);
        let ey = y2 - uy * (node_r + 2.0);
        let _ = writeln!(
            svg,
            r##"<g class="edge"><title>{}</title><path d="M {sx:.1} {sy:.1} L {ex:.1} {ey:.1}" fill="none" stroke="{color}" stroke-width="{width:.2}" stroke-opacity="0.55" marker-end="url(#arrow-{class})"/></g>"##,
            xml_escape_(&title)
        );
    }

    // Virtual ROOT node.
    if layout_.virtual_root_ {
        let _ = writeln!(
            svg,
            r##"<g class="node layout-root-node"><title>ROOT：布局根节点，不是 cidb 中的类型/函数符号</title><rect x="{:.1}" y="{:.1}" width="24" height="24" rx="5" fill="#334155" stroke="#0f172a"/><text x="{:.1}" y="{:.1}" text-anchor="middle" font-size="9" fill="#ffffff">ROOT</text></g>"##,
            center_x - 12.0,
            center_y - 12.0,
            center_x,
            center_y + 3.0
        );
    }

    // Type nodes + labels.
    for (index, node) in nodes_.iter().enumerate() {
        let (x, y) = positions[index];
        let fill = if node.external_ {
            "#334155".to_string()
        } else {
            match color_by_ {
                ColorBy_::Kind => kind_style_(node.kind_).1.to_string(),
                ColorBy_::Layer => node
                    .layer_
                    .as_ref()
                    .and_then(|value| tag_colors.get(value))
                    .cloned()
                    .unwrap_or_else(|| "#94a3b8".to_string()),
                ColorBy_::Domain => node
                    .domain_
                    .as_ref()
                    .and_then(|value| tag_colors.get(value))
                    .cloned()
                    .unwrap_or_else(|| "#94a3b8".to_string()),
            }
        };
        let mut label = node.name_.clone();
        if label.chars().count() > 28 {
            label = label.chars().take(27).collect::<String>() + "…";
        }
        let dx = node.x_;
        let dy = node.y_;
        let norm = (dx * dx + dy * dy).sqrt();
        let (lx, ly, anchor) = if norm < 1e-6 {
            (x + node_r + 4.0, y + 3.0, "start")
        } else {
            (
                x + dx / norm * (node_r + 4.0),
                y + dy / norm * (node_r + 4.0) + 3.0,
                if dx >= 0.0 { "start" } else { "end" },
            )
        };
        let mut tags = String::new();
        if let Some(layer) = &node.layer_ {
            let _ = write!(tags, "layer={layer} ");
        }
        if let Some(domain) = &node.domain_ {
            let _ = write!(tags, "domain={domain} ");
        }
        if let Some(ability) = &node.ability_ {
            let _ = write!(tags, "ability={ability} ");
        }
        let title = if node.external_ {
            format!("{}\n外部 crate（遍历终点）", node.full_path_)
        } else {
            format!(
                "{}\nkind={:?}\n{}",
                node.full_path_,
                node.kind_,
                if tags.is_empty() {
                    "（无 arch 标签）"
                } else {
                    tags.trim()
                }
            )
        };
        if node.external_ {
            let _ = writeln!(
                svg,
                r##"<g class="node external-node"><title>{}</title><rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="2" fill="{fill}" stroke="#ffffff" stroke-width="1.2"/><text x="{lx:.1}" y="{ly:.1}" text-anchor="{anchor}" class="label">{}</text></g>"##,
                xml_escape_(&title),
                x - node_r,
                y - node_r,
                node_r * 2.0,
                node_r * 2.0,
                xml_escape_(&label)
            );
            continue;
        }
        let _ = writeln!(
            svg,
            r##"<g class="node"><title>{}</title><circle cx="{x:.1}" cy="{y:.1}" r="{node_r}" fill="{fill}" stroke="#ffffff" stroke-width="1.2"/><text x="{lx:.1}" y="{ly:.1}" text-anchor="{anchor}" class="label">{}</text></g>"##,
            xml_escape_(&title),
            xml_escape_(&label)
        );
    }

    // Root type marker (single-component layout).
    if !layout_.virtual_root_ && !layout_.component_roots_.is_empty() {
        let root = layout_.component_roots_[0];
        if root < positions.len() {
            let (x, y) = positions[root];
            let _ = writeln!(
                svg,
                r##"<circle cx="{x:.1}" cy="{y:.1}" r="{:.1}" fill="none" stroke="#0f172a" stroke-width="1.2" stroke-dasharray="3 3"/>"##,
                node_r + 4.0
            );
        }
    }

    let _ = writeln!(svg, "</svg>");
    svg
}

/// 主流程。
fn run_() -> Result_<()> {
    let options = match parse_options_() {
        Ok(options) => options,
        Err(message) => {
            if message.starts_with("用法:") {
                eprintln!("{message}");
                return Ok(());
            }
            return Err(message.into());
        }
    };
    let client = Client_::new_(options.socket_);
    let symbols = fetch_symbols_(&client)?;
    eprintln!("cqb_graph: symbols={}", symbols.len());
    let relations = fetch_relations_(&client, &symbols)?;
    let (mut nodes, edges, mut stats) = build_graph_(&symbols, &relations);
    let layout = layout_radial_(&nodes, &edges, &mut stats);
    eprintln!(
        "cqb_graph: types={} relations={} edges={} mapped_relations={} skipped=(unresolved={}, source={}, target={}) self={} components={} isolated={} root={} depth={}",
        stats.type_nodes_,
        stats.relations_fetched_,
        stats.edges_aggregated_,
        stats.mapped_relations_,
        stats.skipped_unresolved_target_,
        stats.skipped_source_owner_,
        stats.skipped_target_owner_,
        stats.self_edges_,
        stats.components_,
        stats.isolated_nodes_,
        if layout.virtual_root_ { "ROOT" } else { "type" },
        stats.max_depth_,
    );
    eprintln!(
        "cqb_graph: layer edges internal={} cross={} unknown={}; domain edges internal={} cross={} unknown={}",
        stats.layer_internal_,
        stats.layer_cross_,
        stats.layer_unknown_,
        stats.domain_internal_,
        stats.domain_cross_,
        stats.domain_unknown_,
    );
    eprintln!(
        "cqb_graph: source-owner skip kinds={:?}",
        stats.source_skip_kinds_
    );
    eprintln!(
        "cqb_graph: target-owner skip kinds={:?}",
        stats.target_skip_kinds_
    );
    // Store positions on nodes for potential future diagnostics (not required by renderer,
    // which also consumes layout.positions_).
    for (index, node) in nodes.iter_mut().enumerate() {
        if let Some((x, y)) = layout.positions_.get(index) {
            node.x_ = *x;
            node.y_ = *y;
        }
    }
    let svg = render_svg_(&nodes, &edges, &stats, &layout, options.color_by_);
    if let Some(parent) = options.output_.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    fs::write(&options.output_, svg)?;
    eprintln!("cqb_graph: wrote {}", options.output_.display());
    if let Some(report_path) = &options.report_ {
        let contract = load_contract_(options.contract_.as_ref())?;
        let analysis = analyze_graph_(&nodes, &edges, options.cluster_, &contract);
        let report = if options.format_ == ReportFormat_::Sarif {
            sarif_report_(&analysis.violations_)
        } else {
            let mut report = json!({
                "schema": "cqb-architecture-report/v1",
                "cluster_algorithm": match options.cluster_ {
                    ClusterBy_::Scc => "scc",
                    ClusterBy_::Component => "component",
                },
                "summary": {
                    "symbols": stats.total_symbols_,
                    "type_nodes": stats.type_nodes_,
                    "external_nodes": stats.external_nodes_,
                    "relations_fetched": stats.relations_fetched_,
                    "edges_aggregated": stats.edges_aggregated_,
                    "mapped_relations": stats.mapped_relations_,
                },
                "contract": {
                    "layer_dependencies": contract.layer_dependencies_,
                    "domain_dependencies": contract.domain_dependencies_,
                },
            });
            if let (Some(target), Some(analysis_object)) =
                (report.as_object_mut(), analysis.report_.as_object())
            {
                for (key, value) in analysis_object {
                    target.insert(key.clone(), value.clone());
                }
            }
            report
        };
        if let Some(parent) = report_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        fs::write(report_path, serde_json::to_string_pretty(&report)?)?;
        eprintln!(
            "cqb_graph: wrote report {} (clusters={}, violations={})",
            report_path.display(),
            analysis
                .report_
                .get("clusters")
                .and_then(|value| value.as_array())
                .map(|value| value.len())
                .unwrap_or(0usize),
            analysis.violations_.len()
        );
    }
    Ok(())
}

/// 程序入口。
fn main() -> ExitCode {
    match run_() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("cqb_graph: {error}");
            ExitCode::FAILURE
        }
    }
}

/// 判断关系种类是否参与架构结构分析。
fn is_analysis_kind_(kind_: RelationKind) -> bool {
    matches!(
        kind_,
        RelationKind::TypeContains
            | RelationKind::SignatureDepends
            | RelationKind::TypeDepends
            | RelationKind::Calls
            | RelationKind::TypeRef
            | RelationKind::Uses
            | RelationKind::Impl
    )
}

/// 判断关系种类是否属于签名依赖（用于层方向与垂直流）。
fn is_signature_kind_(kind_: RelationKind) -> bool {
    matches!(
        kind_,
        RelationKind::SignatureDepends | RelationKind::TypeDepends
    )
}

/// 架构契约：显式声明允许的层间/领域间依赖。
#[derive(Clone, Debug)]
struct ArchContract_ {
    /// 层 -> 允许依赖的层集合。
    layer_dependencies_: BTreeMap<String, BTreeSet<String>>,
    /// 领域 -> 允许依赖的领域集合；为空表示不检查领域方向。
    domain_dependencies_: BTreeMap<String, BTreeSet<String>>,
}

/// 契约违规条目。
#[derive(Clone, Debug)]
struct Violation_ {
    rule_id_: String,
    level_: String,
    message_: String,
    source_: Option<String>,
    target_: Option<String>,
    kind_: Option<String>,
    file_: Option<String>,
    line_: Option<u32>,
    column_: Option<u32>,
}

/// 分析结果。
struct Analysis_ {
    report_: Value,
    violations_: Vec<Violation_>,
}

/// 外部 crate 聚合信息（计数、来源类型、关系种类计数）。
type ExternalDepsAgg_ = BTreeMap<String, (u64, BTreeSet<String>, BTreeMap<String, u64>)>;

/// 内置默认契约：dev-notes 中的 8 层依赖方向。
fn default_contract_() -> ArchContract_ {
    let table: [(&str, &[&str]); 8] = [
        ("model_layer", &[]),
        ("acquisition_layer", &["model_layer"]),
        ("semantic_layer", &["model_layer", "acquisition_layer"]),
        ("reporting_layer", &["model_layer", "semantic_layer"]),
        ("persistence_layer", &["model_layer"]),
        ("query_layer", &["model_layer", "persistence_layer"]),
        (
            "service_layer",
            &["model_layer", "persistence_layer", "query_layer"],
        ),
        ("client_layer", &["model_layer", "query_layer"]),
    ];
    let mut layer_dependencies_ = BTreeMap::new();
    for (layer, deps) in table {
        layer_dependencies_.insert(
            layer.to_string(),
            deps.iter().map(|dep| dep.to_string()).collect(),
        );
    }
    ArchContract_ {
        layer_dependencies_,
        domain_dependencies_: BTreeMap::new(),
    }
}

/// 读取契约 JSON 中的依赖映射。
fn contract_map_(
    value_: &Value,
    keys_: &[&str],
    name_: &str,
) -> std::result::Result<BTreeMap<String, BTreeSet<String>>, String> {
    let mut found: Option<&Value> = None;
    for key in keys_ {
        if let Some(value) = value_.get(*key) {
            found = Some(value);
            break;
        }
    }
    let Some(found) = found else {
        return Ok(BTreeMap::new());
    };
    let Some(object) = found.as_object() else {
        return Err(format!("契约字段 {name_} 必须是对象"));
    };
    let mut out = BTreeMap::new();
    for (key, targets) in object {
        let Some(array) = targets.as_array() else {
            return Err(format!("契约字段 {name_}.{key} 必须是字符串数组"));
        };
        let mut set = BTreeSet::new();
        for target in array {
            let Some(target) = target.as_str() else {
                return Err(format!("契约字段 {name_}.{key} 必须是字符串数组"));
            };
            set.insert(target.to_string());
        }
        out.insert(key.clone(), set);
    }
    Ok(out)
}

/// 从 JSON 值构造契约。
fn contract_from_value_(value_: &Value) -> std::result::Result<ArchContract_, String> {
    Ok(ArchContract_ {
        layer_dependencies_: contract_map_(
            value_,
            &["layer_dependencies", "layers"],
            "layer_dependencies",
        )?,
        domain_dependencies_: contract_map_(
            value_,
            &["domain_dependencies", "domains"],
            "domain_dependencies",
        )?,
    })
}

/// 加载契约文件；未指定时使用内置默认契约。
fn load_contract_(
    path_: Option<&PathBuf>,
) -> std::result::Result<ArchContract_, String> {
    let Some(path) = path_ else {
        return Ok(default_contract_());
    };
    let text = fs::read_to_string(path)
        .map_err(|error| format!("读取契约 {} 失败：{error}", path.display()))?;
    let value: Value = serde_json::from_str(&text)
        .map_err(|error| format!("解析契约 {} 失败：{error}", path.display()))?;
    contract_from_value_(&value)
}

/// 第一遍 DFS 后序列。
fn dfs_postorder_(
    node_: usize,
    adjacency_: &[Vec<usize>],
    visited_: &mut [bool],
    order_: &mut Vec<usize>,
) {
    if visited_[node_] {
        return;
    }
    visited_[node_] = true;
    for &next in &adjacency_[node_] {
        dfs_postorder_(next, adjacency_, visited_, order_);
    }
    order_.push(node_);
}

/// 第二遍 DFS 收集一个强连通分量。
fn dfs_reverse_(
    node_: usize,
    reverse_: &[Vec<usize>],
    assigned_: &mut [bool],
    component_: &mut Vec<usize>,
) {
    if assigned_[node_] {
        return;
    }
    assigned_[node_] = true;
    component_.push(node_);
    for &next in &reverse_[node_] {
        dfs_reverse_(next, reverse_, assigned_, component_);
    }
}

/// 计算有向图的强连通分量（Kosaraju）。
fn strongly_connected_(adjacency_: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let n = adjacency_.len();
    let mut reverse = vec![Vec::new(); n];
    for (node, nexts) in adjacency_.iter().enumerate() {
        for &next in nexts {
            reverse[next].push(node);
        }
    }
    let mut visited = vec![false; n];
    let mut order = Vec::new();
    for node in 0..n {
        dfs_postorder_(node, adjacency_, &mut visited, &mut order);
    }
    let mut assigned = vec![false; n];
    let mut components = Vec::new();
    for node in order.into_iter().rev() {
        if assigned[node] {
            continue;
        }
        let mut component = Vec::new();
        dfs_reverse_(node, &reverse, &mut assigned, &mut component);
        component.sort_unstable();
        components.push(component);
    }
    components
}

/// 计算无向连通分量。
fn connected_components_(adjacency_: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let n = adjacency_.len();
    let mut visited = vec![false; n];
    let mut components = Vec::new();
    for start in 0..n {
        if visited[start] {
            continue;
        }
        let mut stack = vec![start];
        visited[start] = true;
        let mut component = Vec::new();
        while let Some(node) = stack.pop() {
            component.push(node);
            for &next in &adjacency_[node] {
                if !visited[next] {
                    visited[next] = true;
                    stack.push(next);
                }
            }
        }
        component.sort_unstable();
        components.push(component);
    }
    components
}

/// 在给定成员集合内按无向边计算连通分量。
fn induced_components_(
    members_: &[usize],
    undirected_: &[Vec<usize>],
    member_flags_: &[bool],
) -> Vec<Vec<usize>> {
    let mut remaining: BTreeSet<usize> = members_.iter().copied().collect();
    let mut components = Vec::new();
    while let Some(&start) = remaining.iter().next() {
        let mut stack = vec![start];
        remaining.remove(&start);
        let mut component = Vec::new();
        while let Some(node) = stack.pop() {
            component.push(node);
            for &next in &undirected_[node] {
                if member_flags_[next] && remaining.remove(&next) {
                    stack.push(next);
                }
            }
        }
        component.sort_unstable();
        components.push(component);
    }
    components
}

/// 边证据 JSON。
fn edge_evidence_(edge_: &EdgeData_, nodes_: &[TypeNode_]) -> Value {
    json!({
        "source": nodes_[edge_.src_].full_path_,
        "target": nodes_[edge_.dst_].full_path_,
        "kind": edge_.kind_.name(),
        "file": edge_.sample_file_,
        "line": edge_.sample_line_,
        "column": edge_.sample_column_,
    })
}

/// 构造标签冲突条目。
fn conflict_value_(
    kind_: &str,
    message_: String,
    types_: Vec<String>,
    layers_: Vec<String>,
    domains_: Vec<String>,
    clusters_: Vec<String>,
    evidence_: Vec<Value>,
) -> Value {
    json!({
        "kind": kind_,
        "message": message_,
        "types": types_,
        "layers": layers_,
        "domains": domains_,
        "clusters": clusters_,
        "evidence": evidence_,
    })
}

/// 枚举层图中的简单路径。
fn dfs_layer_paths_(
    current_: &str,
    adjacency_: &BTreeMap<String, BTreeSet<String>>,
    path_: &mut Vec<String>,
    out_: &mut Vec<Vec<String>>,
) {
    if out_.len() >= 512usize {
        return;
    }
    if path_.len() >= 2usize {
        out_.push(path_.clone());
    }
    if path_.len() >= 32usize {
        return;
    }
    let Some(nexts) = adjacency_.get(current_) else {
        return;
    };
    for next in nexts {
        if path_.iter().any(|item| item == next) {
            continue;
        }
        path_.push(next.clone());
        dfs_layer_paths_(next, adjacency_, path_, out_);
        path_.pop();
        if out_.len() >= 512usize {
            return;
        }
    }
}

/// 执行架构分析并生成 JSON 报告（不含顶层 schema/summary/contract）。
fn analyze_graph_(
    nodes_: &[TypeNode_],
    edges_: &[EdgeData_],
    cluster_by_: ClusterBy_,
    contract_: &ArchContract_,
) -> Analysis_ {
    let project_nodes: Vec<usize> = (0..nodes_.len())
        .filter(|&index| !nodes_[index].external_)
        .collect();
    let dense_count = project_nodes.len();
    let mut dense_of = vec![usize::MAX; nodes_.len()];
    for (dense, &global) in project_nodes.iter().enumerate() {
        dense_of[global] = dense;
    }
    let node_path = |dense: usize| -> String {
        nodes_[project_nodes[dense]].full_path_.clone()
    };
    let mut directed = vec![Vec::new(); dense_count];
    let mut undirected = vec![Vec::new(); dense_count];
    for edge in edges_ {
        if !is_analysis_kind_(edge.kind_) {
            continue;
        }
        let Some(src) = dense_of.get(edge.src_).copied() else {
            continue;
        };
        let Some(dst) = dense_of.get(edge.dst_).copied() else {
            continue;
        };
        if src == usize::MAX || dst == usize::MAX {
            continue;
        }
        directed[src].push(dst);
        undirected[src].push(dst);
        undirected[dst].push(src);
    }
    for list in &mut directed {
        list.sort_unstable();
        list.dedup();
    }
    for list in &mut undirected {
        list.sort_unstable();
        list.dedup();
    }
    let mut sccs = strongly_connected_(&directed);
    sccs.sort_by(|left, right| {
        right
            .len()
            .cmp(&left.len())
            .then_with(|| node_path(left[0]).cmp(&node_path(right[0])))
    });
    let mut clusters = match cluster_by_ {
        ClusterBy_::Scc => sccs.clone(),
        ClusterBy_::Component => connected_components_(&undirected),
    };
    clusters.sort_by(|left, right| node_path(left[0]).cmp(&node_path(right[0])));
    let cluster_ids: Vec<String> = (0..clusters.len())
        .map(|index| format!("cluster-{}", index + 1usize))
        .collect();
    let mut cluster_of = vec![0usize; dense_count];
    for (cluster_index, cluster) in clusters.iter().enumerate() {
        for &member in cluster {
            cluster_of[member] = cluster_index;
        }
    }
    let mut scc_of = vec![0usize; dense_count];
    for (scc_index, scc) in sccs.iter().enumerate() {
        for &member in scc {
            scc_of[member] = scc_index;
        }
    }
    let mut scc_values = Vec::new();
    for (scc_index, scc) in sccs.iter().enumerate() {
        let cyclic = scc.len() > 1usize
            || scc.iter().any(|&member| directed[member].contains(&member));
        scc_values.push(json!({
            "id": format!("scc-{}", scc_index + 1usize),
            "size": scc.len(),
            "cyclic": cyclic,
            "members": scc.iter().map(|&member| node_path(member)).collect::<Vec<_>>(),
        }));
    }

    let mut cluster_values = Vec::new();
    let mut domain_candidates = Vec::new();
    for (cluster_index, cluster) in clusters.iter().enumerate() {
        let members: Vec<String> = cluster.iter().map(|&member| node_path(member)).collect();
        let mut layers = BTreeSet::new();
        let mut domains = BTreeSet::new();
        let mut abilities = BTreeSet::new();
        for &member in cluster {
            let node = &nodes_[project_nodes[member]];
            if let Some(layer) = &node.layer_ {
                layers.insert(layer.clone());
            }
            if let Some(domain) = &node.domain_ {
                domains.insert(domain.clone());
            }
            if let Some(ability) = &node.ability_ {
                abilities.insert(ability.clone());
            }
        }
        let mut internal_edges: BTreeMap<String, u64> = BTreeMap::new();
        for edge in edges_ {
            if !is_analysis_kind_(edge.kind_) {
                continue;
            }
            let Some(src) = dense_of.get(edge.src_).copied() else {
                continue;
            };
            let Some(dst) = dense_of.get(edge.dst_).copied() else {
                continue;
            };
            if src != usize::MAX
                && dst != usize::MAX
                && cluster_of[src] == cluster_index
                && cluster_of[dst] == cluster_index
            {
                *internal_edges.entry(edge.kind_.name().to_string()).or_insert(0u64) +=
                    edge.count_;
            }
        }
        let layers: Vec<String> = layers.into_iter().collect();
        let domains: Vec<String> = domains.into_iter().collect();
        let abilities: Vec<String> = abilities.into_iter().collect();
        cluster_values.push(json!({
            "id": cluster_ids[cluster_index],
            "size": cluster.len(),
            "members": members,
            "layers": layers,
            "domains": domains,
            "abilities": abilities,
            "internal_edges": internal_edges,
        }));
        domain_candidates.push(json!({
            "id": format!("domain-candidate-{}", cluster_index + 1usize),
            "cluster": cluster_ids[cluster_index],
            "size": cluster.len(),
            "members": members,
            "layers": layers,
            "domains": domains,
        }));
    }

    // 类型级稀疏 DSM 与簇级 DSM。
    let mut dsm_edges: BTreeMap<(String, String), BTreeMap<String, u64>> = BTreeMap::new();
    let mut cluster_matrix_counts: BTreeMap<(usize, usize), BTreeMap<String, u64>> =
        BTreeMap::new();
    let mut fan_in = vec![0u64; dense_count];
    let mut fan_out = vec![0u64; dense_count];
    let mut external_out: Vec<BTreeMap<String, u64>> = vec![BTreeMap::new(); dense_count];
    let mut external_dependencies: ExternalDepsAgg_ = BTreeMap::new();
    for edge in edges_ {
        let src_dense = dense_of.get(edge.src_).copied().unwrap_or(usize::MAX);
        let dst_dense = dense_of.get(edge.dst_).copied().unwrap_or(usize::MAX);
        if src_dense != usize::MAX && dst_dense != usize::MAX {
            if !is_analysis_kind_(edge.kind_) {
                continue;
            }
            if src_dense != dst_dense {
                fan_out[src_dense] += edge.count_;
                fan_in[dst_dense] += edge.count_;
            }
            *dsm_edges
                .entry((node_path(src_dense), node_path(dst_dense)))
                .or_default()
                .entry(edge.kind_.name().to_string())
                .or_insert(0u64) += edge.count_;
            *cluster_matrix_counts
                .entry((cluster_of[src_dense], cluster_of[dst_dense]))
                .or_default()
                .entry(edge.kind_.name().to_string())
                .or_insert(0u64) += edge.count_;
        } else if src_dense != usize::MAX
            && dst_dense == usize::MAX
            && !nodes_[edge.src_].external_
            && nodes_[edge.dst_].external_
        {
            let crate_name = nodes_[edge.dst_].name_.clone();
            *external_out[src_dense].entry(crate_name.clone()).or_insert(0u64) +=
                edge.count_;
            let entry = external_dependencies
                .entry(crate_name)
                .or_insert_with(|| (0u64, BTreeSet::new(), BTreeMap::new()));
            entry.0 += edge.count_;
            entry.1.insert(node_path(src_dense));
            *entry
                .2
                .entry(edge.kind_.name().to_string())
                .or_insert(0u64) += edge.count_;
        }
    }
    let project_paths: Vec<String> = (0..dense_count).map(node_path).collect();
    let mut sorted_paths = project_paths.clone();
    sorted_paths.sort();
    let dsm_edge_values: Vec<Value> = dsm_edges
        .into_iter()
        .map(|((source, target), counts)| {
            let total: u64 = counts.values().copied().sum();
            json!({
                "source": source,
                "target": target,
                "total": total,
                "counts": counts,
            })
        })
        .collect();
    let cluster_count = clusters.len();
    let mut matrix = vec![vec![0u64; cluster_count]; cluster_count];
    let mut cluster_edge_values = Vec::new();
    for ((from, to), counts) in &cluster_matrix_counts {
        let total: u64 = counts.values().copied().sum();
        matrix[*from][*to] = total;
        cluster_edge_values.push(json!({
            "source": cluster_ids[*from],
            "target": cluster_ids[*to],
            "total": total,
            "counts": counts,
        }));
    }
    let fan_in_out_values: Vec<Value> = (0..dense_count)
        .map(|dense| {
            let node = &nodes_[project_nodes[dense]];
            json!({
                "type": node.full_path_,
                "layer": node.layer_,
                "domain": node.domain_,
                "ability": node.ability_,
                "fan_in": fan_in[dense],
                "fan_out": fan_out[dense],
                "external_out": external_out[dense],
            })
        })
        .collect();
    let external_dependency_values: Vec<Value> = external_dependencies
        .into_iter()
        .map(|(crate_name, (count, sources, kinds))| {
            json!({
                "crate": crate_name,
                "count": count,
                "sources": sources.into_iter().collect::<Vec<_>>(),
                "kinds": kinds,
            })
        })
        .collect();

    // 层方向与垂直流：基于签名依赖。
    let mut layer_edge_counts: BTreeMap<(String, String), (u64, BTreeMap<String, u64>)> =
        BTreeMap::new();
    let mut layer_transition_samples: BTreeMap<(String, String), Value> = BTreeMap::new();
    let mut layer_direction_conflicts = Vec::new();
    for edge in edges_ {
        if !is_signature_kind_(edge.kind_) {
            continue;
        }
        if nodes_[edge.src_].external_ || nodes_[edge.dst_].external_ {
            continue;
        }
        let src_layer = nodes_[edge.src_].layer_.clone();
        let dst_layer = nodes_[edge.dst_].layer_.clone();
        let (Some(src_layer), Some(dst_layer)) = (src_layer, dst_layer) else {
            continue;
        };
        if src_layer == dst_layer {
            continue;
        }
        let entry = layer_edge_counts
            .entry((src_layer.clone(), dst_layer.clone()))
            .or_insert_with(|| (0u64, BTreeMap::new()));
        entry.0 += edge.count_;
        *entry
            .1
            .entry(edge.kind_.name().to_string())
            .or_insert(0u64) += edge.count_;
        layer_transition_samples
            .entry((src_layer, dst_layer))
            .or_insert_with(|| edge_evidence_(edge, nodes_));
    }
    let layer_direction_edges: Vec<Value> = layer_edge_counts
        .iter()
        .map(|((from, to), (count, kinds))| {
            json!({
                "from": from,
                "to": to,
                "count": count,
                "kinds": kinds,
            })
        })
        .collect();
    let mut inferred_directions = Vec::new();
    let mut seen_pairs: BTreeSet<(String, String)> = BTreeSet::new();
    for (from, to) in layer_edge_counts.keys() {
        let key = if from <= to {
            (from.clone(), to.clone())
        } else {
            (to.clone(), from.clone())
        };
        if !seen_pairs.insert(key.clone()) {
            continue;
        }
        let forward = layer_edge_counts
            .get(&key)
            .map(|entry| entry.0)
            .unwrap_or(0u64);
        let reverse_key = (key.1.clone(), key.0.clone());
        let reverse = layer_edge_counts
            .get(&reverse_key)
            .map(|entry| entry.0)
            .unwrap_or(0u64);
        let (dominant_from, dominant_to, dominant_count, reverse_count) =
            if forward >= reverse {
                (key.0.clone(), key.1.clone(), forward, reverse)
            } else {
                (key.1.clone(), key.0.clone(), reverse, forward)
            };
        inferred_directions.push(json!({
            "from": dominant_from,
            "to": dominant_to,
            "count": dominant_count,
            "reverse": reverse_count,
            "conflict": forward > 0u64 && reverse > 0u64,
        }));
        if forward > 0u64 && reverse > 0u64 {
            let minority = if forward >= reverse {
                reverse_key.clone()
            } else {
                key.clone()
            };
            let mut evidence = Vec::new();
            for edge in edges_ {
                if !is_signature_kind_(edge.kind_) || evidence.len() >= 5usize {
                    continue;
                }
                let layers = (
                    nodes_[edge.src_].layer_.as_deref(),
                    nodes_[edge.dst_].layer_.as_deref(),
                );
                if layers
                    == (
                        Some(minority.0.as_str()),
                        Some(minority.1.as_str()),
                    )
                {
                    evidence.push(edge_evidence_(edge, nodes_));
                }
            }
            layer_direction_conflicts.push(conflict_value_(
                "layer_direction_conflict",
                format!(
                    "层 {} 与 {} 的签名依赖同时存在双向边（{} 与 {}）",
                    key.0, key.1, forward, reverse
                ),
                Vec::new(),
                vec![minority.0.clone(), minority.1.clone()],
                Vec::new(),
                Vec::new(),
                evidence,
            ));
        }
    }
    inferred_directions.sort_by(|left, right| {
        let left_key = (
            left["from"].as_str().unwrap_or("").to_string(),
            left["to"].as_str().unwrap_or("").to_string(),
        );
        let right_key = (
            right["from"].as_str().unwrap_or("").to_string(),
            right["to"].as_str().unwrap_or("").to_string(),
        );
        left_key.cmp(&right_key)
    });
    let mut layer_adjacency: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (from, to) in layer_edge_counts.keys() {
        layer_adjacency
            .entry(from.clone())
            .or_default()
            .insert(to.clone());
        layer_adjacency.entry(to.clone()).or_default();
    }
    let mut layer_paths = Vec::new();
    for start in layer_adjacency.keys() {
        let mut path = vec![start.clone()];
        dfs_layer_paths_(start, &layer_adjacency, &mut path, &mut layer_paths);
        if layer_paths.len() >= 512usize {
            break;
        }
    }
    layer_paths.sort_by(|left, right| {
        right
            .len()
            .cmp(&left.len())
            .then_with(|| left.cmp(right))
    });
    layer_paths.truncate(64usize);
    let flow_weight = |path: &[String]| -> u64 {
        path.windows(2usize)
            .map(|pair| {
                layer_edge_counts
                    .get(&(pair[0].clone(), pair[1].clone()))
                    .map(|entry| entry.0)
                    .unwrap_or(0u64)
            })
            .min()
            .unwrap_or(0u64)
    };
    let mut vertical_flows = Vec::new();
    let mut ability_candidates = Vec::new();
    for (index, path) in layer_paths.iter().enumerate() {
        let weight = flow_weight(path);
        let steps: Vec<Value> = path
            .windows(2usize)
            .map(|pair| {
                let key = (pair[0].clone(), pair[1].clone());
                let count = layer_edge_counts
                    .get(&key)
                    .map(|entry| entry.0)
                    .unwrap_or(0u64);
                let sample = layer_transition_samples
                    .get(&key)
                    .cloned()
                    .unwrap_or(Value::Null);
                json!({
                    "from_layer": pair[0],
                    "to_layer": pair[1],
                    "count": count,
                    "evidence": sample,
                })
            })
            .collect();
        let flow = json!({
            "id": format!("flow-{}", index + 1usize),
            "layers": path,
            "length": path.len().saturating_sub(1usize),
            "weight": weight,
            "steps": steps,
        });
        if index < 32usize {
            ability_candidates.push(json!({
                "id": format!("ability-{}", index + 1usize),
                "layers": path,
                "length": path.len().saturating_sub(1usize),
                "weight": weight,
            }));
        }
        vertical_flows.push(flow);
    }

    // 标签一致性证据（只读标签，不覆盖人工标签）。
    let mut label_conflicts: Vec<Value> = Vec::new();
    let mut domain_groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut layer_groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut ability_groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for dense in 0..dense_count {
        let node = &nodes_[project_nodes[dense]];
        if let Some(domain) = &node.domain_ {
            domain_groups.entry(domain.clone()).or_default().push(dense);
        }
        if let Some(layer) = &node.layer_ {
            layer_groups.entry(layer.clone()).or_default().push(dense);
        }
        if let Some(ability) = &node.ability_ {
            ability_groups.entry(ability.clone()).or_default().push(dense);
        }
    }
    for (cluster_index, cluster) in clusters.iter().enumerate() {
        if cluster.len() < 2usize {
            continue;
        }
        let mut domains = BTreeSet::new();
        for &member in cluster {
            if let Some(domain) = &nodes_[project_nodes[member]].domain_ {
                domains.insert(domain.clone());
            }
        }
        if domains.len() > 1usize {
            let mut evidence = Vec::new();
            for edge in edges_ {
                if !is_analysis_kind_(edge.kind_) || evidence.len() >= 5usize {
                    continue;
                }
                let Some(src) = dense_of.get(edge.src_).copied() else {
                    continue;
                };
                let Some(dst) = dense_of.get(edge.dst_).copied() else {
                    continue;
                };
                if src != usize::MAX
                    && dst != usize::MAX
                    && cluster_of[src] == cluster_index
                    && cluster_of[dst] == cluster_index
                    && nodes_[project_nodes[src]].domain_ != nodes_[project_nodes[dst]].domain_
                {
                    evidence.push(edge_evidence_(edge, nodes_));
                }
            }
            label_conflicts.push(conflict_value_(
                "cluster_mixes_domains",
                format!(
                    "簇 {} 混合了多个声明 domain",
                    cluster_ids[cluster_index]
                ),
                cluster.iter().map(|&member| node_path(member)).collect(),
                Vec::new(),
                domains.into_iter().collect(),
                vec![cluster_ids[cluster_index].clone()],
                evidence,
            ));
        }
    }
    let mut layer_conflict_evidence: BTreeMap<(String, String), Vec<Value>> = BTreeMap::new();
    for (scc_index, scc) in sccs.iter().enumerate() {
        if scc.len() < 2usize {
            continue;
        }
        let mut layers = BTreeSet::new();
        let mut domains = BTreeSet::new();
        for &member in scc {
            let node = &nodes_[project_nodes[member]];
            if let Some(layer) = &node.layer_ {
                layers.insert(layer.clone());
            }
            if let Some(domain) = &node.domain_ {
                domains.insert(domain.clone());
            }
        }
        if layers.len() > 1usize {
            let scc_id = format!("scc-{}", scc_index + 1usize);
            let mut evidence = Vec::new();
            for edge in edges_ {
                if !is_analysis_kind_(edge.kind_) || evidence.len() >= 5usize {
                    continue;
                }
                let Some(src) = dense_of.get(edge.src_).copied() else {
                    continue;
                };
                let Some(dst) = dense_of.get(edge.dst_).copied() else {
                    continue;
                };
                if src != usize::MAX
                    && dst != usize::MAX
                    && scc_of[src] == scc_index
                    && scc_of[dst] == scc_index
                    && nodes_[project_nodes[src]].layer_ != nodes_[project_nodes[dst]].layer_
                {
                    evidence.push(edge_evidence_(edge, nodes_));
                }
            }
            let layers_vec: Vec<String> = layers.iter().cloned().collect();
            for first in layers.iter() {
                for second in layers.iter() {
                    if first != second {
                        let entry = layer_conflict_evidence
                            .entry((first.clone(), second.clone()))
                            .or_default();
                        if entry.len() < 5usize {
                            entry.extend(evidence.iter().take(5usize).cloned());
                        }
                    }
                }
            }
            label_conflicts.push(conflict_value_(
                "cycle_crosses_layers",
                format!("强连通分量 {scc_id} 跨越多个 layer"),
                scc.iter().map(|&member| node_path(member)).collect(),
                layers_vec,
                Vec::new(),
                vec![scc_id],
                evidence,
            ));
        }
        if domains.len() > 1usize {
            let scc_id = format!("scc-{}", scc_index + 1usize);
            label_conflicts.push(conflict_value_(
                "cycle_mixes_domains",
                format!("强连通分量 {scc_id} 混合了多个声明 domain"),
                scc.iter().map(|&member| node_path(member)).collect(),
                Vec::new(),
                domains.into_iter().collect(),
                vec![scc_id],
                Vec::new(),
            ));
        }
    }
    for (domain, members) in &domain_groups {
        let clusters_for_domain: BTreeSet<String> = members
            .iter()
            .map(|&member| cluster_ids[cluster_of[member]].clone())
            .collect();
        if clusters_for_domain.len() > 1usize {
            label_conflicts.push(conflict_value_(
                "domain_split_across_clusters",
                format!("domain {domain} 的成员分布在多个簇中"),
                members.iter().map(|&member| node_path(member)).collect(),
                Vec::new(),
                vec![domain.clone()],
                clusters_for_domain.into_iter().collect(),
                Vec::new(),
            ));
        }
        if members.len() >= 2usize {
            let mut flags = vec![false; dense_count];
            for &member in members {
                flags[member] = true;
            }
            let components = induced_components_(members, &undirected, &flags);
            if components.len() > 1usize {
                label_conflicts.push(conflict_value_(
                    "domain_disconnected",
                    format!("domain {domain} 的成员在关系图中不连通"),
                    members.iter().map(|&member| node_path(member)).collect(),
                    Vec::new(),
                    vec![domain.clone()],
                    components
                        .iter()
                        .map(|component| {
                            format!(
                                "component({})",
                                component
                                    .iter()
                                    .map(|&member| node_path(member))
                                    .collect::<Vec<_>>()
                                    .join(",")
                            )
                        })
                        .collect(),
                    Vec::new(),
                ));
            }
        }
    }
    for (ability, members) in &ability_groups {
        if members.len() < 2usize {
            continue;
        }
        let mut flags = vec![false; dense_count];
        for &member in members {
            flags[member] = true;
        }
        let components = induced_components_(members, &undirected, &flags);
        if components.len() > 1usize {
            label_conflicts.push(conflict_value_(
                "ability_disconnected",
                format!("ability {ability} 的成员在关系图中不连通"),
                members.iter().map(|&member| node_path(member)).collect(),
                Vec::new(),
                Vec::new(),
                components
                    .iter()
                    .map(|component| {
                        format!(
                            "component({})",
                            component
                                .iter()
                                .map(|&member| node_path(member))
                                .collect::<Vec<_>>()
                                .join(",")
                        )
                    })
                    .collect(),
                Vec::new(),
            ));
        }
    }
    for (layer_from, layer_to) in layer_conflict_evidence.keys() {
        let evidence = layer_conflict_evidence
            .get(&(layer_from.clone(), layer_to.clone()))
            .cloned()
            .unwrap_or_default();
        if !layer_direction_conflicts.iter().any(|conflict| {
            conflict["kind"].as_str() == Some("layer_direction_conflict")
                && conflict["layers"][0].as_str() == Some(layer_from.as_str())
                && conflict["layers"][1].as_str() == Some(layer_to.as_str())
        }) {
            layer_direction_conflicts.push(conflict_value_(
                "layer_direction_conflict",
                format!(
                    "层 {} 与 {} 在强连通分量中互相依赖",
                    layer_from, layer_to
                ),
                Vec::new(),
                vec![layer_from.clone(), layer_to.clone()],
                Vec::new(),
                Vec::new(),
                evidence,
            ));
        }
    }
    label_conflicts.extend(layer_direction_conflicts);

    // 显式契约检查。
    let mut violations: Vec<Violation_> = Vec::new();
    let mut push_violation_ = |violation: Violation_| {
        violations.push(violation);
    };
    for edge in edges_ {
        if !is_analysis_kind_(edge.kind_) {
            continue;
        }
        if nodes_[edge.src_].external_ || nodes_[edge.dst_].external_ {
            continue;
        }
        let src_layer = nodes_[edge.src_].layer_.as_deref();
        let dst_layer = nodes_[edge.dst_].layer_.as_deref();
        if let (Some(src_layer), Some(dst_layer)) = (src_layer, dst_layer)
            && src_layer != dst_layer
            && contract_.layer_dependencies_.contains_key(src_layer)
            && contract_.layer_dependencies_.contains_key(dst_layer)
            && !contract_
                .layer_dependencies_
                .get(src_layer)
                .is_some_and(|allowed| allowed.contains(dst_layer))
        {
            push_violation_(Violation_ {
                rule_id_: "layer-direction".to_string(),
                level_: "error".to_string(),
                message_: format!(
                    "层依赖违规：{} 不允许依赖 {}（{} --{}--> {}）",
                    src_layer,
                    dst_layer,
                    nodes_[edge.src_].full_path_,
                    edge.kind_.name(),
                    nodes_[edge.dst_].full_path_
                ),
                source_: Some(nodes_[edge.src_].full_path_.clone()),
                target_: Some(nodes_[edge.dst_].full_path_.clone()),
                kind_: Some(edge.kind_.name().to_string()),
                file_: Some(edge.sample_file_.clone()),
                line_: Some(edge.sample_line_),
                column_: Some(edge.sample_column_),
            });
        }
        if !contract_.domain_dependencies_.is_empty() {
            let src_domain = nodes_[edge.src_].domain_.as_deref();
            let dst_domain = nodes_[edge.dst_].domain_.as_deref();
            if let (Some(src_domain), Some(dst_domain)) = (src_domain, dst_domain)
                && src_domain != dst_domain
                && contract_.domain_dependencies_.contains_key(src_domain)
                && !contract_
                    .domain_dependencies_
                    .get(src_domain)
                    .is_some_and(|allowed| allowed.contains(dst_domain))
            {
                push_violation_(Violation_ {
                    rule_id_: "domain-direction".to_string(),
                    level_: "error".to_string(),
                    message_: format!(
                        "领域依赖违规：{} 不允许依赖 {}（{} --{}--> {}）",
                        src_domain,
                        dst_domain,
                        nodes_[edge.src_].full_path_,
                        edge.kind_.name(),
                        nodes_[edge.dst_].full_path_
                    ),
                    source_: Some(nodes_[edge.src_].full_path_.clone()),
                    target_: Some(nodes_[edge.dst_].full_path_.clone()),
                    kind_: Some(edge.kind_.name().to_string()),
                    file_: Some(edge.sample_file_.clone()),
                    line_: Some(edge.sample_line_),
                    column_: Some(edge.sample_column_),
                });
            }
        }
    }
    // 层依赖图环检测。
    let mut layer_names: BTreeSet<String> = BTreeSet::new();
    let mut layer_edges_all: Vec<(String, String, &EdgeData_)> = Vec::new();
    for edge in edges_ {
        if !is_analysis_kind_(edge.kind_)
            || nodes_[edge.src_].external_
            || nodes_[edge.dst_].external_
        {
            continue;
        }
        let (Some(src_layer), Some(dst_layer)) = (
            nodes_[edge.src_].layer_.clone(),
            nodes_[edge.dst_].layer_.clone(),
        ) else {
            continue;
        };
        if src_layer == dst_layer {
            continue;
        }
        layer_names.insert(src_layer.clone());
        layer_names.insert(dst_layer.clone());
        layer_edges_all.push((src_layer, dst_layer, edge));
    }
    let layer_names: Vec<String> = layer_names.into_iter().collect();
    let layer_index: BTreeMap<String, usize> = layer_names
        .iter()
        .enumerate()
        .map(|(index, name)| (name.clone(), index))
        .collect();
    let mut layer_directed = vec![Vec::new(); layer_names.len()];
    for (src_layer, dst_layer, _) in &layer_edges_all {
        if let (Some(&src), Some(&dst)) =
            (layer_index.get(src_layer), layer_index.get(dst_layer))
        {
            layer_directed[src].push(dst);
        }
    }
    for list in &mut layer_directed {
        list.sort_unstable();
        list.dedup();
    }
    for scc in strongly_connected_(&layer_directed) {
        if scc.len() < 2usize {
            continue;
        }
        let members: Vec<String> = scc
            .iter()
            .map(|&index| layer_names[index].clone())
            .collect();
        let evidence_edge = layer_edges_all
            .iter()
            .find(|(src_layer, dst_layer, _)| {
                members.contains(src_layer) && members.contains(dst_layer)
            })
            .map(|(_, _, edge)| *edge);
        push_violation_(Violation_ {
            rule_id_: "layer-cycle".to_string(),
            level_: "error".to_string(),
            message_: format!("层依赖存在环：{}", members.join(" -> ")),
            source_: None,
            target_: None,
            kind_: None,
            file_: evidence_edge.map(|edge| edge.sample_file_.clone()),
            line_: evidence_edge.map(|edge| edge.sample_line_),
            column_: evidence_edge.map(|edge| edge.sample_column_),
        });
    }
    violations.sort_by(|left, right| {
        left.rule_id_
            .cmp(&right.rule_id_)
            .then_with(|| left.source_.cmp(&right.source_))
            .then_with(|| left.target_.cmp(&right.target_))
            .then_with(|| left.kind_.cmp(&right.kind_))
            .then_with(|| left.file_.cmp(&right.file_))
            .then_with(|| left.line_.cmp(&right.line_))
    });
    let violation_values: Vec<Value> = violations
        .iter()
        .map(|violation| {
            json!({
                "rule": violation.rule_id_,
                "level": violation.level_,
                "message": violation.message_,
                "source": violation.source_,
                "target": violation.target_,
                "kind": violation.kind_,
                "file": violation.file_,
                "line": violation.line_,
                "column": violation.column_,
            })
        })
        .collect();

    let report = json!({
        "clusters": cluster_values,
        "domain_candidates": domain_candidates,
        "sccs": scc_values,
        "dsm": {
            "unit": "type",
            "nodes": sorted_paths,
            "edges": dsm_edge_values,
        },
        "dsm_clusters": {
            "unit": "cluster",
            "nodes": cluster_ids,
            "matrix": matrix,
            "edges": cluster_edge_values,
        },
        "fan_in_out": fan_in_out_values,
        "external_dependencies": external_dependency_values,
        "layer_directions": {
            "edges": layer_direction_edges,
            "inferred": inferred_directions,
        },
        "vertical_flows": vertical_flows,
        "ability_candidates": ability_candidates,
        "label_conflicts": label_conflicts,
        "violations": violation_values,
    });
    Analysis_ {
        report_: report,
        violations_: violations,
    }
}

/// 把契约违规转换为 SARIF 2.1.0 报告。
fn sarif_report_(violations_: &[Violation_]) -> Value {
    let rules = vec![
        json!({
            "id": "layer-direction",
            "name": "LayerDirection",
            "shortDescription": {"text": "依赖边必须遵守契约声明的层依赖方向"},
            "helpUri": "https://github.com/ljsnogard/cqb-rs/issues/1",
        }),
        json!({
            "id": "domain-direction",
            "name": "DomainDirection",
            "shortDescription": {"text": "依赖边必须遵守契约声明的领域依赖方向"},
            "helpUri": "https://github.com/ljsnogard/cqb-rs/issues/1",
        }),
        json!({
            "id": "layer-cycle",
            "name": "LayerCycle",
            "shortDescription": {"text": "层依赖图不得存在环"},
            "helpUri": "https://github.com/ljsnogard/cqb-rs/issues/1",
        }),
    ];
    let results: Vec<Value> = violations_
        .iter()
        .map(|violation| {
            let mut result = json!({
                "ruleId": violation.rule_id_,
                "level": violation.level_,
                "message": {"text": violation.message_},
                "properties": {
                    "source": violation.source_,
                    "target": violation.target_,
                    "kind": violation.kind_,
                },
            });
            if let Some(file) = &violation.file_ {
                let mut region = json!({
                    "startLine": violation.line_.unwrap_or(1u32),
                });
                if let Some(column) = violation.column_ {
                    region["startColumn"] = json!(column);
                }
                result["locations"] = json!([{
                    "physicalLocation": {
                        "artifactLocation": {"uri": file},
                        "region": region,
                    }
                }]);
            }
            result
        })
        .collect();
    json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "cqb_graph",
                    "informationUri": "https://github.com/ljsnogard/cqb-rs",
                    "rules": rules,
                }
            },
            "results": results,
        }],
    })
}

#[cfg(test)]
mod tests_ {
    use super::*;

    /// 测试目标：关系查询值中的引号与反斜杠被正确转义。
    /// Test goal: quotes and backslashes in relation query values are escaped correctly.
    ///
    /// - 手段：构造包含双引号与反斜杠的符号路径并调用 `quote_relation_value_`。
    /// - 判定：返回的字符串以双引号包围，内部特殊字符前均有反斜杠。
    /// - Method: call `quote_relation_value_` with a path containing a quote and backslash.
    /// - Verdict: the result is wrapped in quotes and every special character is
    ///   backslash-escaped.
    #[test]
    fn quote_relation_value_escapes_() {
        assert_eq!(quote_relation_value_("a\\b\"c"), "\"a\\\\b\\\"c\"");
    }

    /// 测试目标：SVG/XML 文本中的五种特殊字符被转义。
    /// Test goal: the five XML special characters are escaped in generated SVG text.
    ///
    /// - 手段：对包含 `& < > " '` 的字符串调用 `xml_escape_`。
    /// - 判定：返回结果包含对应的实体且不残留原始特殊字符。
    /// - Method: call `xml_escape_` on a string containing `& < > " '`.
    /// - Verdict: the result contains escaped entities and no raw special characters.
    #[test]
    fn xml_escape_handles_markup_() {
        assert_eq!(
            xml_escape_("<a & \"b\" 'c'>"),
            "&lt;a &amp; &quot;b&quot; &apos;c&apos;&gt;"
        );
    }

    /// 测试目标：图构建消费新语义关系并创建外部 crate 节点，SVG 包含对应关系颜色与外部节点。
    /// Test goal: graph building consumes new semantic relations and creates external crate
    /// nodes, and the SVG contains the matching relation colors and external nodes.
    ///
    /// - 手段：构造两个项目类型与 TypeContains/TypeDepends/TypeRef->External("std") 关系，
    ///   调用 `build_graph_`、`layout_radial_` 与 `render_svg_`，并检查新关系样式函数。
    /// - 判定：统计有 1 个外部节点、3 个节点；边包含新关系种类与到 std 的 ExternalDepends；
    ///   SVG 含 ExternalDepends 图例、external-node 节点与 std 标签；SignatureDepends 有独立样式。
    /// - Method: build two project types plus TypeContains/TypeDepends/TypeRef->External("std")
    ///   relations, call `build_graph_`, `layout_radial_` and `render_svg_`, and inspect the
    ///   style helper for new kinds.
    /// - Verdict: stats report one external node and three nodes; edges include the new kinds
    ///   and ExternalDepends to std; the SVG contains the ExternalDepends legend, an
    ///   external-node element and the std label; SignatureDepends has its own style.
    #[test]
    fn graph_handles_semantic_and_external_nodes_() {
        let symbol = |name: &str| SymbolSnapshot::<Global> {
            id: cqb_core::indexing::SymbolId {
                file: AbsString::from_str_in("src/lib.rs", Global),
                kind: DeclKind::Struct,
                path: vec![AbsString::from_str_in(name, Global)],
            },
            name: AbsString::from_str_in(name, Global),
            full_path: AbsString::from_str_in(&format!("demo::{name}"), Global),
            crate_name: Some(AbsString::from_str_in("demo", Global)),
            module_path: Vec::new(),
            visibility: cqb_core::indexing::Visibility::Public,
            signature: AbsString::from_str_in(&format!("struct {name}"), Global),
            doc: AbsString::from_str_in("", Global),
            span: cqb_core::indexing::SourceSpan {
                file: AbsString::from_str_in("src/lib.rs", Global),
                range: cqb_core::indexing::TextRange { start: 0, end: 1 },
                start: cqb_core::indexing::SourcePos { line: 1, column: 1 },
                end: cqb_core::indexing::SourcePos { line: 1, column: 2 },
            },
            tags: Vec::new(),
            fingerprint: 1,
        };
        let a = symbol("A");
        let b = symbol("B");
        let hit = |kind: RelationKind, target: RelationTarget<Global>, resolution, line: u32| {
            RelationHit::<Global> {
                relation: cqb_core::indexing::RelationSnapshot {
                    source: a.id.clone(),
                    target,
                    kind,
                    resolution,
                    span: cqb_core::indexing::SourceSpan {
                        file: AbsString::from_str_in("src/lib.rs", Global),
                        range: cqb_core::indexing::TextRange {
                            start: u64::from(line),
                            end: u64::from(line) + 1,
                        },
                        start: cqb_core::indexing::SourcePos { line, column: 1 },
                        end: cqb_core::indexing::SourcePos { line, column: 2 },
                    },
                },
                source: a.clone(),
                target: None,
                revision: None,
            }
        };
        let contains = RelationHit::<Global> {
            target: Some(b.clone()),
            ..hit(
                RelationKind::TypeContains,
                RelationTarget::Symbol(b.id.clone()),
                RelationResolution::Resolved,
                1,
            )
        };
        let depends = RelationHit::<Global> {
            target: Some(b.clone()),
            ..hit(
                RelationKind::TypeDepends,
                RelationTarget::Symbol(b.id.clone()),
                RelationResolution::Resolved,
                2,
            )
        };
        let external = hit(
            RelationKind::TypeRef,
            RelationTarget::External(AbsString::from_str_in("std", Global)),
            RelationResolution::External,
            3,
        );
        let relations = vec![contains, depends, external];
        let (mut nodes, edges, mut stats) =
            build_graph_(&[a.clone(), b.clone()], &relations);
        assert_eq!(stats.type_nodes_, 2usize);
        assert_eq!(stats.external_nodes_, 1usize);
        assert_eq!(nodes.len(), 3usize);
        let external_index = nodes
            .iter()
            .position(|node| node.external_)
            .expect("应创建外部 crate 节点");
        assert_eq!(nodes[external_index].name_, "std");
        assert!(edges.iter().any(|edge| edge.kind_ == RelationKind::TypeContains));
        assert!(edges.iter().any(|edge| edge.kind_ == RelationKind::TypeDepends));
        assert!(edges.iter().any(|edge| {
            edge.kind_ == RelationKind::ExternalDepends && edge.dst_ == external_index
        }));
        let layout = layout_radial_(&nodes, &edges, &mut stats);
        for (index, node) in nodes.iter_mut().enumerate() {
            if let Some((x, y)) = layout.positions_.get(index) {
                node.x_ = *x;
                node.y_ = *y;
            }
        }
        let svg = render_svg_(&nodes, &edges, &stats, &layout, ColorBy_::Kind);
        assert!(svg.contains("外部依赖 ExternalDepends"));
        assert!(svg.contains("external-node"));
        assert!(svg.contains(">std<"));
        assert_eq!(
            relation_style_(RelationKind::SignatureDepends).0,
            "signature_depends"
        );
    }

    /// 测试目标：架构分析夹具输出 domain 簇、DSM、层方向、至少两条垂直流/ability 候选、
    /// 标签冲突与契约违规，并可重复导出 JSON/SARIF。
    /// Test goal: the architecture analysis fixture outputs domain clusters, DSM, layer
    /// directions, at least two vertical-flow/ability candidates, label conflicts and
    /// contract violations, and reproducibly exports JSON/SARIF.
    ///
    /// - 手段：构造 9 个带 layer/domain/ability 标签的类型与签名依赖/类型包含边（含跨层违规与
    ///   双向环），调用 `analyze_graph_`（SCC 与 component 两种聚类）与 `sarif_report_`。
    /// - 判定：clusters/domain_candidates/dsm/fan_in_out/layer_directions 非空；vertical_flows
    ///   与 ability_candidates 至少 2 条且含跨多层流；label_conflicts 覆盖混合 domain、跨层环、
    ///   domain/ability 不连通与层方向冲突；violations 含 layer-direction/layer-cycle/
    ///   domain-direction；SARIF 为 2.1.0 且 result 数与违规数一致；两次分析 JSON 完全相同。
    /// - Method: build nine types with layer/domain/ability tags plus signature-dependency and
    ///   type-containment edges (including a cross-layer violation and a bidirectional cycle),
    ///   then call `analyze_graph_` (SCC and component clustering) and `sarif_report_`.
    /// - Verdict: clusters/domain_candidates/dsm/fan_in_out/layer_directions are nonempty;
    ///   vertical_flows and ability_candidates contain at least two entries including multi-layer
    ///   flows; label_conflicts cover mixed domains, cross-layer cycles, disconnected
    ///   domain/ability and layer-direction conflicts; violations include layer-direction,
    ///   layer-cycle and domain-direction; SARIF is 2.1.0 with one result per violation; two
    ///   analyses produce identical JSON.
    #[test]
    fn architecture_analysis_fixture_() {
        let node = |path: &str, layer: &str, domain: &str, ability: &str| TypeNode_ {
            full_path_: path.to_string(),
            name_: path.rsplit("::").next().unwrap_or(path).to_string(),
            kind_: DeclKind::Struct,
            external_: false,
            layer_: Some(layer.to_string()),
            domain_: Some(domain.to_string()),
            ability_: Some(ability.to_string()),
            x_: 0.0,
            y_: 0.0,
        };
        let nodes = vec![
            node("demo::ClientAuth", "client_layer", "auth", "login"),
            node("demo::QueryAuth", "query_layer", "auth", "login"),
            node("demo::ModelUser", "model_layer", "user", "login"),
            node("demo::ServiceReport", "service_layer", "report", "report"),
            node(
                "demo::PersistenceReport",
                "persistence_layer",
                "report",
                "report",
            ),
            node("demo::ModelReport", "model_layer", "report", "report"),
            node("demo::ModelMisc", "model_layer", "misc1", "misc"),
            node(
                "demo::AcquisitionMisc",
                "acquisition_layer",
                "misc2",
                "misc",
            ),
            node("demo::ReportingUser", "reporting_layer", "user", "report"),
        ];
        let edge = |src: usize, dst: usize, kind: RelationKind, count: u64, line: u32| {
            EdgeData_ {
                src_: src,
                dst_: dst,
                kind_: kind,
                count_: count,
                sample_file_: "src/lib.rs".to_string(),
                sample_line_: line,
                sample_column_: 1u32,
            }
        };
        let edges = vec![
            edge(0, 1, RelationKind::SignatureDepends, 3, 10),
            edge(1, 2, RelationKind::SignatureDepends, 2, 11),
            edge(0, 2, RelationKind::TypeDepends, 1, 12),
            edge(3, 4, RelationKind::SignatureDepends, 2, 13),
            edge(4, 5, RelationKind::SignatureDepends, 4, 14),
            edge(6, 7, RelationKind::TypeContains, 1, 15),
            edge(7, 6, RelationKind::TypeContains, 1, 16),
        ];
        let mut contract = default_contract_();
        for (domain, allowed) in [
            ("auth", vec!["auth", "user"]),
            ("user", vec!["user"]),
            ("report", vec!["report"]),
            ("misc1", vec!["misc1"]),
            ("misc2", vec!["misc2"]),
        ] {
            contract.domain_dependencies_.insert(
                domain.to_string(),
                allowed.into_iter().map(str::to_string).collect(),
            );
        }
        let analysis = analyze_graph_(&nodes, &edges, ClusterBy_::Scc, &contract);
        let report = &analysis.report_;
        assert!(
            !report["clusters"]
                .as_array()
                .expect("clusters 应为数组")
                .is_empty()
        );
        assert!(
            !report["dsm"]["edges"]
                .as_array()
                .expect("dsm.edges 应为数组")
                .is_empty()
        );
        assert!(
            !report["fan_in_out"]
                .as_array()
                .expect("fan_in_out 应为数组")
                .is_empty()
        );
        assert!(
            !report["layer_directions"]["edges"]
                .as_array()
                .expect("layer_directions.edges 应为数组")
                .is_empty()
        );
        let flows = report["vertical_flows"]
            .as_array()
            .expect("vertical_flows 应为数组");
        assert!(flows.len() >= 2usize, "应至少输出两条垂直流");
        assert!(
            flows
                .iter()
                .filter(|flow| flow["length"].as_u64().unwrap_or(0) >= 2u64)
                .count()
                >= 2usize,
            "应至少两条跨越三层的垂直流"
        );
        let abilities = report["ability_candidates"]
            .as_array()
            .expect("ability_candidates 应为数组");
        assert!(abilities.len() >= 2usize, "应至少输出两个 ability 候选");
        let conflicts = report["label_conflicts"]
            .as_array()
            .expect("label_conflicts 应为数组");
        for kind in [
            "cluster_mixes_domains",
            "cycle_crosses_layers",
            "cycle_mixes_domains",
            "domain_disconnected",
            "ability_disconnected",
            "layer_direction_conflict",
        ] {
            assert!(
                conflicts
                    .iter()
                    .any(|conflict| conflict["kind"].as_str() == Some(kind)),
                "标签冲突应包含 {kind}：{}",
                report["label_conflicts"]
            );
        }
        for rule in ["layer-direction", "layer-cycle", "domain-direction"] {
            assert!(
                analysis
                    .violations_
                    .iter()
                    .any(|violation| violation.rule_id_ == rule),
                "契约违规应包含 {rule}"
            );
        }
        let sarif = sarif_report_(&analysis.violations_);
        assert_eq!(sarif["version"], "2.1.0");
        assert_eq!(
            sarif["runs"][0]["results"]
                .as_array()
                .map(|results| results.len())
                .unwrap_or(0usize),
            analysis.violations_.len()
        );
        assert_eq!(
            sarif["runs"][0]["tool"]["driver"]["rules"]
                .as_array()
                .map(|rules| rules.len())
                .unwrap_or(0usize),
            3usize
        );
        let repeat = analyze_graph_(&nodes, &edges, ClusterBy_::Scc, &contract);
        assert_eq!(
            analysis.report_.to_string(),
            repeat.report_.to_string(),
            "分析报告应可复现"
        );
        let component = analyze_graph_(&nodes, &edges, ClusterBy_::Component, &contract);
        assert!(
            !component.report_["clusters"]
                .as_array()
                .expect("component clusters 应为数组")
                .is_empty()
        );
    }
}
