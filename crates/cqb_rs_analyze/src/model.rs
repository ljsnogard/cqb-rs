//! Rust 结构分析图模型。

use alloc::{alloc::Global, collections::BTreeMap, vec::Vec};
use core::{alloc::AllocatorClone, cmp::Ordering};
use std::{collections::HashMap, hash::RandomState};

use abs_str::String;
use cqb_core::indexing::{
    CfgCondition, DeclKind, RelationKind, RelationResolution, RelationSnapshot, RelationTarget,
    SymbolId, SymbolSnapshot, Visibility,
};

/// 分析用符号节点：只描述 Rust 结构，不携带工程治理标签。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Debug)]
pub struct AnalysisSymbol<A: AllocatorClone = Global> {
    /// 符号身份。
    pub id: SymbolId<A>,
    /// 声明种类。
    pub kind: DeclKind,
    /// 符号名。
    pub name: String<A>,
    /// crate/module 全路径。
    pub full_path: String<A>,
    /// 文件级模块路径。
    pub module_path: Vec<String<A>, A>,
    /// 条件编译归属；`None` 表示无条件。
    pub cfg: Option<CfgCondition<A>>,
    /// 精确可见性。
    pub visibility: Visibility<A>,
    /// 源文件路径。
    pub file: String<A>,
}

/// 分析用关系边：按 `(source, target, kind, resolution)` 归并后的唯一边。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Debug)]
pub struct AnalysisRelation<A: AllocatorClone = Global> {
    /// 关系源符号。
    pub source: SymbolId<A>,
    /// 关系目标：内部符号或外部路径。
    pub target: RelationTarget<A>,
    /// 关系种类。
    pub kind: RelationKind,
    /// 关系解析状态。
    pub resolution: RelationResolution,
    /// 同一关系的源码出现次数。
    pub occurrences: u64,
}

/// 归并键中的目标部分。
enum TargetKey_<A: AllocatorClone> {
    /// 内部符号下标。
    Internal(usize),
    /// 外部路径文本。
    External(String<A>),
}

impl<A: AllocatorClone> PartialEq for TargetKey_<A> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (TargetKey_::Internal(left), TargetKey_::Internal(right)) => left == right,
            (TargetKey_::External(left), TargetKey_::External(right)) => {
                left.as_str() == right.as_str()
            }
            _ => false,
        }
    }
}

impl<A: AllocatorClone> Eq for TargetKey_<A> {}

impl<A: AllocatorClone> PartialOrd for TargetKey_<A> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<A: AllocatorClone> Ord for TargetKey_<A> {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (TargetKey_::Internal(left), TargetKey_::Internal(right)) => left.cmp(right),
            (TargetKey_::External(left), TargetKey_::External(right)) => {
                left.as_str().cmp(right.as_str())
            }
            (TargetKey_::Internal(_), TargetKey_::External(_)) => Ordering::Less,
            (TargetKey_::External(_), TargetKey_::Internal(_)) => Ordering::Greater,
        }
    }
}

/// 关系归并键。
struct EdgeKey_<A: AllocatorClone> {
    /// 源符号下标。
    source_: usize,
    /// 目标。
    target_: TargetKey_<A>,
    /// 关系种类。
    kind_: RelationKind,
    /// 解析状态。
    resolution_: RelationResolution,
}

impl<A: AllocatorClone> PartialEq for EdgeKey_<A> {
    fn eq(&self, other: &Self) -> bool {
        self.source_ == other.source_
            && self.target_ == other.target_
            && self.kind_ == other.kind_
            && self.resolution_ == other.resolution_
    }
}

impl<A: AllocatorClone> Eq for EdgeKey_<A> {}

impl<A: AllocatorClone> PartialOrd for EdgeKey_<A> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl<A: AllocatorClone> Ord for EdgeKey_<A> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.source_
            .cmp(&other.source_)
            .then_with(|| self.target_.cmp(&other.target_))
            .then_with(|| self.kind_.cmp(&other.kind_))
            .then_with(|| self.resolution_.cmp(&other.resolution_))
    }
}

/// 项目分析图；不包含版本、数据库或协议字段。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
pub struct AnalysisGraph<A: AllocatorClone = Global> {
    /// 符号节点表。
    pub(crate) symbols_: Vec<AnalysisSymbol<A>, A>,
    /// 符号身份到节点下标的索引。
    index_: HashMap<SymbolId<A>, usize, RandomState, A>,
    /// 归并后的关系边表。
    pub(crate) edges_: Vec<AnalysisRelation<A>, A>,
    /// 每个节点的出边下标。
    pub(crate) outgoing_: Vec<Vec<usize, A>, A>,
    /// 每个节点的入边下标（仅内部目标）。
    pub(crate) incoming_: Vec<Vec<usize, A>, A>,
}

impl<A: AllocatorClone> AnalysisGraph<A> {
    /// 从版本快照中的符号与关系构造分析图；只复制 Rust 结构信息。
    ///
    /// @ability analyze
    /// @domain analysis
    /// @layer analysis_layer
    pub fn from_snapshot(
        symbols: &[SymbolSnapshot<A>],
        relations: &[RelationSnapshot<A>],
        alloc: A,
    ) -> Self {
        let mut graph_symbols = Vec::new_in(A::clone(&alloc));
        let mut index = HashMap::with_hasher_in(Default::default(), A::clone(&alloc));
        for symbol in symbols {
            let graph_index = graph_symbols.len();
            graph_symbols.push(AnalysisSymbol {
                id: symbol.id.clone(),
                kind: symbol.id.kind,
                name: symbol.name.clone(),
                full_path: symbol.full_path.clone(),
                module_path: symbol.module_path.clone(),
                cfg: symbol.cfg.clone(),
                visibility: symbol.visibility.clone(),
                file: symbol.span.file.clone(),
            });
            index.entry(symbol.id.clone()).or_insert(graph_index);
        }

        let mut edge_counts: BTreeMap<EdgeKey_<A>, u64, A> = BTreeMap::new_in(A::clone(&alloc));
        for relation in relations {
            let Some(&source_index) = index.get(&relation.source) else {
                continue;
            };
            let target = match &relation.target {
                RelationTarget::Symbol(target_id) => match index.get(target_id) {
                    Some(&target_index) => TargetKey_::Internal(target_index),
                    None => continue,
                },
                RelationTarget::External(name) => TargetKey_::External(name.clone()),
            };
            let key = EdgeKey_ {
                source_: source_index,
                target_: target,
                kind_: relation.kind,
                resolution_: relation.resolution,
            };
            *edge_counts.entry(key).or_insert(0u64) += 1u64;
        }

        let symbol_count = graph_symbols.len();
        let mut outgoing = Vec::new_in(A::clone(&alloc));
        let mut incoming = Vec::new_in(A::clone(&alloc));
        for _ in 0..symbol_count {
            outgoing.push(Vec::new_in(A::clone(&alloc)));
            incoming.push(Vec::new_in(A::clone(&alloc)));
        }
        let mut edges = Vec::new_in(A::clone(&alloc));
        for (key, occurrences) in edge_counts {
            let source = graph_symbols[key.source_].id.clone();
            let (target, target_index) = match key.target_ {
                TargetKey_::Internal(target_index) => (
                    RelationTarget::Symbol(graph_symbols[target_index].id.clone()),
                    Some(target_index),
                ),
                TargetKey_::External(name) => (RelationTarget::External(name), None),
            };
            let edge_index = edges.len();
            edges.push(AnalysisRelation {
                source,
                target,
                kind: key.kind_,
                resolution: key.resolution_,
                occurrences,
            });
            outgoing[key.source_].push(edge_index);
            if let Some(target_index) = target_index {
                incoming[target_index].push(edge_index);
            }
        }

        Self {
            symbols_: graph_symbols,
            index_: index,
            edges_: edges,
            outgoing_: outgoing,
            incoming_: incoming,
        }
    }

    /// 按符号身份返回节点下标。
    pub(crate) fn index_of_(&self, symbol: &SymbolId<A>) -> Option<usize> {
        self.index_.get(symbol).copied()
    }

    /// 返回全部符号节点。
    ///
    /// @ability analyze
    /// @domain analysis
    /// @layer analysis_layer
    pub fn symbols(&self) -> &[AnalysisSymbol<A>] {
        &self.symbols_
    }

    /// 返回全部归并后的关系边。
    ///
    /// @ability analyze
    /// @domain analysis
    /// @layer analysis_layer
    pub fn edges(&self) -> &[AnalysisRelation<A>] {
        &self.edges_
    }

    /// 按符号身份查找节点。
    ///
    /// @ability analyze
    /// @domain analysis
    /// @layer analysis_layer
    pub fn symbol(&self, symbol: &SymbolId<A>) -> Option<&AnalysisSymbol<A>> {
        let index = self.index_.get(symbol)?;
        self.symbols_.get(*index)
    }

    /// 遍历某个符号的出边。
    ///
    /// @ability analyze
    /// @domain analysis
    /// @layer analysis_layer
    pub fn outgoing<'a>(
        &'a self,
        symbol: &SymbolId<A>,
    ) -> impl Iterator<Item = &'a AnalysisRelation<A>> + 'a {
        let indices = self
            .index_
            .get(symbol)
            .and_then(|index| self.outgoing_.get(*index));
        indices
            .into_iter()
            .flatten()
            .map(move |edge_index| &self.edges_[*edge_index])
    }

    /// 遍历某个符号的入边。
    ///
    /// @ability analyze
    /// @domain analysis
    /// @layer analysis_layer
    pub fn incoming<'a>(
        &'a self,
        symbol: &SymbolId<A>,
    ) -> impl Iterator<Item = &'a AnalysisRelation<A>> + 'a {
        let indices = self
            .index_
            .get(symbol)
            .and_then(|index| self.incoming_.get(*index));
        indices
            .into_iter()
            .flatten()
            .map(move |edge_index| &self.edges_[*edge_index])
    }
}
