# 下一会话提示词

> 将下面代码块复制到新会话输入框使用。

```text
# 任务：按 CQB-rs 的 dev-notes 全面重写 rs_scan，并实现 cidb、cqb_svr 与查询工具

仓库：/home/lino/projects/me.noli/old-cantare/CQB-rs
当前为 SHA-256 Git 仓库，分支 main，remote `github` 已配置；不要擅自推送。
先读并遵守父目录的 ../AGENTS.md 和本仓库 AGENTS.md；修改前先 `git status`。

## 必读
先读取 dev-notes/ 下当前全部文档，包括：
- dev-notes/2026-12-25-1817-overview.md
- dev-notes/2026-12-25-1817-rs-scan.md
- dev-notes/2026-12-25-1817-cidb.md
- dev-notes/2026-12-25-1817-cqb-svr.md
- dev-notes/2026-12-25-1831-query-cli-design.md

## 必须跟进的 issue
- 开工前运行 `gh issue list --state open` 核对；当前已知没有必须关闭的 issue。
- 按 AGENTS.md：设计定稿和公开 API/接口/配置变更必须先走 GitHub issue 讨论；dev-notes 仍是草案时，不要擅自把待定项当作已确认契约。

## 本期目标
以全部 dev-notes 为准完成实现，不停留在设计阶段：rs_scan 初始化/增量扫描、独立语法解析层、符号/关系与变化追踪；cidb 的 Turso FTS5 当前与历史存储及类型化查询 API；cqb_svr 经 cidb 提供搜索与索引接入（不直接接触 Turso/表/SQL）；新增查询小工具与 GitHub/Lucene 风格查询语法（解析器与适配方案见 query-cli dev-note）。保留各 dev-note 列出的现有可保留资产。

## 纪律与验收
- 遵守 AGENTS.md：异步入口使用 compio/abs_cancel 约定；保持 allocator 风格；测试函数写中英双语 `///` 文档；带 `@` 的 Rust doc comment 未经讨论不得修改；不擅自全仓 cargo fmt。
- 使用现成依赖前核对许可证与维护状态，按 dev-notes 记录的选型执行。
- 分阶段提交，每个提交只做一件事；完成后通过 `cargo test --workspace`、`cargo clippy --workspace --all-targets`、`format_use_imports.py --check`，并更新相关 README/dev-notes。
- 不推送远端；最终报告实现内容、测试结果、未决风险与后续步骤。
```
