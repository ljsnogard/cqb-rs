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

## 已知缺口（在当前索引上实测）

在当前 `.cqb` 索引（源码提交 `5b85715`，790 个符号、8973 条关系）上：

- 图中类型节点 134 个，抓取到的可查询关系 7957 条；`/health` 报告 8973 条，
  差额来自查询接口未暴露的关系（例如 `Contains`/`Depends` 等）；
- 映射到类型级并聚合后为 219 条边（652 条关系命中）；
- 跳过：未解析外部目标 2126 条；源符号无类型归属 5095 条
  （Function 4362、Module 723、Const 9、Impl 1）；目标无类型归属 84 条；
- 因类型级投影产生 263 条自环关系；25 个连通分量、16 个孤立类型，最大 BFS 深度 6；
- 映射关系命中中 layer 内部 445 / 跨 layer 164 / 无 layer 标签 43；
  domain 内部 392 / 跨 domain 217 / 无 domain 标签 43。

这些数字说明：

- 一个纯径向树/dendrogram 无法直接忠实表达关系图：引用图有环、多父节点、自环和孤立点；
  本工具用 BFS 树决定布局，跨树边仍作为普通边绘制，因此树结构是布局信息而非数据层次；
- 函数不是边而仍然是符号；只有能映射到所属类型的函数关系才能落到类型图上。自由函数、
  模块级 use、外部/未解析目标会丢失类型级边信息；
- 查询接口当前没有全量关系统计/枚举，也没有暴露所有关系种类；实现上必须按 crate 前缀
  多次批量查询并分页去重；
- 类型标签（layer/domain）只覆盖此前建模的类型，新 crate 及测试类型/关联类型可能无标签，
  所以按 layer/domain 着色时无标签节点会显示为灰色。函数本身也还没有 domain/layer 标签，
  需要第三步传播后才能按函数做更完整的领域验证。
