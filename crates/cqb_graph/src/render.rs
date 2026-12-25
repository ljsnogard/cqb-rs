//! cqb_graph 的 SVG 渲染。

use std::{
    collections::{BTreeMap, BTreeSet},
    f64::consts::PI,
    fmt::Write as _,
};

use cqb_core::indexing::{DeclKind, RelationKind};

use crate::{
    architecture_layout::ArchitectureLayout_,
    graph::{EdgeData_, GraphStats_, TypeNode_},
    layout::Layout_,
    options::ColorBy_,
};

/// XML 文本转义。
pub(super) fn xml_escape_(text_: &str) -> String {
    text_
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// 关系类型对应的 CSS 类名、显示名与颜色。
pub(super) fn relation_style_(kind_: RelationKind) -> (&'static str, &'static str, &'static str) {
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
pub(super) fn kind_style_(kind_: DeclKind) -> (&'static str, &'static str) {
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
const PALETTE_: [&str; 24] = [
    "#2563eb", "#dc2626", "#16a34a", "#9333ea", "#ea580c", "#0891b2", "#db2777", "#65a30d",
    "#7c3aed", "#0d9488", "#ca8a04", "#4f46e5", "#be123c", "#15803d", "#c026d3", "#0369a1",
    "#b45309", "#4338ca", "#0f766e", "#9f1239", "#a21caf", "#0e7490", "#854d0e", "#1d4ed8",
];

/// 构造图并在代码中渲染 SVG。
pub(super) fn render_svg_(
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
/// 渲染声明架构单图：层环 × ability 扇区 × domain 着色，外部 crate 位于最外环。
pub(super) fn render_architecture_svg_(
    nodes_: &[TypeNode_],
    edges_: &[EdgeData_],
    stats_: &GraphStats_,
    layout_: &ArchitectureLayout_,
) -> String {
    let domains: BTreeSet<String> = nodes_
        .iter()
        .filter(|node| !node.external_)
        .filter_map(|node| node.domain_.clone())
        .collect();
    let domain_colors: BTreeMap<String, String> = domains
        .iter()
        .enumerate()
        .map(|(index, domain)| {
            (
                domain.clone(),
                PALETTE_[index % PALETTE_.len()].to_string(),
            )
        })
        .collect();
    let node_r = 8.5_f64;
    let ring_lines: Vec<String> = layout_
        .rings_
        .iter()
        .map(|ring| ring.label_.clone())
        .collect();
    let mut notes: Vec<String> = vec![
        "扇区：ability（按所在 domain 的类型/函数多数 ability 取主扇区）".to_string(),
        "颜色：domain；灰色=未标注测试/关联类型；深灰方块=外部 crate（最外环）".to_string(),
        "边：灰色细线，悬停显示关系种类与次数；外部 crate 边为虚线".to_string(),
    ];
    if layout_.unclassified_radius_.is_some() {
        notes.push("外环：unclassified（未标注测试/关联类型）".to_string());
    }
    if layout_.external_radius_.is_some() {
        notes.push("最外环：external crates".to_string());
    }
    let domain_rows = domains.len().div_ceil(4usize);
    let legend_lines = 1usize + ring_lines.len() + domain_rows + notes.len();
    let legend_height = 18.0_f64 + 22.0_f64 * legend_lines as f64 + 8.0_f64;
    let chart_radius = (layout_.max_radius_ + 260.0_f64).max(360.0_f64);
    let width = (chart_radius * 2.0_f64).max(1400.0_f64);
    let center_x = width / 2.0_f64;
    let center_y = 40.0_f64 + legend_height + 30.0_f64 + chart_radius;
    let height = center_y + chart_radius + 30.0_f64;
    let mut svg = String::new();
    let _ = writeln!(
        svg,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width:.0}" height="{height:.0}" viewBox="0 0 {width:.0} {height:.0}">
<style>
  text {{ font-family: ui-sans-serif, system-ui, "Noto Sans CJK SC", sans-serif; }}
  .edge {{ stroke-linecap: round; }}
  .edge:hover {{ stroke-opacity: 1 !important; stroke-width: 2.5 !important; }}
  .node:hover circle {{ stroke: #0f172a; stroke-width: 2.5; }}
  .node:hover rect {{ stroke: #0f172a; stroke-width: 2.5; }}
  .label {{ font-size: 9.5px; fill: #0f172a; paint-order: stroke; stroke: #ffffff; stroke-width: 3px; stroke-linejoin: round; }}
  .sector-label {{ font-size: 12px; font-weight: 700; fill: #334155; paint-order: stroke; stroke: #ffffff; stroke-width: 3px; stroke-linejoin: round; }}
  .legend {{ font-size: 12px; fill: #0f172a; }}
  .title {{ font-size: 18px; font-weight: 700; fill: #0f172a; }}
</style>
<defs>
  <marker id="arch-arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="6" markerHeight="6" orient="auto">
    <path d="M 0 0 L 10 5 L 0 10 z" fill="#94a3b8"/>
  </marker>
</defs>"##
    );
    let _ = writeln!(
        svg,
        r##"<rect x="0" y="0" width="{width:.0}" height="{height:.0}" fill="#ffffff"/>"##
    );
    let _ = writeln!(
        svg,
        r##"<text x="{center_x:.1}" y="28" text-anchor="middle" class="title">CQB-rs type graph — layer 环 × ability 扇区 × domain 着色</text>"##
    );
    let legend_w = (width - 40.0_f64).min(1200.0_f64);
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
    ly += 22.0_f64;
    for line in &ring_lines {
        let _ = writeln!(
            svg,
            r##"<text x="32" y="{ly:.1}" class="legend">环：{}</text>"##,
            xml_escape_(line)
        );
        ly += 22.0_f64;
    }
    let domain_labels: Vec<&String> = domains.iter().collect();
    for row in domain_labels.chunks(4usize) {
        let mut lx = 32.0_f64;
        for domain in row {
            let color = domain_colors
                .get(*domain)
                .map(String::as_str)
                .unwrap_or("#94a3b8");
            let _ = writeln!(
                svg,
                r##"<circle cx="{lx:.1}" cy="{:.1}" r="5" fill="{color}"/><text x="{:.1}" y="{ly:.1}" class="legend">{}</text>"##,
                ly - 4.0_f64,
                lx + 10.0_f64,
                xml_escape_(domain)
            );
            lx += 210.0_f64;
        }
        ly += 22.0_f64;
    }
    for note in &notes {
        let _ = writeln!(
            svg,
            r##"<text x="32" y="{ly:.1}" class="legend">{}</text>"##,
            xml_escape_(note)
        );
        ly += 22.0_f64;
    }
    let _ = writeln!(
        svg,
        r##"<g transform="translate({center_x:.1},{center_y:.1})">"##
    );
    let project_outer = layout_
        .rings_
        .last()
        .map(|ring| ring.radius_)
        .unwrap_or(0.0_f64);
    if project_outer > 0.0_f64 {
        for (index, sector) in layout_.sectors_.iter().enumerate() {
            let radius = project_outer;
            let start = sector.start_;
            let end = sector.end_;
            let x1 = radius * start.cos();
            let y1 = radius * start.sin();
            let x2 = radius * end.cos();
            let y2 = radius * end.sin();
            let large_arc = if end - start > PI { 1u8 } else { 0u8 };
            let fill = if index % 2usize == 0usize {
                "#f8fafc"
            } else {
                "#f1f5f9"
            };
            let _ = writeln!(
                svg,
                r##"<path d="M 0 0 L {x1:.1} {y1:.1} A {radius:.1} {radius:.1} 0 {large_arc} 1 {x2:.1} {y2:.1} Z" fill="{fill}" stroke="#e2e8f0" stroke-width="1"><title>{}</title></path>"##,
                xml_escape_(&format!("ability 扇区：{}（{} 个类型）", sector.label_, sector.count_))
            );
        }
    }
    for ring in &layout_.rings_ {
        let _ = writeln!(
            svg,
            r##"<circle cx="0" cy="0" r="{:.1}" fill="none" stroke="#cbd5e1" stroke-width="1.1"><title>{}</title></circle>"##,
            ring.radius_,
            xml_escape_(&ring.label_)
        );
    }
    if let Some(radius) = layout_.unclassified_radius_ {
        let _ = writeln!(
            svg,
            r##"<circle cx="0" cy="0" r="{radius:.1}" fill="none" stroke="#cbd5e1" stroke-width="1" stroke-dasharray="4 4"><title>unclassified（未标注测试/关联类型）</title></circle>"##
        );
    }
    if let Some(radius) = layout_.external_radius_ {
        let _ = writeln!(
            svg,
            r##"<circle cx="0" cy="0" r="{radius:.1}" fill="none" stroke="#94a3b8" stroke-width="1" stroke-dasharray="6 4"><title>external crates（最外环）</title></circle>"##
        );
    }
    let _ = writeln!(svg, r##"<g class="edges">"##);
    for edge in edges_ {
        if edge.src_ == edge.dst_ {
            continue;
        }
        let Some(&(x1, y1)) = layout_.positions_.get(edge.src_) else {
            continue;
        };
        let Some(&(x2, y2)) = layout_.positions_.get(edge.dst_) else {
            continue;
        };
        let dx = x2 - x1;
        let dy = y2 - y1;
        let length = (dx * dx + dy * dy).sqrt();
        if length < 1e-6_f64 {
            continue;
        }
        let ux = dx / length;
        let uy = dy / length;
        let start_x = x1 + ux * (node_r + 2.0_f64);
        let start_y = y1 + uy * (node_r + 2.0_f64);
        let end_x = x2 - ux * (node_r + 3.0_f64);
        let end_y = y2 - uy * (node_r + 3.0_f64);
        let external =
            nodes_[edge.src_].external_ || nodes_[edge.dst_].external_;
        let stroke = if external { "#64748b" } else { "#94a3b8" };
        let dash = if external {
            r##" stroke-dasharray="4 3""##
        } else {
            ""
        };
        let stroke_width =
            0.5_f64 + (edge.count_ as f64).log2().min(3.0_f64) * 0.35_f64;
        let title = format!(
            "{} --{} x{}--> {}",
            nodes_[edge.src_].full_path_,
            edge.kind_.name(),
            edge.count_,
            nodes_[edge.dst_].full_path_
        );
        let _ = writeln!(
            svg,
            r##"<line x1="{start_x:.1}" y1="{start_y:.1}" x2="{end_x:.1}" y2="{end_y:.1}" stroke="{stroke}" stroke-opacity="0.25" stroke-width="{stroke_width:.2}"{dash} marker-end="url(#arch-arrow)" class="edge"><title>{}</title></line>"##,
            xml_escape_(&title)
        );
    }
    let _ = writeln!(svg, r##"</g>"##);
    for (index, node) in nodes_.iter().enumerate() {
        let Some(&(x, y)) = layout_.positions_.get(index) else {
            continue;
        };
        let mut label = node.name_.clone();
        if label.chars().count() > 20usize {
            label = label.chars().take(19usize).collect::<String>() + "…";
        }
        let norm = (x * x + y * y).sqrt();
        let (lx, ly, anchor) = if node.external_ || norm < 1e-6_f64 {
            (x + node_r + 4.0_f64, y + 3.5_f64, "start")
        } else {
            (
                x + x / norm * (node_r + 4.0_f64),
                y + y / norm * (node_r + 4.0_f64) + 3.5_f64,
                if x >= 0.0_f64 { "start" } else { "end" },
            )
        };
        let fill = if node.external_ {
            "#334155".to_string()
        } else {
            node.domain_
                .as_ref()
                .and_then(|domain| domain_colors.get(domain))
                .cloned()
                .unwrap_or_else(|| "#94a3b8".to_string())
        };
        let abilities = if node.abilities_.is_empty() {
            node.ability_.clone().unwrap_or_default()
        } else {
            node.abilities_.join(", ")
        };
        let title = if node.external_ {
            format!("{}\n外部 crate（最外环，遍历终点）", node.full_path_)
        } else {
            format!(
                "{}\nkind={:?}\nlayer={}\ndomain={}\nabilities={}\n主扇区 ability={}\n{}",
                node.full_path_,
                node.kind_,
                node.layer_.as_deref().unwrap_or("（无）"),
                node.domain_.as_deref().unwrap_or("（无）"),
                if abilities.is_empty() {
                    "（无）"
                } else {
                    &abilities
                },
                node.sector_ability_.as_deref().unwrap_or("（无）"),
                if node.layer_.is_none() {
                    "（未分类：测试/关联类型）"
                } else {
                    ""
                }
            )
        };
        if node.external_ {
            let _ = writeln!(
                svg,
                r##"<g class="node external-node"><rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="2" fill="{fill}" stroke="#ffffff" stroke-width="1.2"><title>{}</title></rect><text x="{lx:.1}" y="{ly:.1}" text-anchor="{anchor}" class="label">{}</text></g>"##,
                x - node_r,
                y - node_r,
                node_r * 2.0_f64,
                node_r * 2.0_f64,
                xml_escape_(&title),
                xml_escape_(&label)
            );
        } else {
            let _ = writeln!(
                svg,
                r##"<g class="node"><circle cx="{x:.1}" cy="{y:.1}" r="{node_r:.1}" fill="{fill}" stroke="#ffffff" stroke-width="1.2"><title>{}</title></circle><text x="{lx:.1}" y="{ly:.1}" text-anchor="{anchor}" class="label">{}</text></g>"##,
                xml_escape_(&title),
                xml_escape_(&label)
            );
        }
    }
    let label_radius = layout_.max_radius_ + 28.0_f64;
    for sector in &layout_.sectors_ {
        let middle = (sector.start_ + sector.end_) / 2.0_f64;
        let x = label_radius * middle.cos();
        let y = label_radius * middle.sin();
        let _ = writeln!(
            svg,
            r##"<text x="{x:.1}" y="{y:.1}" text-anchor="middle" class="sector-label">{}</text>"##,
            xml_escape_(&format!("{}（{}）", sector.label_, sector.count_))
        );
    }
    let _ = writeln!(svg, r##"</g>"##);
    svg.push_str("</svg>\n");
    svg
}
