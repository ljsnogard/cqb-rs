# CQB-rs 软件工程建模记录（第四版：按主要能力划分简单 domain）

> 状态：根据用户反馈重做 domain 词表；第一、二步等待用户审阅，第三步（函数标签传播与
> operate/integrate 标注）尚未执行。
>
> 交互式架构图：[docs/modeling-architecture.html](../docs/modeling-architecture.html)

## 本次修订

用户指出：domain 应主要按“类型主要满足的需求/实现的能力”划分，不应过多考虑 layer/crate，
并且应当能用尽可能简单的词说清含义；第三版把 layer/ability 前缀拼进 domain 名，导致
domain 无法独立简洁描述，是错误的。

本版据此调整：

1. **domain 改为 20 个简单的能力/需求词**：`source`、`project`、`file`、`syntax`、
   `comment`、`document`、`tag`、`label`、`symbol`、`relation`、`index`、`history`、
   `query`、`diagnostic`、`cargo`、`git`、`command`、`service`、`protocol`、`allocator`。
   先设计 domain 含义表（见第四节），再为每个类型按**主要能力/需求**选择一个主 domain；
   domain 不再带 crate/layer 前缀，可以跨层、跨 crate 复用。
2. **能力名冲突处理**：简单 domain `index` 与旧 ability `index` 同名，故 ability 改名为
   `indexing`（含义不变），使 ability / domain / layer 取值仍然全局不重名。
3. **重新生成交互式架构图**：图中 ability 为横列、layer 为纵行、domain 为交汇格中的芯片；
   因 domain 按能力复用，同一个 domain 可以出现在多个交汇格。悬停仍可查看 domain 含义、
   类型数、出现位置与示例，以及 layer/ability/依赖说明。
4. **清理旧第三版 domain**：第三版的 62 个交汇格 domain 全部替换；cqb 查询确认 62 个旧
   domain 标签的 `total` 均为 0。

## 范围与排除

- 对象：生产类型（`struct` / `enum` / `trait` / `type_alias` / `union`）共 **121 个**。
- 排除：4 个测试辅助类型（TestRepo、Server、TestDir、ExpectedDecl）；9 个非独立关联类型项
  （`TrDecode::Alloc`、`FromStr::Err`、`TrMessageEncoder::Value`、`TrMessageDecoder::Output`、
  `IntoCommit::Date`/`Id`、`TrVersioned::Commit`）。
- 函数暂不按本版词表重新传播：此前 7 个函数的旧 ability/domain/layer 标签已删除，现有
  9 个函数只保留既有 `@role::operate`；第三步再统一判断。

## 一、ArchLabel 语义与架构图

| 标签 | `ArchLabel` 定义 | 图中表达 |
| --- | --- | --- |
| `Ability` | 能力：软件功能横向扩展的单元 | 横向列（`scan`、`analyze`、`report`、`indexing`、`search`、`serve`、`model`） |
| `Layer` | 层次：软件功能纵向扩展的单元 | 纵向层（L5 顶部 → L0 底部，带 OSI 式依赖） |
| `Domain` | 领域：层次与能力交汇的单元 | layer 行 × ability 列交叉格中的 domain 芯片 |

本版 domain 以能力/需求命名，可以出现在多个 Layer × Ability 交汇格中；图中的交叉格表示
该 domain 在该层/能力下有哪些类型实例。当前 20 个 domain 在 14 个交汇格中共产生 46 个
格内 domain 实例。HTML 图由 cqb_svr 查询结果生成，悬停能力列头、层标签、domain 芯片和
依赖连线均有说明。

## 二、层模型（OSI 式层次）

层名统一带 `_layer` 后缀；`core_layer` 是项目共有核心，其余层为单 crate 独有且只对应一个
ability。依赖方向为上层 → 下层：

| 层 | 级别 | 所属 crate | 对应 ability | 作用域 | 依赖的下层 |
| --- | --- | --- | --- | --- | --- |
| `core_layer` | L0 | `cqb_core` | 多 ability 共用（model/search/report/indexing/analyze/scan） | **项目共有** | 无 |
| `rs_scan_scan_layer` | L1 | `cqb_rs_scan` | `scan` | crate 独有 | `core_layer` |
| `cidb_index_layer` | L1 | `cidb` | `indexing` | crate 独有 | `core_layer` |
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

## 三、Ability 词表

| ability | 含义 |
| --- | --- |
| `scan` | 扫描源码：发现项目/目录/文件，解析语法与注释 token |
| `analyze` | 分析标签、文档、符号、关系，生成代码模型及其变化 |
| `report` | 生成并报告版本快照、增量、诊断与构建检查状态 |
| `indexing` | 在 cidb 中存储、版本化、维护索引与历史（原 `index`，为避免与 domain `index` 同名而改名） |
| `search` | 解析查询并检索符号、标签、关系与历史 |
| `serve` | 以常驻 UDS HTTP 服务接入索引与查询，并编排 rs_scan 子进程 |
| `model` | 定义共享标签词表、协议数据模型与类型化查询模型 |

除 `core_layer` 外，每个层只对应一个 ability；同一 ability 可在多个 crate 层出现。

## 四、Domain 词表（按主要能力/需求）

| domain | 含义 | 类型数 |
| --- | --- | --- |
| `allocator` | 扫描内存分配 | 1 |
| `cargo` | Cargo 构建检查 | 4 |
| `command` | 命令行命令与参数 | 4 |
| `comment` | 原始注释 token | 2 |
| `diagnostic` | 错误、诊断与检查状态 | 10 |
| `document` | 文档块与文档注释 | 4 |
| `file` | 文件指纹、增量变化与文件轮廓 | 4 |
| `git` | git 版本与脏文件 | 1 |
| `history` | 提交、版本历史与历史查询 | 7 |
| `index` | 索引、快照与版本存储 | 15 |
| `label` | 标签词表与元模型 | 5 |
| `project` | 项目、workspace 与文件组织/扫描范围 | 6 |
| `protocol` | 线协议编解码 | 3 |
| `query` | 查询表达式、规格与结果 | 15 |
| `relation` | 符号关系 | 6 |
| `service` | 服务状态 | 1 |
| `source` | 源码文本、行号与位置范围 | 8 |
| `symbol` | 符号身份、声明与轮廓 | 12 |
| `syntax` | 语法树与解析结果 | 7 |
| `tag` | 标签语法与标签出现 | 6 |

每个生产类型只标一个主 domain（按主要满足的需求/实现的能力选），因此 domain 类型数之和
为 121。典型划分依据：

- 源码/位置/文件组织：`source`（位置范围与路径）、`project`（项目/workspace/扫描范围）、
  `file`（文件指纹、增量与文件轮廓）；
- 语法/注释/文档：`syntax`、`comment`、`document`；
- 标签与建模：`tag`、`label`；
- 代码模型：`symbol`、`relation`；
- 存储/历史/查询：`index`、`history`、`query`；
- 错误与构建：`diagnostic`、`cargo`、`git`；
- 交互与运行：`command`、`service`、`protocol`、`allocator`。

错误类型（`ScanError`、`TagError`、`QueryError`、`DbError`、`ErrorResponse`、`CheckDiagnostic`
等）统一归 `diagnostic`；查询协议归 `query`；版本/快照/索引协议归 `index`；提交模型与
历史查询归 `history`。domain 不绑定 layer/crate，例如 `index` 同时出现在 `core_layer` 与
`cidb_index_layer`，`query` 出现在 `cidb_query`/`cidb`/`cqb_query`/`cqb` 多个层。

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

按 ability 的标签出现次数（类型）：`scan` 23、`analyze` 22、`report` 20、`indexing` 22、
`search` 23、`serve` 1、`model` 28。`core_layer` 允许类型携带多个 ability，因此总次数
大于 121；非核心层均为单 ability。15 个历史类型原有的 `@role` 标签保留（13 个
`role::define`、1 个 `role::integrate`、2 个 `role::operate`）。

## 六、第二步 cqb_svr 查询核验与清理

查询方法（通过 cqb_svr `/query`，健康检查用 `curl` 访问 `/health`）：

```bash
./target/debug/cqb query 'kind:struct' --limit 0 --socket .cqb/cqb_svr.http.uds
./target/debug/cqb query 'tag:"@ability model"' --limit 0 --socket .cqb/cqb_svr.http.uds
./target/debug/cqb query 'tag:"@layer core_layer"' --limit 0 --socket .cqb/cqb_svr.http.uds
./target/debug/cqb query 'tag:"@domain index"' --limit 0 --socket .cqb/cqb_svr.http.uds
```

核验结果：

- 121 个生产类型均具备 ability/domain/layer（缺失 0）；20 个 domain 与词表完全一致；
- ability / domain / layer 三类标签取值全局不重名（ability `indexing` vs domain `index` 等）；
- 第三版（交集前缀）的 62 个 domain 标签全部查询为 0；旧的 `@ability index`、
  `@ability error`、`@ability display`、`@domain syntax`、`@layer syntax`、`@layer data`、
  `@domain commit` 也均为 0；
- 非核心层每层仍只有一个 ability；
- 旧函数 ability/domain/layer 标签已删除，仅保留 9 个函数的 `@role::operate`；
- 当前索引（源码提交 `78f33afbb2aa`）：版本 1、790 个符号、8973 条关系、
  `workspace: false`、`check: passed`。

### 原始 cqb_svr 输出

`GET /health` 原始响应：

```json
{"indexed":true,"version":{"id":1,"meta":{"repo":"/home/lino/projects/me.noli/old-cantare/CQB-rs","branch":"dev/v0.1.0","commit":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","parent":"462755f03ab69094355316bf0d3b00adba298a2f47ba356fb672ea0cd4e5d43a","created_at":1798205170,"workspace":false,"check":"passed"},"current":true},"symbols":790,"relations":8973,"versions":1,"check":"passed"}
```

各 ability/layer/domain、旧标签、类型种类与带结果样例的原始查询输出：

```text
### cqb query 'tag:"@ability analyze"' --limit 0
{"query":"tag:\"@ability analyze\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":22}

### cqb query 'tag:"@ability indexing"' --limit 0
{"query":"tag:\"@ability indexing\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":22}

### cqb query 'tag:"@ability model"' --limit 0
{"query":"tag:\"@ability model\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":28}

### cqb query 'tag:"@ability report"' --limit 0
{"query":"tag:\"@ability report\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":20}

### cqb query 'tag:"@ability scan"' --limit 0
{"query":"tag:\"@ability scan\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":23}

### cqb query 'tag:"@ability search"' --limit 0
{"query":"tag:\"@ability search\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":23}

### cqb query 'tag:"@ability serve"' --limit 0
{"query":"tag:\"@ability serve\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":1}

### cqb query 'tag:"@layer cidb_index_layer"' --limit 0
{"query":"tag:\"@layer cidb_index_layer\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":7}

### cqb query 'tag:"@layer cidb_search_layer"' --limit 0
{"query":"tag:\"@layer cidb_search_layer\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":1}

### cqb query 'tag:"@layer core_layer"' --limit 0
{"query":"tag:\"@layer core_layer\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":60}

### cqb query 'tag:"@layer cqb_cli_search_layer"' --limit 0
{"query":"tag:\"@layer cqb_cli_search_layer\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":3}

### cqb query 'tag:"@layer cqb_query_search_layer"' --limit 0
{"query":"tag:\"@layer cqb_query_search_layer\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":3}

### cqb query 'tag:"@layer cqb_svr_serve_layer"' --limit 0
{"query":"tag:\"@layer cqb_svr_serve_layer\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":1}

### cqb query 'tag:"@layer rs_scan_analyze_layer"' --limit 0
{"query":"tag:\"@layer rs_scan_analyze_layer\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":19}

### cqb query 'tag:"@layer rs_scan_report_layer"' --limit 0
{"query":"tag:\"@layer rs_scan_report_layer\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":6}

### cqb query 'tag:"@layer rs_scan_scan_layer"' --limit 0
{"query":"tag:\"@layer rs_scan_scan_layer\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":21}

### cqb query 'tag:"@domain allocator"' --limit 0
{"query":"tag:\"@domain allocator\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":1}

### cqb query 'tag:"@domain cargo"' --limit 0
{"query":"tag:\"@domain cargo\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":4}

### cqb query 'tag:"@domain command"' --limit 0
{"query":"tag:\"@domain command\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":4}

### cqb query 'tag:"@domain comment"' --limit 0
{"query":"tag:\"@domain comment\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":2}

### cqb query 'tag:"@domain diagnostic"' --limit 0
{"query":"tag:\"@domain diagnostic\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":10}

### cqb query 'tag:"@domain document"' --limit 0
{"query":"tag:\"@domain document\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":4}

### cqb query 'tag:"@domain file"' --limit 0
{"query":"tag:\"@domain file\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":4}

### cqb query 'tag:"@domain git"' --limit 0
{"query":"tag:\"@domain git\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":1}

### cqb query 'tag:"@domain history"' --limit 0
{"query":"tag:\"@domain history\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":7}

### cqb query 'tag:"@domain index"' --limit 0
{"query":"tag:\"@domain index\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":15}

### cqb query 'tag:"@domain label"' --limit 0
{"query":"tag:\"@domain label\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":5}

### cqb query 'tag:"@domain project"' --limit 0
{"query":"tag:\"@domain project\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":6}

### cqb query 'tag:"@domain protocol"' --limit 0
{"query":"tag:\"@domain protocol\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":3}

### cqb query 'tag:"@domain query"' --limit 0
{"query":"tag:\"@domain query\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":15}

### cqb query 'tag:"@domain relation"' --limit 0
{"query":"tag:\"@domain relation\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":6}

### cqb query 'tag:"@domain service"' --limit 0
{"query":"tag:\"@domain service\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":1}

### cqb query 'tag:"@domain source"' --limit 0
{"query":"tag:\"@domain source\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":8}

### cqb query 'tag:"@domain symbol"' --limit 0
{"query":"tag:\"@domain symbol\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":12}

### cqb query 'tag:"@domain syntax"' --limit 0
{"query":"tag:\"@domain syntax\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":7}

### cqb query 'tag:"@domain tag"' --limit 0
{"query":"tag:\"@domain tag\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":6}

### cqb query 'tag:"@ability index"' --limit 0
{"query":"tag:\"@ability index\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@ability error"' --limit 0
{"query":"tag:\"@ability error\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@ability display"' --limit 0
{"query":"tag:\"@ability display\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain syntax"' --limit 0
{"query":"tag:\"@domain syntax\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":7}

### cqb query 'tag:"@layer syntax"' --limit 0
{"query":"tag:\"@layer syntax\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@layer data"' --limit 0
{"query":"tag:\"@layer data\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain commit"' --limit 0
{"query":"tag:\"@domain commit\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'kind:struct' --limit 0
{"query":"kind:struct","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":83}

### cqb query 'kind:enum' --limit 0
{"query":"kind:enum","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":31}

### cqb query 'kind:trait' --limit 0
{"query":"kind:trait","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":5}

### cqb query 'kind:type_alias' --limit 0
{"query":"kind:type_alias","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":15}

### cqb query 'tag:"@layer core_layer"' --limit 1
{"query":"tag:\"@layer core_layer\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[["Symbol",{"symbol":{"id":{"file":"crates/cqb_core/src/history.rs","kind":"trait","path":["IntoCommit"]},"name":"IntoCommit","full_path":"cqb_core::history::IntoCommit","crate_name":"cqb_core","module_path":["history"],"visibility":["Public",null],"signature":"pub trait IntoCommit","doc":"所有可以表达出一个提交版本的内容\n\n@role::define\n@ability model, indexing\n@domain history\n@layer core_layer","span":{"file":"crates/cqb_core/src/history.rs","range":{"start":146,"end":297},"start":{"line":7,"column":1},"end":{"line":12,"column":2}},"tags":[{"kind":"meta","meta":"role::define","span":{"file":"crates/cqb_core/src/history.rs","range":{"start":61,"end":74},"start":{"line":3,"column":5},"end":{"line":3,"column":18}}},{"kind":"user","meta":"arch::ability","label":"model","span":{"file":"crates/cqb_core/src/history.rs","range":{"start":79,"end":103},"start":{"line":4,"column":5},"end":{"line":4,"column":29}}},{"kind":"user","meta":"arch::ability","label":"indexing","span":{"file":"crates/cqb_core/src/history.rs","range":{"start":79,"end":103},"start":{"line":4,"column":5},"end":{"line":4,"column":29}}},{"kind":"user","meta":"arch::domain","label":"history","span":{"file":"crates/cqb_core/src/history.rs","range":{"start":108,"end":123},"start":{"line":5,"column":5},"end":{"line":5,"column":20}}},{"kind":"user","meta":"arch::layer","label":"core_layer","span":{"file":"crates/cqb_core/src/history.rs","range":{"start":128,"end":145},"start":{"line":6,"column":5},"end":{"line":6,"column":22}}}],"fingerprint":10543973977021302002},"revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336"}]],"total":60}
```

第三版 62 个旧 domain 标签的清理查询原始输出（全部 `total: 0`）：

```text
### cqb query 'tag:"@domain cidb_index_diagnostic"' --limit 0
{"query":"tag:\"@domain cidb_index_diagnostic\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain cidb_index_history"' --limit 0
{"query":"tag:\"@domain cidb_index_history\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain cidb_index_query"' --limit 0
{"query":"tag:\"@domain cidb_index_query\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain cidb_index_store"' --limit 0
{"query":"tag:\"@domain cidb_index_store\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain cidb_search_query"' --limit 0
{"query":"tag:\"@domain cidb_search_query\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain core_analyze_diagnostic"' --limit 0
{"query":"tag:\"@domain core_analyze_diagnostic\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain core_index_commit"' --limit 0
{"query":"tag:\"@domain core_index_commit\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain core_index_index"' --limit 0
{"query":"tag:\"@domain core_index_index\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain core_index_relation"' --limit 0
{"query":"tag:\"@domain core_index_relation\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain core_index_symbol"' --limit 0
{"query":"tag:\"@domain core_index_symbol\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain core_model_commit"' --limit 0
{"query":"tag:\"@domain core_model_commit\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain core_model_diagnostic"' --limit 0
{"query":"tag:\"@domain core_model_diagnostic\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain core_model_label"' --limit 0
{"query":"tag:\"@domain core_model_label\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain core_model_position"' --limit 0
{"query":"tag:\"@domain core_model_position\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain core_model_protocol"' --limit 0
{"query":"tag:\"@domain core_model_protocol\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain core_model_relation"' --limit 0
{"query":"tag:\"@domain core_model_relation\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain core_model_symbol"' --limit 0
{"query":"tag:\"@domain core_model_symbol\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain core_model_tag"' --limit 0
{"query":"tag:\"@domain core_model_tag\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain core_report_diagnostic"' --limit 0
{"query":"tag:\"@domain core_report_diagnostic\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain core_report_index"' --limit 0
{"query":"tag:\"@domain core_report_index\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain core_report_relation"' --limit 0
{"query":"tag:\"@domain core_report_relation\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain core_report_symbol"' --limit 0
{"query":"tag:\"@domain core_report_symbol\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain core_scan_scope"' --limit 0
{"query":"tag:\"@domain core_scan_scope\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain core_search_history"' --limit 0
{"query":"tag:\"@domain core_search_history\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain core_search_index"' --limit 0
{"query":"tag:\"@domain core_search_index\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain core_search_query"' --limit 0
{"query":"tag:\"@domain core_search_query\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain core_search_relation"' --limit 0
{"query":"tag:\"@domain core_search_relation\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain core_search_symbol"' --limit 0
{"query":"tag:\"@domain core_search_symbol\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain core_search_tag"' --limit 0
{"query":"tag:\"@domain core_search_tag\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain cqb_cli_search_command"' --limit 0
{"query":"tag:\"@domain cqb_cli_search_command\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain cqb_query_search_diagnostic"' --limit 0
{"query":"tag:\"@domain cqb_query_search_diagnostic\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain cqb_query_search_grammar"' --limit 0
{"query":"tag:\"@domain cqb_query_search_grammar\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain cqb_query_search_schema"' --limit 0
{"query":"tag:\"@domain cqb_query_search_schema\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain cqb_svr_serve_state"' --limit 0
{"query":"tag:\"@domain cqb_svr_serve_state\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_analyze_comment"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_comment\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_analyze_diagnostic"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_diagnostic\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_analyze_document"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_document\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_analyze_file"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_file\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_analyze_path"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_path\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_analyze_project"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_project\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_analyze_relation"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_relation\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_analyze_symbol"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_symbol\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_analyze_syntax"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_syntax\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_analyze_tag"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_tag\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_analyze_text"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_text\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_report_cargo"' --limit 0
{"query":"tag:\"@domain rs_scan_report_cargo\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_report_command"' --limit 0
{"query":"tag:\"@domain rs_scan_report_command\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_report_diagnostic"' --limit 0
{"query":"tag:\"@domain rs_scan_report_diagnostic\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_report_git"' --limit 0
{"query":"tag:\"@domain rs_scan_report_git\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_allocator"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_allocator\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_cargo"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_cargo\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_comment"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_comment\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_diagnostic"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_diagnostic\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_directory"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_directory\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_file"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_file\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_line"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_line\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_path"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_path\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_position"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_position\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_project"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_project\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_source"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_source\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_syntax"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_syntax\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_workspace"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_workspace\"","revision":"78f33afbb2aa1bee861393177e0097cfcbfcbe874549f1562fed1b80f0261336","results":[],"total":0}
```

## 七、类型标签清单

以下清单由 `.cqb` 索引的 cqb_svr 查询导出，按 crate 分组，列出每个生产类型的当前
`@ability` / `@domain` / `@layer`：

### `cidb`

- `cidb::db::Command_` (`type_alias`): `@ability indexing` / `@domain index` / `@layer cidb_index_layer`
- `cidb::db::Inner_` (`struct`): `@ability indexing` / `@domain index` / `@layer cidb_index_layer`
- `cidb::db::IndexDb` (`struct`): `@ability indexing` / `@domain index` / `@layer cidb_index_layer`
- `cidb::error::DbError` (`enum`): `@ability indexing` / `@domain diagnostic` / `@layer cidb_index_layer`
- `cidb::query::Params_` (`struct`): `@ability search` / `@domain query` / `@layer cidb_search_layer`
- `cidb::store::WorkerState_` (`struct`): `@ability indexing` / `@domain index` / `@layer cidb_index_layer`
- `cidb::store::SqlParams_` (`type_alias`): `@ability indexing` / `@domain query` / `@layer cidb_index_layer`
- `cidb::store::VersionRow_` (`struct`): `@ability indexing` / `@domain index` / `@layer cidb_index_layer`

### `cqb`

- `cqb::Command_` (`enum`): `@ability search` / `@domain command` / `@layer cqb_cli_search_layer`
- `cqb::Args` (`struct`): `@ability search` / `@domain command` / `@layer cqb_cli_search_layer`
- `cqb::Cli_` (`enum`): `@ability search` / `@domain command` / `@layer cqb_cli_search_layer`

### `cqb_core`

- `cqb_core::history::IntoCommit` (`trait`): `@ability model, indexing` / `@domain history` / `@layer core_layer`
- `cqb_core::history::TrVersioned` (`trait`): `@ability model, indexing` / `@domain history` / `@layer core_layer`
- `cqb_core::history::CommitKey` (`struct`): `@ability model, indexing` / `@domain history` / `@layer core_layer`
- `cqb_core::indexing::model::DeclKind` (`enum`): `@ability model` / `@domain symbol` / `@layer core_layer`
- `cqb_core::indexing::model::TagKind` (`enum`): `@ability model` / `@domain tag` / `@layer core_layer`
- `cqb_core::indexing::model::TextRange` (`struct`): `@ability model` / `@domain source` / `@layer core_layer`
- `cqb_core::indexing::model::SourcePos` (`struct`): `@ability model` / `@domain source` / `@layer core_layer`
- `cqb_core::indexing::model::SourceSpan` (`struct`): `@ability model` / `@domain source` / `@layer core_layer`
- `cqb_core::indexing::model::TagOccurrence` (`struct`): `@ability model` / `@domain tag` / `@layer core_layer`
- `cqb_core::indexing::model::DeclId` (`struct`): `@ability model` / `@domain symbol` / `@layer core_layer`
- `cqb_core::indexing::model::DeclSnapshot` (`struct`): `@ability model` / `@domain symbol` / `@layer core_layer`
- `cqb_core::indexing::model::DeclChange` (`enum`): `@ability model` / `@domain symbol` / `@layer core_layer`
- `cqb_core::indexing::model::IndexOp` (`enum`): `@ability report, indexing` / `@domain index` / `@layer core_layer`
- `cqb_core::indexing::model::IndexUpdate` (`struct`): `@ability report, indexing` / `@domain index` / `@layer core_layer`
- `cqb_core::indexing::model::IndexUpdateResponse` (`struct`): `@ability report, indexing` / `@domain index` / `@layer core_layer`
- `cqb_core::indexing::model::ErrorResponse` (`struct`): `@ability model` / `@domain diagnostic` / `@layer core_layer`
- `cqb_core::indexing::model::ScanRange` (`enum`): `@ability scan` / `@domain project` / `@layer core_layer`
- `cqb_core::indexing::model::ScanScope` (`enum`): `@ability scan` / `@domain project` / `@layer core_layer`
- `cqb_core::indexing::query::QueryField` (`enum`): `@ability search` / `@domain query` / `@layer core_layer`
- `cqb_core::indexing::query::QueryExpr` (`enum`): `@ability search` / `@domain query` / `@layer core_layer`
- `cqb_core::indexing::query::QuerySpec` (`struct`): `@ability search` / `@domain query` / `@layer core_layer`
- `cqb_core::indexing::query::QueryRequest` (`struct`): `@ability search` / `@domain query` / `@layer core_layer`
- `cqb_core::indexing::query::RelationDirection` (`enum`): `@ability search` / `@domain query` / `@layer core_layer`
- `cqb_core::indexing::query::RelationQuery` (`struct`): `@ability search` / `@domain query` / `@layer core_layer`
- `cqb_core::indexing::query::SymbolHit` (`struct`): `@ability search` / `@domain query` / `@layer core_layer`
- `cqb_core::indexing::query::RelationHit` (`struct`): `@ability search` / `@domain query` / `@layer core_layer`
- `cqb_core::indexing::query::QueryResult` (`enum`): `@ability search` / `@domain query` / `@layer core_layer`
- `cqb_core::indexing::query::QueryResponse` (`struct`): `@ability search` / `@domain query` / `@layer core_layer`
- `cqb_core::indexing::query::HistoryChange` (`enum`): `@ability search` / `@domain history` / `@layer core_layer`
- `cqb_core::indexing::query::SymbolHistoryEntry` (`struct`): `@ability search` / `@domain history` / `@layer core_layer`
- `cqb_core::indexing::query::HistoryRequest` (`struct`): `@ability search` / `@domain history` / `@layer core_layer`
- `cqb_core::indexing::query::HistoryResponse` (`struct`): `@ability search` / `@domain history` / `@layer core_layer`
- `cqb_core::indexing::query::HealthResponse` (`struct`): `@ability indexing, search` / `@domain index` / `@layer core_layer`
- `cqb_core::indexing::query::TagFilter` (`struct`): `@ability search` / `@domain query` / `@layer core_layer`
- `cqb_core::indexing::symbol::SymbolId` (`struct`): `@ability model` / `@domain symbol` / `@layer core_layer`
- `cqb_core::indexing::symbol::Visibility` (`enum`): `@ability model` / `@domain symbol` / `@layer core_layer`
- `cqb_core::indexing::symbol::SymbolSnapshot` (`struct`): `@ability model` / `@domain symbol` / `@layer core_layer`
- `cqb_core::indexing::symbol::RelationKind` (`enum`): `@ability model` / `@domain relation` / `@layer core_layer`
- `cqb_core::indexing::symbol::RelationResolution` (`enum`): `@ability model` / `@domain relation` / `@layer core_layer`
- `cqb_core::indexing::symbol::RelationTarget` (`enum`): `@ability model` / `@domain relation` / `@layer core_layer`
- `cqb_core::indexing::symbol::RelationSnapshot` (`struct`): `@ability model` / `@domain relation` / `@layer core_layer`
- `cqb_core::indexing::symbol::CheckStatus` (`enum`): `@ability analyze, report` / `@domain diagnostic` / `@layer core_layer`
- `cqb_core::indexing::symbol::DiagnosticLevel` (`enum`): `@ability analyze, report` / `@domain diagnostic` / `@layer core_layer`
- `cqb_core::indexing::symbol::CheckDiagnostic` (`struct`): `@ability analyze, report` / `@domain diagnostic` / `@layer core_layer`
- `cqb_core::indexing::symbol::VersionMeta` (`struct`): `@ability report, indexing` / `@domain index` / `@layer core_layer`
- `cqb_core::indexing::symbol::VersionInfo` (`struct`): `@ability report, indexing` / `@domain index` / `@layer core_layer`
- `cqb_core::indexing::symbol::Snapshot` (`struct`): `@ability report, indexing` / `@domain index` / `@layer core_layer`
- `cqb_core::indexing::symbol::SymbolChange` (`enum`): `@ability report, indexing` / `@domain symbol` / `@layer core_layer`
- `cqb_core::indexing::symbol::RelationChange` (`enum`): `@ability report, indexing` / `@domain relation` / `@layer core_layer`
- `cqb_core::indexing::symbol::Delta` (`struct`): `@ability report, indexing` / `@domain index` / `@layer core_layer`
- `cqb_core::indexing::symbol::IndexRequest` (`enum`): `@ability report, indexing` / `@domain index` / `@layer core_layer`
- `cqb_core::indexing::symbol::IndexResponse` (`struct`): `@ability report, indexing` / `@domain index` / `@layer core_layer`
- `cqb_core::labels::TrLabel` (`trait`): `@ability model` / `@domain label` / `@layer core_layer`
- `cqb_core::labels::TrUserLabel` (`trait`): `@ability model` / `@domain label` / `@layer core_layer`
- `cqb_core::labels::MetaLabel` (`enum`): `@ability model` / `@domain label` / `@layer core_layer`
- `cqb_core::labels::RoleLabel` (`enum`): `@ability model` / `@domain label` / `@layer core_layer`
- `cqb_core::labels::ArchLabel` (`enum`): `@ability model` / `@domain label` / `@layer core_layer`
- `cqb_core::wire_enum::TrWireName` (`trait`): `@ability model` / `@domain protocol` / `@layer core_layer`
- `cqb_core::wire_enum::WireStringEncoder_` (`struct`): `@ability model` / `@domain protocol` / `@layer core_layer`
- `cqb_core::wire_enum::WireStringDecoder_` (`struct`): `@ability model` / `@domain protocol` / `@layer core_layer`

### `cqb_query`

- `cqb_query::adapter::Adapter_` (`struct`): `@ability search` / `@domain query` / `@layer cqb_query_search_layer`
- `cqb_query::error::QueryError` (`struct`): `@ability search` / `@domain diagnostic` / `@layer cqb_query_search_layer`
- `cqb_query::schema::FieldSpec` (`struct`): `@ability search` / `@domain query` / `@layer cqb_query_search_layer`

### `cqb_rs_scan`

- `cqb_rs_scan::comments::adapter::DocKind` (`enum`): `@ability analyze` / `@domain document` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::comments::adapter::RawDoc` (`struct`): `@ability analyze` / `@domain document` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::comments::adapter::DocSink` (`struct`): `@ability analyze` / `@domain document` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::comments::tags::TagError` (`struct`): `@ability analyze` / `@domain diagnostic` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::comments::tags::ParsedTag` (`type_alias`): `@ability analyze` / `@domain tag` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::comments::tags::ParsedTags` (`type_alias`): `@ability analyze` / `@domain tag` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::error::ScanError` (`enum`): `@ability scan` / `@domain diagnostic` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::incremental::GitInfo` (`struct`): `@ability report` / `@domain git` / `@layer rs_scan_report_layer`
- `cqb_rs_scan::incremental::CheckRun` (`struct`): `@ability report` / `@domain cargo` / `@layer rs_scan_report_layer`
- `cqb_rs_scan::incremental::CargoLine_` (`struct`): `@ability report` / `@domain cargo` / `@layer rs_scan_report_layer`
- `cqb_rs_scan::incremental::CompilerMessage_` (`struct`): `@ability report` / `@domain cargo` / `@layer rs_scan_report_layer`
- `cqb_rs_scan::incremental::MessageSpan_` (`struct`): `@ability report` / `@domain cargo` / `@layer rs_scan_report_layer`
- `cqb_rs_scan::ScanAlloc` (`type_alias`): `@ability scan` / `@domain allocator` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::Args` (`struct`): `@ability report` / `@domain command` / `@layer rs_scan_report_layer`
- `cqb_rs_scan::model::Tag` (`struct`): `@ability analyze` / `@domain tag` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::model::DocBlock` (`struct`): `@ability analyze` / `@domain document` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::model::DeclTarget` (`struct`): `@ability analyze` / `@domain symbol` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::model::OutlineItem` (`struct`): `@ability analyze` / `@domain symbol` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::model::LabelHit` (`struct`): `@ability analyze` / `@domain tag` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::model::FileFingerprint` (`struct`): `@ability scan` / `@domain file` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::model::DiagnosticKind` (`enum`): `@ability analyze` / `@domain diagnostic` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::model::ScanDiagnostic` (`struct`): `@ability analyze` / `@domain diagnostic` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::model::FileOutline` (`struct`): `@ability analyze` / `@domain file` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::model::ScanDelta` (`struct`): `@ability scan` / `@domain file` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::model::FileUpdate` (`enum`): `@ability scan` / `@domain file` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::project::Scanner` (`struct`): `@ability scan` / `@domain project` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::scope::CargoManifest_` (`struct`): `@ability scan` / `@domain project` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::scope::Workspace_` (`struct`): `@ability scan` / `@domain project` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::scope::ResolvedScope_` (`struct`): `@ability scan` / `@domain project` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::span::TextRange` (`struct`): `@ability scan` / `@domain source` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::span::SourcePos` (`struct`): `@ability scan` / `@domain source` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::span::SourcePath` (`struct`): `@ability scan` / `@domain source` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::span::SourceSpan` (`struct`): `@ability scan` / `@domain source` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::span::LineIndex` (`struct`): `@ability scan` / `@domain source` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::syntax::full::FileContext` (`struct`): `@ability analyze` / `@domain syntax` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::syntax::full::FullParse` (`struct`): `@ability analyze` / `@domain syntax` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::syntax::full::TypeCollector_` (`struct`): `@ability analyze` / `@domain symbol` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::syntax::full::CallCollector_` (`struct`): `@ability analyze` / `@domain relation` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::syntax::full::Builder_` (`struct`): `@ability analyze` / `@domain symbol` / `@layer rs_scan_analyze_layer`
- `cqb_rs_scan::syntax::quick::SyntaxItem` (`struct`): `@ability scan` / `@domain syntax` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::syntax::quick::SyntaxFile` (`struct`): `@ability scan` / `@domain syntax` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::syntax::quick::Parsed` (`struct`): `@ability scan` / `@domain syntax` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::syntax::quick::Ctx` (`struct`): `@ability scan` / `@domain syntax` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::syntax::quick::ScopeResult` (`struct`): `@ability scan` / `@domain syntax` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::syntax::token::CommentKind` (`enum`): `@ability scan` / `@domain comment` / `@layer rs_scan_scan_layer`
- `cqb_rs_scan::syntax::token::CommentToken` (`struct`): `@ability scan` / `@domain comment` / `@layer rs_scan_scan_layer`

### `cqb_svr`

- `cqb_svr::AppState_` (`struct`): `@ability serve` / `@domain service` / `@layer cqb_svr_serve_layer`

## 八、待用户审阅的问题

1. **domain 词表**：20 个 domain 的简单含义是否足够清晰？每个类型只选一个主 domain 的
   做法是否接受，还是允许两个并列主 domain？
2. **domain 归属**：`project`/`file`/`source`、`cargo`/`git`、`service`/`command`、
   `allocator`、`protocol` 等划分是否需要合并或改名？
3. **ability 改名**：为消除与 domain `index` 的重名，把 ability `index` 改为 `indexing`；
   `cidb_index_layer` 层名保留。是否接受？
4. **HTML 图**：图中 domain 可出现在多个交汇格（按能力复用）；ability 横列、layer 纵行、
   L0–L5 依赖连线是否仍符合 `ArchLabel` 语义？
5. **其它待决项**：`model`、`serve` ability 是否保留？15 个历史类型 role 是否统一补
   `role::define`？测试辅助类型/关联类型项是否纳入建模？9 个函数保留的旧
   `@role::operate` 是否在第三步一并重判？

## 九、第三步预留（等待词表确认后）

第三步将用 cqb_svr 查询类型引用/使用关系（`references` / `referenced-by` / `type_ref` /
`uses` / `calls` 等）导出函数清单，把结果与判断写入本文件，再根据类型标签传播
ability/domain/layer，并按函数意图标注 `role::operate` / `role::integrate`（可两者都有）。
**当前不执行第三步。**

