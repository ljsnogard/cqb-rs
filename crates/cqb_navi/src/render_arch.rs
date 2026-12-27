//! cqb_graph 的声明架构单图渲染。

use core::alloc::AllocatorClone;
use std::{
    alloc::Global,
    collections::{BTreeMap, BTreeSet},
    f64::consts::PI,
    fmt::Write as _,
};

use abs_str::String as AbsString;

use crate::{
    alloc_util::collect_in_,
    architecture_layout::ArchitectureLayout_,
    graph::{EdgeData_, GraphStats_, TypeNode_},
    render::{PALETTE_, xml_escape_},
};

/// 架构渲染几何与图例参数。
struct ArchFrame_<A: AllocatorClone = Global> {
    domain_colors_: BTreeMap<AbsString<A>, AbsString<A>, A>,
    ring_lines_: Vec<AbsString<A>, A>,
    notes_: Vec<AbsString<A>, A>,
    legend_height_: f64,
    width_: f64,
    height_: f64,
    center_x_: f64,
    center_y_: f64,
    node_r_: f64,
}

/// 图例中的说明行。
fn arch_notes_<A: AllocatorClone>(
    layout_: &ArchitectureLayout_<A>,
    alloc_: &A,
) -> Vec<AbsString<A>, A> {
    let mut notes: Vec<AbsString<A>, A> = Vec::new_in(A::clone(alloc_));
    notes.push(AbsString::from_str_in(
        "扇区：ability（按所在 domain 的类型/函数多数 ability 取主扇区）",
        A::clone(alloc_),
    ));
    notes.push(AbsString::from_str_in(
        "颜色：domain；灰色=未标注测试/关联类型；深灰方块=外部 crate（最外环）",
        A::clone(alloc_),
    ));
    notes.push(AbsString::from_str_in(
        "边：灰色细线，悬停显示关系种类与次数；外部 crate 边为虚线",
        A::clone(alloc_),
    ));
    if layout_.unclassified_radius_.is_some() {
        notes.push(AbsString::from_str_in(
            "外环：unclassified（未标注测试/关联类型）",
            A::clone(alloc_),
        ));
    }
    if layout_.external_radius_.is_some() {
        notes.push(AbsString::from_str_in(
            "最外环：external crates",
            A::clone(alloc_),
        ));
    }
    notes
}

/// 计算架构单图的画布、图例与颜色映射。
fn build_arch_frame_<A: AllocatorClone>(
    nodes_: &[TypeNode_<A>],
    layout_: &ArchitectureLayout_<A>,
    alloc_: &A,
) -> ArchFrame_<A> {
    let mut domains: BTreeSet<AbsString<A>, A> = BTreeSet::new_in(A::clone(alloc_));
    for node in nodes_ {
        if node.external_ {
            continue;
        }
        if let Some(domain) = node.domain_.clone() {
            domains.insert(domain);
        }
    }
    let mut domain_colors_: BTreeMap<AbsString<A>, AbsString<A>, A> =
        BTreeMap::new_in(A::clone(alloc_));
    for (index, domain) in domains.into_iter().enumerate() {
        domain_colors_.insert(
            domain,
            AbsString::from_str_in(
                PALETTE_[index % PALETTE_.len()],
                A::clone(alloc_),
            ),
        );
    }
    let mut ring_lines_: Vec<AbsString<A>, A> = Vec::new_in(A::clone(alloc_));
    for ring in &layout_.rings_ {
        ring_lines_.push(ring.label_.clone());
    }
    let notes_ = arch_notes_(layout_, alloc_);
    let domain_rows = domain_colors_.len().div_ceil(4usize);
    let legend_lines = 1usize + ring_lines_.len() + domain_rows + notes_.len();
    let legend_height_ = 18.0_f64 + 22.0_f64 * legend_lines as f64 + 8.0_f64;
    let chart_radius = (layout_.max_radius_ + 260.0_f64).max(360.0_f64);
    let width_ = (chart_radius * 2.0_f64).max(1400.0_f64);
    let center_x_ = width_ / 2.0_f64;
    let center_y_ = 40.0_f64 + legend_height_ + 30.0_f64 + chart_radius;
    let height_ = center_y_ + chart_radius + 30.0_f64;
    ArchFrame_ {
        domain_colors_,
        ring_lines_,
        notes_,
        legend_height_,
        width_,
        height_,
        center_x_,
        center_y_,
        node_r_: 8.5_f64,
    }
}

/// 写入 SVG 头、样式、箭头定义、背景与标题。
fn write_arch_open_<A: AllocatorClone>(svg_: &mut AbsString<A>, frame_: &ArchFrame_<A>) {
    let width = frame_.width_;
    let height = frame_.height_;
    let center_x = frame_.center_x_;
    let _ = writeln!(
        svg_,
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
        svg_,
        r##"<rect x="0" y="0" width="{width:.0}" height="{height:.0}" fill="#ffffff"/>"##
    );
    let _ = writeln!(
        svg_,
        r##"<text x="{center_x:.1}" y="28" text-anchor="middle" class="title">CQB-rs type graph — layer 环 × ability 扇区 × domain 着色</text>"##
    );
}

/// 写入图例标题、统计与层环说明，返回下一个 y 坐标。
fn write_arch_legend_head_<A: AllocatorClone>(
    svg_: &mut AbsString<A>,
    frame_: &ArchFrame_<A>,
    stats_: &GraphStats_<A>,
    alloc_: &A,
) -> f64 {
    let legend_w = (frame_.width_ - 40.0_f64).min(1200.0_f64);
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
    ly += 22.0_f64;
    for line in &frame_.ring_lines_ {
        let _ = writeln!(
            svg_,
            r##"<text x="32" y="{ly:.1}" class="legend">环：{}</text>"##,
            xml_escape_(line, alloc_)
        );
        ly += 22.0_f64;
    }
    ly
}

/// 写入 domain 颜色图例行，返回下一个 y 坐标。
fn write_arch_domain_rows_<A: AllocatorClone>(
    svg_: &mut AbsString<A>,
    frame_: &ArchFrame_<A>,
    mut ly_: f64,
    alloc_: &A,
) -> f64 {
    let domain_labels: Vec<&AbsString<A>, A> =
        collect_in_(alloc_, frame_.domain_colors_.keys());
    for row in domain_labels.chunks(4usize) {
        let mut lx = 32.0_f64;
        for domain in row {
            let color = frame_
                .domain_colors_
                .get(*domain)
                .map(|color| color.as_str())
                .unwrap_or("#94a3b8");
            let _ = writeln!(
                svg_,
                r##"<circle cx="{lx:.1}" cy="{:.1}" r="5" fill="{color}"/><text x="{:.1}" y="{ly_:.1}" class="legend">{}</text>"##,
                ly_ - 4.0_f64,
                lx + 10.0_f64,
                xml_escape_(domain.as_str(), alloc_)
            );
            lx += 210.0_f64;
        }
        ly_ += 22.0_f64;
    }
    ly_
}

/// 写入图例说明行。
fn write_arch_notes_<A: AllocatorClone>(
    svg_: &mut AbsString<A>,
    frame_: &ArchFrame_<A>,
    mut ly_: f64,
    alloc_: &A,
) {
    for note in &frame_.notes_ {
        let _ = writeln!(
            svg_,
            r##"<text x="32" y="{ly_:.1}" class="legend">{}</text>"##,
            xml_escape_(note, alloc_)
        );
        ly_ += 22.0_f64;
    }
}

/// 写入图例整体。
fn write_arch_legend_<A: AllocatorClone>(
    svg_: &mut AbsString<A>,
    frame_: &ArchFrame_<A>,
    stats_: &GraphStats_<A>,
    alloc_: &A,
) {
    let ly = write_arch_legend_head_(svg_, frame_, stats_, alloc_);
    let ly = write_arch_domain_rows_(svg_, frame_, ly, alloc_);
    write_arch_notes_(svg_, frame_, ly, alloc_);
}

/// 写入平移组、ability 扇区路径。
fn write_arch_sectors_<A: AllocatorClone>(
    svg_: &mut AbsString<A>,
    layout_: &ArchitectureLayout_<A>,
    frame_: &ArchFrame_<A>,
    alloc_: &A,
) {
    let _ = writeln!(
        svg_,
        r##"<g transform="translate({:.1},{:.1})">"##,
        frame_.center_x_,
        frame_.center_y_
    );
    let project_outer = layout_
        .rings_
        .last()
        .map(|ring| ring.radius_)
        .unwrap_or(0.0_f64);
    if project_outer <= 0.0_f64 {
        return;
    }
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
        let title = format_in_!(
            alloc_,
            "ability 扇区：{}（{} 个类型）",
            sector.label_,
            sector.count_
        );
        let _ = writeln!(
            svg_,
            r##"<path d="M 0 0 L {x1:.1} {y1:.1} A {radius:.1} {radius:.1} 0 {large_arc} 1 {x2:.1} {y2:.1} Z" fill="{fill}" stroke="#e2e8f0" stroke-width="1"><title>{}</title></path>"##,
            xml_escape_(&title, alloc_)
        );
    }
}

/// 写入层环、未分类环与外部 crate 环。
fn write_arch_rings_<A: AllocatorClone>(
    svg_: &mut AbsString<A>,
    layout_: &ArchitectureLayout_<A>,
    alloc_: &A,
) {
    for ring in &layout_.rings_ {
        let _ = writeln!(
            svg_,
            r##"<circle cx="0" cy="0" r="{:.1}" fill="none" stroke="#cbd5e1" stroke-width="1.1"><title>{}</title></circle>"##,
            ring.radius_,
            xml_escape_(&ring.label_, alloc_)
        );
    }
    if let Some(radius) = layout_.unclassified_radius_ {
        let _ = writeln!(
            svg_,
            r##"<circle cx="0" cy="0" r="{radius:.1}" fill="none" stroke="#cbd5e1" stroke-width="1" stroke-dasharray="4 4"><title>unclassified（未标注测试/关联类型）</title></circle>"##
        );
    }
    if let Some(radius) = layout_.external_radius_ {
        let _ = writeln!(
            svg_,
            r##"<circle cx="0" cy="0" r="{radius:.1}" fill="none" stroke="#94a3b8" stroke-width="1" stroke-dasharray="6 4"><title>external crates（最外环）</title></circle>"##
        );
    }
}

/// 写入架构图的全部边。
fn write_arch_edges_<A: AllocatorClone>(
    svg_: &mut AbsString<A>,
    nodes_: &[TypeNode_<A>],
    edges_: &[EdgeData_<A>],
    layout_: &ArchitectureLayout_<A>,
    frame_: &ArchFrame_<A>,
    alloc_: &A,
) {
    let node_r = frame_.node_r_;
    let _ = writeln!(svg_, r##"<g class="edges">"##);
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
        let external = nodes_[edge.src_].external_ || nodes_[edge.dst_].external_;
        let stroke = if external { "#64748b" } else { "#94a3b8" };
        let dash = if external {
            r##" stroke-dasharray="4 3""##
        } else {
            ""
        };
        let stroke_width = 0.5_f64 + (edge.count_ as f64).log2().min(3.0_f64) * 0.35_f64;
        let title = format_in_!(
            alloc_,
            "{} --{} x{}--> {}",
            nodes_[edge.src_].full_path_,
            edge.kind_.name(),
            edge.count_,
            nodes_[edge.dst_].full_path_
        );
        let _ = writeln!(
            svg_,
            r##"<line x1="{start_x:.1}" y1="{start_y:.1}" x2="{end_x:.1}" y2="{end_y:.1}" stroke="{stroke}" stroke-opacity="0.25" stroke-width="{stroke_width:.2}"{dash} marker-end="url(#arch-arrow)" class="edge"><title>{}</title></line>"##,
            xml_escape_(&title, alloc_)
        );
    }
    let _ = writeln!(svg_, r##"</g>"##);
}

/// 架构图节点填充色。
fn arch_node_fill_<A: AllocatorClone>(
    node_: &TypeNode_<A>,
    frame_: &ArchFrame_<A>,
    alloc_: &A,
) -> AbsString<A> {
    if node_.external_ {
        return AbsString::from_str_in("#334155", A::clone(alloc_));
    }
    node_
        .domain_
        .as_ref()
        .and_then(|domain| frame_.domain_colors_.get(domain))
        .cloned()
        .unwrap_or_else(|| AbsString::from_str_in("#94a3b8", A::clone(alloc_)))
}

/// 架构图节点显示标签（过长时截断）。
fn arch_node_label_<A: AllocatorClone>(node_: &TypeNode_<A>, alloc_: &A) -> AbsString<A> {
    let mut label = node_.name_.clone();
    if label.chars().count() > 20usize {
        let mut truncated = AbsString::new_in(A::clone(alloc_));
        for ch in label.chars().take(19usize) {
            truncated.push(ch);
        }
        truncated.push('…');
        label = truncated;
    }
    label
}

/// 架构图节点标签相对位置。
fn arch_label_anchor_<A: AllocatorClone>(
    node_: &TypeNode_<A>,
    x_: f64,
    y_: f64,
    node_r_: f64,
) -> (f64, f64, &'static str) {
    let norm = (x_ * x_ + y_ * y_).sqrt();
    if node_.external_ || norm < 1e-6_f64 {
        (x_ + node_r_ + 4.0_f64, y_ + 3.5_f64, "start")
    } else {
        (
            x_ + x_ / norm * (node_r_ + 4.0_f64),
            y_ + y_ / norm * (node_r_ + 4.0_f64) + 3.5_f64,
            if x_ >= 0.0_f64 { "start" } else { "end" },
        )
    }
}

/// 架构图节点 title 文本。
fn arch_node_title_<A: AllocatorClone>(node_: &TypeNode_<A>, alloc_: &A) -> AbsString<A> {
    if node_.external_ {
        return format_in_!(
            alloc_,
            "{}\n外部 crate（最外环，遍历终点）",
            node_.full_path_
        );
    }
    let abilities = if node_.abilities_.is_empty() {
        node_
            .ability_
            .clone()
            .unwrap_or_else(|| AbsString::new_in(A::clone(alloc_)))
    } else {
        let mut joined = AbsString::new_in(A::clone(alloc_));
        for (index, ability) in node_.abilities_.iter().enumerate() {
            if index > 0usize {
                joined.push_str(", ");
            }
            joined.push_str(ability.as_str());
        }
        joined
    };
    format_in_!(
        alloc_,
        "{}\nkind={:?}\nlayer={}\ndomain={}\nabilities={}\n主扇区 ability={}\n{}",
        node_.full_path_,
        node_.kind_,
        node_.layer_.as_deref().unwrap_or("（无）"),
        node_.domain_.as_deref().unwrap_or("（无）"),
        if abilities.is_empty() {
            "（无）"
        } else {
            abilities.as_str()
        },
        node_.sector_ability_.as_deref().unwrap_or("（无）"),
        if node_.layer_.is_none() {
            "（未分类：测试/关联类型）"
        } else {
            ""
        }
    )
}

/// 写入架构图节点。
fn write_arch_nodes_<A: AllocatorClone>(
    svg_: &mut AbsString<A>,
    nodes_: &[TypeNode_<A>],
    layout_: &ArchitectureLayout_<A>,
    frame_: &ArchFrame_<A>,
    alloc_: &A,
) {
    let node_r = frame_.node_r_;
    for (index, node_) in nodes_.iter().enumerate() {
        let Some(&(x, y)) = layout_.positions_.get(index) else {
            continue;
        };
        let fill = arch_node_fill_(node_, frame_, alloc_);
        let label = arch_node_label_(node_, alloc_);
        let (lx, ly, anchor) = arch_label_anchor_(node_, x, y, node_r);
        let title = arch_node_title_(node_, alloc_);
        if node_.external_ {
            let _ = writeln!(
                svg_,
                r##"<g class="node external-node"><rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" rx="2" fill="{fill}" stroke="#ffffff" stroke-width="1.2"><title>{}</title></rect><text x="{lx:.1}" y="{ly:.1}" text-anchor="{anchor}" class="label">{}</text></g>"##,
                x - node_r,
                y - node_r,
                node_r * 2.0_f64,
                node_r * 2.0_f64,
                xml_escape_(&title, alloc_),
                xml_escape_(&label, alloc_)
            );
        } else {
            let _ = writeln!(
                svg_,
                r##"<g class="node"><circle cx="{x:.1}" cy="{y:.1}" r="{node_r:.1}" fill="{fill}" stroke="#ffffff" stroke-width="1.2"><title>{}</title></circle><text x="{lx:.1}" y="{ly:.1}" text-anchor="{anchor}" class="label">{}</text></g>"##,
                xml_escape_(&title, alloc_),
                xml_escape_(&label, alloc_)
            );
        }
    }
}

/// 写入扇区标签并闭合平移组。
fn write_arch_sector_labels_<A: AllocatorClone>(
    svg_: &mut AbsString<A>,
    layout_: &ArchitectureLayout_<A>,
    alloc_: &A,
) {
    let label_radius = layout_.max_radius_ + 28.0_f64;
    for sector in &layout_.sectors_ {
        let middle = (sector.start_ + sector.end_) / 2.0_f64;
        let x = label_radius * middle.cos();
        let y = label_radius * middle.sin();
        let label = format_in_!(
            alloc_,
            "{}（{}）",
            sector.label_,
            sector.count_
        );
        let _ = writeln!(
            svg_,
            r##"<text x="{x:.1}" y="{y:.1}" text-anchor="middle" class="sector-label">{}</text>"##,
            xml_escape_(&label, alloc_)
        );
    }
}

/// 主流程。
/// 渲染声明架构单图：层环 × ability 扇区 × domain 着色，外部 crate 位于最外环。
pub(super) fn render_architecture_svg_<A: AllocatorClone>(
    nodes_: &[TypeNode_<A>],
    edges_: &[EdgeData_<A>],
    stats_: &GraphStats_<A>,
    layout_: &ArchitectureLayout_<A>,
    alloc_: &A,
) -> AbsString<A> {
    let frame_ = build_arch_frame_(nodes_, layout_, alloc_);
    let mut svg = AbsString::new_in(A::clone(alloc_));
    write_arch_open_(&mut svg, &frame_);
    write_arch_legend_(&mut svg, &frame_, stats_, alloc_);
    write_arch_sectors_(&mut svg, layout_, &frame_, alloc_);
    write_arch_rings_(&mut svg, layout_, alloc_);
    write_arch_edges_(&mut svg, nodes_, edges_, layout_, &frame_, alloc_);
    write_arch_nodes_(&mut svg, nodes_, layout_, &frame_, alloc_);
    write_arch_sector_labels_(&mut svg, layout_, alloc_);
    let _ = writeln!(svg, r##"</g>"##);
    svg.push_str("</svg>\n");
    svg
}
