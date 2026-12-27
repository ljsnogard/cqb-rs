//! cqb_graph 的 SVG 渲染。

use core::alloc::AllocatorClone;
use std::{
    alloc::Global,
    collections::{BTreeMap, BTreeSet},
    fmt::Write as _,
};

use abs_str::String as AbsString;
use cqb_core::indexing::{DeclKind, RelationKind};

use crate::{
    alloc_util::{collect_in_, vec_with_capacity_in_},
    graph::{EdgeData_, GraphStats_, TypeNode_},
    layout::Layout_,
    options::ColorBy_,
};

/// XML 文本转义。
pub(super) fn xml_escape_<A: AllocatorClone>(
    text_: &str,
    alloc_: &A,
) -> AbsString<A> {
    let mut out = AbsString::with_capacity_in(text_.len(), A::clone(alloc_));
    for ch in text_.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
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
pub(super) const PALETTE_: [&str; 24] = [
    "#2563eb", "#dc2626", "#16a34a", "#9333ea", "#ea580c", "#0891b2", "#db2777", "#65a30d",
    "#7c3aed", "#0d9488", "#ca8a04", "#4f46e5", "#be123c", "#15803d", "#c026d3", "#0369a1",
    "#b45309", "#4338ca", "#0f766e", "#9f1239", "#a21caf", "#0e7490", "#854d0e", "#1d4ed8",
];

/// 渲染几何参数。
struct Frame_ {
    width_: f64,
    height_: f64,
    center_x_: f64,
    center_y_: f64,
    legend_height_: f64,
    node_r_: f64,
}

/// 图例数据与颜色映射。
struct Legend_<A: AllocatorClone = Global> {
    node_rows_: Vec<Vec<(AbsString<A>, AbsString<A>), A>, A>,
    edge_rows_: Vec<Vec<(AbsString<A>, AbsString<A>), A>, A>,
    edge_kinds_: BTreeSet<RelationKind, A>,
    tag_colors_: BTreeMap<AbsString<A>, AbsString<A>, A>,
    height_: f64,
}

/// 收集节点图例与标签颜色映射。
fn collect_node_legend_<A: AllocatorClone>(
    nodes_: &[TypeNode_<A>],
    color_by_: ColorBy_,
    alloc_: &A,
) -> (
    Vec<(AbsString<A>, AbsString<A>), A>,
    BTreeMap<AbsString<A>, AbsString<A>, A>,
) {
    let mut node_legend: Vec<(AbsString<A>, AbsString<A>), A> =
        Vec::new_in(A::clone(alloc_));
    let mut tag_colors: BTreeMap<AbsString<A>, AbsString<A>, A> =
        BTreeMap::new_in(A::clone(alloc_));
    match color_by_ {
        ColorBy_::Kind => {
            for node in nodes_ {
                if node.external_ {
                    continue;
                }
                let (kind, color) = kind_style_(node.kind_);
                node_legend.push((
                    AbsString::from_str_in(kind, A::clone(alloc_)),
                    AbsString::from_str_in(color, A::clone(alloc_)),
                ));
            }
            node_legend.sort_by(|left, right| left.0.cmp(&right.0));
            node_legend.dedup_by(|left, right| left.0 == right.0);
        }
        ColorBy_::Layer | ColorBy_::Domain => {
            let mut values: BTreeSet<AbsString<A>, A> =
                BTreeSet::new_in(A::clone(alloc_));
            for node in nodes_ {
                let value = match color_by_ {
                    ColorBy_::Layer => node.layer_.clone(),
                    ColorBy_::Domain => node.domain_.clone(),
                    ColorBy_::Kind => None,
                };
                if let Some(value) = value {
                    values.insert(value);
                }
            }
            for (index, value) in values.into_iter().enumerate() {
                let color = AbsString::from_str_in(
                    PALETTE_[index % PALETTE_.len()],
                    A::clone(alloc_),
                );
                tag_colors.insert(value.clone(), color.clone());
                node_legend.push((value, color));
            }
        }
    }
    if nodes_.iter().any(|node| node.external_) {
        node_legend.push((
            AbsString::from_str_in("external crate", A::clone(alloc_)),
            AbsString::from_str_in("#334155", A::clone(alloc_)),
        ));
    }
    (node_legend, tag_colors)
}

/// 收集关系边图例与出现的边种类。
fn collect_edge_legend_<A: AllocatorClone>(
    edges_: &[EdgeData_<A>],
    alloc_: &A,
) -> (Vec<(AbsString<A>, AbsString<A>), A>, BTreeSet<RelationKind, A>) {
    let mut edge_legend: Vec<(AbsString<A>, AbsString<A>), A> =
        Vec::new_in(A::clone(alloc_));
    let mut edge_kinds: BTreeSet<RelationKind, A> = BTreeSet::new_in(A::clone(alloc_));
    for edge in edges_ {
        edge_kinds.insert(edge.kind_);
    }
    for kind in &edge_kinds {
        let (_, label, color) = relation_style_(*kind);
        edge_legend.push((
            AbsString::from_str_in(label, A::clone(alloc_)),
            AbsString::from_str_in(color, A::clone(alloc_)),
        ));
    }
    (edge_legend, edge_kinds)
}

/// 把图例项按每行 4 个切分为行。
fn chunk_rows_<A: AllocatorClone>(
    entries_: &[(AbsString<A>, AbsString<A>)],
    alloc_: &A,
) -> Vec<Vec<(AbsString<A>, AbsString<A>), A>, A> {
    let mut rows: Vec<Vec<(AbsString<A>, AbsString<A>), A>, A> =
        Vec::new_in(A::clone(alloc_));
    for chunk in entries_.chunks(4usize) {
        let mut row: Vec<(AbsString<A>, AbsString<A>), A> =
            Vec::new_in(A::clone(alloc_));
        for entry in chunk {
            row.push(entry.clone());
        }
        rows.push(row);
    }
    rows
}

/// 构造图例数据并计算图例高度。
fn build_legend_<A: AllocatorClone>(
    nodes_: &[TypeNode_<A>],
    edges_: &[EdgeData_<A>],
    color_by_: ColorBy_,
    alloc_: &A,
) -> Legend_<A> {
    let (node_legend, tag_colors_) = collect_node_legend_(nodes_, color_by_, alloc_);
    let (edge_legend, edge_kinds_) = collect_edge_legend_(edges_, alloc_);
    let node_rows_ = chunk_rows_(&node_legend, alloc_);
    let edge_rows_ = chunk_rows_(&edge_legend, alloc_);
    let mut legend_line_count = 1usize; // title
    legend_line_count += 1 + node_rows_.len();
    legend_line_count += 1 + edge_rows_.len();
    legend_line_count += 3;
    let height_ = 22.0 + legend_line_count as f64 * 22.0;
    Legend_ {
        node_rows_,
        edge_rows_,
        edge_kinds_,
        tag_colors_,
        height_,
    }
}

/// 计算画布尺寸与中心点。
fn build_frame_<A: AllocatorClone>(layout_: &Layout_<A>, legend_: &Legend_<A>) -> Frame_ {
    let label_margin = 230.0_f64;
    let chart_radius = (layout_.max_radius_ + label_margin).max(320.0);
    let width_ = (chart_radius * 2.0).max(1050.0);
    let center_x_ = width_ / 2.0;
    let top_band = legend_.height_ + 28.0;
    let center_y_ = top_band + chart_radius;
    let height_ = top_band + chart_radius * 2.0;
    Frame_ {
        width_,
        height_,
        center_x_,
        center_y_,
        legend_height_: legend_.height_,
        node_r_: 9.0_f64,
    }
}

/// 节点在画布坐标系中的位置。
fn positions_<A: AllocatorClone>(
    nodes_: &[TypeNode_<A>],
    frame_: &Frame_,
    alloc_: &A,
) -> Vec<(f64, f64), A> {
    let mut positions: Vec<(f64, f64), A> =
        vec_with_capacity_in_(alloc_, nodes_.len());
    for node in nodes_ {
        positions.push((frame_.center_x_ + node.x_, frame_.center_y_ + node.y_));
    }
    positions
}

/// 写入 SVG 开头、样式、背景与标题。
fn write_svg_open_<A: AllocatorClone>(svg_: &mut AbsString<A>, frame_: &Frame_) {
    let width = frame_.width_;
    let height = frame_.height_;
    let center_x = frame_.center_x_;
    let _ = writeln!(
        svg_,
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{width:.0}" height="{height:.0}" viewBox="0 0 {width:.0} {height:.0}">"##
    );
    let _ = writeln!(
        svg_,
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
        svg_,
        r##"<rect x="0" y="0" width="{width:.0}" height="{height:.0}" fill="#ffffff"/>"##
    );
    let _ = writeln!(
        svg_,
        r##"<text x="{center_x:.1}" y="28" text-anchor="middle" class="title">CQB-rs type relation graph</text>"##
    );
}

/// 写入节点图例行并返回下一个 y 坐标。
fn write_legend_node_rows_<A: AllocatorClone>(
    svg_: &mut AbsString<A>,
    rows_: &[Vec<(AbsString<A>, AbsString<A>), A>],
    mut ly_: f64,
    alloc_: &A,
) -> f64 {
    for row in rows_ {
        let mut lx = 32.0_f64;
        for (label, color) in row {
            let _ = writeln!(
                svg_,
                r##"<circle cx="{lx:.1}" cy="{:.1}" r="5" fill="{color}"/>"##,
                ly_ - 4.0
            );
            let _ = writeln!(
                svg_,
                r##"<text x="{:.1}" y="{ly_:.1}" class="legend">{}</text>"##,
                lx + 10.0,
                xml_escape_(label, alloc_)
            );
            lx += 180.0;
        }
        ly_ += 22.0;
    }
    ly_
}

/// 写入边图例行并返回下一个 y 坐标。
fn write_legend_edge_rows_<A: AllocatorClone>(
    svg_: &mut AbsString<A>,
    rows_: &[Vec<(AbsString<A>, AbsString<A>), A>],
    mut ly_: f64,
    alloc_: &A,
) -> f64 {
    for row in rows_ {
        let mut lx = 32.0_f64;
        for (label, color) in row {
            let _ = writeln!(
                svg_,
                r##"<line x1="{:.1}" y1="{:.1}" x2="{:.1}" y2="{:.1}" stroke="{color}" stroke-width="3"/>"##,
                lx,
                ly_ - 4.0,
                lx + 16.0,
                ly_ - 4.0
            );
            let _ = writeln!(
                svg_,
                r##"<text x="{:.1}" y="{ly_:.1}" class="legend">{}</text>"##,
                lx + 22.0,
                xml_escape_(label, alloc_)
            );
            lx += 200.0;
        }
        ly_ += 22.0;
    }
    ly_
}

/// 写入图例背景、统计与颜色说明。
fn write_legend_<A: AllocatorClone>(
    svg_: &mut AbsString<A>,
    frame_: &Frame_,
    legend_: &Legend_<A>,
    stats_: &GraphStats_<A>,
    layout_: &Layout_<A>,
    color_by_: ColorBy_,
    alloc_: &A,
) {
    let legend_w = (frame_.width_ - 40.0).min(1100.0);
    let _ = writeln!(
        svg_,
        r##"<rect x="20" y="40" width="{legend_w:.1}" height="{:.1}" rx="8" fill="#f8fafc" stroke="#cbd5e1"/>"##,
        frame_.legend_height_
    );
    let mut ly = 58.0_f64;
    let _ = writeln!(
        svg_,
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
    ly = write_legend_node_rows_(svg_, &legend_.node_rows_, ly, alloc_);
    ly = write_legend_edge_rows_(svg_, &legend_.edge_rows_, ly, alloc_);
    let _ = writeln!(
        svg_,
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
        svg_,
        r##"<text x="32" y="{ly:.1}" class="legend">颜色维度：{color_by}；关系边颜色见上；完整路径、标签可在节点 title 中查看</text>"##,
        color_by = match color_by_ {
            ColorBy_::Kind => "声明种类",
            ColorBy_::Layer => "layer 标签",
            ColorBy_::Domain => "domain 标签",
        }
    );
}

/// 写入关系边箭头 marker 定义。
fn write_markers_<A: AllocatorClone>(
    svg_: &mut AbsString<A>,
    edge_kinds_: &BTreeSet<RelationKind, A>,
) {
    let _ = writeln!(svg_, "<defs>");
    for kind in edge_kinds_ {
        let (class, _, color) = relation_style_(*kind);
        let _ = writeln!(
            svg_,
            r##"<marker id="arrow-{class}" markerWidth="7" markerHeight="7" refX="6" refY="3.5" orient="auto"><path d="M0,0 L7,3.5 L0,7 Z" fill="{color}"/></marker>"##
        );
    }
    let _ = writeln!(svg_, "</defs>");
}

/// 写入虚拟 ROOT 到各组件根的连接线。
fn write_root_links_<A: AllocatorClone>(
    svg_: &mut AbsString<A>,
    layout_: &Layout_<A>,
    frame_: &Frame_,
    positions_: &[(f64, f64)],
) {
    if !layout_.virtual_root_ {
        return;
    }
    let _ = writeln!(svg_, r##"<g class="layout-root">"##);
    for &root in &layout_.component_roots_ {
        let (x, y) = positions_[root];
        let _ = writeln!(
            svg_,
            r##"<line x1="{:.1}" y1="{:.1}" x2="{x:.1}" y2="{y:.1}" stroke="#94a3b8" stroke-width="0.7" stroke-dasharray="3 4"><title>layout root connector (not a cidb relation)</title></line>"##,
            frame_.center_x_,
            frame_.center_y_
        );
    }
    let _ = writeln!(svg_, "</g>");
}

/// 写入一条关系边（自环或普通边）。
fn write_edge_<A: AllocatorClone>(
    svg_: &mut AbsString<A>,
    nodes_: &[TypeNode_<A>],
    frame_: &Frame_,
    positions_: &[(f64, f64)],
    edge_: &EdgeData_<A>,
    alloc_: &A,
) {
    let (class, _, color) = relation_style_(edge_.kind_);
    let (x1, y1) = positions_[edge_.src_];
    let (x2, y2) = positions_[edge_.dst_];
    let width = (0.7 + (edge_.count_ as f64).ln_1p() * 0.35).min(2.4);
    let title = format_in_!(
        alloc_,
        "{} --{}x{}--> {}",
        nodes_[edge_.src_].full_path_,
        class,
        edge_.count_,
        nodes_[edge_.dst_].full_path_
    );
    if edge_.src_ == edge_.dst_ {
        let r = frame_.node_r_ + 5.0;
        let x_a = x1 + frame_.node_r_ * 0.6;
        let y_a = y1 - frame_.node_r_ * 0.6;
        let x_b = x1 - frame_.node_r_ * 0.6;
        let y_b = y1 - frame_.node_r_ * 0.6;
        let _ = writeln!(
            svg_,
            r##"<g class="edge"><title>{}</title><path d="M {x_a:.1} {y_a:.1} C {:.1} {:.1}, {:.1} {:.1}, {x_b:.1} {y_b:.1}" fill="none" stroke="{color}" stroke-width="{width:.2}" stroke-opacity="0.55" marker-end="url(#arrow-{class})"/></g>"##,
            xml_escape_(&title, alloc_),
            x1 + r * 1.8,
            y1 - r * 2.0,
            x1 - r * 1.8,
            y1 - r * 2.0,
        );
        return;
    }
    let dx = x2 - x1;
    let dy = y2 - y1;
    let dist = (dx * dx + dy * dy).sqrt();
    if dist < 1.0 {
        return;
    }
    let ux = dx / dist;
    let uy = dy / dist;
    let sx = x1 + ux * (frame_.node_r_ + 1.0);
    let sy = y1 + uy * (frame_.node_r_ + 1.0);
    let ex = x2 - ux * (frame_.node_r_ + 2.0);
    let ey = y2 - uy * (frame_.node_r_ + 2.0);
    let _ = writeln!(
        svg_,
        r##"<g class="edge"><title>{}</title><path d="M {sx:.1} {sy:.1} L {ex:.1} {ey:.1}" fill="none" stroke="{color}" stroke-width="{width:.2}" stroke-opacity="0.55" marker-end="url(#arrow-{class})"/></g>"##,
        xml_escape_(&title, alloc_)
    );
}

/// 按关系种类与端点排序后写入全部边。
fn write_edges_<A: AllocatorClone>(
    svg_: &mut AbsString<A>,
    nodes_: &[TypeNode_<A>],
    edges_: &[EdgeData_<A>],
    frame_: &Frame_,
    positions_: &[(f64, f64)],
    alloc_: &A,
) {
    let mut edges_sorted: Vec<&EdgeData_<A>, A> = collect_in_(alloc_, edges_.iter());
    edges_sorted.sort_by(|left, right| {
        relation_style_(left.kind_)
            .0
            .cmp(relation_style_(right.kind_).0)
            .then_with(|| left.src_.cmp(&right.src_))
            .then_with(|| left.dst_.cmp(&right.dst_))
    });
    for edge in edges_sorted {
        write_edge_(svg_, nodes_, frame_, positions_, edge, alloc_);
    }
}

/// 写入虚拟 ROOT 节点。
fn write_root_node_<A: AllocatorClone>(svg_: &mut AbsString<A>, layout_: &Layout_<A>, frame_: &Frame_) {
    if !layout_.virtual_root_ {
        return;
    }
    let _ = writeln!(
        svg_,
        r##"<g class="node layout-root-node"><title>ROOT：布局根节点，不是 cidb 中的类型/函数符号</title><rect x="{:.1}" y="{:.1}" width="24" height="24" rx="5" fill="#334155" stroke="#0f172a"/><text x="{:.1}" y="{:.1}" text-anchor="middle" font-size="9" fill="#ffffff">ROOT</text></g>"##,
        frame_.center_x_ - 12.0,
        frame_.center_y_ - 12.0,
        frame_.center_x_,
        frame_.center_y_ + 3.0
    );
}

/// 节点填充色。
fn node_fill_<A: AllocatorClone>(
    node_: &TypeNode_<A>,
    color_by_: ColorBy_,
    tag_colors_: &BTreeMap<AbsString<A>, AbsString<A>, A>,
    alloc_: &A,
) -> AbsString<A> {
    if node_.external_ {
        return AbsString::from_str_in("#334155", A::clone(alloc_));
    }
    match color_by_ {
        ColorBy_::Kind => {
            AbsString::from_str_in(kind_style_(node_.kind_).1, A::clone(alloc_))
        }
        ColorBy_::Layer => node_
            .layer_
            .as_ref()
            .and_then(|value| tag_colors_.get(value))
            .cloned()
            .unwrap_or_else(|| AbsString::from_str_in("#94a3b8", A::clone(alloc_))),
        ColorBy_::Domain => node_
            .domain_
            .as_ref()
            .and_then(|value| tag_colors_.get(value))
            .cloned()
            .unwrap_or_else(|| AbsString::from_str_in("#94a3b8", A::clone(alloc_))),
    }
}

/// 节点显示标签（过长时截断）。
fn node_label_<A: AllocatorClone>(node_: &TypeNode_<A>, alloc_: &A) -> AbsString<A> {
    let mut label = node_.name_.clone();
    if label.chars().count() > 28usize {
        let mut truncated = AbsString::new_in(A::clone(alloc_));
        for ch in label.chars().take(27usize) {
            truncated.push(ch);
        }
        truncated.push('…');
        label = truncated;
    }
    label
}

/// 节点标签相对位置。
fn node_label_anchor_<A: AllocatorClone>(
    node_: &TypeNode_<A>,
    x_: f64,
    y_: f64,
    node_r_: f64,
) -> (f64, f64, &'static str) {
    let dx = node_.x_;
    let dy = node_.y_;
    let norm = (dx * dx + dy * dy).sqrt();
    if norm < 1e-6 {
        (x_ + node_r_ + 4.0, y_ + 3.0, "start")
    } else {
        (
            x_ + dx / norm * (node_r_ + 4.0),
            y_ + dy / norm * (node_r_ + 4.0) + 3.0,
            if dx >= 0.0 { "start" } else { "end" },
        )
    }
}

/// 节点 title 文本（路径、种类与 arch 标签）。
fn node_title_<A: AllocatorClone>(node_: &TypeNode_<A>, alloc_: &A) -> AbsString<A> {
    let mut tags = AbsString::new_in(A::clone(alloc_));
    if let Some(layer) = &node_.layer_ {
        let _ = write!(tags, "layer={layer} ");
    }
    if let Some(domain) = &node_.domain_ {
        let _ = write!(tags, "domain={domain} ");
    }
    if let Some(ability) = &node_.ability_ {
        let _ = write!(tags, "ability={ability} ");
    }
    if node_.external_ {
        format_in_!(alloc_, "{}\n外部 crate（遍历终点）", node_.full_path_)
    } else {
        format_in_!(
            alloc_,
            "{}\nkind={:?}\n{}",
            node_.full_path_,
            node_.kind_,
            if tags.is_empty() {
                "（无 arch 标签）"
            } else {
                tags.trim()
            }
        )
    }
}

/// 写入全部类型节点与外部 crate 节点。
fn write_nodes_<A: AllocatorClone>(
    svg_: &mut AbsString<A>,
    nodes_: &[TypeNode_<A>],
    positions_: &[(f64, f64)],
    frame_: &Frame_,
    color_by_: ColorBy_,
    tag_colors_: &BTreeMap<AbsString<A>, AbsString<A>, A>,
    alloc_: &A,
) {
    let node_r = frame_.node_r_;
    for (index, node_) in nodes_.iter().enumerate() {
        let (x, y) = positions_[index];
        let fill = node_fill_(node_, color_by_, tag_colors_, alloc_);
        let label = node_label_(node_, alloc_);
        let (lx, ly, anchor) = node_label_anchor_(node_, x, y, node_r);
        let title = node_title_(node_, alloc_);
        if node_.external_ {
            let _ = writeln!(
                svg_,
                r##"<g class="node external-node"><title>{}</title><rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="2" fill="{fill}" stroke="#ffffff" stroke-width="1.2"/><text x="{lx:.1}" y="{ly:.1}" text-anchor="{anchor}" class="label">{}</text></g>"##,
                xml_escape_(&title, alloc_),
                x - node_r,
                y - node_r,
                node_r * 2.0,
                node_r * 2.0,
                xml_escape_(&label, alloc_)
            );
            continue;
        }
        let _ = writeln!(
            svg_,
            r##"<g class="node"><title>{}</title><circle cx="{x:.1}" cy="{y:.1}" r="{node_r}" fill="{fill}" stroke="#ffffff" stroke-width="1.2"/><text x="{lx:.1}" y="{ly:.1}" text-anchor="{anchor}" class="label">{}</text></g>"##,
            xml_escape_(&title, alloc_),
            xml_escape_(&label, alloc_)
        );
    }
}

/// 写入单组件布局的根类型标记。
fn write_root_marker_<A: AllocatorClone>(
    svg_: &mut AbsString<A>,
    layout_: &Layout_<A>,
    frame_: &Frame_,
    positions_: &[(f64, f64)],
) {
    if layout_.virtual_root_ || layout_.component_roots_.is_empty() {
        return;
    }
    let root = layout_.component_roots_[0];
    if root < positions_.len() {
        let (x, y) = positions_[root];
        let _ = writeln!(
            svg_,
            r##"<circle cx="{x:.1}" cy="{y:.1}" r="{:.1}" fill="none" stroke="#0f172a" stroke-width="1.2" stroke-dasharray="3 3"/>"##,
            frame_.node_r_ + 4.0
        );
    }
}

/// 构造图并在代码中渲染 SVG。
pub(super) fn render_svg_<A: AllocatorClone>(
    nodes_: &[TypeNode_<A>],
    edges_: &[EdgeData_<A>],
    stats_: &GraphStats_<A>,
    layout_: &Layout_<A>,
    color_by_: ColorBy_,
    alloc_: &A,
) -> AbsString<A> {
    let legend_ = build_legend_(nodes_, edges_, color_by_, alloc_);
    let frame_ = build_frame_(layout_, &legend_);
    let positions_ = positions_(nodes_, &frame_, alloc_);
    let mut svg = AbsString::new_in(A::clone(alloc_));
    write_svg_open_(&mut svg, &frame_);
    write_legend_(&mut svg, &frame_, &legend_, stats_, layout_, color_by_, alloc_);
    write_markers_(&mut svg, &legend_.edge_kinds_);
    write_root_links_(&mut svg, layout_, &frame_, &positions_);
    write_edges_(&mut svg, nodes_, edges_, &frame_, &positions_, alloc_);
    write_root_node_(&mut svg, layout_, &frame_);
    write_nodes_(
        &mut svg,
        nodes_,
        &positions_,
        &frame_,
        color_by_,
        &legend_.tag_colors_,
        alloc_,
    );
    write_root_marker_(&mut svg, layout_, &frame_, &positions_);
    let _ = writeln!(svg, "</svg>");
    svg
}
