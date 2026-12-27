//! 架构分析的共享图视图。

use core::alloc::AllocatorClone;
use std::{
    alloc::Global,
    collections::BTreeMap,
};

use abs_str::String as AbsString;

use crate::{
    graph::{EdgeData_, TypeNode_},
    report::{EdgeEvidence_, LabelConflict_},
};

/// 把任意迭代器收集进给定 allocator 的 `Vec`。
pub(super) fn collect_in_<T, A, I>(alloc_: &A, items_: I) -> Vec<T, A>
where
    A: AllocatorClone,
    I: IntoIterator<Item = T>,
{
    let mut out = Vec::new_in(A::clone(alloc_));
    out.extend(items_);
    out
}

/// 把 A 分配的字符串键表复制到报告 wire 使用的 `Global` 容器壳。
///
/// wire 类型中的 `BTreeMap`/`BTreeSet` 因 denco 嵌套机器只带 `A: Allocator`
/// 约束而必须使用 `Global` 容器，键与值字符串仍来自调用方 allocator。
pub(super) fn map_global_<A, V>(
    source_: &BTreeMap<AbsString<A>, V, A>,
) -> BTreeMap<AbsString<A>, V, Global>
where
    A: AllocatorClone,
    V: Clone,
{
    let mut out = BTreeMap::new();
    for (key, value) in source_ {
        out.insert(key.clone(), value.clone());
    }
    out
}

/// 去掉外部 crate 节点后的稠密图视图。
pub(super) struct GraphView_<'a, A: AllocatorClone = Global> {
    pub(super) nodes_: &'a [TypeNode_<A>],
    pub(super) edges_: &'a [EdgeData_<A>],
    /// 结果数据使用的 allocator。
    pub(super) alloc_: A,
    pub(super) project_nodes_: Vec<usize>,
    pub(super) dense_of_: Vec<usize>,
}

impl<'a, A: AllocatorClone> GraphView_<'a, A> {
    /// 构造稠密图索引：`project_nodes_` 为稠密编号到全局节点的映射。
    pub(super) fn new_(
        nodes_: &'a [TypeNode_<A>],
        edges_: &'a [EdgeData_<A>],
        alloc_: A,
    ) -> Self {
        let project_nodes_: Vec<usize> = (0..nodes_.len())
            .filter(|&index| !nodes_[index].external_)
            .collect();
        let mut dense_of_ = vec![usize::MAX; nodes_.len()];
        for (dense, &global) in project_nodes_.iter().enumerate() {
            dense_of_[global] = dense;
        }
        Self {
            nodes_,
            edges_,
            alloc_,
            project_nodes_,
            dense_of_,
        }
    }

    /// 返回项目内节点数量。
    pub(super) fn dense_count_(&self) -> usize {
        self.project_nodes_.len()
    }

    /// 返回稠密节点对应的类型全路径。
    pub(super) fn node_path_(&self, dense_: usize) -> AbsString<A> {
        self.nodes_[self.project_nodes_[dense_]].full_path_.clone()
    }

    /// 把文本复制进视图 allocator。
    pub(super) fn text_(&self, text_: &str) -> AbsString<A> {
        AbsString::from_str_in(text_, A::clone(&self.alloc_))
    }

    /// 构造一条关系边证据。
    pub(super) fn edge_evidence_(&self, edge_: &EdgeData_<A>) -> EdgeEvidence_<A> {
        EdgeEvidence_ {
            source_: self.nodes_[edge_.src_].full_path_.clone(),
            target_: self.nodes_[edge_.dst_].full_path_.clone(),
            kind_: self.text_(edge_.kind_.name()),
            file_: edge_.sample_file_.clone(),
            line_: edge_.sample_line_,
            column_: edge_.sample_column_,
        }
    }

    /// 构造标签冲突条目。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn conflict_(
        &self,
        kind_: &str,
        message_: AbsString<A>,
        types_: Vec<AbsString<A>, A>,
        layers_: Vec<AbsString<A>, A>,
        domains_: Vec<AbsString<A>, A>,
        clusters_: Vec<AbsString<A>, A>,
        evidence_: Vec<EdgeEvidence_<A>, A>,
    ) -> LabelConflict_<A> {
        LabelConflict_ {
            kind_: self.text_(kind_),
            message_,
            types_,
            layers_,
            domains_,
            clusters_,
            evidence_,
        }
    }
}
