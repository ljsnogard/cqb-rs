//! cidb 的任意度数依赖查询（BFS 最短路径）。

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use abs_str::String as AbsString;
use cqb_core::indexing::{
    DEPS_DEFAULT_MAX_DEPTH, DEPS_MAX_DEPTH, DepsEntry, DepsRequest, DepsResponse,
    RelationDirection, RelationKind, RelationResolution, RelationSnapshot, RelationTarget,
    Snapshot,
};

use crate::{
    error::DbError,
    store::{WorkerState_, encode_symbol_key_},
};

/// `/deps` 邻接节点。
///
/// @ability search
/// @domain query
/// @layer persistence_layer
enum DepsNode_ {
    /// 项目符号（存储键与全路径）。
    Symbol {
        /// 符号存储键。
        key_: String,
        /// 符号全路径。
        label_: String,
    },
    /// 外部 crate 终点。
    External {
        /// crate 根名。
        name_: String,
    },
}

impl DepsNode_ {
    /// 返回遍历去重键。
    fn key_(&self) -> String {
        match self {
            Self::Symbol {
                key_,
                ..
            } => key_.clone(),
            Self::External {
                name_,
            } => format!("\u{1e}external\u{1e}{name_}"),
        }
    }

    /// 返回路径中显示的符号标签。
    fn label_(&self) -> String {
        match self {
            Self::Symbol {
                label_,
                ..
            } => label_.clone(),
            Self::External {
                name_,
            } => name_.clone(),
        }
    }
}

/// `/deps` 邻接边。
///
/// @ability search
/// @domain query
/// @layer persistence_layer
struct DepsEdge_ {
    /// 下一节点。
    target_: DepsNode_,
    /// 关系种类。
    kind_: RelationKind,
    /// 关系解析状态。
    resolution_: RelationResolution,
}

/// 校验并返回最大深度。
fn deps_max_depth_(request_: &DepsRequest) -> Result<u32, DbError> {
    let max_depth = request_.max_depth.unwrap_or(DEPS_DEFAULT_MAX_DEPTH);
    if max_depth == 0u32 || max_depth > DEPS_MAX_DEPTH {
        return Err(DbError::InvalidQuery(format!(
            "max_depth 必须在 1..={DEPS_MAX_DEPTH} 之间，收到 {max_depth}"
        )));
    }
    Ok(max_depth)
}

/// 返回查询使用的关系种类集合。
fn deps_kinds_(request_: &DepsRequest, include_external_: bool) -> Vec<RelationKind> {
    let mut kinds: Vec<RelationKind> = match &request_.kinds {
        Some(kinds) if !kinds.is_empty() => kinds.to_vec(),
        _ => vec![
            RelationKind::TypeContains,
            RelationKind::SignatureDepends,
            RelationKind::TypeDepends,
        ],
    };
    if include_external_ && !kinds.contains(&RelationKind::ExternalDepends) {
        kinds.push(RelationKind::ExternalDepends);
    }
    kinds
}

/// 构建全路径到存储键的索引。
fn deps_full_paths_(snapshot_: &Snapshot) -> BTreeMap<String, String> {
    let mut full_path_by_key: BTreeMap<String, String> = BTreeMap::new();
    for symbol in &snapshot_.symbols {
        full_path_by_key.insert(
            encode_symbol_key_(&symbol.id),
            symbol.full_path.as_str().to_string(),
        );
    }
    full_path_by_key
}

/// 查找依赖查询起点并返回（存储键, 全路径）。
fn deps_start_(snapshot_: &Snapshot, symbol_: &str) -> Result<(String, String), DbError> {
    let start = snapshot_
        .symbols
        .iter()
        .find(|symbol| symbol.full_path.as_str() == symbol_)
        .or_else(|| {
            snapshot_
                .symbols
                .iter()
                .find(|symbol| symbol.name.as_str() == symbol_)
        })
        .ok_or_else(|| DbError::InvalidQuery(format!("找不到依赖查询起点：{symbol_}")))?;
    Ok((
        encode_symbol_key_(&start.id),
        start.full_path.as_str().to_string(),
    ))
}

/// 添加一条出向边。
fn deps_add_outgoing_(
    adjacency_: &mut BTreeMap<String, Vec<DepsEdge_>>,
    relation_: &RelationSnapshot,
    full_path_by_key_: &BTreeMap<String, String>,
    include_external_: bool,
) {
    let source_key = encode_symbol_key_(&relation_.source);
    if !full_path_by_key_.contains_key(&source_key) {
        return;
    }
    match &relation_.target {
        RelationTarget::Symbol(target_id) => {
            let target_key = encode_symbol_key_(target_id);
            let Some(target_path) = full_path_by_key_.get(&target_key) else {
                return;
            };
            adjacency_.entry(source_key).or_default().push(DepsEdge_ {
                target_: DepsNode_::Symbol {
                    key_: target_key,
                    label_: target_path.clone(),
                },
                kind_: relation_.kind,
                resolution_: relation_.resolution,
            });
        }
        RelationTarget::External(name) => {
            if !include_external_ || relation_.resolution != RelationResolution::External {
                return;
            }
            adjacency_.entry(source_key).or_default().push(DepsEdge_ {
                target_: DepsNode_::External {
                    name_: name.as_str().to_string(),
                },
                kind_: relation_.kind,
                resolution_: relation_.resolution,
            });
        }
    }
}

/// 添加一条入向边。
fn deps_add_incoming_(
    adjacency_: &mut BTreeMap<String, Vec<DepsEdge_>>,
    relation_: &RelationSnapshot,
    full_path_by_key_: &BTreeMap<String, String>,
) {
    let RelationTarget::Symbol(target_id) = &relation_.target else {
        return;
    };
    let target_key = encode_symbol_key_(target_id);
    if !full_path_by_key_.contains_key(&target_key) {
        return;
    }
    let source_key = encode_symbol_key_(&relation_.source);
    let Some(source_path) = full_path_by_key_.get(&source_key) else {
        return;
    };
    adjacency_.entry(target_key).or_default().push(DepsEdge_ {
        target_: DepsNode_::Symbol {
            key_: source_key,
            label_: source_path.clone(),
        },
        kind_: relation_.kind,
        resolution_: relation_.resolution,
    });
}

/// 构建依赖邻接表并按标签、关系种类、键排序。
fn deps_adjacency_(
    snapshot_: &Snapshot,
    kinds_: &[RelationKind],
    direction_: RelationDirection,
    include_external_: bool,
) -> BTreeMap<String, Vec<DepsEdge_>> {
    let full_path_by_key = deps_full_paths_(snapshot_);
    let mut adjacency: BTreeMap<String, Vec<DepsEdge_>> = BTreeMap::new();
    for relation in &snapshot_.relations {
        if !kinds_.contains(&relation.kind)
            || relation.resolution == RelationResolution::Unresolved
        {
            continue;
        }
        match direction_ {
            RelationDirection::Outgoing => {
                deps_add_outgoing_(&mut adjacency, relation, &full_path_by_key, include_external_);
            }
            RelationDirection::Incoming => {
                deps_add_incoming_(&mut adjacency, relation, &full_path_by_key);
            }
        }
    }
    for edges in adjacency.values_mut() {
        edges.sort_by(|left, right| {
            left.target_
                .label_()
                .cmp(&right.target_.label_())
                .then_with(|| left.kind_.name().cmp(right.kind_.name()))
                .then_with(|| right.target_.key_().cmp(&left.target_.key_()))
        });
    }
    adjacency
}

/// BFS 枚举依赖节点与最短路径。
fn deps_bfs_(
    adjacency_: &BTreeMap<String, Vec<DepsEdge_>>,
    start_key_: String,
    start_label_: String,
    max_depth_: u32,
) -> Vec<DepsEntry> {
    let mut visited: BTreeSet<String> = BTreeSet::new();
    visited.insert(start_key_.clone());
    let mut queue: VecDeque<(String, u32, Vec<String>)> = VecDeque::new();
    queue.push_back((start_key_, 0u32, vec![start_label_]));
    let mut entries: Vec<DepsEntry> = Vec::new();
    while let Some((node_key, depth, path)) = queue.pop_front() {
        if depth >= max_depth_ {
            continue;
        }
        let Some(edges) = adjacency_.get(&node_key) else {
            continue;
        };
        for edge in edges {
            let next_key = edge.target_.key_();
            if !visited.insert(next_key.clone()) {
                continue;
            }
            let next_label = edge.target_.label_();
            let next_depth = depth + 1u32;
            let mut next_path = path.clone();
            next_path.push(next_label.clone());
            entries.push(DepsEntry {
                symbol: AbsString::from_str_in(&next_label, std::alloc::Global),
                degree: next_depth,
                path: next_path
                    .iter()
                    .map(|part| AbsString::from_str_in(part, std::alloc::Global))
                    .collect(),
                kind: edge.kind_,
                resolution: edge.resolution_,
            });
            if matches!(edge.target_, DepsNode_::Symbol { .. }) {
                queue.push_back((next_key, next_depth, next_path));
            }
        }
    }
    entries
}

/// 按度数、符号名与路径排序依赖结果。
fn deps_sort_(entries_: &mut [DepsEntry]) {
    entries_.sort_by(|left, right| {
        left.degree
            .cmp(&right.degree)
            .then_with(|| left.symbol.as_str().cmp(right.symbol.as_str()))
            .then_with(|| {
                let left_path: Vec<&str> =
                    left.path.iter().map(|part| part.as_str()).collect();
                let right_path: Vec<&str> =
                    right.path.iter().map(|part| part.as_str()).collect();
                left_path.cmp(&right_path)
            })
    });
}

impl WorkerState_ {
    /// 执行任意度数依赖查询（BFS 最短路径）。
    pub(crate) fn deps_(&self, request: &DepsRequest) -> Result<DepsResponse, DbError> {
        let version = self.version_by_revision_(
            request.revision.as_ref().map(|value| value.as_str()),
        )?;
        let version_id = version.id_;
        let revision = Some(AbsString::from_str_in(
            &version.revision_(),
            std::alloc::Global,
        ));
        let direction = request.direction.unwrap_or(RelationDirection::Outgoing);
        let max_depth = deps_max_depth_(request)?;
        let include_external = request.include_external.unwrap_or(false);
        let kinds = deps_kinds_(request, include_external);
        let snapshot = self.load_snapshot_(version_id)?;
        let (start_key, start_label) = deps_start_(&snapshot, request.symbol.as_str())?;
        let adjacency = deps_adjacency_(&snapshot, &kinds, direction, include_external);
        let mut entries = deps_bfs_(&adjacency, start_key, start_label, max_depth);
        deps_sort_(&mut entries);
        let total = entries.len() as u64;
        Ok(DepsResponse {
            symbol: request.symbol.clone(),
            direction,
            revision,
            max_depth,
            include_external,
            entries,
            total,
        })
    }
}
