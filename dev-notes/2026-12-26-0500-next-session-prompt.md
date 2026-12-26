# 下一会话提示词

> 将下面代码块复制到新会话输入框使用。

```text
# 任务：CQB-rs 新建共享 HTTP/UDS crate，收敛客户端/服务端辅助并继续 rustqual 结构优化

仓库：/home/lino/projects/me.noli/old-cantare/CQB-rs
分支：refactor/code-qual
当前 HEAD：8b75bb9（工作区干净；不要推送远端）
先读并遵守父目录 ../AGENTS.md 和 CQB-rs/AGENTS.md；修改前先 `git status`。

## 必读
- dev-notes/2026-12-26-0423-rustqual-refactor.md
- dev-notes/2026-12-26-0500-rustqual-status.md（当前 rustqual 未完成目标与已确认事项）
- crates/cqb_*/README.md、rs_scan/README.md 中与 HTTP/UDS/异步取消有关的说明
- AGENTS.md 的公开 API、allocator、异步取消、测试双语注释、import 规范

## 必须跟进的 issue
- https://github.com/ljsnogard/denco.rs/issues/27（json_denco 动态 JSON/serde_json::Value 缺口；已开，不要重复）
- 开工前运行 `gh issue list --state open` 检查 cqb-rs 是否有共享 crate/allocator 的 issue。
  新建共享 crate、公开导出、公共 API 变化必须先按 AGENTS 开 issue 定稿（现象/证据 → 影响 →
  候选方案 → 验收标准），不要在未定稿前擅自改公开 API。
- 不要重复发明 HTTP 解析：使用 hyper 处理 HTTP/1，cyper-core 提供 compio 适配。

## 已确认的设计（来自用户）
1. 独立共享 crate（暂定名 cqb_http，最终名称/模块导出以 cqb-rs issue 定稿）：
   - 用 hyper + cyper-core 薄封装；已验证 hyper legacy client + 薄 UDS connector
     （compio UnixStream + cyper_core::HyperStream + CompioExecutor）可编译并通过 UDS
     发送 HTTP/1.1 POST；HTTP 编解码/头解析交给 hyper，不再手写 header/Content-Length/
     parse_response 设施。
   - 尽可能集中所有 UDS + HTTP 客户端和服务端相关实现：JSON 编解码、UDS 客户端、
     服务端响应/查询参数等通用 HTTP 辅助、UDS 路径/仓库根查找；业务和 cidb 相关逻辑
     （如 db_error_response_、blocking_db_、分析任务业务）可留在原 crate。
   - 所有客户端改为 compio 异步，**不保留同步传输**；cqb_graph 的同步
     std::os::unix::net::UnixStream 客户端与手写响应解析要迁走。
   - 遵守 abs_cancel：公开异步入口使用 `gen_may_cancel_future` 生成 `{Op}Async`，
     调用者 `.await` 或 `.may_cancel_with(token).await`；取消错误映射本地 Cancelled。
     注意：实测 compio CancelToken::with_cancel 不会中断 hyper 在途请求；按 rs_scan
     现有的 `abs_cancel::ok_or::XtOkOr` 上层竞速模式实现并记录该限制，若要求底层取消
     需另行评估/上游支持。
   - 版本：工作区 compio 0.19.2、cyper-axum 0.9.0、hyper 1.13.x、hyper-util 0.1.22；
     cyper 0.10 beta 需要 compio 0.20，本轮不升级 compio。
2. serde_json / json_denco：
   - 接受共存；cqb_graph 保留 serde_json；协议消息继续用 json_denco；
   - 不要重复开 denco issue；cqb_svr 动态 params/contract 可保留 serde_json 边界，
     固定 job 状态后续可类型化为 A 泛型结构 + json_denco。
3. allocator 改造先只做 cqb_svr：
   - JobState_/JobTask_/AnalysisJobs_/AnalysisJobsInner_/AppState_/ServerArgs_ 及 handler、
     query_params、响应缓冲改 A 泛型；main 选择 BumpListAlloc（页策略/free-list 需确认）；
   - cqb_svr 自有类型之外的 cidb 公共 API/Turso 行值、axum/hyper Response/Bytes、
     mpsc 内部节点、std::thread、动态 serde_json::Value 仍是 Global 边界，需在文档和
     验收中明确；不要顺手扩散到其它 crate 的 allocator 改造。
   - 任务表长期保留问题（已完成任务是否清理）需与 allocator 改造一起确认。

## 本轮目标（建议顺序）
1. 按 AGENTS 开/确认 cqb-rs issue，确定共享 crate 名称、模块导出、是否 feature 化 server
   部分与公开 API 边界。
2. 新建共享 crate 并加入 workspace；先实现 `wire`（集中 encode_json_/decode_json_），
   迁移 cqb、cqb_graph、cqb_svr、rs_scan 的 4 份 JSON 编解码。
3. 实现基于 hyper + cyper-core 的 compio 异步 UDS 客户端（含 abs_cancel 公开入口与测试），
   迁移 cqb、cqb_graph、rs_scan 的 HTTP 解析/客户端/仓库根查找；删除手写 HTTP 解析和
   cqb_graph 同步 std UnixStream 传输；cqb_graph 入口改为 compio 异步运行时。
4. 将 cqb_svr 可通用的服务端 HTTP 辅助（json_response_、error_response_、query_params_
   等）迁入共享 crate；保留 cidb 业务辅助在原处；确保路由/状态码/响应内容不变。
5. 按 issue 定稿结果推进 cqb_svr allocator 泛型化（若本轮时间不足，至少完成共享 crate
   与客户端/服务端迁移，并更新 dev-notes 留下下一阶段范围）。
6. 更新 README/dev-notes，重新运行 rustqual 并记录指标与剩余目标（rs_scan 拆分、
   cqb_graph 长函数、cqb_core/cqb_query 模块、TQ_UNTESTED、公共 API 死代码等）。

## 纪律与验收
- 小步提交，一个提交只做一件事；提交信息写明对应的 rustqual 建议和提交目的。
- 不修改带 `@` 的 Rust doc comment，除非先讨论；测试函数用中英双语 `///` 文档注释；
  异步测试优先 `#[compio::test]`，不要用 block_on 模拟。
- 遵守 import 规范（`python3 ../format_use_imports.py --check .`）；不要擅自全仓 cargo fmt。
- 不提交构建产物、临时产物、密钥或与环境相关的本地路径。
- 验收前运行并报告：
  - `cargo test --workspace`
  - `cargo clippy --workspace --all-targets`
  - `python3 ../format_use_imports.py --check .`
- 不推送远端；最终报告完成项、测试结果、未决风险与下一阶段目标。
```
