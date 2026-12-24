# cqb_svr

面向 coding agent 的代码搜索后台服务，通过 Unix domain socket 提供 HTTP/JSON 接口。

## 启动与 socket 位置

先在项目根目录构建整个 workspace（生成与 `cqb_svr` 同目录的 `rs_scan` 可执行文件），
再启动：

```bash
cargo build --workspace
./target/debug/cqb_svr
```

服务会向上查找包含 `.git` 的目录，创建 `.cqb/` 并把 socket 绑定到：

```text
<项目根>/.cqb/cqb_svr.http.uds
```

启动后会自动拉起同目录（或 PATH 中）的 `rs_scan` 子进程，使用项目根目录的
`Cargo.toml` 作为初始扫描范围；`rs_scan` 会把扫描结果通过同一个 socket 以
`POST /index` 提交回来。可用 `--rs-scan <path>` 指定 `rs_scan` 可执行文件。

索引全部保存在内存中，进程退出即消失；不主动监听文件变化，等待 `rs_scan` 主动推送
更新。`cqb_svr` 重启后需要重新收到 `rs_scan` 的全量索引（当前版本不做断线重连）。

## HTTP 接口

所有请求/响应体都是 JSON（编码由 `json_denco` 完成，类型定义在
`cqb_core::indexing`）。

- `POST /query`
  ```bash
  curl --unix-socket .cqb/cqb_svr.http.uds -sS \
    -X POST http://localhost/query \
    -H 'Content-Type: application/json' \
    -d '{"query":"domain label"}'
  ```
  返回命中的代码声明位置（文件、种类、名称、语法路径、行列/字节范围与标签），不返回
  源码原文。
- `POST /index`：接收 `IndexUpdate`（`Upsert` / `Remove` / `RemoveFile` 操作），由
  `rs_scan` 或测试脚本提交。
- `GET /health`：返回当前索引的声明数量。

### 查询语法

按 Google 风格裁剪到关键字与布尔组合：

- 空白连接多个关键字 → 隐式 AND；
- `OR`（大写）→ 或；
- `-term` 或 `NOT term` → 非；
- 括号 `(...)` 分组；同时接受大写 `AND`；
- 关键字匹配标签的元标签名或用户标签名：例如 `@role::[define, operate]` 贡献
  `role`、`define`、`operate`；`@domain document, comment` 贡献 `domain`、`document`、
  `comment`。布尔优先级：`NOT` > `AND` > `OR`。

## 测试方法

`crates/cqb_svr/tests/curl_uds.rs` 是使用真实 `curl` 通过 UDS 的集成测试，覆盖
`POST /index`、`POST /query` 的 AND/OR/NOT/括号、400 错误、`Expect: 100-continue`
与 `GET /health`：

```bash
cargo test -p cqb_svr
```

手动复现时，在项目根目录启动 `cqb_svr` 后执行上面的 curl 命令即可；`curl` 默认的
HTTP/1.1 keep-alive、chunked 与 `Expect: 100-continue` 请求由底层的
axum/cyper-axum 正常处理。
