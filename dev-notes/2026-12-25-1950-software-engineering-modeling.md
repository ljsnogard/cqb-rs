# CQB-rs 软件工程建模记录（第三版：分层架构与交互式 SVG）

> 状态：按用户反馈重做词表并补充可交互 HTML 架构图；第一、二步等待用户审阅词表，
> 第三步（函数标签传播与 operate/integrate 标注）尚未执行。
>
> 交互式架构图：[docs/modeling-architecture.html](../docs/modeling-architecture.html)

## 本次修订

1. **按 `ArchLabel` 语义对齐三类标签**
   - `Ability`：软件功能横向扩展的单元 → 架构图的横向列；
   - `Layer`：软件功能纵向扩展的单元 → 架构图的纵向层（OSI 式 L0–L5 依赖）；
   - `Domain`：层次与能力交汇的单元 → 架构图中层行与能力列交叉格内的 domain 芯片。
   - domain 标签统一改为交汇格前缀：`core_<ability>_<object>` 或
     `<layer-base>_<object>`。由此每个 domain 标签唯一归属于一个 Layer × Ability 交汇格；
     上一版按 crate 前缀共享的 domain（如 `core_label`、`rs_scan_diagnostic`）已全部替换。
2. **生成可交互 SVG 架构图**：`docs/modeling-architecture.html` 用 SVG 绘制分层架构，
   ability 为列、layer 为行、domain 位于行列交汇格；悬停 ability 列头、layer 标签、domain
   芯片或依赖连线可显示含义；可切换依赖连线显示。
3. **保留原始查询证据**：本文件继续收录 `GET /health`、ability/layer/domain/旧标签的原始
   cqb_svr 查询输出，以及 121 个生产类型清单。

## 范围与排除

- 对象：生产类型（`struct` / `enum` / `trait` / `type_alias` / `union`）共 **121 个**。
- 排除：4 个测试辅助类型（TestRepo、Server、TestDir、ExpectedDecl）；9 个非独立关联类型项
  （`TrDecode::Alloc`、`FromStr::Err`、`TrMessageEncoder::Value`、`TrMessageDecoder::Output`、
  `IntoCommit::Date`/`Id`、`TrVersioned::Commit`）。
- 函数暂不按本版词表重新传播：此前 7 个函数的旧 ability/domain/layer 标签已删除，现有
  9 个函数只保留既有 `@role::operate`；第三步再按类型引用关系与函数意图统一判断。

## 一、ArchLabel 语义与架构图

`ArchLabel` 的定义与图中对应关系：

| 标签 | `ArchLabel` 定义 | 图中表达 |
| --- | --- | --- |
| `Ability` | 能力：软件功能横向扩展的单元 | 横向列（`scan`、`analyze`、`report`、`index`、`search`、`serve`、`model`） |
| `Layer` | 层次：软件功能纵向扩展的单元 | 纵向层（L5 顶部 → L0 底部，带依赖箭头与 OSI 式分层） |
| `Domain` | 领域：层次与能力交汇的单元 | 某个 layer 行 × 某个 ability 列的交叉格中的 domain 芯片 |

domain 命名规则：

- `core_layer` 共享 core 层的多个 ability，domain 为 `core_<ability>_<object>`；
- 其它 crate 独有层每层只对应一个 ability，domain 为 `<layer-base>_<object>`
  （例如 `rs_scan_analyze_layer` 的 domain 以 `rs_scan_analyze_` 开头）。

由此 `domain` 名称本身即能看出所属层/能力；当前 **62 个 domain** 分别落在 **14 个有内容的
Layer × Ability 交汇格**中，且每个 domain 只出现在一个格内。HTML 图由 cqb_svr 查询结果
（源码提交锚点、121 个生产类型）生成，图中每个 domain 芯片都带悬停说明。

## 二、层模型（OSI 式层次）

层名统一带 `_layer` 后缀；`core_layer` 是项目共有核心，其余层为单 crate 独有且只对应一个
ability。依赖方向为上层 → 下层：

| 层 | 级别 | 所属 crate | 对应 ability | 作用域 | 依赖的下层 |
| --- | --- | --- | --- | --- | --- |
| `core_layer` | L0 | `cqb_core` | 多 ability 共用（model/report/index/search/scan/analyze） | **项目共有** | 无 |
| `rs_scan_scan_layer` | L1 | `cqb_rs_scan` | `scan` | crate 独有 | `core_layer` |
| `cidb_index_layer` | L1 | `cidb` | `index` | crate 独有 | `core_layer` |
| `cqb_query_search_layer` | L1 | `cqb_query` | `search` | crate 独有 | `core_layer` |
| `rs_scan_analyze_layer` | L2 | `cqb_rs_scan` | `analyze` | crate 独有 | `core_layer`、`rs_scan_scan_layer` |
| `cidb_search_layer` | L2 | `cidb` | `search` | crate 独有 | `core_layer`、`cidb_index_layer` |
| `rs_scan_report_layer` | L3 | `cqb_rs_scan` | `report` | crate 独有 | `core_layer`、`rs_scan_analyze_layer` |
| `cqb_svr_serve_layer` | L4 | `cqb_svr` | `serve` | crate 独有 | `core_layer`、`cidb_index_layer`、`cidb_search_layer`、`cqb_query_search_layer`、`rs_scan_report_layer`（运行时启动子进程） |
| `cqb_cli_search_layer` | L5 | `cqb` | `search` | crate 独有 | `core_layer`、`cqb_query_search_layer`、`cqb_svr_serve_layer`（运行时 UDS HTTP） |

```text
L0  core_layer（项目共有核心）
     ├── L1 rs_scan_scan_layer ──▶ L2 rs_scan_analyze_layer ──▶ L3 rs_scan_report_layer
     ├── L1 cidb_index_layer ──▶ L2 cidb_search_layer
     └── L1 cqb_query_search_layer
L4  cqb_svr_serve_layer  ← cidb_index_layer, cidb_search_layer, cqb_query_search_layer,
                            rs_scan_report_layer（运行时子进程）
L5  cqb_cli_search_layer ← cqb_query_search_layer, cqb_svr_serve_layer（运行时 UDS HTTP）
```

`rs_scan`、`cidb`、`cqb_query` 是从 core 分出的同级下层；`cqb_svr`（L4）和 `cqb`（L5）是
更高消费层。依赖图与 HTML 图中的实线（编译依赖）和橙色虚线（运行时依赖）一致。

## 三、Ability 词表

| ability | 含义 |
| --- | --- |
| `scan` | 扫描源码：发现项目/目录/文件，解析语法与注释 token |
| `analyze` | 分析标签、文档、符号、关系，生成代码模型及其变化 |
| `report` | 生成并报告版本快照、增量、诊断与构建检查状态 |
| `index` | 在 cidb 中存储、版本化、维护索引与历史 |
| `search` | 解析查询并检索符号、标签、关系与历史 |
| `serve` | 以常驻 UDS HTTP 服务接入索引与查询，并编排 rs_scan 子进程 |
| `model` | 定义共享标签词表、协议数据模型与类型化查询模型 |

除 `core_layer` 外，每个层只对应一个 ability；同一 ability 可在多个 crate 层出现
（如 `search` 分布在 cidb/cqb_query/cqb 的独立层）。

## 四、Domain 词表（Layer × Ability 交汇）

domain 的对象后缀含义（同一对象后缀可出现在不同交汇格中，但完整 domain 名称唯一）：

| 对象后缀 | 含义 |
| --- | --- |
| `allocator` | 扫描 arena allocator（ScanAlloc） |
| `cargo` | Cargo 清单、workspace 与构建检查 |
| `command` | 命令行参数与命令 |
| `comment` | 原始注释 token |
| `commit` | 提交/版本模型（IntoCommit/TrVersioned/CommitKey） |
| `diagnostic` | 错误、诊断与检查状态 |
| `directory` | 目录 |
| `document` | 文档块与文档文本 |
| `file` | 文件、指纹与文件增量 |
| `git` | git 版本与脏文件 |
| `grammar` | 查询文本与语法错误 |
| `history` | 历史查询与版本历史行 |
| `index` | 索引快照、增量、版本与索引操作 |
| `label` | 标签元模型（MetaLabel/RoleLabel/ArchLabel 等） |
| `line` | 行 |
| `path` | 路径 |
| `position` | 字节范围与行列位置 |
| `project` | 项目/扫描根 |
| `protocol` | 线协议与 JSON 编解码 |
| `query` | 查询表达式、查询规格、查询结果与 SQL 参数 |
| `relation` | 关系及关系目标 |
| `schema` | 查询字段 schema |
| `scope` | 扫描范围 |
| `source` | 源码文件/文本 |
| `state` | 服务状态 |
| `store` | 索引/版本存储与 worker 状态 |
| `symbol` | 符号身份、快照与声明 |
| `syntax` | 语法树与语法条目 |
| `tag` | 标签语法与标签出现 |
| `text` | 文本 |
| `workspace` | Cargo workspace |

### 各交汇格中的 domain

| Layer | Ability | Domain（层次与能力交汇的具体领域） |
| --- | --- | --- |
| `cqb_cli_search_layer` | `search` | `cqb_cli_search_command` |
| `cqb_svr_serve_layer` | `serve` | `cqb_svr_serve_state` |
| `rs_scan_report_layer` | `report` | `rs_scan_report_cargo`、`rs_scan_report_command`、`rs_scan_report_diagnostic`、`rs_scan_report_git` |
| `rs_scan_analyze_layer` | `analyze` | `rs_scan_analyze_comment`、`rs_scan_analyze_diagnostic`、`rs_scan_analyze_document`、`rs_scan_analyze_file`、`rs_scan_analyze_path`、`rs_scan_analyze_project`、`rs_scan_analyze_relation`、`rs_scan_analyze_symbol`、`rs_scan_analyze_syntax`、`rs_scan_analyze_tag`、`rs_scan_analyze_text` |
| `cidb_search_layer` | `search` | `cidb_search_query` |
| `rs_scan_scan_layer` | `scan` | `rs_scan_scan_allocator`、`rs_scan_scan_cargo`、`rs_scan_scan_comment`、`rs_scan_scan_diagnostic`、`rs_scan_scan_directory`、`rs_scan_scan_file`、`rs_scan_scan_line`、`rs_scan_scan_path`、`rs_scan_scan_position`、`rs_scan_scan_project`、`rs_scan_scan_source`、`rs_scan_scan_syntax`、`rs_scan_scan_workspace` |
| `cidb_index_layer` | `index` | `cidb_index_diagnostic`、`cidb_index_history`、`cidb_index_query`、`cidb_index_store` |
| `cqb_query_search_layer` | `search` | `cqb_query_search_diagnostic`、`cqb_query_search_grammar`、`cqb_query_search_schema` |
| `core_layer` | `scan` | `core_scan_scope` |
| `core_layer` | `analyze` | `core_analyze_diagnostic` |
| `core_layer` | `report` | `core_report_diagnostic`、`core_report_index`、`core_report_relation`、`core_report_symbol` |
| `core_layer` | `index` | `core_index_commit`、`core_index_index`、`core_index_relation`、`core_index_symbol` |
| `core_layer` | `search` | `core_search_history`、`core_search_index`、`core_search_query`、`core_search_relation`、`core_search_symbol`、`core_search_tag` |
| `core_layer` | `model` | `core_model_commit`、`core_model_diagnostic`、`core_model_label`、`core_model_position`、`core_model_protocol`、`core_model_relation`、`core_model_symbol`、`core_model_tag` |

## 五、第一步标注结果

121 个生产类型全部具备 `@ability` / `@domain` / `@layer`，缺失 0。按层分布：

| 层 | 类型数 |
| --- | --- |
| `core_layer` | 60 |
| `rs_scan_scan_layer` | 21 |
| `rs_scan_analyze_layer` | 19 |
| `rs_scan_report_layer` | 6 |
| `cidb_index_layer` | 7 |
| `cidb_search_layer` | 1 |
| `cqb_query_search_layer` | 3 |
| `cqb_svr_serve_layer` | 1 |
| `cqb_cli_search_layer` | 3 |

按 ability 的标签出现次数（类型）：`scan` 23、`analyze` 22、`report` 20、`index` 22、
`search` 23、`serve` 1、`model` 28。`core_layer` 允许类型携带多个 ability，因此总次数
大于 121；非核心层均为单 ability。

分 crate 归类原则与前版一致：`cqb_core` 全部在 `core_layer`；`cqb_rs_scan` 按
`scan → analyze → report` 分层；`cidb` 分 `index`/`search`；`cqb_query` 为 `search`；
`cqb_svr` 为 `serve`；`cqb` 为 `search`。15 个历史类型原有的 `@role` 标签保留（13 个
`role::define`、1 个 `role::integrate`、2 个 `role::operate`）。

## 六、第二步 cqb_svr 查询核验与清理

查询方法（通过 cqb_svr `/query`，健康检查用 `curl` 访问 `/health`）：

```bash
./target/debug/cqb query 'kind:struct' --limit 0 --socket .cqb/cqb_svr.http.uds
./target/debug/cqb query 'tag:"@ability model"' --limit 0 --socket .cqb/cqb_svr.http.uds
./target/debug/cqb query 'tag:"@layer core_layer"' --limit 0 --socket .cqb/cqb_svr.http.uds
./target/debug/cqb query 'tag:"@domain core_model_label"' --limit 0 --socket .cqb/cqb_svr.http.uds
```

核验结果：

- 121 个生产类型均具备 ability/domain/layer（缺失 0）；
- 62 个 domain 按命名前缀校验，每个都唯一归属于一个 Layer × Ability 交汇格；
- 非核心层每层恰好一个 ability；
- 上一版（第二版）的 41 个 crate 前缀 domain 标签全部查询为 0；更早的
  `@ability error`、`@ability display`、`@domain syntax`、`@layer syntax`、`@layer data`、
  `@domain commit` 也均为 0；
- 旧函数 ability/domain/layer 标签已删除，仅保留 9 个函数的 `@role::operate`；
- 当前索引（源码提交 `ae29680d5ea1`）：版本 1、790 个符号、8973 条关系、
  `workspace: false`、`check: passed`。

### 原始 cqb_svr 输出

`GET /health` 原始响应：

```json
{"indexed":true,"version":{"id":1,"meta":{"repo":"/home/lino/projects/me.noli/old-cantare/CQB-rs","branch":"dev/v0.1.0","commit":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","parent":"79045789033c3593f96f61f47554f0331032088d157c8a25316736f7890357e3","created_at":1798200800,"workspace":false,"check":"passed"},"current":true},"symbols":790,"relations":8973,"versions":1,"check":"passed"}
```

各 ability/layer/domain、旧标签、类型种类与带结果样例的原始查询输出：

```text
### cqb query 'tag:"@ability analyze"' --limit 0
{"query":"tag:\"@ability analyze\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":22}

### cqb query 'tag:"@ability index"' --limit 0
{"query":"tag:\"@ability index\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":22}

### cqb query 'tag:"@ability model"' --limit 0
{"query":"tag:\"@ability model\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":28}

### cqb query 'tag:"@ability report"' --limit 0
{"query":"tag:\"@ability report\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":20}

### cqb query 'tag:"@ability scan"' --limit 0
{"query":"tag:\"@ability scan\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":23}

### cqb query 'tag:"@ability search"' --limit 0
{"query":"tag:\"@ability search\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":23}

### cqb query 'tag:"@ability serve"' --limit 0
{"query":"tag:\"@ability serve\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@layer cidb_index_layer"' --limit 0
{"query":"tag:\"@layer cidb_index_layer\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":7}

### cqb query 'tag:"@layer cidb_search_layer"' --limit 0
{"query":"tag:\"@layer cidb_search_layer\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@layer core_layer"' --limit 0
{"query":"tag:\"@layer core_layer\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":60}

### cqb query 'tag:"@layer cqb_cli_search_layer"' --limit 0
{"query":"tag:\"@layer cqb_cli_search_layer\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":3}

### cqb query 'tag:"@layer cqb_query_search_layer"' --limit 0
{"query":"tag:\"@layer cqb_query_search_layer\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":3}

### cqb query 'tag:"@layer cqb_svr_serve_layer"' --limit 0
{"query":"tag:\"@layer cqb_svr_serve_layer\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@layer rs_scan_analyze_layer"' --limit 0
{"query":"tag:\"@layer rs_scan_analyze_layer\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":19}

### cqb query 'tag:"@layer rs_scan_report_layer"' --limit 0
{"query":"tag:\"@layer rs_scan_report_layer\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":6}

### cqb query 'tag:"@layer rs_scan_scan_layer"' --limit 0
{"query":"tag:\"@layer rs_scan_scan_layer\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":21}

### cqb query 'tag:"@domain cidb_index_diagnostic"' --limit 0
{"query":"tag:\"@domain cidb_index_diagnostic\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@domain cidb_index_history"' --limit 0
{"query":"tag:\"@domain cidb_index_history\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@domain cidb_index_query"' --limit 0
{"query":"tag:\"@domain cidb_index_query\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":2}

### cqb query 'tag:"@domain cidb_index_store"' --limit 0
{"query":"tag:\"@domain cidb_index_store\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":5}

### cqb query 'tag:"@domain cidb_search_query"' --limit 0
{"query":"tag:\"@domain cidb_search_query\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@domain core_analyze_diagnostic"' --limit 0
{"query":"tag:\"@domain core_analyze_diagnostic\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":3}

### cqb query 'tag:"@domain core_index_commit"' --limit 0
{"query":"tag:\"@domain core_index_commit\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":3}

### cqb query 'tag:"@domain core_index_index"' --limit 0
{"query":"tag:\"@domain core_index_index\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":12}

### cqb query 'tag:"@domain core_index_relation"' --limit 0
{"query":"tag:\"@domain core_index_relation\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@domain core_index_symbol"' --limit 0
{"query":"tag:\"@domain core_index_symbol\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@domain core_model_commit"' --limit 0
{"query":"tag:\"@domain core_model_commit\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":3}

### cqb query 'tag:"@domain core_model_diagnostic"' --limit 0
{"query":"tag:\"@domain core_model_diagnostic\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@domain core_model_label"' --limit 0
{"query":"tag:\"@domain core_model_label\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":5}

### cqb query 'tag:"@domain core_model_position"' --limit 0
{"query":"tag:\"@domain core_model_position\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":3}

### cqb query 'tag:"@domain core_model_protocol"' --limit 0
{"query":"tag:\"@domain core_model_protocol\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":3}

### cqb query 'tag:"@domain core_model_relation"' --limit 0
{"query":"tag:\"@domain core_model_relation\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":4}

### cqb query 'tag:"@domain core_model_symbol"' --limit 0
{"query":"tag:\"@domain core_model_symbol\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":7}

### cqb query 'tag:"@domain core_model_tag"' --limit 0
{"query":"tag:\"@domain core_model_tag\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":2}

### cqb query 'tag:"@domain core_report_diagnostic"' --limit 0
{"query":"tag:\"@domain core_report_diagnostic\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":3}

### cqb query 'tag:"@domain core_report_index"' --limit 0
{"query":"tag:\"@domain core_report_index\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":11}

### cqb query 'tag:"@domain core_report_relation"' --limit 0
{"query":"tag:\"@domain core_report_relation\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@domain core_report_symbol"' --limit 0
{"query":"tag:\"@domain core_report_symbol\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@domain core_scan_scope"' --limit 0
{"query":"tag:\"@domain core_scan_scope\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":2}

### cqb query 'tag:"@domain core_search_history"' --limit 0
{"query":"tag:\"@domain core_search_history\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":4}

### cqb query 'tag:"@domain core_search_index"' --limit 0
{"query":"tag:\"@domain core_search_index\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@domain core_search_query"' --limit 0
{"query":"tag:\"@domain core_search_query\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":11}

### cqb query 'tag:"@domain core_search_relation"' --limit 0
{"query":"tag:\"@domain core_search_relation\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":3}

### cqb query 'tag:"@domain core_search_symbol"' --limit 0
{"query":"tag:\"@domain core_search_symbol\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":2}

### cqb query 'tag:"@domain core_search_tag"' --limit 0
{"query":"tag:\"@domain core_search_tag\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@domain cqb_cli_search_command"' --limit 0
{"query":"tag:\"@domain cqb_cli_search_command\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":3}

### cqb query 'tag:"@domain cqb_query_search_diagnostic"' --limit 0
{"query":"tag:\"@domain cqb_query_search_diagnostic\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@domain cqb_query_search_grammar"' --limit 0
{"query":"tag:\"@domain cqb_query_search_grammar\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":2}

### cqb query 'tag:"@domain cqb_query_search_schema"' --limit 0
{"query":"tag:\"@domain cqb_query_search_schema\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@domain cqb_svr_serve_state"' --limit 0
{"query":"tag:\"@domain cqb_svr_serve_state\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@domain rs_scan_analyze_comment"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_comment\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@domain rs_scan_analyze_diagnostic"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_diagnostic\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":2}

### cqb query 'tag:"@domain rs_scan_analyze_document"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_document\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":5}

### cqb query 'tag:"@domain rs_scan_analyze_file"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_file\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@domain rs_scan_analyze_path"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_path\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@domain rs_scan_analyze_project"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_project\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@domain rs_scan_analyze_relation"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_relation\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":4}

### cqb query 'tag:"@domain rs_scan_analyze_symbol"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_symbol\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":8}

### cqb query 'tag:"@domain rs_scan_analyze_syntax"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_syntax\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":4}

### cqb query 'tag:"@domain rs_scan_analyze_tag"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_tag\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":6}

### cqb query 'tag:"@domain rs_scan_analyze_text"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_text\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@domain rs_scan_report_cargo"' --limit 0
{"query":"tag:\"@domain rs_scan_report_cargo\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":4}

### cqb query 'tag:"@domain rs_scan_report_command"' --limit 0
{"query":"tag:\"@domain rs_scan_report_command\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@domain rs_scan_report_diagnostic"' --limit 0
{"query":"tag:\"@domain rs_scan_report_diagnostic\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":4}

### cqb query 'tag:"@domain rs_scan_report_git"' --limit 0
{"query":"tag:\"@domain rs_scan_report_git\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@domain rs_scan_scan_allocator"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_allocator\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@domain rs_scan_scan_cargo"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_cargo\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":2}

### cqb query 'tag:"@domain rs_scan_scan_comment"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_comment\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":3}

### cqb query 'tag:"@domain rs_scan_scan_diagnostic"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_diagnostic\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@domain rs_scan_scan_directory"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_directory\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@domain rs_scan_scan_file"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_file\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":6}

### cqb query 'tag:"@domain rs_scan_scan_line"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_line\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":2}

### cqb query 'tag:"@domain rs_scan_scan_path"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_path\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":2}

### cqb query 'tag:"@domain rs_scan_scan_position"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_position\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":4}

### cqb query 'tag:"@domain rs_scan_scan_project"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_project\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":4}

### cqb query 'tag:"@domain rs_scan_scan_source"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_source\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":4}

### cqb query 'tag:"@domain rs_scan_scan_syntax"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_syntax\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":7}

### cqb query 'tag:"@domain rs_scan_scan_workspace"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_workspace\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":1}

### cqb query 'tag:"@ability error"' --limit 0
{"query":"tag:\"@ability error\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@ability display"' --limit 0
{"query":"tag:\"@ability display\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain syntax"' --limit 0
{"query":"tag:\"@domain syntax\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@layer syntax"' --limit 0
{"query":"tag:\"@layer syntax\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@layer data"' --limit 0
{"query":"tag:\"@layer data\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain commit"' --limit 0
{"query":"tag:\"@domain commit\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'kind:struct' --limit 0
{"query":"kind:struct","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":83}

### cqb query 'kind:enum' --limit 0
{"query":"kind:enum","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":31}

### cqb query 'kind:trait' --limit 0
{"query":"kind:trait","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":5}

### cqb query 'kind:type_alias' --limit 0
{"query":"kind:type_alias","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":15}

### cqb query 'tag:"@layer core_layer"' --limit 1
{"query":"tag:\"@layer core_layer\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[["Symbol",{"symbol":{"id":{"file":"crates/cqb_core/src/history.rs","kind":"trait","path":["IntoCommit"]},"name":"IntoCommit","full_path":"cqb_core::history::IntoCommit","crate_name":"cqb_core","module_path":["history"],"visibility":["Public",null],"signature":"pub trait IntoCommit","doc":"所有可以表达出一个提交版本的内容\n\n@role::define\n@ability model, index\n@domain core_model_commit, core_index_commit\n@layer core_layer","span":{"file":"crates/cqb_core/src/history.rs","range":{"start":172,"end":323},"start":{"line":7,"column":1},"end":{"line":12,"column":2}},"tags":[{"kind":"meta","meta":"role::define","span":{"file":"crates/cqb_core/src/history.rs","range":{"start":61,"end":74},"start":{"line":3,"column":5},"end":{"line":3,"column":18}}},{"kind":"user","meta":"arch::ability","label":"model","span":{"file":"crates/cqb_core/src/history.rs","range":{"start":79,"end":100},"start":{"line":4,"column":5},"end":{"line":4,"column":26}}},{"kind":"user","meta":"arch::ability","label":"index","span":{"file":"crates/cqb_core/src/history.rs","range":{"start":79,"end":100},"start":{"line":4,"column":5},"end":{"line":4,"column":26}}},{"kind":"user","meta":"arch::domain","label":"core_model_commit","span":{"file":"crates/cqb_core/src/history.rs","range":{"start":105,"end":149},"start":{"line":5,"column":5},"end":{"line":5,"column":49}}},{"kind":"user","meta":"arch::domain","label":"core_index_commit","span":{"file":"crates/cqb_core/src/history.rs","range":{"start":105,"end":149},"start":{"line":5,"column":5},"end":{"line":5,"column":49}}},{"kind":"user","meta":"arch::layer","label":"core_layer","span":{"file":"crates/cqb_core/src/history.rs","range":{"start":154,"end":171},"start":{"line":6,"column":5},"end":{"line":6,"column":22}}}],"fingerprint":18158830219356929462},"revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d"}]],"total":60}
```

第二版 41 个旧 domain 标签的清理查询原始输出（全部 `total: 0`）：

```text
### cqb query 'tag:"@domain cidb_diagnostic"' --limit 0
{"query":"tag:\"@domain cidb_diagnostic\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain cidb_history"' --limit 0
{"query":"tag:\"@domain cidb_history\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain cidb_index"' --limit 0
{"query":"tag:\"@domain cidb_index\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain cidb_query"' --limit 0
{"query":"tag:\"@domain cidb_query\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain core_commit"' --limit 0
{"query":"tag:\"@domain core_commit\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain core_diagnostic"' --limit 0
{"query":"tag:\"@domain core_diagnostic\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain core_history"' --limit 0
{"query":"tag:\"@domain core_history\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain core_index"' --limit 0
{"query":"tag:\"@domain core_index\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain core_label"' --limit 0
{"query":"tag:\"@domain core_label\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain core_position"' --limit 0
{"query":"tag:\"@domain core_position\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain core_protocol"' --limit 0
{"query":"tag:\"@domain core_protocol\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain core_query"' --limit 0
{"query":"tag:\"@domain core_query\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain core_relation"' --limit 0
{"query":"tag:\"@domain core_relation\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain core_scope"' --limit 0
{"query":"tag:\"@domain core_scope\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain core_symbol"' --limit 0
{"query":"tag:\"@domain core_symbol\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain core_tag"' --limit 0
{"query":"tag:\"@domain core_tag\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain cqb_cli_command"' --limit 0
{"query":"tag:\"@domain cqb_cli_command\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain cqb_query_diagnostic"' --limit 0
{"query":"tag:\"@domain cqb_query_diagnostic\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain cqb_query_grammar"' --limit 0
{"query":"tag:\"@domain cqb_query_grammar\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain cqb_query_schema"' --limit 0
{"query":"tag:\"@domain cqb_query_schema\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain cqb_svr_state"' --limit 0
{"query":"tag:\"@domain cqb_svr_state\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_allocator"' --limit 0
{"query":"tag:\"@domain rs_scan_allocator\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_cargo"' --limit 0
{"query":"tag:\"@domain rs_scan_cargo\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_command"' --limit 0
{"query":"tag:\"@domain rs_scan_command\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_comment"' --limit 0
{"query":"tag:\"@domain rs_scan_comment\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_diagnostic"' --limit 0
{"query":"tag:\"@domain rs_scan_diagnostic\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_directory"' --limit 0
{"query":"tag:\"@domain rs_scan_directory\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_document"' --limit 0
{"query":"tag:\"@domain rs_scan_document\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_file"' --limit 0
{"query":"tag:\"@domain rs_scan_file\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_git"' --limit 0
{"query":"tag:\"@domain rs_scan_git\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_line"' --limit 0
{"query":"tag:\"@domain rs_scan_line\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_path"' --limit 0
{"query":"tag:\"@domain rs_scan_path\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_position"' --limit 0
{"query":"tag:\"@domain rs_scan_position\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_project"' --limit 0
{"query":"tag:\"@domain rs_scan_project\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_relation"' --limit 0
{"query":"tag:\"@domain rs_scan_relation\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_source"' --limit 0
{"query":"tag:\"@domain rs_scan_source\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_symbol"' --limit 0
{"query":"tag:\"@domain rs_scan_symbol\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_syntax"' --limit 0
{"query":"tag:\"@domain rs_scan_syntax\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_tag"' --limit 0
{"query":"tag:\"@domain rs_scan_tag\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_text"' --limit 0
{"query":"tag:\"@domain rs_scan_text\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_workspace"' --limit 0
{"query":"tag:\"@domain rs_scan_workspace\"","revision":"ae29680d5ea138ba12c19116ea6c6cbe13d6ce1de0c7d6fdb4c14eb226cde70d","results":[],"total":0}
```

## 七、类型标签清单

以下清单由 `.cqb` 索引的 cqb_svr 查询导出，按 crate 分组，列出每个生产类型的当前
`@ability` / `@domain` / `@layer`：

### `cidb`

- `cidb::db::Command_` (`type_alias`): `@ability index` / `@domain cidb_index_store` / `@layer cidb_index_layer`
- `cidb::db::Inner_` (`struct`): `@ability index` / `@domain cidb_index_store` / `@layer cidb_index_layer`
- `cidb::db::IndexDb` (`struct`): `@ability index` / `@domain cidb_index_store, cidb_index_query` / `@layer cidb_index_layer`
- `cidb::error::DbError` (`enum`): `@ability index` / `@domain cidb_index_diagnostic` / `@layer cidb_index_layer`
- `cidb::query::Params_` (`struct`): `@ability search` / `@domain cidb_search_query` / `@layer cidb_search_layer`
- `cidb::store::WorkerState_` (`struct`): `@ability index` / `@domain cidb_index_store` / `@layer cidb_index_layer`
- `cidb::store::SqlParams_` (`type_alias`): `@ability index` / `@domain cidb_index_query` / `@layer cidb_index_layer`
- `cidb::store::VersionRow_` (`struct`): `@ability index` / `@domain cidb_index_store, cidb_index_history` / `@layer cidb_index_layer`

### `cqb`

- `cqb::Command_` (`enum`): `@ability search` / `@domain cqb_cli_search_command` / `@layer cqb_cli_search_layer`
- `cqb::Args` (`struct`): `@ability search` / `@domain cqb_cli_search_command` / `@layer cqb_cli_search_layer`
- `cqb::Cli_` (`enum`): `@ability search` / `@domain cqb_cli_search_command` / `@layer cqb_cli_search_layer`

### `cqb_core`

- `cqb_core::history::IntoCommit` (`trait`): `@ability model, index` / `@domain core_model_commit, core_index_commit` / `@layer core_layer`
- `cqb_core::history::TrVersioned` (`trait`): `@ability model, index` / `@domain core_model_commit, core_index_commit` / `@layer core_layer`
- `cqb_core::history::CommitKey` (`struct`): `@ability model, index` / `@domain core_model_commit, core_index_commit` / `@layer core_layer`
- `cqb_core::indexing::model::DeclKind` (`enum`): `@ability model` / `@domain core_model_symbol` / `@layer core_layer`
- `cqb_core::indexing::model::TagKind` (`enum`): `@ability model` / `@domain core_model_tag` / `@layer core_layer`
- `cqb_core::indexing::model::TextRange` (`struct`): `@ability model` / `@domain core_model_position` / `@layer core_layer`
- `cqb_core::indexing::model::SourcePos` (`struct`): `@ability model` / `@domain core_model_position` / `@layer core_layer`
- `cqb_core::indexing::model::SourceSpan` (`struct`): `@ability model` / `@domain core_model_position` / `@layer core_layer`
- `cqb_core::indexing::model::TagOccurrence` (`struct`): `@ability model` / `@domain core_model_tag` / `@layer core_layer`
- `cqb_core::indexing::model::DeclId` (`struct`): `@ability model` / `@domain core_model_symbol` / `@layer core_layer`
- `cqb_core::indexing::model::DeclSnapshot` (`struct`): `@ability model` / `@domain core_model_symbol` / `@layer core_layer`
- `cqb_core::indexing::model::DeclChange` (`enum`): `@ability model` / `@domain core_model_symbol` / `@layer core_layer`
- `cqb_core::indexing::model::IndexOp` (`enum`): `@ability report, index` / `@domain core_report_index, core_index_index` / `@layer core_layer`
- `cqb_core::indexing::model::IndexUpdate` (`struct`): `@ability report, index` / `@domain core_report_index, core_index_index` / `@layer core_layer`
- `cqb_core::indexing::model::IndexUpdateResponse` (`struct`): `@ability report, index` / `@domain core_report_index, core_index_index` / `@layer core_layer`
- `cqb_core::indexing::model::ErrorResponse` (`struct`): `@ability model` / `@domain core_model_diagnostic` / `@layer core_layer`
- `cqb_core::indexing::model::ScanRange` (`enum`): `@ability scan` / `@domain core_scan_scope` / `@layer core_layer`
- `cqb_core::indexing::model::ScanScope` (`enum`): `@ability scan` / `@domain core_scan_scope` / `@layer core_layer`
- `cqb_core::indexing::query::QueryField` (`enum`): `@ability search` / `@domain core_search_query` / `@layer core_layer`
- `cqb_core::indexing::query::QueryExpr` (`enum`): `@ability search` / `@domain core_search_query` / `@layer core_layer`
- `cqb_core::indexing::query::QuerySpec` (`struct`): `@ability search` / `@domain core_search_query` / `@layer core_layer`
- `cqb_core::indexing::query::QueryRequest` (`struct`): `@ability search` / `@domain core_search_query` / `@layer core_layer`
- `cqb_core::indexing::query::RelationDirection` (`enum`): `@ability search` / `@domain core_search_query, core_search_relation` / `@layer core_layer`
- `cqb_core::indexing::query::RelationQuery` (`struct`): `@ability search` / `@domain core_search_query, core_search_relation` / `@layer core_layer`
- `cqb_core::indexing::query::SymbolHit` (`struct`): `@ability search` / `@domain core_search_symbol, core_search_query` / `@layer core_layer`
- `cqb_core::indexing::query::RelationHit` (`struct`): `@ability search` / `@domain core_search_relation, core_search_query` / `@layer core_layer`
- `cqb_core::indexing::query::QueryResult` (`enum`): `@ability search` / `@domain core_search_query` / `@layer core_layer`
- `cqb_core::indexing::query::QueryResponse` (`struct`): `@ability search` / `@domain core_search_query` / `@layer core_layer`
- `cqb_core::indexing::query::HistoryChange` (`enum`): `@ability search` / `@domain core_search_history` / `@layer core_layer`
- `cqb_core::indexing::query::SymbolHistoryEntry` (`struct`): `@ability search` / `@domain core_search_history, core_search_symbol` / `@layer core_layer`
- `cqb_core::indexing::query::HistoryRequest` (`struct`): `@ability search` / `@domain core_search_history` / `@layer core_layer`
- `cqb_core::indexing::query::HistoryResponse` (`struct`): `@ability search` / `@domain core_search_history` / `@layer core_layer`
- `cqb_core::indexing::query::HealthResponse` (`struct`): `@ability index, search` / `@domain core_index_index, core_search_index` / `@layer core_layer`
- `cqb_core::indexing::query::TagFilter` (`struct`): `@ability search` / `@domain core_search_tag, core_search_query` / `@layer core_layer`
- `cqb_core::indexing::symbol::SymbolId` (`struct`): `@ability model` / `@domain core_model_symbol` / `@layer core_layer`
- `cqb_core::indexing::symbol::Visibility` (`enum`): `@ability model` / `@domain core_model_symbol` / `@layer core_layer`
- `cqb_core::indexing::symbol::SymbolSnapshot` (`struct`): `@ability model` / `@domain core_model_symbol` / `@layer core_layer`
- `cqb_core::indexing::symbol::RelationKind` (`enum`): `@ability model` / `@domain core_model_relation` / `@layer core_layer`
- `cqb_core::indexing::symbol::RelationResolution` (`enum`): `@ability model` / `@domain core_model_relation` / `@layer core_layer`
- `cqb_core::indexing::symbol::RelationTarget` (`enum`): `@ability model` / `@domain core_model_relation` / `@layer core_layer`
- `cqb_core::indexing::symbol::RelationSnapshot` (`struct`): `@ability model` / `@domain core_model_relation` / `@layer core_layer`
- `cqb_core::indexing::symbol::CheckStatus` (`enum`): `@ability analyze, report` / `@domain core_analyze_diagnostic, core_report_diagnostic` / `@layer core_layer`
- `cqb_core::indexing::symbol::DiagnosticLevel` (`enum`): `@ability analyze, report` / `@domain core_analyze_diagnostic, core_report_diagnostic` / `@layer core_layer`
- `cqb_core::indexing::symbol::CheckDiagnostic` (`struct`): `@ability analyze, report` / `@domain core_analyze_diagnostic, core_report_diagnostic` / `@layer core_layer`
- `cqb_core::indexing::symbol::VersionMeta` (`struct`): `@ability report, index` / `@domain core_report_index, core_index_index` / `@layer core_layer`
- `cqb_core::indexing::symbol::VersionInfo` (`struct`): `@ability report, index` / `@domain core_report_index, core_index_index` / `@layer core_layer`
- `cqb_core::indexing::symbol::Snapshot` (`struct`): `@ability report, index` / `@domain core_report_index, core_index_index` / `@layer core_layer`
- `cqb_core::indexing::symbol::SymbolChange` (`enum`): `@ability report, index` / `@domain core_report_index, core_report_symbol, core_index_index, core_index_symbol` / `@layer core_layer`
- `cqb_core::indexing::symbol::RelationChange` (`enum`): `@ability report, index` / `@domain core_report_index, core_report_relation, core_index_index, core_index_relation` / `@layer core_layer`
- `cqb_core::indexing::symbol::Delta` (`struct`): `@ability report, index` / `@domain core_report_index, core_index_index` / `@layer core_layer`
- `cqb_core::indexing::symbol::IndexRequest` (`enum`): `@ability report, index` / `@domain core_report_index, core_index_index` / `@layer core_layer`
- `cqb_core::indexing::symbol::IndexResponse` (`struct`): `@ability report, index` / `@domain core_report_index, core_index_index` / `@layer core_layer`
- `cqb_core::labels::TrLabel` (`trait`): `@ability model` / `@domain core_model_label` / `@layer core_layer`
- `cqb_core::labels::TrUserLabel` (`trait`): `@ability model` / `@domain core_model_label` / `@layer core_layer`
- `cqb_core::labels::MetaLabel` (`enum`): `@ability model` / `@domain core_model_label` / `@layer core_layer`
- `cqb_core::labels::RoleLabel` (`enum`): `@ability model` / `@domain core_model_label` / `@layer core_layer`
- `cqb_core::labels::ArchLabel` (`enum`): `@ability model` / `@domain core_model_label` / `@layer core_layer`
- `cqb_core::wire_enum::TrWireName` (`trait`): `@ability model` / `@domain core_model_protocol` / `@layer core_layer`
- `cqb_core::wire_enum::WireStringEncoder_` (`struct`): `@ability model` / `@domain core_model_protocol` / `@layer core_layer`
- `cqb_core::wire_enum::WireStringDecoder_` (`struct`): `@ability model` / `@domain core_model_protocol` / `@layer core_layer`

### `cqb_query`

- `cqb_query::adapter::Adapter_` (`struct`): `@ability search` / `@domain cqb_query_search_grammar` / `@layer cqb_query_search_layer`
- `cqb_query::error::QueryError` (`struct`): `@ability search` / `@domain cqb_query_search_grammar, cqb_query_search_diagnostic` / `@layer cqb_query_search_layer`
- `cqb_query::schema::FieldSpec` (`struct`): `@ability search` / `@domain cqb_query_search_schema` / `@layer cqb_query_search_layer`

### `cqb_rs_scan`

- `cqb_rs_scan::comments::adapter::DocKind` (`enum`): `@ability analyze` / `@domain rs_scan_analyze_document, rs_scan_analyze_comment` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::comments::adapter::RawDoc` (`struct`): `@ability analyze` / `@domain rs_scan_analyze_document, rs_scan_analyze_text` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::comments::adapter::DocSink` (`struct`): `@ability analyze` / `@domain rs_scan_analyze_document, rs_scan_analyze_tag` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::comments::tags::TagError` (`struct`): `@ability analyze` / `@domain rs_scan_analyze_tag` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::comments::tags::ParsedTag` (`type_alias`): `@ability analyze` / `@domain rs_scan_analyze_tag` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::comments::tags::ParsedTags` (`type_alias`): `@ability analyze` / `@domain rs_scan_analyze_tag` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::error::ScanError` (`enum`): `@ability scan` / `@domain rs_scan_scan_diagnostic` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::incremental::GitInfo` (`struct`): `@ability report` / `@domain rs_scan_report_git` / `@layer rs_scan_report_layer`
- `cqb_rs_scan::incremental::CheckRun` (`struct`): `@ability report` / `@domain rs_scan_report_cargo, rs_scan_report_diagnostic` / `@layer rs_scan_report_layer`
- `cqb_rs_scan::incremental::CargoLine_` (`struct`): `@ability report` / `@domain rs_scan_report_cargo, rs_scan_report_diagnostic` / `@layer rs_scan_report_layer`
- `cqb_rs_scan::incremental::CompilerMessage_` (`struct`): `@ability report` / `@domain rs_scan_report_cargo, rs_scan_report_diagnostic` / `@layer rs_scan_report_layer`
- `cqb_rs_scan::incremental::MessageSpan_` (`struct`): `@ability report` / `@domain rs_scan_report_cargo, rs_scan_report_diagnostic` / `@layer rs_scan_report_layer`
- `cqb_rs_scan::ScanAlloc` (`type_alias`): `@ability scan` / `@domain rs_scan_scan_allocator` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::Args` (`struct`): `@ability report` / `@domain rs_scan_report_command` / `@layer rs_scan_report_layer`
- `cqb_rs_scan::model::Tag` (`struct`): `@ability analyze` / `@domain rs_scan_analyze_tag` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::model::DocBlock` (`struct`): `@ability analyze` / `@domain rs_scan_analyze_document` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::model::DeclTarget` (`struct`): `@ability analyze` / `@domain rs_scan_analyze_symbol` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::model::OutlineItem` (`struct`): `@ability analyze` / `@domain rs_scan_analyze_symbol, rs_scan_analyze_document` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::model::LabelHit` (`struct`): `@ability analyze` / `@domain rs_scan_analyze_tag, rs_scan_analyze_symbol` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::model::FileFingerprint` (`struct`): `@ability scan` / `@domain rs_scan_scan_file` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::model::DiagnosticKind` (`enum`): `@ability analyze` / `@domain rs_scan_analyze_diagnostic` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::model::ScanDiagnostic` (`struct`): `@ability analyze` / `@domain rs_scan_analyze_diagnostic` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::model::FileOutline` (`struct`): `@ability analyze` / `@domain rs_scan_analyze_file, rs_scan_analyze_symbol` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::model::ScanDelta` (`struct`): `@ability scan` / `@domain rs_scan_scan_file` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::model::FileUpdate` (`enum`): `@ability scan` / `@domain rs_scan_scan_file` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::project::Scanner` (`struct`): `@ability scan` / `@domain rs_scan_scan_project, rs_scan_scan_source, rs_scan_scan_file` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::scope::CargoManifest_` (`struct`): `@ability scan` / `@domain rs_scan_scan_cargo, rs_scan_scan_project` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::scope::Workspace_` (`struct`): `@ability scan` / `@domain rs_scan_scan_cargo, rs_scan_scan_workspace, rs_scan_scan_project` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::scope::ResolvedScope_` (`struct`): `@ability scan` / `@domain rs_scan_scan_project, rs_scan_scan_directory, rs_scan_scan_path, rs_scan_scan_file` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::span::TextRange` (`struct`): `@ability scan` / `@domain rs_scan_scan_position` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::span::SourcePos` (`struct`): `@ability scan` / `@domain rs_scan_scan_position, rs_scan_scan_line` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::span::SourcePath` (`struct`): `@ability scan` / `@domain rs_scan_scan_path, rs_scan_scan_file` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::span::SourceSpan` (`struct`): `@ability scan` / `@domain rs_scan_scan_position, rs_scan_scan_source` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::span::LineIndex` (`struct`): `@ability scan` / `@domain rs_scan_scan_source, rs_scan_scan_line, rs_scan_scan_position` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::syntax::full::FileContext` (`struct`): `@ability analyze` / `@domain rs_scan_analyze_project, rs_scan_analyze_path` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::syntax::full::FullParse` (`struct`): `@ability analyze` / `@domain rs_scan_analyze_syntax, rs_scan_analyze_symbol, rs_scan_analyze_relation` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::syntax::full::TypeCollector_` (`struct`): `@ability analyze` / `@domain rs_scan_analyze_syntax, rs_scan_analyze_symbol, rs_scan_analyze_relation` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::syntax::full::CallCollector_` (`struct`): `@ability analyze` / `@domain rs_scan_analyze_syntax, rs_scan_analyze_symbol, rs_scan_analyze_relation` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::syntax::full::Builder_` (`struct`): `@ability analyze` / `@domain rs_scan_analyze_syntax, rs_scan_analyze_symbol, rs_scan_analyze_relation` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::syntax::quick::SyntaxItem` (`struct`): `@ability scan` / `@domain rs_scan_scan_syntax` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::syntax::quick::SyntaxFile` (`struct`): `@ability scan` / `@domain rs_scan_scan_syntax, rs_scan_scan_source, rs_scan_scan_comment` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::syntax::quick::Parsed` (`struct`): `@ability scan` / `@domain rs_scan_scan_syntax` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::syntax::quick::Ctx` (`struct`): `@ability scan` / `@domain rs_scan_scan_syntax` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::syntax::quick::ScopeResult` (`struct`): `@ability scan` / `@domain rs_scan_scan_syntax` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::syntax::token::CommentKind` (`enum`): `@ability scan` / `@domain rs_scan_scan_comment, rs_scan_scan_syntax` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::syntax::token::CommentToken` (`struct`): `@ability scan` / `@domain rs_scan_scan_comment, rs_scan_scan_syntax` / `@layer rs_scan_scan_layer`

### `cqb_svr`

- `cqb_svr::AppState_` (`struct`): `@ability serve` / `@domain cqb_svr_serve_state` / `@layer cqb_svr_serve_layer`

## 八、待用户审阅的问题

1. **HTML 图与 ArchLabel 对齐**：图中 ability 为横向列、layer 为纵向行（L5 在顶、L0 在底）、
   domain 位于交汇格；`core_layer` 的多 ability 行与其它单 ability 行是否表达正确？
   依赖连线（含 cqb_svr→rs_scan 的运行时虚线）是否与预期层关系一致？
2. **domain 粒度与命名**：62 个 domain 是否可接受？`core_<ability>_<object>` 与
   `<layer-base>_<object>` 的命名是否清晰？一个交汇格内包含多个对象 domain 是否符合
   “层次与能力交汇”的理解？
3. **层依赖**：`rs_scan_report_layer` 是否还应依赖 `rs_scan_scan_layer`；`cqb_svr` 对
   `rs_scan_report_layer`、`cqb_cli` 对 `cqb_svr_serve_layer` 的运行时依赖是否保留在层图中？
4. **ability 词表**：`model`、`serve` 是否保留，`serve` 是否并入 `search`？
5. **类型 role**：目前只有 15 个历史类型保留 role；是否给全部生产类型统一补
   `role::define`，还是 role 只用于函数（第三步）？
6. **范围与函数旧 role**：测试辅助类型/关联类型项是否纳入建模？9 个函数上保留的
   `@role::operate` 是否在第三步也重新判断？

## 九、第三步预留（等待词表确认后）

第三步将用 cqb_svr 查询类型引用/使用关系（`references` / `referenced-by` / `type_ref` /
`uses` / `calls` 等）导出函数清单，把结果与判断写入本文件，再根据类型标签传播
ability/domain/layer，并按函数意图标注 `role::operate` / `role::integrate`（可两者都有）。
**当前不执行第三步。**

