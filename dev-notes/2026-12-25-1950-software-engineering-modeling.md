# CQB-rs 软件工程建模记录（第六版：按问题划分 Layer + 径向分层架构图）

> 状态：根据用户反馈重做 layer 词表；第一、二步等待用户审阅，第三步（函数标签传播与
> operate/integrate 标注）尚未执行。
>
> 本版 ability/domain/layer 标签与第五版相同；可视化由稀疏的二维矩阵改为径向分层图：
> 中心是共享模型，外层是 A/B 两条分支，浅色环段表示被下游 ability 复用的层。
>
> 交互式架构图：[docs/modeling-architecture.html](../docs/modeling-architecture.html)

## 本次修订：layer 到底解决什么问题

上一版 layer 名称是 `<crate>_<ability>_layer` 的机械拼接，例如
`cqb_svr_serve_layer`、`rs_scan_report_layer`。它们表达的是“哪个 crate + 哪个 ability”，
不是“这一层解决什么问题”，所以很难用自然语言给出层的定义。

上一版把 `cqb_svr_serve_layer` 排在 `rs_scan_report_layer` 上方也是错误的。实际依赖是：

- **编译依赖**：`cqb_svr` 依赖 `cqb_core`、`cidb`、`cqb_query`；`cqb_rs_scan` 只依赖
  `cqb_core`。`cqb_svr` 与 `rs_scan` 之间没有编译依赖；
- **运行时交互**：`cqb_svr` 启动 `rs_scan` 子进程；`rs_scan` 完成扫描后通过
  `POST /index` 把快照/增量报回 `cqb_svr`；`cqb` CLI 通过 UDS HTTP 访问 `cqb_svr`。

启动进程、网络上报、UDS 请求是**运行时交互**，不是层叠依赖。上一版把这种运行时关系
画进垂直层序，才产生了“为什么服务层在报告层上面”的假象。本版把两者分开。

## 五版 layer 词表（8 个按问题命名的层）

标签值必须是合法标识符，因此层名用下划线连接；本版每个名字由“问题概念 + `_layer`”
组成（例如 `acquisition_layer` 即源码采集层），不再包含 crate 或 ability 名。

| layer | 阶段/分支 | 解决的问题 | 贡献 crate | 作用域 | ability | 依赖的下层 |
| --- | --- | --- | --- | --- | --- | --- |
| `model_layer` | 共享底座 L0 | 定义所有层共用的标签词表、符号/关系/查询协议、版本与历史模型 | `cqb_core` | **项目共有** | 多 ability 共用（model/search/report/indexing/analyze/scan） | 无 |
| `acquisition_layer` | 扫描分支 A1 | 发现项目/workspace/文件与扫描范围，读取源码并提取语法/注释 token，维护文件指纹与增量 | `cqb_rs_scan` | crate 独有 | `scan` | `model_layer` |
| `semantic_layer` | 扫描分支 A2 | 把语法与注释解析成文档、标签、符号、关系及文件轮廓 | `cqb_rs_scan` | crate 独有 | `analyze` | `model_layer`、`acquisition_layer` |
| `reporting_layer` | 扫描分支 A3 | 把语义模型整理成版本化快照/增量、git/cargo 检查与诊断报告 | `cqb_rs_scan` | crate 独有 | `report` | `model_layer`、`semantic_layer` |
| `persistence_layer` | 索引/查询分支 B1 | 版本化保存/读取索引、快照、符号/关系与历史 | `cidb` | crate 独有 | `indexing` | `model_layer` |
| `query_layer` | 索引/查询分支 B2 | 把查询文本解析为类型化查询规格，并在索引上执行检索 | `cqb_query` + `cidb` | **跨 crate 共享** | `search` | `model_layer`、`persistence_layer` |
| `service_layer` | 索引/查询分支 B3 | 通过 UDS HTTP 暴露索引接收、查询与健康检查，并管理扫描进程生命周期 | `cqb_svr` | crate 独有 | `serve` | `model_layer`、`persistence_layer`、`query_layer` |
| `client_layer` | 索引/查询分支 B3 | 解析命令行参数，通过查询层构造请求并经 UDS HTTP 访问服务 | `cqb` | crate 独有 | `search` | `model_layer`、`query_layer` |

层依赖图（箭头方向：上层依赖下层）：

```text
共享底座  model_layer (L0)
            │
            ├── 扫描分支 A
            │     acquisition_layer (A1) ──▶ semantic_layer (A2) ──▶ reporting_layer (A3)
            │
            └── 索引/查询分支 B
                  persistence_layer (B1) ──▶ query_layer (B2) ──▶ service_layer / client_layer (B3)
```

A 扫描分支与 B 索引/查询分支是并列的，均只从 `model_layer` 向下游展开；
`reporting_layer` 与 `service_layer` 不在同一条竖线上，没有上下层关系。
`service_layer` 与 `client_layer` 同处 B3，都依赖 `query_layer`。

### 编译依赖依据（各 crate `Cargo.toml`）

| crate | workspace 内编译依赖 |
| --- | --- |
| `cqb_core` | 无 |
| `cqb_rs_scan` | `cqb_core` |
| `cidb` | `cqb_core` |
| `cqb_query` | `cqb_core` |
| `cqb_svr` | `cqb_core`、`cqb_query`、`cidb` |
| `cqb` | `cqb_core`、`cqb_query` |

可见 `cqb_svr` 与 `cqb_rs_scan` 之间没有编译依赖；把 `service_layer` 放在
`reporting_layer` 之上没有依据。两者在运行时通过子进程启动与 `POST /index` 协作，
因此只列入下面的运行时交互，不列入层依赖图。

### 运行时交互（不是层叠依赖）

- `service_layer`（cqb_svr）启动 `rs_scan` 子进程，运行 A 分支
  （`acquisition_layer → semantic_layer → reporting_layer`）；
- `reporting_layer`（rs_scan）通过 `POST /index` 向 `service_layer` 上报快照/增量；
- `client_layer`（cqb）通过 UDS HTTP 访问 `service_layer` 执行查询。

这些关系不画成垂直层依赖箭头；HTML 图中单独放在“运行时交互（不是层叠依赖）”区域。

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
| `Ability` | 能力：软件功能横向扩展的单元 | 圆周上的能力扇区（`scan`、`analyze`、`report`、`indexing`、`search`、`serve`；`model` 位于中心） |
| `Layer` | 层次：软件功能纵向扩展的单元 | 从中心向外的同心环；本版按解决的问题命名，分共享底座与 A/B 两条分支 |
| `Domain` | 领域：层次与能力交汇的单元 | 环段与能力扇区的交叉段；domain 含义在层段悬停提示和下方 domain 词表中查看 |

本版 domain 仍按主要能力/需求命名，可跨层、跨 crate 复用；20 个 domain 在 13 个交汇格中
共产生 45 个格内 domain 实例。HTML 图改为径向布局：

- **中心**：`model_layer`，所有 ability 与各路 crate 共用的共享模型/协议；
- **右半 A 扫描分支**：`acquisition_layer → semantic_layer → reporting_layer`；
- **左半 B 索引/查询分支**：`persistence_layer → query_layer → service_layer/client_layer`；
- **同心环**由内向外表示依赖阶段（A1/A2/A3、B1/B2/B3）；
- **深色环段**是该层自己承载类型的能力格，**浅色环段**是该层被下游 ability 复用的部分
  （例如 persistence 被 search/serve 复用，query 被 serve 复用）；
- 悬停层段、ability 标签、中心、layer/domain 卡片可查看含义、类型数、domain、依赖；
  可取消勾选“显示被下游 ability 复用的层”只看各 ability 自己实现的层。

这比二维矩阵更紧凑：中心共享底座只出现一次，A/B 两条需求链路各自向外展开，复用层用
浅色环段跨能力扇区呈现，不再把大量空白格铺满表格。

## 二、Ability 词表

| ability | 含义 |
| --- | --- |
| `scan` | 扫描源码：发现项目/目录/文件，解析语法与注释 token |
| `analyze` | 分析标签、文档、符号、关系，生成代码模型及其变化 |
| `report` | 生成并报告版本快照、增量、诊断与构建检查状态 |
| `indexing` | 在 cidb 中存储、版本化、维护索引与历史 |
| `search` | 解析查询并检索符号、标签、关系与历史 |
| `serve` | 以常驻 UDS HTTP 服务接入索引与查询，并编排 rs_scan 子进程 |
| `model` | 定义共享标签词表、协议数据模型与类型化查询模型 |

## 三、Domain 词表（按主要能力/需求）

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
为 121。domain 不绑定 layer/crate，例如 `index` 同时出现在 `model_layer` 与
`persistence_layer`，`query` 出现在 `query_layer`；错误类型统一归 `diagnostic`，查询协议
归 `query`，版本/快照/索引协议归 `index`，提交模型与历史查询归 `history`。

## 四、第一步标注结果

121 个生产类型全部具备 `@ability` / `@domain` / `@layer`，缺失 0。按新层分布：

| 层 | 类型数 |
| --- | ---: |
| `model_layer` | 60 |
| `acquisition_layer` | 21 |
| `semantic_layer` | 19 |
| `persistence_layer` | 7 |
| `reporting_layer` | 6 |
| `query_layer` | 4 |
| `client_layer` | 3 |
| `service_layer` | 1 |

按 ability 的标签出现次数（类型）：`scan` 23、`analyze` 22、`report` 20、`indexing` 22、
`search` 23、`serve` 1、`model` 28。`model_layer` 允许多 ability；其余层每层恰好一个
ability。15 个历史类型原有的 `@role` 标签保留（13 个 `role::define`、1 个
`role::integrate`、2 个 `role::operate`）。

## 五、第二步 cqb_svr 查询核验与清理

查询方法（通过 cqb_svr `/query`，健康检查用 `curl` 访问 `/health`）：

```bash
./target/debug/cqb query 'kind:struct' --limit 0 --socket .cqb/cqb_svr.http.uds
./target/debug/cqb query 'tag:"@ability model"' --limit 0 --socket .cqb/cqb_svr.http.uds
./target/debug/cqb query 'tag:"@layer model_layer"' --limit 0 --socket .cqb/cqb_svr.http.uds
./target/debug/cqb query 'tag:"@domain index"' --limit 0 --socket .cqb/cqb_svr.http.uds
```

核验结果：

- 121 个生产类型均具备 ability/domain/layer（缺失 0）；20 个 domain 与词表完全一致；
- 8 个 layer 与词表完全一致；非核心层每层单一 ability；
- ability / domain / layer 三类标签取值全局不重名；
- 第四版 9 个旧 layer 名（`core_layer`、`rs_scan_*_layer`、`cidb_*_layer`、
  `cqb_query_search_layer`、`cqb_svr_serve_layer`、`cqb_cli_search_layer`）全部查询为 0；
- 第三版 62 个旧 domain 标签查询全部为 0；更早的 `@ability index`、`@ability error`、
  `@ability display`、`@domain syntax`、`@layer syntax`、`@layer data`、`@domain commit`
  也均为 0；
- 旧函数 ability/domain/layer 标签已删除，仅保留 9 个函数的 `@role::operate`；
- 当前索引（源码提交 `5b857159a80c`）：版本 1、790 个符号、8973 条关系、
  `workspace: false`、`check: passed`。

### 原始 cqb_svr 输出

`GET /health` 原始响应：

```json
{"indexed":true,"version":{"id":1,"meta":{"repo":"/home/lino/projects/me.noli/old-cantare/CQB-rs","branch":"dev/v0.1.0","commit":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","parent":"9f721bf050dea5d8a30f8cb4e4d5236676e15e60622e91ac3ac9bfe54adbd25b","created_at":1798205987,"workspace":false,"check":"passed"},"current":true},"symbols":790,"relations":8973,"versions":1,"check":"passed"}
```

各 ability/layer/domain、旧标签、类型种类与带结果样例的原始查询输出：

```text
### cqb query 'tag:"@ability analyze"' --limit 0
{"query":"tag:\"@ability analyze\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":22}

### cqb query 'tag:"@ability indexing"' --limit 0
{"query":"tag:\"@ability indexing\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":22}

### cqb query 'tag:"@ability model"' --limit 0
{"query":"tag:\"@ability model\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":28}

### cqb query 'tag:"@ability report"' --limit 0
{"query":"tag:\"@ability report\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":20}

### cqb query 'tag:"@ability scan"' --limit 0
{"query":"tag:\"@ability scan\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":23}

### cqb query 'tag:"@ability search"' --limit 0
{"query":"tag:\"@ability search\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":23}

### cqb query 'tag:"@ability serve"' --limit 0
{"query":"tag:\"@ability serve\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":1}

### cqb query 'tag:"@layer acquisition_layer"' --limit 0
{"query":"tag:\"@layer acquisition_layer\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":21}

### cqb query 'tag:"@layer client_layer"' --limit 0
{"query":"tag:\"@layer client_layer\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":3}

### cqb query 'tag:"@layer model_layer"' --limit 0
{"query":"tag:\"@layer model_layer\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":60}

### cqb query 'tag:"@layer persistence_layer"' --limit 0
{"query":"tag:\"@layer persistence_layer\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":7}

### cqb query 'tag:"@layer query_layer"' --limit 0
{"query":"tag:\"@layer query_layer\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":4}

### cqb query 'tag:"@layer reporting_layer"' --limit 0
{"query":"tag:\"@layer reporting_layer\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":6}

### cqb query 'tag:"@layer semantic_layer"' --limit 0
{"query":"tag:\"@layer semantic_layer\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":19}

### cqb query 'tag:"@layer service_layer"' --limit 0
{"query":"tag:\"@layer service_layer\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":1}

### cqb query 'tag:"@domain allocator"' --limit 0
{"query":"tag:\"@domain allocator\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":1}

### cqb query 'tag:"@domain cargo"' --limit 0
{"query":"tag:\"@domain cargo\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":4}

### cqb query 'tag:"@domain command"' --limit 0
{"query":"tag:\"@domain command\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":4}

### cqb query 'tag:"@domain comment"' --limit 0
{"query":"tag:\"@domain comment\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":2}

### cqb query 'tag:"@domain diagnostic"' --limit 0
{"query":"tag:\"@domain diagnostic\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":10}

### cqb query 'tag:"@domain document"' --limit 0
{"query":"tag:\"@domain document\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":4}

### cqb query 'tag:"@domain file"' --limit 0
{"query":"tag:\"@domain file\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":4}

### cqb query 'tag:"@domain git"' --limit 0
{"query":"tag:\"@domain git\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":1}

### cqb query 'tag:"@domain history"' --limit 0
{"query":"tag:\"@domain history\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":7}

### cqb query 'tag:"@domain index"' --limit 0
{"query":"tag:\"@domain index\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":15}

### cqb query 'tag:"@domain label"' --limit 0
{"query":"tag:\"@domain label\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":5}

### cqb query 'tag:"@domain project"' --limit 0
{"query":"tag:\"@domain project\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":6}

### cqb query 'tag:"@domain protocol"' --limit 0
{"query":"tag:\"@domain protocol\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":3}

### cqb query 'tag:"@domain query"' --limit 0
{"query":"tag:\"@domain query\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":15}

### cqb query 'tag:"@domain relation"' --limit 0
{"query":"tag:\"@domain relation\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":6}

### cqb query 'tag:"@domain service"' --limit 0
{"query":"tag:\"@domain service\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":1}

### cqb query 'tag:"@domain source"' --limit 0
{"query":"tag:\"@domain source\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":8}

### cqb query 'tag:"@domain symbol"' --limit 0
{"query":"tag:\"@domain symbol\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":12}

### cqb query 'tag:"@domain syntax"' --limit 0
{"query":"tag:\"@domain syntax\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":7}

### cqb query 'tag:"@domain tag"' --limit 0
{"query":"tag:\"@domain tag\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":6}

### cqb query 'tag:"@ability index"' --limit 0
{"query":"tag:\"@ability index\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@ability error"' --limit 0
{"query":"tag:\"@ability error\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@ability display"' --limit 0
{"query":"tag:\"@ability display\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain syntax"' --limit 0
{"query":"tag:\"@domain syntax\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":7}

### cqb query 'tag:"@layer syntax"' --limit 0
{"query":"tag:\"@layer syntax\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@layer data"' --limit 0
{"query":"tag:\"@layer data\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain commit"' --limit 0
{"query":"tag:\"@domain commit\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'kind:struct' --limit 0
{"query":"kind:struct","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":83}

### cqb query 'kind:enum' --limit 0
{"query":"kind:enum","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":31}

### cqb query 'kind:trait' --limit 0
{"query":"kind:trait","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":5}

### cqb query 'kind:type_alias' --limit 0
{"query":"kind:type_alias","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":15}
```

第四版 9 个旧 layer 标签的清理查询原始输出（全部 `total: 0`）：

```text
### cqb query 'tag:"@layer core_layer"' --limit 0
{"query":"tag:\"@layer core_layer\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@layer rs_scan_scan_layer"' --limit 0
{"query":"tag:\"@layer rs_scan_scan_layer\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@layer rs_scan_analyze_layer"' --limit 0
{"query":"tag:\"@layer rs_scan_analyze_layer\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@layer rs_scan_report_layer"' --limit 0
{"query":"tag:\"@layer rs_scan_report_layer\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@layer cidb_index_layer"' --limit 0
{"query":"tag:\"@layer cidb_index_layer\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@layer cidb_search_layer"' --limit 0
{"query":"tag:\"@layer cidb_search_layer\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@layer cqb_query_search_layer"' --limit 0
{"query":"tag:\"@layer cqb_query_search_layer\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@layer cqb_svr_serve_layer"' --limit 0
{"query":"tag:\"@layer cqb_svr_serve_layer\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@layer cqb_cli_search_layer"' --limit 0
{"query":"tag:\"@layer cqb_cli_search_layer\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}
```

第三版 62 个旧 domain 标签的清理查询原始输出（全部 `total: 0`）：

```text
### cqb query 'tag:"@domain cidb_index_diagnostic"' --limit 0
{"query":"tag:\"@domain cidb_index_diagnostic\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain cidb_index_history"' --limit 0
{"query":"tag:\"@domain cidb_index_history\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain cidb_index_query"' --limit 0
{"query":"tag:\"@domain cidb_index_query\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain cidb_index_store"' --limit 0
{"query":"tag:\"@domain cidb_index_store\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain cidb_search_query"' --limit 0
{"query":"tag:\"@domain cidb_search_query\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain core_analyze_diagnostic"' --limit 0
{"query":"tag:\"@domain core_analyze_diagnostic\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain core_index_commit"' --limit 0
{"query":"tag:\"@domain core_index_commit\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain core_index_index"' --limit 0
{"query":"tag:\"@domain core_index_index\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain core_index_relation"' --limit 0
{"query":"tag:\"@domain core_index_relation\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain core_index_symbol"' --limit 0
{"query":"tag:\"@domain core_index_symbol\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain core_model_commit"' --limit 0
{"query":"tag:\"@domain core_model_commit\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain core_model_diagnostic"' --limit 0
{"query":"tag:\"@domain core_model_diagnostic\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain core_model_label"' --limit 0
{"query":"tag:\"@domain core_model_label\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain core_model_position"' --limit 0
{"query":"tag:\"@domain core_model_position\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain core_model_protocol"' --limit 0
{"query":"tag:\"@domain core_model_protocol\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain core_model_relation"' --limit 0
{"query":"tag:\"@domain core_model_relation\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain core_model_symbol"' --limit 0
{"query":"tag:\"@domain core_model_symbol\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain core_model_tag"' --limit 0
{"query":"tag:\"@domain core_model_tag\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain core_report_diagnostic"' --limit 0
{"query":"tag:\"@domain core_report_diagnostic\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain core_report_index"' --limit 0
{"query":"tag:\"@domain core_report_index\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain core_report_relation"' --limit 0
{"query":"tag:\"@domain core_report_relation\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain core_report_symbol"' --limit 0
{"query":"tag:\"@domain core_report_symbol\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain core_scan_scope"' --limit 0
{"query":"tag:\"@domain core_scan_scope\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain core_search_history"' --limit 0
{"query":"tag:\"@domain core_search_history\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain core_search_index"' --limit 0
{"query":"tag:\"@domain core_search_index\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain core_search_query"' --limit 0
{"query":"tag:\"@domain core_search_query\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain core_search_relation"' --limit 0
{"query":"tag:\"@domain core_search_relation\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain core_search_symbol"' --limit 0
{"query":"tag:\"@domain core_search_symbol\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain core_search_tag"' --limit 0
{"query":"tag:\"@domain core_search_tag\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain cqb_cli_search_command"' --limit 0
{"query":"tag:\"@domain cqb_cli_search_command\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain cqb_query_search_diagnostic"' --limit 0
{"query":"tag:\"@domain cqb_query_search_diagnostic\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain cqb_query_search_grammar"' --limit 0
{"query":"tag:\"@domain cqb_query_search_grammar\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain cqb_query_search_schema"' --limit 0
{"query":"tag:\"@domain cqb_query_search_schema\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain cqb_svr_serve_state"' --limit 0
{"query":"tag:\"@domain cqb_svr_serve_state\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_analyze_comment"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_comment\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_analyze_diagnostic"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_diagnostic\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_analyze_document"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_document\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_analyze_file"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_file\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_analyze_path"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_path\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_analyze_project"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_project\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_analyze_relation"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_relation\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_analyze_symbol"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_symbol\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_analyze_syntax"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_syntax\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_analyze_tag"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_tag\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_analyze_text"' --limit 0
{"query":"tag:\"@domain rs_scan_analyze_text\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_report_cargo"' --limit 0
{"query":"tag:\"@domain rs_scan_report_cargo\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_report_command"' --limit 0
{"query":"tag:\"@domain rs_scan_report_command\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_report_diagnostic"' --limit 0
{"query":"tag:\"@domain rs_scan_report_diagnostic\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_report_git"' --limit 0
{"query":"tag:\"@domain rs_scan_report_git\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_allocator"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_allocator\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_cargo"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_cargo\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_comment"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_comment\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_diagnostic"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_diagnostic\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_directory"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_directory\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_file"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_file\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_line"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_line\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_path"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_path\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_position"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_position\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_project"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_project\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_source"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_source\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_syntax"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_syntax\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}

### cqb query 'tag:"@domain rs_scan_scan_workspace"' --limit 0
{"query":"tag:\"@domain rs_scan_scan_workspace\"","revision":"5b857159a80c73171920e2377cc5fbbc19e7653f232890188f1f4fed7cf19c08","results":[],"total":0}
```

## 六、类型标签清单

以下清单由 `.cqb` 索引的 cqb_svr 查询导出，按 crate 分组，列出每个生产类型的当前
`@ability` / `@domain` / `@layer`：

### `cidb`

- `cidb::db::Command_` (`type_alias`): `@ability indexing` / `@domain index` / `@layer persistence_layer`
- `cidb::db::Inner_` (`struct`): `@ability indexing` / `@domain index` / `@layer persistence_layer`
- `cidb::db::IndexDb` (`struct`): `@ability indexing` / `@domain index` / `@layer persistence_layer`
- `cidb::error::DbError` (`enum`): `@ability indexing` / `@domain diagnostic` / `@layer persistence_layer`
- `cidb::query::Params_` (`struct`): `@ability search` / `@domain query` / `@layer query_layer`
- `cidb::store::WorkerState_` (`struct`): `@ability indexing` / `@domain index` / `@layer persistence_layer`
- `cidb::store::SqlParams_` (`type_alias`): `@ability indexing` / `@domain query` / `@layer persistence_layer`
- `cidb::store::VersionRow_` (`struct`): `@ability indexing` / `@domain index` / `@layer persistence_layer`

### `cqb`

- `cqb::Command_` (`enum`): `@ability search` / `@domain command` / `@layer client_layer`
- `cqb::Args` (`struct`): `@ability search` / `@domain command` / `@layer client_layer`
- `cqb::Cli_` (`enum`): `@ability search` / `@domain command` / `@layer client_layer`

### `cqb_core`

- `cqb_core::history::IntoCommit` (`trait`): `@ability model, indexing` / `@domain history` / `@layer model_layer`
- `cqb_core::history::TrVersioned` (`trait`): `@ability model, indexing` / `@domain history` / `@layer model_layer`
- `cqb_core::history::CommitKey` (`struct`): `@ability model, indexing` / `@domain history` / `@layer model_layer`
- `cqb_core::indexing::model::DeclKind` (`enum`): `@ability model` / `@domain symbol` / `@layer model_layer`
- `cqb_core::indexing::model::TagKind` (`enum`): `@ability model` / `@domain tag` / `@layer model_layer`
- `cqb_core::indexing::model::TextRange` (`struct`): `@ability model` / `@domain source` / `@layer model_layer`
- `cqb_core::indexing::model::SourcePos` (`struct`): `@ability model` / `@domain source` / `@layer model_layer`
- `cqb_core::indexing::model::SourceSpan` (`struct`): `@ability model` / `@domain source` / `@layer model_layer`
- `cqb_core::indexing::model::TagOccurrence` (`struct`): `@ability model` / `@domain tag` / `@layer model_layer`
- `cqb_core::indexing::model::DeclId` (`struct`): `@ability model` / `@domain symbol` / `@layer model_layer`
- `cqb_core::indexing::model::DeclSnapshot` (`struct`): `@ability model` / `@domain symbol` / `@layer model_layer`
- `cqb_core::indexing::model::DeclChange` (`enum`): `@ability model` / `@domain symbol` / `@layer model_layer`
- `cqb_core::indexing::model::IndexOp` (`enum`): `@ability report, indexing` / `@domain index` / `@layer model_layer`
- `cqb_core::indexing::model::IndexUpdate` (`struct`): `@ability report, indexing` / `@domain index` / `@layer model_layer`
- `cqb_core::indexing::model::IndexUpdateResponse` (`struct`): `@ability report, indexing` / `@domain index` / `@layer model_layer`
- `cqb_core::indexing::model::ErrorResponse` (`struct`): `@ability model` / `@domain diagnostic` / `@layer model_layer`
- `cqb_core::indexing::model::ScanRange` (`enum`): `@ability scan` / `@domain project` / `@layer model_layer`
- `cqb_core::indexing::model::ScanScope` (`enum`): `@ability scan` / `@domain project` / `@layer model_layer`
- `cqb_core::indexing::query::QueryField` (`enum`): `@ability search` / `@domain query` / `@layer model_layer`
- `cqb_core::indexing::query::QueryExpr` (`enum`): `@ability search` / `@domain query` / `@layer model_layer`
- `cqb_core::indexing::query::QuerySpec` (`struct`): `@ability search` / `@domain query` / `@layer model_layer`
- `cqb_core::indexing::query::QueryRequest` (`struct`): `@ability search` / `@domain query` / `@layer model_layer`
- `cqb_core::indexing::query::RelationDirection` (`enum`): `@ability search` / `@domain query` / `@layer model_layer`
- `cqb_core::indexing::query::RelationQuery` (`struct`): `@ability search` / `@domain query` / `@layer model_layer`
- `cqb_core::indexing::query::SymbolHit` (`struct`): `@ability search` / `@domain query` / `@layer model_layer`
- `cqb_core::indexing::query::RelationHit` (`struct`): `@ability search` / `@domain query` / `@layer model_layer`
- `cqb_core::indexing::query::QueryResult` (`enum`): `@ability search` / `@domain query` / `@layer model_layer`
- `cqb_core::indexing::query::QueryResponse` (`struct`): `@ability search` / `@domain query` / `@layer model_layer`
- `cqb_core::indexing::query::HistoryChange` (`enum`): `@ability search` / `@domain history` / `@layer model_layer`
- `cqb_core::indexing::query::SymbolHistoryEntry` (`struct`): `@ability search` / `@domain history` / `@layer model_layer`
- `cqb_core::indexing::query::HistoryRequest` (`struct`): `@ability search` / `@domain history` / `@layer model_layer`
- `cqb_core::indexing::query::HistoryResponse` (`struct`): `@ability search` / `@domain history` / `@layer model_layer`
- `cqb_core::indexing::query::HealthResponse` (`struct`): `@ability indexing, search` / `@domain index` / `@layer model_layer`
- `cqb_core::indexing::query::TagFilter` (`struct`): `@ability search` / `@domain query` / `@layer model_layer`
- `cqb_core::indexing::symbol::SymbolId` (`struct`): `@ability model` / `@domain symbol` / `@layer model_layer`
- `cqb_core::indexing::symbol::Visibility` (`enum`): `@ability model` / `@domain symbol` / `@layer model_layer`
- `cqb_core::indexing::symbol::SymbolSnapshot` (`struct`): `@ability model` / `@domain symbol` / `@layer model_layer`
- `cqb_core::indexing::symbol::RelationKind` (`enum`): `@ability model` / `@domain relation` / `@layer model_layer`
- `cqb_core::indexing::symbol::RelationResolution` (`enum`): `@ability model` / `@domain relation` / `@layer model_layer`
- `cqb_core::indexing::symbol::RelationTarget` (`enum`): `@ability model` / `@domain relation` / `@layer model_layer`
- `cqb_core::indexing::symbol::RelationSnapshot` (`struct`): `@ability model` / `@domain relation` / `@layer model_layer`
- `cqb_core::indexing::symbol::CheckStatus` (`enum`): `@ability analyze, report` / `@domain diagnostic` / `@layer model_layer`
- `cqb_core::indexing::symbol::DiagnosticLevel` (`enum`): `@ability analyze, report` / `@domain diagnostic` / `@layer model_layer`
- `cqb_core::indexing::symbol::CheckDiagnostic` (`struct`): `@ability analyze, report` / `@domain diagnostic` / `@layer model_layer`
- `cqb_core::indexing::symbol::VersionMeta` (`struct`): `@ability report, indexing` / `@domain index` / `@layer model_layer`
- `cqb_core::indexing::symbol::VersionInfo` (`struct`): `@ability report, indexing` / `@domain index` / `@layer model_layer`
- `cqb_core::indexing::symbol::Snapshot` (`struct`): `@ability report, indexing` / `@domain index` / `@layer model_layer`
- `cqb_core::indexing::symbol::SymbolChange` (`enum`): `@ability report, indexing` / `@domain symbol` / `@layer model_layer`
- `cqb_core::indexing::symbol::RelationChange` (`enum`): `@ability report, indexing` / `@domain relation` / `@layer model_layer`
- `cqb_core::indexing::symbol::Delta` (`struct`): `@ability report, indexing` / `@domain index` / `@layer model_layer`
- `cqb_core::indexing::symbol::IndexRequest` (`enum`): `@ability report, indexing` / `@domain index` / `@layer model_layer`
- `cqb_core::indexing::symbol::IndexResponse` (`struct`): `@ability report, indexing` / `@domain index` / `@layer model_layer`
- `cqb_core::labels::TrLabel` (`trait`): `@ability model` / `@domain label` / `@layer model_layer`
- `cqb_core::labels::TrUserLabel` (`trait`): `@ability model` / `@domain label` / `@layer model_layer`
- `cqb_core::labels::MetaLabel` (`enum`): `@ability model` / `@domain label` / `@layer model_layer`
- `cqb_core::labels::RoleLabel` (`enum`): `@ability model` / `@domain label` / `@layer model_layer`
- `cqb_core::labels::ArchLabel` (`enum`): `@ability model` / `@domain label` / `@layer model_layer`
- `cqb_core::wire_enum::TrWireName` (`trait`): `@ability model` / `@domain protocol` / `@layer model_layer`
- `cqb_core::wire_enum::WireStringEncoder_` (`struct`): `@ability model` / `@domain protocol` / `@layer model_layer`
- `cqb_core::wire_enum::WireStringDecoder_` (`struct`): `@ability model` / `@domain protocol` / `@layer model_layer`

### `cqb_query`

- `cqb_query::adapter::Adapter_` (`struct`): `@ability search` / `@domain query` / `@layer query_layer`
- `cqb_query::error::QueryError` (`struct`): `@ability search` / `@domain diagnostic` / `@layer query_layer`
- `cqb_query::schema::FieldSpec` (`struct`): `@ability search` / `@domain query` / `@layer query_layer`

### `cqb_rs_scan`

- `cqb_rs_scan::comments::adapter::DocKind` (`enum`): `@ability analyze` / `@domain document` / `@layer semantic_layer`
- `cqb_rs_scan::comments::adapter::RawDoc` (`struct`): `@ability analyze` / `@domain document` / `@layer semantic_layer`
- `cqb_rs_scan::comments::adapter::DocSink` (`struct`): `@ability analyze` / `@domain document` / `@layer semantic_layer`
- `cqb_rs_scan::comments::tags::TagError` (`struct`): `@ability analyze` / `@domain diagnostic` / `@layer semantic_layer`
- `cqb_rs_scan::comments::tags::ParsedTag` (`type_alias`): `@ability analyze` / `@domain tag` / `@layer semantic_layer`
- `cqb_rs_scan::comments::tags::ParsedTags` (`type_alias`): `@ability analyze` / `@domain tag` / `@layer semantic_layer`
- `cqb_rs_scan::error::ScanError` (`enum`): `@ability scan` / `@domain diagnostic` / `@layer acquisition_layer`
- `cqb_rs_scan::incremental::GitInfo` (`struct`): `@ability report` / `@domain git` / `@layer reporting_layer`
- `cqb_rs_scan::incremental::CheckRun` (`struct`): `@ability report` / `@domain cargo` / `@layer reporting_layer`
- `cqb_rs_scan::incremental::CargoLine_` (`struct`): `@ability report` / `@domain cargo` / `@layer reporting_layer`
- `cqb_rs_scan::incremental::CompilerMessage_` (`struct`): `@ability report` / `@domain cargo` / `@layer reporting_layer`
- `cqb_rs_scan::incremental::MessageSpan_` (`struct`): `@ability report` / `@domain cargo` / `@layer reporting_layer`
- `cqb_rs_scan::ScanAlloc` (`type_alias`): `@ability scan` / `@domain allocator` / `@layer acquisition_layer`
- `cqb_rs_scan::Args` (`struct`): `@ability report` / `@domain command` / `@layer reporting_layer`
- `cqb_rs_scan::model::Tag` (`struct`): `@ability analyze` / `@domain tag` / `@layer semantic_layer`
- `cqb_rs_scan::model::DocBlock` (`struct`): `@ability analyze` / `@domain document` / `@layer semantic_layer`
- `cqb_rs_scan::model::DeclTarget` (`struct`): `@ability analyze` / `@domain symbol` / `@layer semantic_layer`
- `cqb_rs_scan::model::OutlineItem` (`struct`): `@ability analyze` / `@domain symbol` / `@layer semantic_layer`
- `cqb_rs_scan::model::LabelHit` (`struct`): `@ability analyze` / `@domain tag` / `@layer semantic_layer`
- `cqb_rs_scan::model::FileFingerprint` (`struct`): `@ability scan` / `@domain file` / `@layer acquisition_layer`
- `cqb_rs_scan::model::DiagnosticKind` (`enum`): `@ability analyze` / `@domain diagnostic` / `@layer semantic_layer`
- `cqb_rs_scan::model::ScanDiagnostic` (`struct`): `@ability analyze` / `@domain diagnostic` / `@layer semantic_layer`
- `cqb_rs_scan::model::FileOutline` (`struct`): `@ability analyze` / `@domain file` / `@layer semantic_layer`
- `cqb_rs_scan::model::ScanDelta` (`struct`): `@ability scan` / `@domain file` / `@layer acquisition_layer`
- `cqb_rs_scan::model::FileUpdate` (`enum`): `@ability scan` / `@domain file` / `@layer acquisition_layer`
- `cqb_rs_scan::project::Scanner` (`struct`): `@ability scan` / `@domain project` / `@layer acquisition_layer`
- `cqb_rs_scan::scope::CargoManifest_` (`struct`): `@ability scan` / `@domain project` / `@layer acquisition_layer`
- `cqb_rs_scan::scope::Workspace_` (`struct`): `@ability scan` / `@domain project` / `@layer acquisition_layer`
- `cqb_rs_scan::scope::ResolvedScope_` (`struct`): `@ability scan` / `@domain project` / `@layer acquisition_layer`
- `cqb_rs_scan::span::TextRange` (`struct`): `@ability scan` / `@domain source` / `@layer acquisition_layer`
- `cqb_rs_scan::span::SourcePos` (`struct`): `@ability scan` / `@domain source` / `@layer acquisition_layer`
- `cqb_rs_scan::span::SourcePath` (`struct`): `@ability scan` / `@domain source` / `@layer acquisition_layer`
- `cqb_rs_scan::span::SourceSpan` (`struct`): `@ability scan` / `@domain source` / `@layer acquisition_layer`
- `cqb_rs_scan::span::LineIndex` (`struct`): `@ability scan` / `@domain source` / `@layer acquisition_layer`
- `cqb_rs_scan::syntax::full::FileContext` (`struct`): `@ability analyze` / `@domain syntax` / `@layer semantic_layer`
- `cqb_rs_scan::syntax::full::FullParse` (`struct`): `@ability analyze` / `@domain syntax` / `@layer semantic_layer`
- `cqb_rs_scan::syntax::full::TypeCollector_` (`struct`): `@ability analyze` / `@domain symbol` / `@layer semantic_layer`
- `cqb_rs_scan::syntax::full::CallCollector_` (`struct`): `@ability analyze` / `@domain relation` / `@layer semantic_layer`
- `cqb_rs_scan::syntax::full::Builder_` (`struct`): `@ability analyze` / `@domain symbol` / `@layer semantic_layer`
- `cqb_rs_scan::syntax::quick::SyntaxItem` (`struct`): `@ability scan` / `@domain syntax` / `@layer acquisition_layer`
- `cqb_rs_scan::syntax::quick::SyntaxFile` (`struct`): `@ability scan` / `@domain syntax` / `@layer acquisition_layer`
- `cqb_rs_scan::syntax::quick::Parsed` (`struct`): `@ability scan` / `@domain syntax` / `@layer acquisition_layer`
- `cqb_rs_scan::syntax::quick::Ctx` (`struct`): `@ability scan` / `@domain syntax` / `@layer acquisition_layer`
- `cqb_rs_scan::syntax::quick::ScopeResult` (`struct`): `@ability scan` / `@domain syntax` / `@layer acquisition_layer`
- `cqb_rs_scan::syntax::token::CommentKind` (`enum`): `@ability scan` / `@domain comment` / `@layer acquisition_layer`
- `cqb_rs_scan::syntax::token::CommentToken` (`struct`): `@ability scan` / `@domain comment` / `@layer acquisition_layer`

### `cqb_svr`

- `cqb_svr::AppState_` (`struct`): `@ability serve` / `@domain service` / `@layer service_layer`

## 七、待用户审阅的问题

1. **径向分层图**：中心共享 `model_layer`、同心环阶段、右半 A / 左半 B 分支、浅色复用层段
   和悬浮/勾选交互是否比二维矩阵更务实、更易读？是否还需要调整布局或补充信息？
2. **layer 名称与问题定义**：8 个 layer 名称（`model_layer`、`acquisition_layer`、
   `semantic_layer`、`reporting_layer`、`persistence_layer`、`query_layer`、
   `service_layer`、`client_layer`）是否能清楚表达各自解决的问题？是否需要改名、拆分
   （例如 acquisition 拆成 source/syntax；semantic 合并解析）或合并？
3. **分支与层级**：扫描分支 A（acquisition → semantic → reporting）与索引/查询分支 B
   （persistence → query → service/client）并列的划分是否准确？`query_layer` 跨
   `cqb_query` + `cidb` 是否可接受？
4. **运行时交互**：`cqb_svr` 启动 `rs_scan`、`rs_scan` 上报 `/index`、CLI 访问 UDS
   HTTP 不再作为层依赖，而是单列运行时交互；是否还有其它运行时关系需要列出？
5. **domain / ability**：20 个 domain、ability `indexing` 命名是否保持；是否需要调整？
6. **其它待决项**：`model`、`serve` ability 是否保留？15 个历史类型 role 是否统一补
   `role::define`？测试辅助类型/关联类型项是否纳入建模？9 个函数保留的旧
   `@role::operate` 是否在第三步一并重判？

## 八、第三步预留（等待词表确认后）

第三步将用 cqb_svr 查询类型引用/使用关系（`references` / `referenced-by` / `type_ref` /
`uses` / `calls` 等）导出函数清单，把结果与判断写入本文件，再根据类型标签传播
ability/domain/layer，并按函数意图标注 `role::operate` / `role::integrate`（可两者都有）。
**当前不执行第三步。**

## 九、2026-12-26 词表修订（定稿于 #3）

- 新增 `analysis_layer`（问题阶段：消费索引事实生成架构分析/报告；编译依赖
  `model_layer`，运行时通过服务接口取数）；`cqb_graph` 的生产类型使用
  `analysis_layer` + ability `analyze`。
- `query_layer` 修订为只包含 `cqb_query` 等查询前端；`cidb` 内的 SQL/查询实现与辅助
  （`Params_`、`DepsNode_`、`DepsEdge_`）归入 `persistence_layer`，保持
  persistence → model 的单向依赖。
- `Scanner` 改标 `semantic_layer`/`analyze`；`ScanDiagnostic`/`DiagnosticKind` 改标
  `acquisition_layer`/`scan`；消除 acquisition ↔ semantic 双向层依赖。
- 新增 `analysis` domain 承载 cqb_graph 的分析配置/契约/报告编排；cqb_graph 的
  `TypeNode_` 归 `symbol`、`EdgeData_` 归 `relation`、`Client_`/`Result_` 归 `query`。
- 单类型 domain `allocator`、`git` 暂保留；`diagnostic` 作为横切主题保留；`source/file/
  document/comment/tag/syntax` 与 `query/index/history/service` 保留细分子域，机器聚类
  另由 `cluster_id` 表达。
- 完整证据与待复核项见 `2026-12-26-0255-self-architecture-review.md` 与 Issue #3。
