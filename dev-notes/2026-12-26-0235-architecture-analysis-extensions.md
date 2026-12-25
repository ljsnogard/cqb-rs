# 架构分析扩展与异步任务（Issue #2）

## Issue 索引

- **#2**：架构分析扩展：异构加权聚类、分层/能力提取、漂移建议与异步报告接口
  - 状态：实现完成（2026-12-26；验收证据见 issue #2 评论）
  - 链接：https://github.com/ljsnogard/cqb-rs/issues/2
  - 关联文档：`2026-12-26-0100-semantic-relations-issue.md`、
    `2026-12-26-0139-parser-evaluation.md`

## 设计定稿摘要

- 重型分析采用异步任务接口（`POST /analysis/jobs`、`GET /analysis/jobs/{id}`、
  `GET /analysis/jobs/{id}/result`、`DELETE /analysis/jobs/{id}`、
  `GET /analysis/latest`）；`/query`、`/deps`、`/history` 保持同步轻量。
- HTTP 接口保留并公开，但文档推荐通过 `cqb_graph --report ... --async ...` 驱动；
  服务端分析 worker 线程通过子进程运行 `cqb_graph`，不占用 cidb 单 worker；
  也支持 `cqb_graph --report` 本地离线/CI 分析。
- 缓存键为 `(version_id, algorithm_version, 规范化 params/contract 哈希)`：同一 cidb
  版本与参数直接复用 `.cqb/analysis/` 下 JSON/SARIF（`cached:true`）；索引产生新版本才
  重新计算。不扫描源码/做全量内容哈希，避免状态检测成本。

## 算法与风险边界

- 异构边加权：默认权重（TypeContains 4、SignatureDepends 3.5、TypeDepends 3、Calls/Impl 2、
  TypeRef 1、Uses/Contains/Depends 0.5、ExternalDepends 0）；高加权度 hub 乘以
  `hub_threshold/degree`；外部 crate 节点不进入聚类。
- 相似度：加权无向邻居的 Jaccard + Adamic-Adar；超过 2000 个类型时跳过全对计算。
- 聚类：除 scc/component 外，在加权无向图上实现 Louvain 与 Leiden（局部移动 + 连通细化 +
  聚合，确定性 seed）；`min_cluster_size` 后处理合并小社区。当前 Leiden 是不依赖外部 crate
  的简化连通细化实现，不保证与参考 Leiden 实现逐簇一致。
- 分层：SCC 凝聚 DAG 的拓扑/最长路径 rank、`layer_hints`、环内 feedback edges。
- Ability：入口（默认入度为 0 的公开类型，可由 `entry_symbols` 覆盖）到出口的简单路径、
  按入口/出口聚合候选；有向图 Brandes 边介数；路径有条数/长度上限。
- Git 共变：默认最近 100 个提交（0 关闭），按当前文件路径映射到类型，Jaccard 作为可选
  弱权重修正；文件改名/历史版本映射为近似证据。
- 漂移/建议：`cluster_drift`（cluster 多数 domain/layer 不一致、邻居簇漂移）与
  `suggested_domain`（未标注类型的簇、多数 domain 与 Top-3 邻居证据），全部只读，不覆盖
  人工标签。

## 验证记录（2026-12-26）

- 当前索引版本 9（949 个符号、15638 条关系，workspace 快照）上通过 `cqb_graph --async`
  提交并完成分析（参数：`cluster=leiden, seed=42, cochange_commits=20`）：
  - schema `cqb-architecture-report/v2`，revision `v9`，Leiden 18 个簇、modularity 0.0575；
  - similarity top 20、condensation ranks 156/feedback edges 85、edge_betweenness top 30；
  - entry_exit_flows 37、entry_exit_ability_candidates 18；
  - Git 共变 6 个提交、50 个共变对；cluster_drift 96、suggested_domain 36；
  - 契约 violations 27（与 Issue #1 的层规则一致）。
- 同参数再次提交命中缓存（`cached:true`，cqb_graph 完成约 8ms），`/analysis/latest?revision=v9`
  返回同一报告；`.cqb/analysis/` 产出 `v9-<hash>.json` 与 `.sarif`。
- 测试覆盖：`community_analysis_extensions_`、`architecture_analysis_fixture_`（新增权重/
  相似度/凝聚 DAG/入口路径/共变/漂移断言）、`analysis_jobs_over_uds_`（提交、轮询、JSON/
  SARIF、缓存命中、缓存失效、latest、错误路径、`cqb_graph --async`）与 `cli_help_...`。
- `cargo test --workspace`、`cargo clippy --workspace --all-targets`、
  `python3 ../format_use_imports.py --check .` 通过（仅既有 `Cargo.toml` license warning）。

## 遗留风险

- 异步 worker 通过 `cqb_graph` 子进程反复调用 `/query` 分页抓取关系，大型索引仍较慢；
  后续可增加批量导出/本地只读快照，保持查询协议不变。
- 分析任务队列为单 worker 串行；高并发任务需要排队/进度细化/多 worker 配置。
- 缓存按 cidb 版本号判断，重新索引即使内容相同也会产生新 version_id 而重算（换取零内容
  哈希成本）。
- Git 共变与入口集合是启发式事实，应与人工标签一样作为证据审阅，不应自动改写源码或标签。
