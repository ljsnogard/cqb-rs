//! cqb_graph 架构契约检查与违规列表。

use core::alloc::AllocatorClone;
use std::collections::{BTreeMap, BTreeSet};

use abs_str::String as AbsString;

use crate::{
    algorithms::strongly_connected_,
    contract::{ArchContract_, Violation_, is_contract_kind_},
    graph::EdgeData_,
    report::{ViolationItem_, violation_item_},
};

use super::context::{GraphView_, collect_in_};

/// 按显式契约检查层方向与领域方向，并检测层依赖环。
pub(super) fn check_contract_<A: AllocatorClone>(
    view_: &GraphView_<A>,
    contract_: &ArchContract_<A>,
) -> (Vec<Violation_<A>, A>, Vec<ViolationItem_<A>, A>) {
    let nodes_ = view_.nodes_;
    let edges_ = view_.edges_;
    // 显式契约检查。
    let mut violations: Vec<Violation_<A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    let mut push_violation_ = |violation: Violation_<A>| {
        violations.push(violation);
    };
    for edge in edges_ {
        if !is_contract_kind_(edge.kind_) {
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
                rule_id_: view_.text_("layer-direction"),
                level_: view_.text_("error"),
                message_: format_in_!(
                    &view_.alloc_,
                    "层依赖违规：{} 不允许依赖 {}（{} --{}--> {}）",
                    src_layer,
                    dst_layer,
                    nodes_[edge.src_].full_path_,
                    edge.kind_.name(),
                    nodes_[edge.dst_].full_path_
                ),
                source_: Some(nodes_[edge.src_].full_path_.clone()),
                target_: Some(nodes_[edge.dst_].full_path_.clone()),
                kind_: Some(view_.text_(edge.kind_.name())),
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
                    rule_id_: view_.text_("domain-direction"),
                    level_: view_.text_("error"),
                    message_: format_in_!(
                        &view_.alloc_,
                        "领域依赖违规：{} 不允许依赖 {}（{} --{}--> {}）",
                        src_domain,
                        dst_domain,
                        nodes_[edge.src_].full_path_,
                        edge.kind_.name(),
                        nodes_[edge.dst_].full_path_
                    ),
                    source_: Some(nodes_[edge.src_].full_path_.clone()),
                    target_: Some(nodes_[edge.dst_].full_path_.clone()),
                    kind_: Some(view_.text_(edge.kind_.name())),
                    file_: Some(edge.sample_file_.clone()),
                    line_: Some(edge.sample_line_),
                    column_: Some(edge.sample_column_),
                });
            }
        }
    }
    // 层依赖图环检测。
    let mut layer_names: BTreeSet<AbsString<A>, A> =
        BTreeSet::new_in(A::clone(&view_.alloc_));
    let mut layer_edges_all: Vec<(AbsString<A>, AbsString<A>, &EdgeData_<A>), A> =
        Vec::new_in(A::clone(&view_.alloc_));
    for edge in edges_ {
        if !is_contract_kind_(edge.kind_)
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
    let layer_names: Vec<AbsString<A>, A> =
        collect_in_(&view_.alloc_, layer_names);
    let mut layer_index: BTreeMap<AbsString<A>, usize, A> =
        BTreeMap::new_in(A::clone(&view_.alloc_));
    for (index, name) in layer_names.iter().enumerate() {
        layer_index.insert(name.clone(), index);
    }
    let mut layer_directed: Vec<Vec<usize, A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    for _ in 0..layer_names.len() {
        layer_directed.push(Vec::new_in(A::clone(&view_.alloc_)));
    }
    for (src_layer, dst_layer, _) in &layer_edges_all {
        if let (Some(&src), Some(&dst)) = (
            layer_index.get(src_layer.as_str()),
            layer_index.get(dst_layer.as_str()),
        ) {
            layer_directed[src].push(dst);
        }
    }
    for list in &mut layer_directed {
        list.sort_unstable();
        list.dedup();
    }
    for scc in strongly_connected_(&layer_directed, &view_.alloc_) {
        if scc.len() < 2usize {
            continue;
        }
        let mut members: Vec<AbsString<A>, A> =
            Vec::new_in(A::clone(&view_.alloc_));
        for &index in &scc {
            members.push(layer_names[index].clone());
        }
        let evidence_edge = layer_edges_all
            .iter()
            .find(|(src_layer, dst_layer, _)| {
                members.contains(src_layer) && members.contains(dst_layer)
            })
            .map(|(_, _, edge)| *edge);
        push_violation_(Violation_ {
            rule_id_: view_.text_("layer-cycle"),
            level_: view_.text_("error"),
            message_: format_in_!(
                &view_.alloc_,
                "层依赖存在环：{}",
                members.join(" -> ")
            ),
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
    let mut violation_values: Vec<ViolationItem_<A>, A> =
        Vec::new_in(A::clone(&view_.alloc_));
    for violation in &violations {
        violation_values.push(violation_item_(violation));
    }
    (violations, violation_values)
}
