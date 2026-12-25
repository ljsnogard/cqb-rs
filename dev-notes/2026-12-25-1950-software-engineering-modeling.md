# CQB-rs 软件工程建模记录（第二版）

> 状态：根据用户反馈重做第一、二步，等待词表审阅后再进入第三步；本文件仍是草稿。
> 第三步约束：必须基于 cqb 查询结果，先查类型引用/使用关系得到函数清单，再把类型标签
> 传播给函数并标注 `role::operate` / `role::integrate`（可同时具备）。

## 本次重做的修正点

上一版报告存在三个问题，本版全部重做：

1. `domain` 与 `layer` 都出现过同名 `syntax`，且 `ability index` 与 `domain index` 同名；
   本版要求 ability / domain / layer 三类标签取值全局不重名，并用 cqb 查询验证。
2. 上一版 layer 过于笼统（如跨 crate 的 `data`、`scanning`），没有所属 crate、作用域与
   上下依赖；本版按 crate 与 ability 划分 OSI 式层级，明确每一层是项目共有还是 crate
   独有，以及依赖哪些下层。
3. 上一版 domain 把不同 crate 的 domain 混在一起统计；本版 domain 以所属 crate 前缀
   命名并按 crate 分组。

## 范围与排除

- 对象：生产类型（`struct` / `enum` / `trait` / `type_alias` / `union`）共 **121 个**。
- 排除：4 个测试辅助类型（TestRepo、Server、TestDir、ExpectedDecl）；9 个非独立关联
  类型项（`TrDecode::Alloc`、`FromStr::Err`、`TrMessageEncoder::Value`、
  `TrMessageDecoder::Output`、`IntoCommit::Date`/`Id`、`TrVersioned::Commit`）。
- 函数暂不按本版词表重新传播：此前 7 个函数的旧 ability/domain/layer 标签已删除，现有
  9 个函数只保留既有的 `@role::operate`；第三步再按类型引用关系与函数意图统一判断。

## 一、层模型（OSI 式层次）

层名统一带 `_layer` 后缀；除最底层 `core_layer` 外，每一层都属于单个 crate、只对应一个
ability，并明确依赖下层（依赖方向为上层 → 下层）。这些层构成偏序依赖图而不是单一链：
`rs_scan`、`cidb`、`cqb_query` 是从 `core_layer` 分出的同级下层，`cqb_svr` 与 `cqb` 是
更高的消费层。

| 层 | 级别 | 所属 crate | 对应 ability | 作用域 | 依赖的下层 |
| --- | --- | --- | --- | --- | --- |
| `core_layer` | L0 | `cqb_core` | 多 ability 共用（model/report/index/search/scan/analyze） | **项目共有**（所有 crate 共享） | 无 |
| `rs_scan_scan_layer` | L1 | `cqb_rs_scan` | `scan` | crate 独有 | `core_layer` |
| `cidb_index_layer` | L1 | `cidb` | `index` | crate 独有 | `core_layer` |
| `cqb_query_search_layer` | L1 | `cqb_query` | `search` | crate 独有 | `core_layer` |
| `rs_scan_analyze_layer` | L2 | `cqb_rs_scan` | `analyze` | crate 独有 | `core_layer`、`rs_scan_scan_layer` |
| `cidb_search_layer` | L2 | `cidb` | `search` | crate 独有 | `core_layer`、`cidb_index_layer` |
| `rs_scan_report_layer` | L3 | `cqb_rs_scan` | `report` | crate 独有 | `core_layer`、`rs_scan_analyze_layer`（经扫描/分析结果） |
| `cqb_svr_serve_layer` | L4 | `cqb_svr` | `serve` | crate 独有 | `core_layer`、`cidb_index_layer`、`cidb_search_layer`、`cqb_query_search_layer`、`rs_scan_report_layer`（运行时启动子进程） |
| `cqb_cli_search_layer` | L5 | `cqb` | `search` | crate 独有 | `core_layer`、`cqb_query_search_layer`、`cqb_svr_serve_layer`（运行时 HTTP/UDS） |

```text
L0  core_layer（项目共有核心）
     ├── L1 rs_scan_scan_layer ──▶ L2 rs_scan_analyze_layer ──▶ L3 rs_scan_report_layer
     ├── L1 cidb_index_layer ──▶ L2 cidb_search_layer
     └── L1 cqb_query_search_layer
L4  cqb_svr_serve_layer  ← cidb_index_layer, cidb_search_layer, cqb_query_search_layer,
                            rs_scan_report_layer（运行时子进程）
L5  cqb_cli_search_layer ← cqb_query_search_layer, cqb_svr_serve_layer（运行时 UDS HTTP）
```

依赖关系说明：

- `cqb_core` 只有 `core_layer`，是全项目共有的最底层；允许一个类型携带多个 ability
  正是因为它承载共享概念。
- `rs_scan` 内部按 ability 拆为 `scan → analyze → report` 三层，上层消费下层的扫描结果
  与模型。
- `cidb` 中 `search` 层依赖 `index` 层的数据库/版本存储；只有 `index` 层直接管理索引与
  历史。
- `cqb_query` 只做查询语法适配，独立于 `cidb`，直接依赖 `core_layer` 的查询模型。
- `cqb_svr` 通过 HTTP 接收索引协议、通过 cidb/cqb_query 提供查询，并在运行时启动
  `rs_scan` 子进程，因此位于 L4。
- `cqb` 客户端只依赖核心查询模型（编译期）并通过 UDS HTTP 访问 cqb_svr（运行时），位于
  L5。

## 二、Ability 词表

| ability | 含义 |
| --- | --- |
| `scan` | 扫描源码：发现项目/目录/文件，解析语法与注释 token |
| `analyze` | 分析标签、文档、符号、关系，生成代码模型及其变化 |
| `report` | 生成并报告版本快照、增量、诊断与构建检查状态 |
| `index` | 在 cidb 中存储、版本化、维护索引与历史 |
| `search` | 解析查询并检索符号、标签、关系与历史 |
| `serve` | 以常驻 UDS HTTP 服务接入索引与查询，并编排 rs_scan 子进程 |
| `model` | 定义共享标签词表、协议数据模型与类型化查询模型 |

约束：除 `core_layer` 外，每个层只对应上表中的一个 ability（已用 cqb 查询验证）；同一
ability 可以跨越多个 crate 的独立层（如 `search` 分布在 cidb/cqb_query/cqb 三个 crate
层），但不会让多个 ability 在非核心层共享同一层。

## 三、Domain 词表（按所属 crate 分组）

domain 以所属 crate 前缀命名，避免不同 crate 的 domain 混在一起。

### `cqb_core`（12 个）

- `core_label`：标签元模型（MetaLabel/RoleLabel/ArchLabel 等）
- `core_commit`：提交/版本模型（IntoCommit/TrVersioned/CommitKey）
- `core_symbol`：符号身份、快照与声明
- `core_tag`：标签出现与标签种类
- `core_position`：字节范围与行列位置
- `core_index`：索引快照、增量、版本与索引操作
- `core_relation`：关系及关系目标
- `core_query`：查询表达式、查询规格与查询结果
- `core_history`：历史查询与历史条目
- `core_diagnostic`：诊断、检查状态与错误响应
- `core_protocol`：线协议与 JSON 编解码
- `core_scope`：扫描范围

### `cqb_rs_scan`（20 个）

- `rs_scan_source`：源码文件/文本
- `rs_scan_syntax`：语法树与语法条目
- `rs_scan_comment`：原始注释 token
- `rs_scan_document`：文档块与文档文本
- `rs_scan_tag`：标签语法与标签出现
- `rs_scan_symbol`：符号、轮廓与声明目标
- `rs_scan_relation`：符号关系
- `rs_scan_project`：项目/扫描根
- `rs_scan_workspace`：Cargo workspace
- `rs_scan_directory`：目录
- `rs_scan_path`：路径
- `rs_scan_file`：文件、指纹与文件增量
- `rs_scan_line`：行
- `rs_scan_position`：位置/范围
- `rs_scan_text`：文本
- `rs_scan_git`：git 版本与脏文件
- `rs_scan_cargo`：Cargo 清单与构建检查
- `rs_scan_diagnostic`：错误与诊断
- `rs_scan_allocator`：扫描 arena allocator（ScanAlloc）
- `rs_scan_command`：rs_scan CLI 参数与命令

### `cidb`（4 个）

- `cidb_index`：索引、版本与 worker 存储状态
- `cidb_query`：查询与 SQL 参数
- `cidb_diagnostic`：数据库错误
- `cidb_history`：版本历史行

### `cqb_query`（3 个）

- `cqb_query_grammar`：查询文本与语法错误
- `cqb_query_diagnostic`：查询诊断/错误
- `cqb_query_schema`：查询字段 schema

### `cqb_svr`（1 个）

- `cqb_svr_state`：服务状态

### `cqb`（1 个）

- `cqb_cli_command`：CLI 命令与参数

## 四、第一步标注结果

121 个生产类型全部补齐 `@ability` / `@domain` / `@layer`，无缺失。按层分布：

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

按 ability 的标签出现次数（类型；`core_layer` 中允许多 ability，因此总和大于 121）：
`scan` 23、`analyze` 22、`report` 20、`index` 22、`search` 23、`serve` 1、
`model` 28。

分 crate 归类原则：

- `cqb_core`：全部类型属于 `core_layer`，按共享词表/协议/查询模型标注；
- `cqb_rs_scan`：`syntax/quick`、`syntax/token`、`project`、`scope`、`span`、文件指纹/
  增量/错误/分配器归 `scan`；`comments`、`syntax/full`、模型标签/文档/符号/轮廓归
  `analyze`；`incremental` 的 git/cargo/诊断类型与 `Args` 归 `report`；
- `cidb`：数据库句柄、worker、错误与版本行归 `index`；查询 SQL 参数归 `search`；
- `cqb_query`：查询适配、错误与 schema 归 `search`；
- `cqb_svr`：服务状态归 `serve`；
- `cqb`：CLI 命令/参数归 `search`。

15 个历史类型原有的 `@role` 标签保留（13 个 `role::define`、1 个 `role::integrate`、
2 个 `role::operate`）；是否给全部类型统一补 `role::define` 仍列为待审问题。

## 五、第二步 cqb_svr 查询核验与清理

查询方法（全部经由 cqb_svr 的 `/query`，或用 `curl` 查询 `/health`）：

```bash
./target/debug/cqb query 'kind:struct' --limit 0 --socket .cqb/cqb_svr.http.uds
./target/debug/cqb query 'tag:"@ability model"' --limit 0 --socket .cqb/cqb_svr.http.uds
./target/debug/cqb query 'tag:"@layer core_layer"' --limit 0 --socket .cqb/cqb_svr.http.uds
# 同法查询其余 ability/layer/domain 与旧标签
```

核验结果：

- 121 个生产类型均具备 ability/domain/layer（缺失 0）；
- 非核心层每层恰好一个 ability，通过 `tag:"@layer ..."` 与类型标签清单复核；
- 旧的同名/旧词表标签已清理：`@ability error`、`@ability display`、`@domain syntax`、
  `@layer syntax`、`@layer data`、`@domain commit` 的查询总数均为 0；
- 原函数上遗留的 ability/domain/layer 标签已删除，仅保留 9 个函数的
  `@role::operate`，第三步再重新判断；
- 当前索引版本元数据：`workspace: false`、`check: passed`、790 个符号、8973 条关系。

### 原始 cqb_svr 输出

以下为 `GET /health` 的原始响应：

```json
{"indexed":true,"version":{"id":1,"meta":{"repo":"/home/lino/projects/me.noli/old-cantare/CQB-rs","branch":"dev/v0.1.0","commit":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","parent":"575ba0dbf90eae44b1228937f353558314c69075fbfd7f843f6f0e8b5efebee9","created_at":1798200002,"workspace":false,"check":"passed"},"current":true},"symbols":790,"relations":8973,"versions":1,"check":"passed"}
```

以下为各 ability/layer、旧标签与类型种类查询的原始输出（`cqb` 只转发 cqb_svr 返回的
JSON，以下为服务端响应体；`--limit 0` 只保留总数）：

```text
### cqb query 'tag:"@ability scan"' --limit 0
{"query":"tag:\"@ability scan\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":23}

### cqb query 'tag:"@ability analyze"' --limit 0
{"query":"tag:\"@ability analyze\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":22}

### cqb query 'tag:"@ability report"' --limit 0
{"query":"tag:\"@ability report\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":20}

### cqb query 'tag:"@ability index"' --limit 0
{"query":"tag:\"@ability index\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":22}

### cqb query 'tag:"@ability search"' --limit 0
{"query":"tag:\"@ability search\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":23}

### cqb query 'tag:"@ability serve"' --limit 0
{"query":"tag:\"@ability serve\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":1}

### cqb query 'tag:"@ability model"' --limit 0
{"query":"tag:\"@ability model\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":28}

### cqb query 'tag:"@layer core_layer"' --limit 0
{"query":"tag:\"@layer core_layer\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":60}

### cqb query 'tag:"@layer rs_scan_scan_layer"' --limit 0
{"query":"tag:\"@layer rs_scan_scan_layer\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":21}

### cqb query 'tag:"@layer rs_scan_analyze_layer"' --limit 0
{"query":"tag:\"@layer rs_scan_analyze_layer\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":19}

### cqb query 'tag:"@layer rs_scan_report_layer"' --limit 0
{"query":"tag:\"@layer rs_scan_report_layer\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":6}

### cqb query 'tag:"@layer cidb_index_layer"' --limit 0
{"query":"tag:\"@layer cidb_index_layer\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":7}

### cqb query 'tag:"@layer cidb_search_layer"' --limit 0
{"query":"tag:\"@layer cidb_search_layer\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":1}

### cqb query 'tag:"@layer cqb_query_search_layer"' --limit 0
{"query":"tag:\"@layer cqb_query_search_layer\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":3}

### cqb query 'tag:"@layer cqb_svr_serve_layer"' --limit 0
{"query":"tag:\"@layer cqb_svr_serve_layer\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":1}

### cqb query 'tag:"@layer cqb_cli_search_layer"' --limit 0
{"query":"tag:\"@layer cqb_cli_search_layer\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":3}

### cqb query 'tag:"@ability error"' --limit 0
{"query":"tag:\"@ability error\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":0}

### cqb query 'tag:"@ability display"' --limit 0
{"query":"tag:\"@ability display\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":0}

### cqb query 'tag:"@domain syntax"' --limit 0
{"query":"tag:\"@domain syntax\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":0}

### cqb query 'tag:"@layer syntax"' --limit 0
{"query":"tag:\"@layer syntax\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":0}

### cqb query 'tag:"@layer data"' --limit 0
{"query":"tag:\"@layer data\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":0}

### cqb query 'tag:"@domain commit"' --limit 0
{"query":"tag:\"@domain commit\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":0}

### cqb query 'kind:struct' --limit 0
{"query":"kind:struct","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":83}

### cqb query 'kind:enum' --limit 0
{"query":"kind:enum","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":31}

### cqb query 'kind:trait' --limit 0
{"query":"kind:trait","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":5}

### cqb query 'kind:type_alias' --limit 0
{"query":"kind:type_alias","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":15}

### cqb query 'kind:union' --limit 0
{"query":"kind:union","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":0}

### cqb query 'tag:"@layer core_layer"' --limit 1
{"query":"tag:\"@layer core_layer\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[["Symbol",{"symbol":{"id":{"file":"crates/cqb_core/src/history.rs","kind":"trait","path":["IntoCommit"]},"name":"IntoCommit","full_path":"cqb_core::history::IntoCommit","crate_name":"cqb_core","module_path":["history"],"visibility":["Public",null],"signature":"pub trait IntoCommit","doc":"所有可以表达出一个提交版本的内容\n\n@role::define\n@ability model, index\n@domain core_commit\n@layer core_layer","span":{"file":"crates/cqb_core/src/history.rs","range":{"start":147,"end":298},"start":{"line":7,"column":1},"end":{"line":12,"column":2}},"tags":[{"kind":"meta","meta":"role::define","span":{"file":"crates/cqb_core/src/history.rs","range":{"start":61,"end":74},"start":{"line":3,"column":5},"end":{"line":3,"column":18}}},{"kind":"user","meta":"arch::ability","label":"model","span":{"file":"crates/cqb_core/src/history.rs","range":{"start":79,"end":100},"start":{"line":4,"column":5},"end":{"line":4,"column":26}}},{"kind":"user","meta":"arch::ability","label":"index","span":{"file":"crates/cqb_core/src/history.rs","range":{"start":79,"end":100},"start":{"line":4,"column":5},"end":{"line":4,"column":26}}},{"kind":"user","meta":"arch::domain","label":"core_commit","span":{"file":"crates/cqb_core/src/history.rs","range":{"start":105,"end":124},"start":{"line":5,"column":5},"end":{"line":5,"column":24}}},{"kind":"user","meta":"arch::layer","label":"core_layer","span":{"file":"crates/cqb_core/src/history.rs","range":{"start":129,"end":146},"start":{"line":6,"column":5},"end":{"line":6,"column":22}}}],"fingerprint":18071712231553955725},"revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c"}]],"total":60}
```

### Domain 原始查询输出（按 crate 分组）

以下为 41 个 crate 前缀 domain 的 cqb_svr 原始总数输出：

```text
### cqb query 'tag:"@domain cidb_diagnostic"' --limit 0
{"query":"tag:\"@domain cidb_diagnostic\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":1}

### cqb query 'tag:"@domain cidb_history"' --limit 0
{"query":"tag:\"@domain cidb_history\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":1}

### cqb query 'tag:"@domain cidb_index"' --limit 0
{"query":"tag:\"@domain cidb_index\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":5}

### cqb query 'tag:"@domain cidb_query"' --limit 0
{"query":"tag:\"@domain cidb_query\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":3}

### cqb query 'tag:"@domain cli_command"' --limit 0
{"query":"tag:\"@domain cli_command\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":0}

### cqb query 'tag:"@domain core_commit"' --limit 0
{"query":"tag:\"@domain core_commit\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":3}

### cqb query 'tag:"@domain core_diagnostic"' --limit 0
{"query":"tag:\"@domain core_diagnostic\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":4}

### cqb query 'tag:"@domain core_history"' --limit 0
{"query":"tag:\"@domain core_history\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":4}

### cqb query 'tag:"@domain core_index"' --limit 0
{"query":"tag:\"@domain core_index\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":12}

### cqb query 'tag:"@domain core_label"' --limit 0
{"query":"tag:\"@domain core_label\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":5}

### cqb query 'tag:"@domain core_position"' --limit 0
{"query":"tag:\"@domain core_position\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":3}

### cqb query 'tag:"@domain core_protocol"' --limit 0
{"query":"tag:\"@domain core_protocol\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":3}

### cqb query 'tag:"@domain core_query"' --limit 0
{"query":"tag:\"@domain core_query\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":11}

### cqb query 'tag:"@domain core_relation"' --limit 0
{"query":"tag:\"@domain core_relation\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":8}

### cqb query 'tag:"@domain core_scope"' --limit 0
{"query":"tag:\"@domain core_scope\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":2}

### cqb query 'tag:"@domain core_symbol"' --limit 0
{"query":"tag:\"@domain core_symbol\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":10}

### cqb query 'tag:"@domain core_tag"' --limit 0
{"query":"tag:\"@domain core_tag\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":3}

### cqb query 'tag:"@domain cqb_query_diagnostic"' --limit 0
{"query":"tag:\"@domain cqb_query_diagnostic\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":1}

### cqb query 'tag:"@domain cqb_query_grammar"' --limit 0
{"query":"tag:\"@domain cqb_query_grammar\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":2}

### cqb query 'tag:"@domain cqb_query_schema"' --limit 0
{"query":"tag:\"@domain cqb_query_schema\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":1}

### cqb query 'tag:"@domain rs_scan_allocator"' --limit 0
{"query":"tag:\"@domain rs_scan_allocator\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":1}

### cqb query 'tag:"@domain rs_scan_cargo"' --limit 0
{"query":"tag:\"@domain rs_scan_cargo\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":6}

### cqb query 'tag:"@domain rs_scan_command"' --limit 0
{"query":"tag:\"@domain rs_scan_command\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":1}

### cqb query 'tag:"@domain rs_scan_comment"' --limit 0
{"query":"tag:\"@domain rs_scan_comment\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":4}

### cqb query 'tag:"@domain rs_scan_diagnostic"' --limit 0
{"query":"tag:\"@domain rs_scan_diagnostic\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":7}

### cqb query 'tag:"@domain rs_scan_directory"' --limit 0
{"query":"tag:\"@domain rs_scan_directory\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":1}

### cqb query 'tag:"@domain rs_scan_document"' --limit 0
{"query":"tag:\"@domain rs_scan_document\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":5}

### cqb query 'tag:"@domain rs_scan_file"' --limit 0
{"query":"tag:\"@domain rs_scan_file\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":7}

### cqb query 'tag:"@domain rs_scan_git"' --limit 0
{"query":"tag:\"@domain rs_scan_git\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":1}

### cqb query 'tag:"@domain rs_scan_line"' --limit 0
{"query":"tag:\"@domain rs_scan_line\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":2}

### cqb query 'tag:"@domain rs_scan_path"' --limit 0
{"query":"tag:\"@domain rs_scan_path\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":3}

### cqb query 'tag:"@domain rs_scan_position"' --limit 0
{"query":"tag:\"@domain rs_scan_position\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":4}

### cqb query 'tag:"@domain rs_scan_project"' --limit 0
{"query":"tag:\"@domain rs_scan_project\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":5}

### cqb query 'tag:"@domain rs_scan_relation"' --limit 0
{"query":"tag:\"@domain rs_scan_relation\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":4}

### cqb query 'tag:"@domain rs_scan_source"' --limit 0
{"query":"tag:\"@domain rs_scan_source\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":4}

### cqb query 'tag:"@domain rs_scan_symbol"' --limit 0
{"query":"tag:\"@domain rs_scan_symbol\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":8}

### cqb query 'tag:"@domain rs_scan_syntax"' --limit 0
{"query":"tag:\"@domain rs_scan_syntax\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":11}

### cqb query 'tag:"@domain rs_scan_tag"' --limit 0
{"query":"tag:\"@domain rs_scan_tag\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":6}

### cqb query 'tag:"@domain rs_scan_text"' --limit 0
{"query":"tag:\"@domain rs_scan_text\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":1}

### cqb query 'tag:"@domain rs_scan_workspace"' --limit 0
{"query":"tag:\"@domain rs_scan_workspace\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":1}

### cqb query 'tag:"@domain cqb_svr_state"' --limit 0
{"query":"tag:\"@domain cqb_svr_state\"","revision":"d00c6111bb5d9beedd9a089ec93c049b7f3c59d3ae9e37395c2675d57207220c","results":[],"total":1}
```

## 六、类型标签清单

以下清单由 `.cqb` 索引的 `cqb_svr` 查询结果导出，按 crate 分组，列出每个生产类型的
当前 `@ability` / `@domain` / `@layer`：

### `cidb`

- `cidb::db::Command_` (`type_alias`): `@ability index` / `@domain cidb_index` / `@layer cidb_index_layer`
- `cidb::db::Inner_` (`struct`): `@ability index` / `@domain cidb_index` / `@layer cidb_index_layer`
- `cidb::db::IndexDb` (`struct`): `@ability index` / `@domain cidb_index, cidb_query` / `@layer cidb_index_layer`
- `cidb::error::DbError` (`enum`): `@ability index` / `@domain cidb_diagnostic` / `@layer cidb_index_layer`
- `cidb::query::Params_` (`struct`): `@ability search` / `@domain cidb_query` / `@layer cidb_search_layer`
- `cidb::store::WorkerState_` (`struct`): `@ability index` / `@domain cidb_index` / `@layer cidb_index_layer`
- `cidb::store::SqlParams_` (`type_alias`): `@ability index` / `@domain cidb_query` / `@layer cidb_index_layer`
- `cidb::store::VersionRow_` (`struct`): `@ability index` / `@domain cidb_index, cidb_history` / `@layer cidb_index_layer`

### `cqb`

- `cqb::Command_` (`enum`): `@ability search` / `@domain cqb_cli_command` / `@layer cqb_cli_search_layer`
- `cqb::Args` (`struct`): `@ability search` / `@domain cqb_cli_command` / `@layer cqb_cli_search_layer`
- `cqb::Cli_` (`enum`): `@ability search` / `@domain cqb_cli_command` / `@layer cqb_cli_search_layer`

### `cqb_core`

- `cqb_core::history::IntoCommit` (`trait`): `@ability model, index` / `@domain core_commit` / `@layer core_layer`
- `cqb_core::history::TrVersioned` (`trait`): `@ability model, index` / `@domain core_commit` / `@layer core_layer`
- `cqb_core::history::CommitKey` (`struct`): `@ability model, index` / `@domain core_commit` / `@layer core_layer`
- `cqb_core::indexing::model::DeclKind` (`enum`): `@ability model` / `@domain core_symbol` / `@layer core_layer`
- `cqb_core::indexing::model::TagKind` (`enum`): `@ability model` / `@domain core_tag` / `@layer core_layer`
- `cqb_core::indexing::model::TextRange` (`struct`): `@ability model` / `@domain core_position` / `@layer core_layer`
- `cqb_core::indexing::model::SourcePos` (`struct`): `@ability model` / `@domain core_position` / `@layer core_layer`
- `cqb_core::indexing::model::SourceSpan` (`struct`): `@ability model` / `@domain core_position` / `@layer core_layer`
- `cqb_core::indexing::model::TagOccurrence` (`struct`): `@ability model` / `@domain core_tag` / `@layer core_layer`
- `cqb_core::indexing::model::DeclId` (`struct`): `@ability model` / `@domain core_symbol` / `@layer core_layer`
- `cqb_core::indexing::model::DeclSnapshot` (`struct`): `@ability model` / `@domain core_symbol` / `@layer core_layer`
- `cqb_core::indexing::model::DeclChange` (`enum`): `@ability model` / `@domain core_symbol` / `@layer core_layer`
- `cqb_core::indexing::model::IndexOp` (`enum`): `@ability report, index` / `@domain core_index` / `@layer core_layer`
- `cqb_core::indexing::model::IndexUpdate` (`struct`): `@ability report, index` / `@domain core_index` / `@layer core_layer`
- `cqb_core::indexing::model::IndexUpdateResponse` (`struct`): `@ability report, index` / `@domain core_index` / `@layer core_layer`
- `cqb_core::indexing::model::ErrorResponse` (`struct`): `@ability model` / `@domain core_diagnostic` / `@layer core_layer`
- `cqb_core::indexing::model::ScanRange` (`enum`): `@ability scan` / `@domain core_scope` / `@layer core_layer`
- `cqb_core::indexing::model::ScanScope` (`enum`): `@ability scan` / `@domain core_scope` / `@layer core_layer`
- `cqb_core::indexing::query::QueryField` (`enum`): `@ability search` / `@domain core_query` / `@layer core_layer`
- `cqb_core::indexing::query::QueryExpr` (`enum`): `@ability search` / `@domain core_query` / `@layer core_layer`
- `cqb_core::indexing::query::QuerySpec` (`struct`): `@ability search` / `@domain core_query` / `@layer core_layer`
- `cqb_core::indexing::query::QueryRequest` (`struct`): `@ability search` / `@domain core_query` / `@layer core_layer`
- `cqb_core::indexing::query::RelationDirection` (`enum`): `@ability search` / `@domain core_query, core_relation` / `@layer core_layer`
- `cqb_core::indexing::query::RelationQuery` (`struct`): `@ability search` / `@domain core_query, core_relation` / `@layer core_layer`
- `cqb_core::indexing::query::SymbolHit` (`struct`): `@ability search` / `@domain core_symbol, core_query` / `@layer core_layer`
- `cqb_core::indexing::query::RelationHit` (`struct`): `@ability search` / `@domain core_relation, core_query` / `@layer core_layer`
- `cqb_core::indexing::query::QueryResult` (`enum`): `@ability search` / `@domain core_query` / `@layer core_layer`
- `cqb_core::indexing::query::QueryResponse` (`struct`): `@ability search` / `@domain core_query` / `@layer core_layer`
- `cqb_core::indexing::query::HistoryChange` (`enum`): `@ability search` / `@domain core_history` / `@layer core_layer`
- `cqb_core::indexing::query::SymbolHistoryEntry` (`struct`): `@ability search` / `@domain core_history, core_symbol` / `@layer core_layer`
- `cqb_core::indexing::query::HistoryRequest` (`struct`): `@ability search` / `@domain core_history` / `@layer core_layer`
- `cqb_core::indexing::query::HistoryResponse` (`struct`): `@ability search` / `@domain core_history` / `@layer core_layer`
- `cqb_core::indexing::query::HealthResponse` (`struct`): `@ability index, search` / `@domain core_index` / `@layer core_layer`
- `cqb_core::indexing::query::TagFilter` (`struct`): `@ability search` / `@domain core_tag, core_query` / `@layer core_layer`
- `cqb_core::indexing::symbol::SymbolId` (`struct`): `@ability model` / `@domain core_symbol` / `@layer core_layer`
- `cqb_core::indexing::symbol::Visibility` (`enum`): `@ability model` / `@domain core_symbol` / `@layer core_layer`
- `cqb_core::indexing::symbol::SymbolSnapshot` (`struct`): `@ability model` / `@domain core_symbol` / `@layer core_layer`
- `cqb_core::indexing::symbol::RelationKind` (`enum`): `@ability model` / `@domain core_relation` / `@layer core_layer`
- `cqb_core::indexing::symbol::RelationResolution` (`enum`): `@ability model` / `@domain core_relation` / `@layer core_layer`
- `cqb_core::indexing::symbol::RelationTarget` (`enum`): `@ability model` / `@domain core_relation` / `@layer core_layer`
- `cqb_core::indexing::symbol::RelationSnapshot` (`struct`): `@ability model` / `@domain core_relation` / `@layer core_layer`
- `cqb_core::indexing::symbol::CheckStatus` (`enum`): `@ability analyze, report` / `@domain core_diagnostic` / `@layer core_layer`
- `cqb_core::indexing::symbol::DiagnosticLevel` (`enum`): `@ability analyze, report` / `@domain core_diagnostic` / `@layer core_layer`
- `cqb_core::indexing::symbol::CheckDiagnostic` (`struct`): `@ability analyze, report` / `@domain core_diagnostic` / `@layer core_layer`
- `cqb_core::indexing::symbol::VersionMeta` (`struct`): `@ability report, index` / `@domain core_index` / `@layer core_layer`
- `cqb_core::indexing::symbol::VersionInfo` (`struct`): `@ability report, index` / `@domain core_index` / `@layer core_layer`
- `cqb_core::indexing::symbol::Snapshot` (`struct`): `@ability report, index` / `@domain core_index` / `@layer core_layer`
- `cqb_core::indexing::symbol::SymbolChange` (`enum`): `@ability report, index` / `@domain core_index, core_symbol` / `@layer core_layer`
- `cqb_core::indexing::symbol::RelationChange` (`enum`): `@ability report, index` / `@domain core_index, core_relation` / `@layer core_layer`
- `cqb_core::indexing::symbol::Delta` (`struct`): `@ability report, index` / `@domain core_index` / `@layer core_layer`
- `cqb_core::indexing::symbol::IndexRequest` (`enum`): `@ability report, index` / `@domain core_index` / `@layer core_layer`
- `cqb_core::indexing::symbol::IndexResponse` (`struct`): `@ability report, index` / `@domain core_index` / `@layer core_layer`
- `cqb_core::labels::TrLabel` (`trait`): `@ability model` / `@domain core_label` / `@layer core_layer`
- `cqb_core::labels::TrUserLabel` (`trait`): `@ability model` / `@domain core_label` / `@layer core_layer`
- `cqb_core::labels::MetaLabel` (`enum`): `@ability model` / `@domain core_label` / `@layer core_layer`
- `cqb_core::labels::RoleLabel` (`enum`): `@ability model` / `@domain core_label` / `@layer core_layer`
- `cqb_core::labels::ArchLabel` (`enum`): `@ability model` / `@domain core_label` / `@layer core_layer`
- `cqb_core::wire_enum::TrWireName` (`trait`): `@ability model` / `@domain core_protocol` / `@layer core_layer`
- `cqb_core::wire_enum::WireStringEncoder_` (`struct`): `@ability model` / `@domain core_protocol` / `@layer core_layer`
- `cqb_core::wire_enum::WireStringDecoder_` (`struct`): `@ability model` / `@domain core_protocol` / `@layer core_layer`

### `cqb_query`

- `cqb_query::adapter::Adapter_` (`struct`): `@ability search` / `@domain cqb_query_grammar` / `@layer cqb_query_search_layer`
- `cqb_query::error::QueryError` (`struct`): `@ability search` / `@domain cqb_query_grammar, cqb_query_diagnostic` / `@layer cqb_query_search_layer`
- `cqb_query::schema::FieldSpec` (`struct`): `@ability search` / `@domain cqb_query_schema` / `@layer cqb_query_search_layer`

### `cqb_rs_scan`

- `cqb_rs_scan::comments::adapter::DocKind` (`enum`): `@ability analyze` / `@domain rs_scan_document, rs_scan_comment` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::comments::adapter::RawDoc` (`struct`): `@ability analyze` / `@domain rs_scan_document, rs_scan_text` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::comments::adapter::DocSink` (`struct`): `@ability analyze` / `@domain rs_scan_document, rs_scan_tag` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::comments::tags::TagError` (`struct`): `@ability analyze` / `@domain rs_scan_tag` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::comments::tags::ParsedTag` (`type_alias`): `@ability analyze` / `@domain rs_scan_tag` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::comments::tags::ParsedTags` (`type_alias`): `@ability analyze` / `@domain rs_scan_tag` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::error::ScanError` (`enum`): `@ability scan` / `@domain rs_scan_diagnostic` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::incremental::GitInfo` (`struct`): `@ability report` / `@domain rs_scan_git` / `@layer rs_scan_report_layer`
- `cqb_rs_scan::incremental::CheckRun` (`struct`): `@ability report` / `@domain rs_scan_cargo, rs_scan_diagnostic` / `@layer rs_scan_report_layer`
- `cqb_rs_scan::incremental::CargoLine_` (`struct`): `@ability report` / `@domain rs_scan_cargo, rs_scan_diagnostic` / `@layer rs_scan_report_layer`
- `cqb_rs_scan::incremental::CompilerMessage_` (`struct`): `@ability report` / `@domain rs_scan_cargo, rs_scan_diagnostic` / `@layer rs_scan_report_layer`
- `cqb_rs_scan::incremental::MessageSpan_` (`struct`): `@ability report` / `@domain rs_scan_cargo, rs_scan_diagnostic` / `@layer rs_scan_report_layer`
- `cqb_rs_scan::ScanAlloc` (`type_alias`): `@ability scan` / `@domain rs_scan_allocator` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::Args` (`struct`): `@ability report` / `@domain rs_scan_command` / `@layer rs_scan_report_layer`
- `cqb_rs_scan::model::Tag` (`struct`): `@ability analyze` / `@domain rs_scan_tag` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::model::DocBlock` (`struct`): `@ability analyze` / `@domain rs_scan_document` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::model::DeclTarget` (`struct`): `@ability analyze` / `@domain rs_scan_symbol` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::model::OutlineItem` (`struct`): `@ability analyze` / `@domain rs_scan_symbol, rs_scan_document` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::model::LabelHit` (`struct`): `@ability analyze` / `@domain rs_scan_tag, rs_scan_symbol` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::model::FileFingerprint` (`struct`): `@ability scan` / `@domain rs_scan_file` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::model::DiagnosticKind` (`enum`): `@ability analyze` / `@domain rs_scan_diagnostic` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::model::ScanDiagnostic` (`struct`): `@ability analyze` / `@domain rs_scan_diagnostic` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::model::FileOutline` (`struct`): `@ability analyze` / `@domain rs_scan_file, rs_scan_symbol` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::model::ScanDelta` (`struct`): `@ability scan` / `@domain rs_scan_file` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::model::FileUpdate` (`enum`): `@ability scan` / `@domain rs_scan_file` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::project::Scanner` (`struct`): `@ability scan` / `@domain rs_scan_project, rs_scan_source, rs_scan_file` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::scope::CargoManifest_` (`struct`): `@ability scan` / `@domain rs_scan_cargo, rs_scan_project` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::scope::Workspace_` (`struct`): `@ability scan` / `@domain rs_scan_cargo, rs_scan_workspace, rs_scan_project` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::scope::ResolvedScope_` (`struct`): `@ability scan` / `@domain rs_scan_project, rs_scan_directory, rs_scan_path, rs_scan_file` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::span::TextRange` (`struct`): `@ability scan` / `@domain rs_scan_position` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::span::SourcePos` (`struct`): `@ability scan` / `@domain rs_scan_position, rs_scan_line` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::span::SourcePath` (`struct`): `@ability scan` / `@domain rs_scan_path, rs_scan_file` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::span::SourceSpan` (`struct`): `@ability scan` / `@domain rs_scan_position, rs_scan_source` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::span::LineIndex` (`struct`): `@ability scan` / `@domain rs_scan_source, rs_scan_line, rs_scan_position` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::syntax::full::FileContext` (`struct`): `@ability analyze` / `@domain rs_scan_project, rs_scan_path` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::syntax::full::FullParse` (`struct`): `@ability analyze` / `@domain rs_scan_syntax, rs_scan_symbol, rs_scan_relation` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::syntax::full::TypeCollector_` (`struct`): `@ability analyze` / `@domain rs_scan_syntax, rs_scan_symbol, rs_scan_relation` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::syntax::full::CallCollector_` (`struct`): `@ability analyze` / `@domain rs_scan_syntax, rs_scan_symbol, rs_scan_relation` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::syntax::full::Builder_` (`struct`): `@ability analyze` / `@domain rs_scan_syntax, rs_scan_symbol, rs_scan_relation` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::syntax::quick::SyntaxItem` (`struct`): `@ability scan` / `@domain rs_scan_syntax` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::syntax::quick::SyntaxFile` (`struct`): `@ability scan` / `@domain rs_scan_syntax, rs_scan_source, rs_scan_comment` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::syntax::quick::Parsed` (`struct`): `@ability scan` / `@domain rs_scan_syntax` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::syntax::quick::Ctx` (`struct`): `@ability scan` / `@domain rs_scan_syntax` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::syntax::quick::ScopeResult` (`struct`): `@ability scan` / `@domain rs_scan_syntax` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::syntax::token::CommentKind` (`enum`): `@ability scan` / `@domain rs_scan_comment, rs_scan_syntax` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::syntax::token::CommentToken` (`struct`): `@ability scan` / `@domain rs_scan_comment, rs_scan_syntax` / `@layer rs_scan_scan_layer`

### `cqb_svr`

- `cqb_svr::AppState_` (`struct`): `@ability serve` / `@domain cqb_svr_state` / `@layer cqb_svr_serve_layer`

## 七、待用户审阅的问题

1. **层模型**：每层命名、归属 crate、`core_layer` 项目共有/其它层 crate 独有的划分，
   以及 L0→L5 的依赖图是否符合预期？`rs_scan_report_layer` 是否还应依赖
   `rs_scan_scan_layer`；`cqb_svr` 对 `rs_scan` 的运行时依赖是否应画在层图里？
2. **非核心层单一 ability**：本版强制非核心层只对应一个 ability（例如 `IndexDb` 只在
   `cidb_index_layer`，search 由 `cidb_search_layer` 和 core 查询模型承担）；是否接受这种
   拆分，还是要为跨能力的边界类型单独设层？
3. **domain 粒度与命名**：41 个 crate 前缀 domain 是否过多/过细（如 `rs_scan_line`、
   `rs_scan_position`、`rs_scan_text`），`core_*` / `rs_scan_*` / `cidb_*` /
   `cqb_query_*` / `cqb_svr_*` / `cqb_cli_*` 前缀是否清晰？是否需要合并或改名？
4. **ability 词表**：`model`（共享核心建模）与 `serve`（服务编排）是否保留？`serve` 是否
   应并入 `search`？
5. **类型 role**：目前只有 15 个历史类型保留 role；是否给全部生产类型统一补
   `role::define`，还是 role 只用于函数（第三步）？
6. **排除范围与旧函数 role**：测试辅助类型/关联类型项是否纳入建模？9 个函数上保留的
   `@role::operate` 是否在第三步也重新判断？

## 八、第三步预留（等待词表确认后）

第三步将用 cqb_svr 查询类型引用/使用关系（`references` / `referenced-by` / `type_ref` /
`uses` / `calls` 等）导出函数清单，把结果与判断写入本文件，再根据类型标签传播
ability/domain/layer，并按函数意图标注 `role::operate` / `role::integrate`（可两者都有）。
**当前不执行第三步。**

