# cqb_navi

`cqb_navi` 通过多次调用 `cqb_svr` 的 `/query` 接口，抓取当前索引中的类型与关系，
网络传输使用 `cqb_http` 的 compio 异步 UDS 客户端（入口运行在 compio 运行时；CPU/报告
逻辑保持同步），默认输出一张声明架构 SVG。无头模式承接原 `cqb_graph` 的全部 12 个参数、
默认输出与退出码；`cqb_graph` 已在验收后移除，`cqb_svr` 的分析 worker 默认由 `cqb_navi`
运行。启用 Cargo feature `gui` 时另提供 nsh 图形界面（工作区浏览、代码搜索、标签词汇表、
只读文档与 SVG 查看）。

## 构建与运行

无头（默认，不启用 GUI feature）：

```bash
cargo build -p cqb_navi
./target/debug/cqb_navi --socket .cqb/cqb_svr.http.uds --output type-graph.svg
```

GUI（Linux；需要 GTK 4.14+ 与 WebKitGTK 6.0；nsh 锁定为 0.11.0）：

```bash
cargo run -p cqb_navi --features gui -- --gui [DIR]
```

- `DIR` 省略时打开最近一次仍然存在的工作区；没有有效历史时显示最近工作区列表。
- GUI 只接受 `--gui [DIR]`，不能与 CLI-only 选项混用。
- 未启用 `gui` feature 时传入 `--gui` 会明确报错。
- 关闭 `gui` feature 的构建不引入 nsh/GTK。`tokio` 在本次改动之前已由
  `cqb_http`/hyper 依赖链带入，与 `gui` feature 无关。
- 无窗口 GUI 测试使用 Linux-only 开发依赖 nsh-testing / nsh-engine，不进入默认构建。

## 无头 CLI

先确保 `cqb_svr` 已运行（默认读取仓库根 `.cqb/cqb_svr.http.uds`），然后：

```bash
cargo run -p cqb_navi -- [--socket <uds>] [--output <svg>] \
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

### 抓取方式

1. 按所有 `DeclKind` 分页获取全部符号；
2. 取符号全路径的 crate 前缀（如 `cqb_core`、`cidb`），对每个前缀批量查询
   `references:<prefix>*`、`implements:<prefix>*`、`contains:<prefix>*`、
   `depends:<prefix>*` 与 `external-depends:<prefix>*`，分页去重；
3. 函数、impl 块通过最长类型全路径前缀或唯一类型名映射到所属类型；
4. 未解析的外部目标、没有所属类型的函数/模块源关系会被跳过并计入统计。

### 布局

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

### 架构分析报告（Phase 4）

`--report <path>` 会在生成 SVG 的同时输出机器可读分析报告，`--format json`（默认）为
`cqb-architecture-report/v2` JSON，`--format sarif` 为 SARIF 2.1.0（把契约违规写入
`runs[0].results`），`--format both` 同时写 JSON 与同名 `.sarif`。`--cluster` 支持
`scc`（默认强连通分量）、`component`（弱连通分量）、`louvain` 与 `leiden`（加权社区
发现，连通细化）；`--params <json>` 提供权重、seed、模块度分辨率、入口与共变参数；
报告记录 `algorithm_version`、`revision`、`params`、`seed` 与 `generated_at`。

#### 异步任务与缓存（推荐路径）

重型分析不要用同步 HTTP 请求直接调用；推荐通过 `cqb_navi` 驱动 `cqb_svr` 的异步任务
接口：

```bash
cqb_navi --report report.json --async --cluster leiden --params analysis-params.json
```

`--async` 会向 `cqb_svr` 提交 `POST /analysis/jobs`、轮询 `GET /analysis/jobs/{id}`、完成后
读取 `/analysis/jobs/{id}/result?format=json|sarif` 并写入 `--report`；不带 `--async` 时在
本进程抓取并分析（适合离线/CI）。`cqb_svr` 的 `/analysis/*` HTTP 接口公开但**不推荐
Agent 直接调用**，其任务由独立 worker 线程运行 `cqb_navi`，不占用 cidb 查询 worker。
启动 `cqb_svr` 时可用 `--cqb-navi <path>` 指定 worker 的可执行文件；默认取同目录或 PATH
中的 `cqb_navi`，旧的 `--cqb-graph <path>` 作为过渡兼容别名保留。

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

## GUI 行为

- **工具栏与菜单**：顶部左上角的汉堡按钮展开/收起与工作区名称同行的水平
  `File`/`Edit`/`View`/`Help` 菜单栏。展开后悬停任意一级菜单会自动打开其下拉，移到另一
  个一级菜单悬停会自动切换；下拉中的二级子菜单同样悬停展开。菜单栏展开期间只移开指针
  不会收起；选择菜单项、点击汉堡按钮，或点击菜单栏/汉堡按钮之外（内容区透明遮罩、工作区
  名称、顶栏快捷按钮）时会收起。`File` 收纳
  `Open Folder…`、`Recent Workspaces`（切换到侧栏历史视图）与 `Quit`；`Edit` 对当前
  只读代码/文本查看器提供 `Copy`、`Select All`（撤销、重做、剪切、粘贴在只读查看器中
  禁用）；`View` 提供 `New Search Tab`、`Tag Vocabulary`、`File Tree`（切换到侧栏文件
  视图）、`Show Sidebar`、`Search Results in New Tab` 与 WebKit 兼容模式开关；`Help`
  显示关于对话框。顶部栏显示当前工作区名称和“搜索/词汇表/侧栏”快捷按钮。
- **工作区**：根为 `.cqb` 的父目录，传入 `.cqb` 本身或其父目录都可打开。访问历史记录
  MRU，支持切换、移除与清空；无参数启动时优先打开上次有效工作区，否则侧栏打开“最近
  工作区”视图。
- **用户数据**：历史与设置保存在用户级数据目录（Linux 通常为
  `~/.local/share/cqb_navi/`，尊重 `XDG_DATA_HOME`）：`workspaces.json`、`settings.json`。
  `settings.json` 的 `webkit_disable_sandbox` 控制 WebKit 兼容模式，
  `search_results_new_tab`（默认 true）控制搜索结果打开方式。
- **侧栏与右栏标签页**：左侧栏不是标签容器，没有 tab 标题与前进/后退；底部常备“文件”
  “历史”“服务”图标切换视图。右侧是标签容器，标签类型包括文档、搜索与标签词汇表；
  右栏标签列表左侧有前进/后退按钮，记录由搜索结果/文件打开产生的标签切换与文档位置
  （含搜索标签被替换时的快照恢复）；手动点击标签不写入历史，关闭标签会清理指向它的
  历史记录。当前不支持标签跨栏移动。
- **左栏（侧栏）**：默认在打开工作区后显示“文件”视图（文件树）；底部“历史”图标切换到
  最近工作区，“服务”图标显示工作区路径、连接状态、索引按钮、状态消息与 WebKit 兼容
  模式设置。服务图标常备在侧栏底部，其圆点/颜色随连接状态变化（已连接有索引为 `●`，
  连接但未索引为 `◐`，启动中为 `◌`，失败为 `✕`，未连接为 `○`）。左栏可拖动分隔条
  调整宽度，宽度在本会话保留；`View → Show Sidebar` 或顶栏“侧栏”可隐藏/显示左栏，
  隐藏后右栏占满宽度，隐藏时底部图标也随左栏隐藏。
- **服务生命周期**：打开工作区时若 `cqb_svr` 未运行，提示并可在确认后由 `cqb_navi`
  托管启动；托管服务以 `--no-initial-scan` 启动，已有服务只连接不终止。退出应用时结束
  本进程启动的 `cqb_svr` 与 `rs_scan`；切换工作区时保留已托管服务直到退出。
- **索引**：没有 `.cqb` 但存在 `Cargo.toml` 时提示建立索引。初始索引、增量索引与全量
  索引都由 `cqb_navi` 启动 `rs_scan --once` 并跟踪；增量以 `/health` 返回的当前版本
  commit 为 base，缺失时退化为全量。侧栏“服务”视图显示服务状态、版本与 commit，并提供
  “增量索引”“全量索引”按钮。
- **搜索**：`View → New Search Tab`、顶栏“搜索”可新建搜索标签，可同时打开多个；每个
  搜索标签独立保存输入、结果、总数、运行/错误状态与语法帮助开关。新搜索标签（查询为空）
  直接显示“支持的查询语法”帮助：基础 AND/OR/NOT、括号、引号、`*` 前缀、`field:value`
  语法，从 `cqb_query::fields()` 生成的全部字段/取值/示例，以及可点击后填入并执行的常用
  示例（含 `refs`/`uses`/`calls` 对应的 `referenced-by`/`references`/`called-by`、tag、
  关系过滤与 rev；含 `::` 的字段值加引号后，引号内词尾 `*` 仍按前缀匹配）。查询非空时
  右上角可在“语法帮助/返回结果”间切换。输入后回车提交
  `cqb_svr /query`（上限 100 条）；提交前用 `cqb_query::parse_query` 本地校验，错误
  信息与 `cqb_svr`/`cqb` 一致。历史版本可在表达式中写 `rev:<commit|vN>`，不提供单独的
  版本下拉。点击结果时按 `search_results_new_tab` 配置：开启时在右栏新建/聚焦文档标签，
  关闭时把触发该结果的搜索标签替换为文档标签。不索引源码正文。`cqb` 的 `history`/`deps`
  是独立子命令与接口，本轮搜索页不提供专用结果视图。
- **标签词汇表**：`View → Tag Vocabulary` 或顶栏“词汇表”打开/聚焦唯一的标签词汇表
  标签。内容通过 `POST /tags` 显示唯一用户标签词汇表与“待审/全部”过滤（标签文本、
  出现次数、批准状态、是否收录），以及“词汇表已锁定/未锁定”状态和“锁定/解锁”按钮
  （`POST /tags/lock`）。对词汇表中的每个标签提供“批准”“删除”按钮
  （`POST /tags/review`），批准是词汇表级的，会同时批准该标签的所有出现；未收录标签
  （词汇表锁定期间扫描到）以“未收录”显示且不可批准。“位置”或点击标签条目会通过
  `POST /tags/occurrences` 查看当前版本的出现位置并跳转源文件。“缺失标签”模式调用
  `POST /tags/gaps`，按默认建模对象（类型与函数）与 `@ability/@domain/@layer` 要求列出
  缺失标签的符号。列表单次最多显示 1000 条并显示总数（服务端响应支持 `limit`/`offset`
  分页）；服务未就绪或请求失败时显示错误。批准/删除/锁定提交期间面板变灰并显示
  “提交中…”，同时忽略重复提交；成功后面板显示结果反馈并自动刷新列表，无需手动点击
  “刷新”。面板只修改 `cqb_svr` 中的词汇表/批准状态，不修改源码注释；索引完成后若
  词汇表标签存在会自动刷新。
- **文件树**：基于 nsh 官方 `Tree` 组件，行内容通过其 `render_item` 按深度缩进并按目录
  展开状态旋转箭头，带悬停、选中与键盘焦点样式；遵循 `.gitignore`、隐藏 `.git`/`.cqb`、
  按需加载子目录，单击文件在右栏打开/聚焦文档标签。
- **查看器**：右栏可有多个文档标签、每个标签一个文档，不支持栏内分屏；`.rs` 用 nsh
  Editor 只读高亮，其他 UTF-8 文本以纯文本只读显示，二进制显示说明而不预览，SVG 在
  WebView 中渲染。
- **SVG 视口**：SVG 源码内联到 WebView 内的通用 HTML 视口页，保留 hover、点击、SVG
  脚本与工作区内相对资源；Ctrl+滚轮缩放，中键拖动平移，Ctrl+0 复位。XML 声明与
  DOCTYPE 不会带入视口页；`<script>`/`<style>` 的 CDATA 包装会去掉。
- **WebKit 兼容模式**：默认保持 WebKit 沙箱；开关默认关闭、持久化，修改后需重启
  `cqb_navi` 生效。开启时在创建 WebView 前设置
  `WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1`（当前环境 WebKitGTK 6.0 的已验证规避）。

本阶段不包含编辑、LSP、终端、Git 集成、标签会话与滚动位置跨重启保存或多窗口；
侧栏视图在切换工作区时回到文件视图，右栏标签在切换工作区时重置。`nsh run`/`nsh package` 与发行打包尚未纳入本轮。

## 测试

```bash
cargo test -p cqb_navi
cargo test -p cqb_navi --features gui
cargo test -p cqb_svr
python3 ../format_use_imports.py --check .
```

`--features gui` 下的 `gui::window_tests_` 用 nsh-testing 无窗口引擎驱动真实 App，覆盖
顶部汉堡按钮展开与工作区名称同行的水平菜单栏、悬停一级菜单自动展开/切换、移开不收起与点击外部收起、从 File 菜单打开历史并切换工作区、嵌套文件树缩进与懒加载、
Edit 菜单的 Select All / Copy、空历史启动、标签词汇表标签、搜索多标签、搜索结果新开/
替换与前进后退、搜索语法帮助/示例/本地校验、侧栏文件/历史/服务图标视图、左栏隐藏与
拖动调宽、标签批准提交中反馈与自动刷新以及 WebKit/搜索打开模式设置持久化。
`gui::tags` 的测试通过临时 UDS HTTP 服务验证 `/tags`、`/tags/review`、`/tags/lock`、
`/tags/occurrences`、`/tags/gaps` 请求编码与响应解析。Linux 人工验证覆盖服务托管与退出
清理、初始/增量/全量索引、搜索符号与关系跳转、文件树、多标签查看、前进后退、侧栏
图标视图、左栏隐藏/调宽以及 SVG 渲染/交互/缩放/平移。标签审核协议、GUI 行为与验收
标准见 [Issue #8](https://github.com/ljsnogard/cqb-rs/issues/8)，标签页化布局与可调
左右栏见 [Issue #9](https://github.com/ljsnogard/cqb-rs/issues/9)；原 GUI 需求见
[Issue #7](https://github.com/ljsnogard/cqb-rs/issues/7)。

无头 CLI 集成测试检查 `--help` 列出全部 12 个无头选项，以及非法参数以非零退出码失败。
验收阶段曾在小型工作区对原 `cqb_graph` 与 `cqb_navi` 使用相同参数（覆盖
architecture/radial、color-by、cluster scc/component、`--rev`、`--no-svg` 与
`--format both`）比较生成的 SVG/JSON/SARIF，文件逐字节一致且退出码相同；原 `cqb_graph`
现已移除。`cqb_svr` 的 worker 默认查找同目录或 PATH 中的 `cqb_navi`，过渡选项
`--cqb-graph` 仍被接受。运行 `cqb_svr` 的集成测试前需先构建 workspace，确保同目录存在
`cqb_navi` 二进制。
