# 下一会话提示词

> 将下面代码块复制到新会话输入框使用。

```text
# 任务：实现 CQB-rs 语义类型关系与依赖查询（Issue #1）

仓库：/home/lino/projects/me.noli/old-cantare/CQB-rs
当前分支：dev/v0.1.0；remote `github` 已配置；不要擅自推送远端。
先读并遵守父目录的 ../AGENTS.md 和本仓库 AGENTS.md；修改前先 `git status`。

## 必读
- GitHub issue #1：`gh issue view 1`（唯一事实来源；步骤、语义与验收标准都在其中）
- dev-notes/2026-12-26-0100-semantic-relations-issue.md
- dev-notes/2026-12-25-1950-software-engineering-modeling.md
- dev-notes/2026-12-25-2340-type-graph-crate.md
- 代码与 README：rs_scan、cqb_core、cidb、cqb_query、cqb_svr、cqb、cqb_graph

## 必须跟进/关闭的 issue
- #1：语义类型关系与依赖查询。按 issue 中的 Phase 0–5 顺序执行，每个 Phase 的验收全部通过后再进入下一个 Phase；将测试证据和结果回填 issue。
- 开工前运行 `gh issue list --state open` 核对是否有新增关联/阻塞 issue；按 AGENTS.md，公开 API/协议语义如有未决分歧先在 issue 中记录并等待确认。

## 执行与验收要求
- issue #1 中的关系语义、目标模型、外部 crate 规则、查询协议和逐阶段验收标准是唯一依据；不要根据本提示词重新发明语义。
- 本 issue 已完成可执行分解：Phase 0（修复本地解析）、Phase 1（显式语义关系/外部 crate 归一化）、Phase 2（直接查询字段）、Phase 3（任意度数依赖接口）、Phase 4（DSM/SCC/契约与解析器评估）、Phase 5（收尾与验证）；以 issue 正文为准。
- 小步提交，一个提交只做一件事；不推送；不擅自全仓 cargo fmt；测试函数保持中英双语文档注释；带 `@` 的 Rust doc comment 未经讨论不得修改。
- 最终报告每阶段完成情况、测试/检查命令结果（`cargo test --workspace`、`cargo clippy --workspace --all-targets`、`python3 ../format_use_imports.py --check .` 及 issue 指定查询/接口验证）以及未决风险。
```
