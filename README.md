# CQB-rs

CQB（Code Query Base）的 Rust 实现：扫描 Rust 项目源码，建立带版本的符号/关系/标签索引，
并通过后台服务与 CLI 向 coding agent 提供代码搜索与历史查询。

## 核心思想与愿景

CQB-rs 的核心定位不是静态符号检索，而是面向人机协同的代码结构索引与分析引擎。
它将 domain、layer 与 ability 视为从真实代码关系图中涌现出的结构抽象，
而非预设的目录规范：
- 领域（Domain）：由强内聚类型构成的社区簇（高模块度子图），承载相对封闭的数据模型与业务不变量；
- 分层（Layer）：由领域间签名级依赖（参数、返回值、接口/Trait 契约）诱导出的有向偏序或分层结构；
- 能力（Ability）：跨越多个分层的垂直调用流或端到端执行切片，体现某项完整业务/系统职责。


在此基础上，人工标签扮演的是意图锚点（Intent Anchors）而非先验分类器：
编写阶段记录第一手设计意图，缺失阶段则借助多维关系图（包含、签名依赖、调用、外部 crate 依赖）、
$k$-跳邻域查询与图聚类进行候选反推与一致性校验。
最终，Coding Agent 既能通过少量标签快速定位结构分布、抑制上下文噪声，也能在重构时以真实依赖图为依据校验标签是否漂移。

## Workspace

- `crates/cqb_core`：共享标签/位置/版本化索引协议与类型化查询模型（allocator 化 +
  `json_denco` 编解码）；
- `crates/cqb_rs_analyze`：Rust 项目结构分析库（分析图模型、可扩展度数公式、扇入/扇出
  四象限算法）；只依赖 `cqb_core` 的模型类型，不接触 `cidb`、HTTP 或协议编解码；
- `crates/rs_scan`：Rust 源码扫描器，产出初始化 `Snapshot` 或 `Delta`；
- `crates/cidb`：Turso FTS 存储层，封装版本、符号、关系、标签、历史与查询；
- `crates/cqb_svr`：UDS HTTP 服务，编排查询语法、cidb 与 rs_scan 子进程；
- `crates/cqb_http`：共享 UDS HTTP/JSON 辅助（hyper + compio 异步客户端、服务端响应与查询参数、仓库根/UDS 路径）；
- `crates/cqb_query`：GitHub/Lucene 风格查询语法适配与 schema；
- `crates/cqb`：查询小工具（`query`/`refs`/`uses`/`calls`/`history`/`deps`/`schema`）；
- `crates/cqb_navi`：类型图/架构报告 CLI（承接原 `cqb_graph` 的无头参数与输出），启用
  `gui` feature 时提供 nsh 图形界面（工作区/左右栏标签页/搜索/标签词汇表/只读查看器）；

## 快速开始

```bash
cargo build --workspace

# 在目标 git 仓库中启动服务（会拉起 rs_scan 做初始化快照）
./target/debug/cqb_svr

# 另一个终端查询
./target/debug/cqb query 'kind:function tag:"@role::define"' --pretty
./target/debug/cqb refs 'some::Symbol'
./target/debug/cqb query 'contains:"cqb_core::labels::MetaLabel"' --pretty
./target/debug/cqb query 'depends:"cqb_core::indexing::symbol::SymbolId"' --pretty
./target/debug/cqb deps 'cqb_core::labels::MetaLabel' --depth 2 --kind type_contains --pretty
./target/debug/cqb history some_fn
./target/debug/cqb schema --help
```

语义关系、外部 crate 归一化、任意度数依赖查询与架构分析报告（层次方向、垂直流、DSM、
SCC、标签一致性与契约 SARIF）见 Issue #1 的实现说明与各 crate README：

高价值结构目标可通过 `cqb_svr` 的 `POST /targets` 一次获取（默认 production 作用域，
按高扇入/低扇出、低扇入/高扇出、双高、双低与 external_surface 分组，支持自由权重、阈值
与多档位共识；详见 [Issue #15](https://github.com/ljsnogard/cqb-rs/issues/15)、
[Issue #16](https://github.com/ljsnogard/cqb-rs/issues/16) 与
[cqb_svr README](crates/cqb_svr/README.md)）：

```bash
curl --unix-socket .cqb/cqb_svr.http.uds -sS \
  -X POST http://localhost/targets \
  -H 'Content-Type: application/json' \
  -d '{"formula":"weighted","weights":{"calls":3.0},"limit":100,"offset":0}'
```

```bash
# 默认生成单张声明架构 SVG（layer 环 / ability 扇区 / domain 着色）
./target/debug/cqb_navi --output docs/type-graph.svg
# 旧版径向事实图（可选）
./target/debug/cqb_navi --output docs/type-graph-radial.svg --layout radial --color-by kind
# 生成架构分析 JSON/SARIF
./target/debug/cqb_navi --output docs/type-graph.svg \
  --report architecture.json --format json --cluster scc
./target/debug/cqb_navi --report architecture.sarif --format sarif
# 重型分析推荐走异步任务并由 cqb_navi 驱动（HTTP 接口公开但不推荐直接调用）
./target/debug/cqb_navi --report architecture.json --async --cluster leiden
```

服务 socket 位于 `<repo>/.cqb/cqb_svr.http.uds`，Turso 数据库位于 `.cqb/cidb.db`。
增量扫描可手动执行：

```bash
./target/debug/rs_scan --root <repo> --socket <repo>/.cqb/cqb_svr.http.uds \
  --cargo Cargo.toml --incremental --base HEAD --once
```

## 图形界面（cqb_navi）

`cqb_navi` 默认是无头 CLI（承接原 `cqb_graph` 的参数与输出）；GUI 只在 Linux 的
`gui` feature 下构建（需要 GTK 4.14+ 与 WebKitGTK 6.0，nsh 固定 0.11.0）：

```bash
cargo run -p cqb_navi --features gui -- --gui [DIR]
```

界面提供顶部左上角汉堡按钮展开/收起的水平 `File`/`Edit`/`View`/`Help` 菜单栏（与
工作区名称同行；悬停一级菜单自动展开/切换，点击菜单外区域收起；打开目录与最近工作区
入口在 `File` 中）、左侧栏底部常备的“文件/
历史/服务”图标视图（文件树遵循 `.gitignore` 并懒加载；服务图标反映 `cqb_svr` 连接
状态并提供索引按钮）、右侧标签页（文档、向 `cqb_svr /query` 提交的多搜索标签——空状态
展示 `cqb_query` 语法、字段与可点击示例，标签词汇表）及标签列表左侧的前进/后退历史。左栏可隐藏且可拖动调宽；只读查看器支持 Rust
高亮、纯文本、二进制占位与 WebView SVG 视口。搜索结果的打开行为由 `settings.json`
的 `search_results_new_tab`（默认 true）控制：新开标签或在当前搜索标签中替换为文档；
`View → Tag Vocabulary` 打开标签词汇表标签，可查看唯一用户标签词汇表与锁定状态、
锁定/解锁、批准/删除标签、查看出现位置，并通过 `cqb_svr` 查找缺少
`@ability/@domain/@layer` 的类型与函数。侧栏没有前进/后退与标签标题。
未运行服务时可提示启动并托管；托管服务以
`cqb_svr --no-initial-scan` 启动，初始/增量/全量扫描由 `cqb_navi` 启动并清理
`rs_scan --once`。详细行为、WebKit 兼容模式开关、数据文件位置与限制见
[cqb_navi README](crates/cqb_navi/README.md)。

### 标签生命周期

- `cidb` 维护**用户标签词汇表**（`tag_vocabulary`），汇总所有搜集上来的用户标签
  （`@ability`/`@domain`/`@layer` 的具体标签名），每个 `(元标签类别, 标签名)` 只出现
  一次；元标签（如 `@role::define`）是引擎内置枚举，不进入该词汇表，始终有效。
- `rs_scan` 扫描到的标签先写入版本化 `tags` 表记录出现位置；词汇表未锁定时，应用快照/增量
  会自动把出现过的用户标签收录为未批准条目。词汇表锁定（`tag_vocabulary_state`）期间
  不允许新增词汇表条目，新扫描标签只记录位置并按未批准处理。
- 有效标签 = 元标签 + 词汇表中已批准的用户标签。未批准或未收录的用户标签不出现在
  `/query` 返回的符号标签中，也不参与 `tag:` 过滤、`tags_text` 全文标签文本与架构分析。
- 批准是词汇表级的：批准一个用户标签后，代码/索引中该标签的所有出现一并生效；删除词汇表
  条目会使其出现不再生效，但 `tags` 中的出现位置仍保留。解锁词汇表时会补收已经记录但
  尚未收录的用户标签。`cqb_navi` 的 GUI 只修改这些词汇表/批准状态，不修改源码注释。
- `cqb_svr` 通过 `POST /tags`（唯一标签列表与锁定状态、未收录标签）、`POST /tags/review`
  （批准/删除）、`POST /tags/lock`（锁定/解锁）、`POST /tags/occurrences`（出现位置）与
  `POST /tags/gaps`（缺失标签）暴露标签词汇表接口。删除 `.cqb/` 会同时丢失词汇表与批准
  状态，重建索引后用户标签回到未批准；详见
  [Issue #8](https://github.com/ljsnogard/cqb-rs/issues/8)、
  [cqb_svr README](crates/cqb_svr/README.md) 与
  [cqb_navi README](crates/cqb_navi/README.md)。

## 架构分析扩展：算法目的、调用时机与结果使用

这一轮扩展的目标不是自动改写标签，而是把 Issue #1 的类型关系事实转成**可审阅的
domain/layer/ability 候选证据**，并让架构约束可以进入工程流程。`cqb_navi` 是推荐入口：
`--report` 输出 JSON/SARIF，重型分析用 `--async` 提交异步任务（HTTP `/analysis/*` 接口
公开但不推荐 Agent 直接调用）。

### 算法扩展与对应输出

| 能力 | 主要输出字段 | 服务于什么目的 |
| --- | --- | --- |
| 异构边加权 + hub 降权 | `community`、`dsm` | 避免把 Contains/调用/外部依赖等同加权；降低全局 hub 对聚类的粘连 |
| Jaccard / Adamic-Adar 相似度 | `similarity` | 找出共享邻居的强关联类型对，作为聚类与领域解释证据 |
| Louvain / Leiden 社区发现 | `clusters`、`domain_candidates` | 从加权无向图得到 **domain 候选簇**；保留 scc/component 兼容模式 |
| SCC 凝聚 DAG + 拓扑/最长路径分层 | `sccs`、`condensation`、`layer_directions` | 推导 **layer 方向/层级**，暴露环内 feedback edges 与跨层回边 |
| 入口到出口路径 + 边介数 | `entry_exit_flows`、`entry_exit_ability_candidates`、`edge_betweenness` | 抽取 **ability 垂直流候选**，识别关键路径与瓶颈边 |
| Git 共变 | `cochange` | 用历史共变作为弱权重修正/线索，弥补静态图的盲区（可关闭） |
| 标签漂移与建议 | `cluster_drift`、`suggested_domain` | 对比人工标签与聚类/邻居事实，给出只读改标/重构候选 |
| DSM / fan-in-out / SCC / 契约 | `dsm`、`dsm_clusters`、`fan_in_out`、`violations`（可导出 SARIF） | 架构质量检查、循环依赖检查、PR/CI 规则闸门 |

### 在代码工程的什么阶段调用

1. **项目接入/初次建模**：建立索引后跑一次 `--cluster leiden` 报告，观察 `clusters` 与
   `domain_candidates` 中每组成员，用人工命名补全/修正 `@domain`；同时看
   `layer_directions`、`vertical_flows` 和 `entry_exit_ability_candidates` 形成
   layer/ability 词典。此时标签是意图锚点，报告只是候选。
2. **新增 crate/模块、跨层重构或大功能合并后**：重建索引并重新提交异步报告，重点看
   `cluster_drift`、`suggested_domain`、`condensation.feedback_edges` 与新出现的
   `violations`；决定是修改代码边界还是修正标签。不要直接覆盖人工标签。
3. **PR/CI 架构门禁**：以 `--contract <json>` 显式声明分层/领域允许边，用
   `--format sarif` 输出违规；同版本同参数任务会命中 `.cqb/analysis/` 缓存。CI 可离线运行
   `cqb_navi`，Agent 在线使用 `--async`。
4. **定期架构巡检/版本对比**：比较不同版本的 `clusters`、`dsm`、`fan_in_out` 与
   `cochange`，识别 hub 类型、循环依赖、跨层回边和共变热点。
5. **临时局部查询**：用 `cqb deps`/`/deps` 按符号查任意度数最短路径；全图聚类/报告不要
   塞进同步 `/query` 请求，统一走 `cqb_navi --async` 或离线 CLI。

### 得到结果后怎么用

- 先看 `clusters`/`domain_candidates` 的成员集合，再对照 `fan_in_out` 中的
  `@domain/@layer/@ability`：簇内成员与人工标签不一致时，记录为
  `cluster_mixes_domains`/`cluster_drift` 证据，由人决定改代码边界、改标签或保留理由。
- `layer_directions.inferred` 给出层间主导方向；`condensation.feedback_edges` 是待拆环/
  架构违例候选；`violations` 是契约规则结果（当前解析器的方法调用启发式可能产生误报，
  因此契约检查暂不纳入启发式 `Calls`，并应结合 file/line 与 `references`/`depends`
  证据复核）。
- `entry_exit_flows` 与 `entry_exit_ability_candidates` 给出从入口到出口的路径和共享层；
  用 `entry_symbols` 指定公共 API/CLI 入口后，这些路径就是 ability 候选的证据，不应仅凭
  自动聚类改名。
- `similarity` 与 `cochange` 是“为什么应考虑归为一组”的辅助证据（共变按当前文件路径
  近似，适合弱修正）；`suggested_domain` 为未标注类型提供 Top-3 邻居/簇建议，写回代码前
  必须经人工确认和代码评审。
- 报告不自动修改任何 `@` 文档标签；标签词表调整和 `@` 注释修改按仓库纪律先在 issue
  讨论定稿。当前对 CQB-rs 自身的聚类/分层/能力复核与标签建议示例见
  [自分析复核](dev-notes/2026-12-26-0255-self-architecture-review.md)；详细参数、报告
  字段与缓存规则见 [cqb_navi README](crates/cqb_navi/README.md)。

## 索引目录与版本管理

`.cqb/`（`cidb.db`、WAL、UDS socket 与 `analysis/` 缓存）是**本地派生的二进制索引与
缓存**，已由 `.gitignore` 排除，**不应提交到 Git**：它无法有效 diff/merge，会随版本快照
快速膨胀，且 socket/本地 version_id 不具备可移植性。Git 中的源码与提交历史才是事实来源。

删除 `.cqb/` 后：

- 当前版本可通过启动 `cqb_svr`（自动拉起 `rs_scan` 初始化）或运行 `rs_scan` 重建；
  用户标签词汇表与批准状态也保存在该数据库中，重建后用户标签重新回到未批准状态；
- `cqb history`/跨版本 diff/历史版本查询需要按 Git 提交区间回填快照（当前尚无一条命令
  完成全历史回填，见 Issue #4 的后续建议）；
- `.cqb/analysis/` 是可丢弃的分析缓存，按新的 `version_id` 重算即可；需要长期留档的架构
  结论应提交小型 JSON/SARIF 报告或外部 artifact，而不是提交数据库。

`docs/type-graph*.svg` 等可审阅的生成物可以提交，但应与 `.cqb/` 数据库区分：前者是
报告产物，后者是机器本地索引状态。

## 设计文档

`dev-notes/` 保存当前草案、实现记录与 GitHub issue 索引约定；设计定稿与公开 API 变更
需按 `AGENTS.md` 走 issue 讨论。已知限制（Turso 预发布版本与 `branches` 厂商补丁、
FTS 分值排序、单 worker 并发、常驻增量通知、历史改名链等）见各 crate README 与
`dev-notes/2026-12-25-1817-overview.md`。

## 验收

```bash
cargo test --workspace
cargo clippy --workspace --all-targets
python3 ../format_use_imports.py --check .
```
