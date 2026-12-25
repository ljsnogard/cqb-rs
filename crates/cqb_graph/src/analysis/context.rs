//! 架构分析的共享图视图。

use crate::graph::{EdgeData_, TypeNode_};

/// 去掉外部 crate 节点后的稠密图视图。
pub(super) struct GraphView_<'a> {
    pub(super) nodes_: &'a [TypeNode_],
    pub(super) edges_: &'a [EdgeData_],
    pub(super) project_nodes_: Vec<usize>,
    pub(super) dense_of_: Vec<usize>,
}

impl<'a> GraphView_<'a> {
    /// 构造稠密图索引：`project_nodes_` 为稠密编号到全局节点的映射。
    pub(super) fn new_(nodes_: &'a [TypeNode_], edges_: &'a [EdgeData_]) -> Self {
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
            project_nodes_,
            dense_of_,
        }
    }

    /// 返回项目内节点数量。
    pub(super) fn dense_count_(&self) -> usize {
        self.project_nodes_.len()
    }

    /// 返回稠密节点对应的类型全路径。
    pub(super) fn node_path_(&self, dense_: usize) -> String {
        self.nodes_[self.project_nodes_[dense_]].full_path_.clone()
    }

    /// 返回稠密节点对应的类型节点。
    pub(super) fn project_node_(&self, dense_: usize) -> &TypeNode_ {
        &self.nodes_[self.project_nodes_[dense_]]
    }
}
