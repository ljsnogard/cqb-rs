//! cqb_graph 架构分析的簇视图与 domain 候选。

use core::alloc::AllocatorClone;
use std::{
    alloc::Global,
    collections::{BTreeMap, BTreeSet},
};

use abs_str::String as AbsString;

use crate::{
    contract::is_analysis_kind_,
    report::{ClusterItem_, DomainCandidate_},
};

use super::{
    context::{GraphView_, collect_in_},
    prepare::Prepared_,
};

/// 生成簇视图与 domain 候选。
pub(super) fn build_cluster_values_<A: AllocatorClone>(
    view_: &GraphView_<A>,
    prepared_: &Prepared_<A>,
) -> (Vec<ClusterItem_<A>, A>, Vec<DomainCandidate_<A>, A>) {
    let nodes_ = view_.nodes_;
    let edges_ = view_.edges_;
    let dense_of = view_.dense_of_.as_slice();
    let project_nodes = view_.project_nodes_.as_slice();
    let node_path = |dense: usize| view_.node_path_(dense);
    let clusters = &prepared_.clusters_;
    let cluster_of = &prepared_.cluster_of_;
    let cluster_ids = &prepared_.cluster_ids_;
    let mut cluster_values: Vec<ClusterItem_<A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    let mut domain_candidates: Vec<DomainCandidate_<A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    for (cluster_index, cluster) in clusters.iter().enumerate() {
        let mut members_: Vec<AbsString<A>, A> =
            Vec::new_in(A::clone(&view_.alloc_));
        for &member in cluster {
            members_.push(node_path(member));
        }
        let mut layers: BTreeSet<AbsString<A>, A> =
            BTreeSet::new_in(A::clone(&view_.alloc_));
        let mut domains: BTreeSet<AbsString<A>, A> =
            BTreeSet::new_in(A::clone(&view_.alloc_));
        let mut abilities: BTreeSet<AbsString<A>, A> =
            BTreeSet::new_in(A::clone(&view_.alloc_));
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
        let mut internal_edges_: BTreeMap<AbsString<A>, u64, Global> =
            BTreeMap::new();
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
                *internal_edges_
                    .entry(view_.text_(edge.kind_.name()))
                    .or_insert(0u64) += edge.count_;
            }
        }
        let layers_: Vec<AbsString<A>, A> = collect_in_(&view_.alloc_, layers);
        let domains_: Vec<AbsString<A>, A> = collect_in_(&view_.alloc_, domains);
        let abilities_: Vec<AbsString<A>, A> = collect_in_(&view_.alloc_, abilities);
        cluster_values.push(ClusterItem_ {
            id_: cluster_ids[cluster_index].clone(),
            size_: cluster.len() as u64,
            members_: members_.clone(),
            layers_: layers_.clone(),
            domains_: domains_.clone(),
            abilities_,
            internal_edges_,
        });
        domain_candidates.push(DomainCandidate_ {
            id_: format_in_!(
                &view_.alloc_,
                "domain-candidate-{}",
                cluster_index + 1usize
            ),
            cluster_: cluster_ids[cluster_index].clone(),
            size_: cluster.len() as u64,
            members_,
            layers_,
            domains_,
        });
    }
    (cluster_values, domain_candidates)
}
