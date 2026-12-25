# 语义类型关系与依赖查询（Issue #1）

## Issue 索引

- **#1**：语义类型关系与依赖查询：类型包含/依赖、外部 crate 归一化、任意度数依赖
  - 状态：实现完成（Phase 0–5，2026-12-26；验收证据与测试结果见 issue 评论）
  - 链接：https://github.com/ljsnogard/cqb-rs/issues/1
  - 关联文档：`2026-12-25-1950-software-engineering-modeling.md`、
    `2026-12-25-2340-type-graph-crate.md`、`2026-12-26-0139-parser-evaluation.md`
- **#2**：架构分析扩展：异构加权聚类、分层/能力提取、漂移建议与异步报告接口
  - 状态：实现完成（2026-12-26；异步 `/analysis/jobs`、算法扩展与缓存证据见注释）
  - 链接：https://github.com/ljsnogard/cqb-rs/issues/2
  - 关联文档：`2026-12-26-0235-architecture-analysis-extensions.md`、
    `2026-12-26-0139-parser-evaluation.md`
- **#3**：CQB-rs 自分析标签复核：新增类型标签、layer 边界与 analysis 层/域提案
  - 状态：实现完成（2026-12-26；标签/层边界/契约调整与自分析验证见注释）
  - 链接：https://github.com/ljsnogard/cqb-rs/issues/3
  - 关联文档：`2026-12-26-0255-self-architecture-review.md`
- **#4**：索引目录 `.cqb` 的版本管理策略与历史重建
  - 状态：open（设计建议：`.cqb` 保持不纳入 Git；历史回填/报告留档策略见正文）
  - 链接：https://github.com/ljsnogard/cqb-rs/issues/4
  - 关联文档：根 README「索引目录与版本管理」小节
- **#5**：type-graph 声明架构单图：layer 环、ability 扇区、domain 着色
  - 状态：实现完成（2026-12-26；默认 `--layout architecture`，单图替代三张 SVG）
  - 链接：https://github.com/ljsnogard/cqb-rs/issues/5
  - 关联文档：`2026-12-25-2340-type-graph-crate.md`
- **#6**：共享 HTTP/UDS crate（cqb_http）：收敛 JSON/HTTP 客户端与服务端辅助，并评估
  cqb_svr allocator 泛型化
  - 状态：实现完成（2026-12-26；共享 crate、客户端/服务端迁移与 cqb_svr allocator 泛型化；
    任务表保留策略待确认）
  - 链接：https://github.com/ljsnogard/cqb-rs/issues/6
  - 关联文档：`2026-12-26-0530-shared-http-crate.md`、`2026-12-26-0423-rustqual-refactor.md`

## 计划摘要

- 最终目标：`domain`/`layer`/`ability` 是类型关系聚类分析后的标签（紧密簇 → domain；domain 间的签名依赖 → layer；多条垂直流 → ability）；标签最好编码时记录、也可事后反推，但必须由关系事实支撑和校验。README 的“核心思想与愿景”记录了完整表述。
- 事实层与标签/契约层分离：类型/函数/模块的实际定义、引用、包含、依赖是事实；标签记录人的聚类命名，通过显式规则、聚类/DSM 和演化证据验证，不由关系图自动覆盖。
- 关系显式化：保留 `Contains` 作为 AST/符号嵌套；新增/明确 `TypeContains`（字段/变体包含类型）、`SignatureDepends`（函数签名依赖）、`TypeDepends`（关联函数向 owner 类型提升）；外部具体类型/函数统一为外部 crate 节点。
- 查询：直接字段 `contains`/`depends` 等；新增 `/deps` 任意度数遍历查询（最短度数、方向、关系种类过滤、最大深度、环处理、外部 crate 终止）；Phase 4 增加 domain 簇/DSM/层方向/垂直流/标签一致性分析、SCC/契约校验、解析器评估与 SARIF 输出。
- 可执行步骤与逐阶段验收标准以 issue #1 正文为准；本 note 只记录索引与摘要。

## 实现结果摘要（定稿于 #1）

- `cqb_core`：`RelationKind` 增加 `TypeContains`/`SignatureDepends`/`TypeDepends`/`ExternalDepends`；
  `RelationResolution` 区分 `Resolved`/`External`/`Unresolved`；`QueryField` 增加
  `contains`/`contained-by`/`depends`/`depended-by`/`nests`/`nested-by`/
  `external-depends`/`external-depended-by`/`resolution`/`external`/`relation-kind`；
  新增 `DepsRequest`/`DepsEntry`/`DepsResponse`（默认深度 5、上限 32）。
- `rs_scan`：kind-aware 本地/跨文件解析、泛型与 primitive 排除、use 导入别名与外部 crate
  归一化、字段/变体包含、函数签名依赖、impl/trait 关联函数向 owner 类型提升、
  `ExternalDepends` 派生与存储键去重。
- `cidb`/`cqb_svr`/`cqb`：语义关系字段与状态/外部/关系种类过滤、`/deps` BFS 查询、
  `cqb deps` 子命令及历史版本支持。
- `cqb_graph`：消费新关系与外部 crate 节点，输出 JSON/SARIF 架构分析报告
  （clusters/domain_candidates/SCC/DSM/fan-in-out/层方向/垂直流/标签冲突/契约违规），
  支持 `--cluster scc|component` 与 `--contract`。
- 解析器评估：当前环境无 rust-analyzer 组件与 SCIP；本期保留 syn/tree-sitter 快速路径，
  查询协议保持解析器无关，后续 issue 输入见 `2026-12-26-0139-parser-evaluation.md`。
