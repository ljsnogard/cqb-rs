# cqb_graph

`cqb_graph` 通过多次调用 `cqb_svr` 的 `/query` 接口，抓取当前索引中的类型与关系，
把类型画成节点、把引用/调用/impl 关系画成不同颜色的有向边，输出径向 SVG。

## 用法

先确保 `cqb_svr` 已运行（默认读取仓库根 `.cqb/cqb_svr.http.uds`），然后：

```bash
cargo run -p cqb_graph -- [--socket <uds>] [--output <svg>] [--color-by kind|layer|domain] \
  [--report <path>] [--format json|sarif] [--cluster scc|component] [--contract <json>]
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
- `--color-by` 改变节点着色维度（声明种类、layer 标签、domain 标签），边颜色不变；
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

- 当前实现是**径向 BFS 树/森林布局**：每个连通分量选度数最高的类型为根，按 BFS 层次放在
  同心环上；多个分量时在中心画一个仅用于布局的 `ROOT`（虚线连接到各分量根）；
- 无任何类型级边的类型放在外圈“孤立节点”环；
- 所有关系边（包括跨树边、自环）仍会绘制；BFS 树只决定节点位置，不删除跨树边。

## 架构分析报告（Phase 4）

`--report <path>` 会在生成 SVG 的同时输出机器可读分析报告，`--format json`（默认）为
`cqb-architecture-report/v1` JSON，`--format sarif` 为 SARIF 2.1.0（把契约违规写入
`runs[0].results`）。`--cluster scc`（默认）按强连通分量聚类，`--cluster component`
按弱连通分量聚类。

JSON 报告顶层包含：

- `summary`：符号/类型/外部 crate/边与映射关系统计；
- `clusters`、`domain_candidates`：簇成员、层/domain/ability 标签与内部关系计数；
- `sccs`：强连通分量与是否成环；
- `dsm`（类型级稀疏矩阵）与 `dsm_clusters`（簇级矩阵）；
- `fan_in_out`、`external_dependencies`；
- `layer_directions`：按 `SignatureDepends`/`TypeDepends` 统计的层间有向边与推断方向，
  双向边标记 `conflict`；
- `vertical_flows`、`ability_candidates`：层依赖图中的简单路径（多层层级流）与能力候选；
- `label_conflicts`：人工 `domain`/`layer`/`ability` 标签与关系事实不一致的证据（簇混合
  domain、环跨层、domain/ability 不连通、层方向冲突等；只输出证据，不覆盖标签）；
- `violations`：契约违规（`layer-direction`、`layer-cycle`、`domain-direction`）。

`--contract <json>` 指定显式契约，未指定时使用内置的 8 层依赖表（见 dev-notes 的分层
词表）。格式示例：

```json
{
  "layer_dependencies": {
    "model_layer": [],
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

## 当前实现与实测（Issue #1 后）

当前 `.cqb` 索引（版本 6，源码提交 `b8f3d1b`）上：896 个符号、13825 条关系；实跑：

- 类型节点 154 个、外部 crate 节点 22 个、聚合边 830 条（2038 条关系命中）；
- 抓取关系 12637 条；跳过：unresolved 目标 920 条、源符号无类型归属 8094 条
  （Function 7334、Module 758、Impl 1、Const 1）、目标无类型归属 117 条；
- 因类型级投影产生 346 条自环关系；10 个连通分量、7 个孤立类型、最大 BFS 深度 5；
- 架构报告（`--report --format json`）：150 个簇/domain 候选、5 组层方向（1 组双向
  冲突）、8 条垂直流与 ability 候选、38 条标签冲突证据、27 条契约违规；同数量 SARIF
  结果可由 `--format sarif` 导出。

这些数字说明：

- 纯径向树/dendrogram 仍只能作为布局骨架：引用图有环、多父节点、自环和孤立点，跨树边
  仍作为普通边绘制；
- 函数不是边而仍然是符号；只有能映射到所属类型的函数关系才能落到类型图上，自由函数、
  模块级 use、外部/未解析目标仍会形成类型级边信息损失；
- 语义关系字段与外部 crate 归一化已由 Issue #1 提供，但 `Contains` 词法包含、旧
  `Depends` 等原始事实仍需要专门字段或查询扩展；类型标签只覆盖此前建模的类型，测试/
  关联类型与函数仍可能无 layer/domain/ability 标签；
- 解析为语法级启发式（未切换 rust-analyzer/SCIP），unresolved 与层方向冲突等应作为
  架构假设的证据继续人工审阅，而不是自动改写标签。
