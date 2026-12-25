//! cqb_graph 架构契约检查与违规列表。

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::{
    algorithms::strongly_connected_,
    contract::{ArchContract_, Violation_, is_contract_kind_},
    graph::EdgeData_,
};

use super::context::GraphView_;

/// 按显式契约检查层方向与领域方向，并检测层依赖环。
pub(super) fn check_contract_(
    view_: &GraphView_,
    contract_: &ArchContract_,
) -> (Vec<Violation_>, Vec<Value>) {
    let nodes_ = view_.nodes_;
    let edges_ = view_.edges_;
    // 显式契约检查。
    let mut violations: Vec<Violation_> = Vec::new();
    let mut push_violation_ = |violation: Violation_| {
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
    (violations, violation_values)
}
