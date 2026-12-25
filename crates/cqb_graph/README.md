# cqb_graph

`cqb_graph` 通过多次调用 `cqb_svr` 的 `/query` 接口，抓取当前索引中的类型与关系，
网络传输使用 `cqb_http` 的 compio 异步 UDS 客户端（入口运行在 compio 运行时；CPU/报告
逻辑保持同步），
默认输出一张声明架构 SVG：按 layer 深度分环、按 ability 分扇区、按 domain 着色；
也保留旧的径向事实图布局用于调试关系。

## 用法

先确保 `cqb_svr` 已运行（默认读取仓库根 `.cqb/cqb_svr.http.uds`），然后：

```bash
cargo run -p cqb_graph -- [--socket <uds>] [--output <svg>] \
  [--layout architecture|radial] [--color-by kind|layer|domain] \
  [--report <path>] [--format json|sarif|both] \
  [--cluster scc|component|louvain|leiden] [--contract <json>] [--params <json>] \
  [--rev <rev>] [--no-svg] [--async]
```

- 节点 = `struct` / `enum` / `union` / `trait` / `type_alias`；
- 边类型与颜色：
  - `Calls`：函数调用，红色；
  - `TypeRef`：类型引用，蓝色；
  - `Uses`：use/路径依赖，绿色；
  - `Impl`：trait 实现，紫色；
  - `TypeContains`：类型包含，青色；`SignatureDepends`：签名依赖，橙色；
  - `TypeDepends`：类型依赖，玫红；`ExternalDepends`：外部 crate 依赖，灰色；
- 外部 crate 是终点节点（深色方形），不继续展开内部结构；
- 默认 `--layout architecture`：半径由契约层依赖 DAG 的最长路径深度决定（model 在内层，
  acquisition/persistence/analysis 等按深度向外），角度按 ability 组成扇区，节点颜色按
  domain 分配；详情见下节“布局”；
- `--layout radial` 保留旧版径向 BFS 布局，此时 `--color-by kind|layer|domain` 才生效，
  并用关系颜色区分边；
- 多次关系重复时按 `(源类型, 目标类型, 关系类型)` 聚合，边的宽度/透明度随出现次数变化，
  节点/边 `<title>` 中保留完整路径与次数。

## 抓取方式

1. 按所有 `DeclKind` 分页获取全部符号；
2. 取符号全路径的 crate 前缀（如 `cqb_core`、`cidb`），对每个前缀批量查询
   `references:<prefix>*`、`implements:<prefix>*`、`contains:<prefix>*`、
   `depends:<prefix>*` 与 `external-depends:<prefix>*`，分页去重；
3. 函数、impl 块通过最长类型全路径前缀或唯一类型名映射到所属类型；
4. 未解析的外部目标、没有所属类型的函数/模块源关系会被跳过并计入统计。

## 布局

默认是**声明架构布局**（`--layout architecture`）：

- **层环**：从契约层依赖 DAG 计算每层最长路径深度（L0 model；L1 acquisition/persistence/
  analysis；L2 semantic/query；L3 reporting/service/client），半径按深度递增；
- **ability 扇区**：扇区顺序为 model/scan/analyze/report/indexing/search/serve（其它
  ability 按名称追加）；每个扇区内的节点按所在层环再分组，沿扇区弧均匀分布；
- **主 ability**：不复用标签的简单第一个值，而是统计该节点所在 domain 的全部类型与函数
  （`@domain` + `@ability`）中各 ability 的出现次数，取最多的那个；并列时优先节点自身
  的标签顺序；完整标签列表仍写入节点 `<title>`；
- **domain 着色**：节点填充色由 domain 决定，左侧图例列出全部 domain；
- **外部 crate**：放在最外环（深灰方形），不参与层/ability/domain 排序；无标签的测试/
  关联类型放在独立 `unclassified` 外环；
- **边**：灰色细线、低透明度，保留方向箭头与 `<title>` 中的关系种类/次数；涉及外部
  crate 的边为虚线；节点形状/边框与 hover 用于查看完整路径、layer、domain、abilities
  与主扇区 ability。

`--layout radial` 仍保留旧的**径向 BFS 树/森林布局**：每个连通分量选度数最高的类型为
根，按 BFS 层次放在同心环上；无类型级边的类型放在外圈“孤立节点”环；关系边按种类
着色（`--color-by` 控制节点着色）。

## 架构分析报告（Phase 4）

`--report <path>` 会在生成 SVG 的同时输出机器可读分析报告，`--format json`（默认）为
`cqb-architecture-report/v2` JSON，`--format sarif` 为 SARIF 2.1.0（把契约违规写入
`runs[0].results`），`--format both` 同时写 JSON 与同名 `.sarif`。`--cluster` 支持
`scc`（默认强连通分量）、`component`（弱连通分量）、`louvain` 与 `leiden`（加权社区
发现，连通细化）；`--params <json>` 提供权重、seed、模块度分辨率、入口与共变参数；
报告记录 `algorithm_version`、`revision`、`params`、`seed` 与 `generated_at`。

### 异步任务与缓存（推荐路径）

重型分析不要用同步 HTTP 请求直接调用；推荐通过 `cqb_graph` 驱动 `cqb_svr` 的异步任务
接口：

```bash
cqb_graph --report report.json --async --cluster leiden --params analysis-params.json
```

`--async` 会向 `cqb_svr` 提交 `POST /analysis/jobs`、轮询 `GET /analysis/jobs/{id}`、完成后
读取 `/analysis/jobs/{id}/result?format=json|sarif` 并写入 `--report`；不带 `--async` 时在
本进程抓取并分析（适合离线/CI）。`cqb_svr` 的 `/analysis/*` HTTP 接口公开但**不推荐
Agent 直接调用**，其任务由独立 worker 线程运行 `cqb_graph`，不占用 cidb 查询 worker。

缓存键为 `(version_id, algorithm_version, 规范化 params/contract 哈希)`：同一 cidb 版本与
参数直接复用 `.cqb/analysis/` 下的报告（响应 `cached:true`）；只有索引产生新版本才重新
计算。缓存只按版本号判断，不做源码/全量内容扫描，避免状态检测本身成为重成本。

`--params <json>` 的默认/可覆盖字段示例：

```json
{
  "cluster": "leiden",
  "seed": 42,
  "resolution": 1.0,
  "min_cluster_size": 1,
  "hub_threshold": 20.0,
  "weights": {"type_contains": 4.0, "signature_depends": 3.5, "calls": 2.0},
  "similarity_top_n": 20,
  "entry_symbols": [],
  "max_paths": 200,
  "max_path_length": 8,
  "cochange_commits": 100,
  "cochange_weight": 0.5
}
```

`cluster` 可用 `scc`/`component`/`louvain`/`leiden`；`louvain`/`leiden` 在加权无向图上
运行（关系种类权重 × 出现次数，再对高加权度 hub 乘以 `hub_threshold/degree` 降权），
`leiden` 在每轮局部移动后做连通细化；`min_cluster_size` 会把小社区合并到连接最强的
相邻社区。`similarity_top_n` 控制 Jaccard/Adamic-Adar 输出数量（图超过 2000 个类型时
跳过全对相似度计算以控制成本）。

JSON 报告顶层包含：

- `summary`：符号/类型/外部 crate/边与映射关系统计；
- `clusters`、`domain_candidates`：簇成员、层/domain/ability 标签与内部关系计数；
- `community`：聚类算法、模块度、seed、resolution、最小簇大小、hub 阈值、关系权重与
  加权边数；
- `similarity`：Jaccard + Adamic-Adar top 对；
- `condensation`：SCC 凝聚 DAG、拓扑/最长路径 rank、`layer_hints` 与环内 `feedback_edges`；
- `edge_betweenness`：有向图边介数 top 列表；
- `entry_exit_flows`、`entry_exit_ability_candidates`：从入口（默认入度为 0 的公开类型，
  可用 `entry_symbols` 覆盖）到出口的路径与按入口/出口聚合的 ability 候选；
- `cochange`：Git 历史共变对（`cochange_commits` 默认 100，0 关闭；Jaccard 作为聚类弱
  权重修正）；
- `cluster_drift`、`suggested_domain`：只读的标签漂移证据与未标注类型的 domain 建议
  （Top-3 邻居证据；不覆盖人工标签）；
- `sccs`：强连通分量与是否成环；
- `dsm`（类型级稀疏矩阵）与 `dsm_clusters`（簇级矩阵）；
- `fan_in_out`、`external_dependencies`；
- `layer_directions`：按 `SignatureDepends`/`TypeDepends` 统计的层间有向边与推断方向，
  双向边标记 `conflict`；
- `vertical_flows`、`ability_candidates`：层依赖图中的简单路径（多层层级流）与能力候选；
- `label_conflicts`：人工 `domain`/`layer`/`ability` 标签与关系事实不一致的证据（簇混合
  domain、环跨层、domain/ability 不连通、层方向冲突等；只输出证据，不覆盖标签）；
- `violations`：契约违规（`layer-direction`、`layer-cycle`、`domain-direction`）。

契约检查目前只采用 `TypeContains`/`SignatureDepends`/`TypeDepends`/`TypeRef`/`Uses`/`Impl`
等高置信关系，暂不把语法级方法名启发式的 `Calls` 计入 `layer-direction`/`domain-direction`/
`layer-cycle`；避免如 `x.as_str()`、`Vec::new()` 等同名方法把跨层依赖误配到其它类型。

`--contract <json>` 指定显式契约，未指定时使用内置的 9 层依赖表（含 `analysis_layer`，
见 dev-notes 的分层词表与 Issue #3 的标签复核）。格式示例：

```json
{
  "layer_dependencies": {
    "model_layer": [],
    "analysis_layer": ["model_layer"],
    "acquisition_layer": ["model_layer"],
    "semantic_layer": ["model_layer", "acquisition_layer"]
  },
  "domain_dependencies": {
    "auth": ["auth", "user"],
    "user": ["user"]
  }
}
```

`layer_dependencies.<层>` 列出该层允许直接依赖的其它层（同层总是允许）；
`domain_dependencies` 为空/缺省时只检查层规则，非空时按来源 domain 列出允许依赖的目标
domain。所有检查只报告证据，不自动改写源码中的标签。
