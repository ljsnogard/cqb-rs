# 高价值目标分析（Issue #15）

## Issue 索引

- **#15**：高价值目标分析：`cqb_rs_analyze`（Rust 类型结构分析库）与 `cqb_svr POST /targets`
  - 状态：实现完成（2026-12-29；API 形状、算法与验收标准见 issue 正文与验证评论）
  - 链接：https://github.com/ljsnogard/cqb-rs/issues/15

## 边界判断（定稿于 #15）

- `cqb_rs_analyze` 定位为**项目工程维度的 rust-analyzer**：只对 Rust 类型系统自身的结构信息建模并实现分析算法。
- 在范围内：分析图模型、关系权重、可扩展度数公式、结构指标与图算法。
- 不在范围内：`cidb`/SQL、`revision` 解析、HTTP/UDS、JSON 协议、CLI/GUI/渲染/SARIF、`domain`/`layer`/`ability` 架构标签与聚类、Git 采集。
- **不以迁移 `cqb_navi` 为目标**；`cqb_navi` 保持原位，本 issue 未改动其代码。
- 依赖方向：`cqb_rs_analyze → cqb_core`（仅模型类型）；`cqb_svr → cidb + cqb_core + cqb_rs_analyze`。
- wire 类型中的 `BTreeMap` 容器壳使用 `Global` allocator（键/值仍按 `A` 分配），沿用 #14 对 denco 嵌套子机 `AllocatorClone` 边界的决定；分析 crate 自有容器保持 allocator 泛型。

## 实现摘要

- **`cqb_rs_analyze`**：新增纯分析 crate。
  - `AnalysisGraph`/`AnalysisSymbol`/`AnalysisRelation` 从版本快照构造分析图；关系按 `(source, target, kind, resolution)` 归并并记录 `occurrences`，建立入/出邻接索引。
  - `RelationWeights` 提供默认权重（`contains=0, impl=2, uses=0.5, calls=2, type_ref=1, depends=0.5, type_contains=4, signature_depends=3.5, type_depends=3, external_depends=0`）。
  - `DegreeFormula` 扩展点：每个符号/方向从 `Accumulator: Default` 开始，逐项 `add` 更新状态，`finish` 输出 `DegreeValue`（数值 + 按关系种类分解）；默认实现 `WeightedDegree`，新增公式无需改图遍历/分类/排序。
  - `analyze_targets`：按候选种类计算扇入/扇出，默认阈值取候选值 p25/p75，支持逐字段覆盖；`value ≤ low → Low`、`value ≥ high → High`、中段不进入列表，`low == high` 退化为二值切分；输出四类分组、稳定排序与统计。
- **`cqb_core`**：新增 `cqb_core::indexing::query::targets` 协议类型与常量（`TargetsRequest`/`TargetsResponse`/`TargetGroup`/`TargetEntry`/`TargetThresholdOverrides`/`TargetThresholds`/`TargetParamsEcho`/`TargetStats`/`TargetFormula`/`TargetCategory`）。可选字段为 `None` 时 JSON 中省略（`json_denco` 约定）。
- **`cidb`**：新增 `IndexDb::snapshot(revision)`，按当前版本/提交号/`v<编号>` 读取完整符号与关系快照，复用现有加载与有效标签逻辑。
- **`cqb_svr`**：新增同步 `POST /targets`；解析关系名/权重/阈值/候选种类，校验非法参数（400），在一个 `spawn_blocking` 中读取快照并计算，按 `SymbolId` 映射完整 `SymbolSnapshot` 组装 `SymbolHit`，按类别应用 `limit`（默认 100、上限 1000）与 `offset`，回显实际参数、`algorithm_version` 与统计。
- **测试**：`cqb_rs_analyze` 6 个单元测试（手算度数、隐式阈值与中段、边归并/自环/unresolved/外部边、自定义公式扩展、参数校验、Global 与 BumpListAlloc 一致性）；`cidb` 快照版本测试；`cqb_svr` `targets_over_uds_` 覆盖默认四象限、自定义权重/阈值、分页、指定版本、非法权重/kind/formula/阈值 400。

## 验证记录（2026-12-29）

- `cargo test --workspace`：全部通过（`cqb_svr` 8 个单元 + 6 个 curl/UDS 集成测试；`cqb_rs_analyze` 6 个单元测试）。
- `cargo clippy --workspace --all-targets`：通过（仅既有 workspace manifest license 警告）。
- `python3 ../format_use_imports.py --check .`：通过（152 个文件）。
- 现有项目索引（版本 19：1759 符号、28084 关系）实测 `POST /targets`：`algorithm_version=cqb-rs-analyze/targets/1`，阈值 `fan_in_low=2, fan_in_high=6, fan_out_low=2, fan_out_high=13`；四类 total 分别为 131/170/68/231，统计 `symbols=1759, candidates=1289, resolved_edges=8190, external_edges=2357`。
- 本地提交：`4aab253`（cqb_core 协议）、`0ccc30f`（cqb_rs_analyze crate）、`44a95e2`（cidb 快照接口）、`d417d44`（cqb_svr `/targets`）。

## 备注与后续

- 符号粒度：函数与类型分别独立计算，不自动把方法指标合并到所属类型（现有 `TypeDepends` 提升关系照常参与）。
- 本次不引入缓存；按关系种类的不同邻居计数与权重无关，后续可在访问层按版本缓存计数表，仅重新组合权重/阈值。
- HTTP 协议本次只支持 `weighted` 公式；新增公式先在 `cqb_rs_analyze` 实现 `DegreeFormula`，再按需扩展协议中的公式名与专属参数。
