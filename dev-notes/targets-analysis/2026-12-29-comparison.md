# 高价值目标分析：v20 基线与 v21 多档位对比（2026-12-29）

## 保存的报告

- 上一版（v20，旧 `targets/1`、全量口径）：`2026-12-29-v20-baseline.json`
- 本次（v21，`targets/2`、production 作用域、五个档位与共识）：`2026-12-29-v21-production-profile-targets.json`

## 数据版本

| 项目 | v20 基线 | v21 本次 |
| --- | ---: | ---: |
| 索引版本 | 20 | 21 |
| 符号数 | 2047 | 2100 |
| 关系数 | 32546 | 33419 |
| 算法版本 | targets/1 | targets/2 |
| 作用域 | 旧全量（无 scope） | production（默认） |
| 候选数 | 1521 | 1395（production）/ 1569（all） |
| 分组 total | 149 / 207 / 75 / 246 | 128 / 180 / 67 / 150 / external_surface 117 |

v21 新增了 `external_surface`（public 低内部扇入与测试入口）、cfg/test 条件与 production/test 作用域；v20 报告中的测试代码与 public 低内部扇入符号当时仍混在四类中。

## 差异判定方法

1. 符号身份使用 `(file, kind, path)`，不使用名字，避免同名误配。
2. 对每个类别计算集合 Jaccard：`|A∩B| / |A∪B|`。
3. 对每类前 20 名计算 Top-20 重合率：共同前 20 数量 / 20。
4. 对同类别共同符号计算名次 Spearman 相关系数。
5. 统计共同符号的类别迁移率（分类是否改变）。
6. 对多档位：两两档位集合 Jaccard，以及共识响应的 `category_support`（与主档位分类一致比例）分布。

本文采用的“差异大/中/小”经验阈值（不是通用标准，仅为本报告的判定约定）：

- Jaccard：≥0.8 小，0.5–0.8 中，<0.5 大；
- Top-20 重合率：≥0.8 小，0.5–0.8 中，<0.5 大；
- Spearman：≥0.8 认为名次一致性好。

## 基线 vs 本次 production 默认档位

| 类别 | Jaccard | Top-20 重合 | Spearman | 共同符号 |
| --- | ---: | ---: | ---: | ---: |
| high_in_low_out | 0.649 | 0.85 | 0.965 | 109 |
| low_in_high_out | 0.759 | 0.90 | 0.997 | 167 |
| high_in_high_out | 0.632 | 0.95 | 0.986 | 55 |
| low_in_low_out | 0.467 | 0.75 | 0.927 | 126 |
| **全部条目** | **0.632** | 平均 0.863 | — | 511 |

共同符号 511 个，其中 54 个（10.6%）发生类别迁移。整体集合差异中等，双低差异大；但 Top-20 头部差异小、同类别名次一致性很高。

基线 vs 当前 **all** 作用域（尽量还原旧的全量宇宙）：

| 类别 | Jaccard | Top-20 重合 | Spearman |
| --- | ---: | ---: | ---: |
| high_in_low_out | 0.961 | 1.00 | 0.990 |
| low_in_high_out | 0.813 | 0.90 | 0.997 |
| high_in_high_out | 0.962 | 0.90 | 0.975 |
| low_in_low_out | 0.719 | 0.75 | 1.000 |
| **全部条目** | **0.806** | 平均 0.887 | — |

基线 677 个条目全部包含在当前 all 的 840 个条目内（新增的 246 个 `external_surface` 与 53 个新符号带来的条目）；类别迁移 101/677（14.9%），主要流向新的 `external_surface`。这说明 v20→v21 的集合差异大部分来自作用域/可见性语义升级和新代码，而不是权重档位。

当前 production 默认 vs 当前 all 默认：整体 Jaccard 0.684，`external_surface` Jaccard 0.365；即默认 production 改变的主要是测试样本与边界分组的尾部。

## 五个档位的分别结果（production）

| 档位 | HL | LH | HH | LL | external_surface |
| --- | ---: | ---: | ---: | ---: | ---: |
| default | 128 | 180 | 67 | 150 | 117 |
| structural | 146 | 156 | 98 | 145 | 116 |
| call_usage | 101 | 212 | 54 | 176 | 126 |
| syntax | 117 | 179 | 68 | 148 | 112 |
| perturbed | 119 | 195 | 45 | 152 | 129 |

两两档位整体 Jaccard 范围 0.620–0.945；分类别范围：

- high_in_low_out：0.525–0.930
- low_in_high_out：0.426–0.994
- **high_in_high_out：0.078–0.753**（结构档位 vs 调用档位仅 0.078）
- **low_in_low_out：0.820–0.990**（几乎不受权重影响）
- external_surface：0.646–0.907

五个档位合计 642 个 production 主分组条目：439 个（68.4%）在所有档位保持同分类，平均 `category_support=0.913`。按类别：

| 类别 | 条目 | support=1 | 比例 |
| --- | ---: | ---: | ---: |
| high_in_low_out | 128 | 83 | 64.8% |
| low_in_high_out | 180 | 110 | 61.1% |
| high_in_high_out | 67 | 9 | 13.4% |
| low_in_low_out | 150 | 145 | 96.7% |
| external_surface | 117 | 92 | 78.6% |

## 多档位共识下的高价值目标摘要

- **高扇入 + 低扇出（稳定锚点）**：`cidb::error::DbError`、`cqb_rs_scan::span::SourcePath::as_str`、`cqb_rs_scan::span::SourcePath::from_str_in`、`cqb_core::indexing::symbol::model::RelationKind`、`cqb_navi::gui::tabs::PaneId_`、`cqb_core::indexing::model::DeclKind` 等均 support=1，且默认档位与共识名次一致。
- **低扇入 + 高扇出（稳定编排入口）**：`cqb_navi::run_async_`、`cidb::store::tags::WorkerState_::tag_gaps_`、`cqb_rs_scan::syntax::full::walk::Builder_::walk_item_`、`cidb::store::tags::WorkerState_::tag_occurrences_`、`cqb_svr::target_handlers::handle_targets_`、`cidb::query::search::WorkerState_::search_` 等 support=1。
- **高扇入 + 高扇出（权重敏感优化目标）**：`cqb_navi::gui::app::AppState_`（默认/五档位共识第 1，support=1）、`cidb::store::state::WorkerState_`、`cqb_rs_scan::model::FileOutline`、`cidb::db::IndexDb`、`cqb_navi::report::AnalysisSections_` 是稳定首选；但 67 个 HH 中仅 9 个五档位分类一致，其余 58 个至少在一个档位改变分类，说明大多数双高需要按档位证据复核，不能只看单次排名。
- **低扇入 + 低扇出**：145/150 在五档位分类一致，但其中仍包含 `search_order_`、`Params_::new_`、`escape_lucene_word_` 这类在 `format!` 中真实调用但 Call 关系未解析的误报；高稳定性不等于语义上真的无用，仍需源码核验。
- **external_surface**：顶部为 `cqb_rs_analyze::targets::analyze_targets_consensus`、`cqb_core::indexing::diff::diff_declarations`、`cidb::db::IndexDb::tag_review` 等；它们是 public/测试边界，不应作为低价值/死代码处理。

## 结论

1. **头部目标差异小，完整清单差异中等偏大**：基线 vs 当前 production 的整体 Jaccard 0.632、双低 0.467（大），但 Top-20 重合 0.75–0.95、同类别名次相关 0.927–0.997。
2. **差异主要来自语义升级和代码版本，不是扇入/扇出权重**：基线 vs 当前 all 整体 Jaccard 0.806，基线所有目标仍全部存在；测试排除和 public 边界把大量条目移入 `external_surface`。
3. **权重档位最影响双高，最不影响双低**：HH 的五档位分类支持率仅 13.4%，LL 达 96.7%。因此共识排名/`category_support` 适合用来识别“权重敏感的双高优化目标”，而不适合单独证明双低目标真的无用。
