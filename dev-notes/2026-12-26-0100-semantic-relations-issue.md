# 语义类型关系与依赖查询（Issue #1）

## Issue 索引

- **#1**：语义类型关系与依赖查询：类型包含/依赖、外部 crate 归一化、任意度数依赖
  - 状态：open（设计/实施计划，步骤与验收标准见 issue 正文）
  - 链接：https://github.com/ljsnogard/cqb-rs/issues/1
  - 关联文档：`2026-12-25-1950-software-engineering-modeling.md`、`2026-12-25-2340-type-graph-crate.md`

## 计划摘要

- 事实层与架构契约层分离：类型/函数/模块的实际定义、引用、包含、依赖是事实；domain/layer 是契约/假设，通过显式规则和演化证据验证，不由关系图自动生成既成事实。
- 关系显式化：保留 `Contains` 作为 AST/符号嵌套；新增/明确 `TypeContains`（字段/变体包含类型）、`SignatureDepends`（函数签名依赖）、`TypeDepends`（关联函数向 owner 类型提升）；外部具体类型/函数统一为外部 crate 节点。
- 查询：直接字段 `contains`/`depends` 等；新增 `/deps` 任意度数遍历查询（最短度数、方向、关系种类过滤、最大深度、环处理、外部 crate 终止）；后续 Phase 4 增加 DSM/SCC/分层/领域契约与 SARIF 输出。
- 可执行步骤与逐阶段验收标准以 issue #1 正文为准；本 note 只记录索引与摘要。
