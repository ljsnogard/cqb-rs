# cqb_navi 搜索语法帮助与本地校验（2026-12-26 23:20）

> 分支：`feat/cqb-navi`。设计定稿与验收标准以 GitHub Issue #10 为准；本文只做 issue
> 索引、实现记录、验证结果与稳定结论摘要。

## Issue 索引

- **#10**：cqb_navi 搜索页展示完整 cqb_query 语法、示例与本地校验
  - 状态：实现完成，待用户验收
  - 链接：https://github.com/ljsnogard/cqb-rs/issues/10
  - 相关：#9（搜索标签页布局）、#7（GUI 搜索初始需求）

## 实现记录

- `cqb_navi` 的 `gui` feature 增加可选依赖 `cqb_query`；搜索页直接复用 `cqb_query::fields()`
  的字段、取值与示例，保证展示内容与 `cqb_svr`/`cqb` 使用的解析器同步。
- 搜索标签新增 `help_` 状态，默认显示帮助；查询为空时始终显示帮助，避免刚打开时空白。
  查询非空时搜索框右侧提供“语法帮助/返回结果”切换；执行查询后帮助自动收起。
- 帮助页包含：
  - 基础语法（AND/OR/NOT、括号、引号、`*` 前缀、`field:value`）；
  - 可点击示例（kind/name/tag/references/referenced-by/calls/called-by/depends+resolution、
    rev），点击后填入并立即搜索；
  - 从 `cqb_query::fields()` 生成的全部字段说明、取值与示例；
  - 说明 `refs`/`uses`/`calls` 分别对应 `referenced-by`/`references`/`called-by`。
- 提交前用 `cqb_query::parse_query` 做本地校验；非法查询直接在搜索标签内显示错误，不发往
  `/query`。实际查询仍把原始表达式提交给 `/query`，由服务端用同一解析器处理。
- 搜索空结果/运行中状态显示“没有匹配结果”/“搜索中…”，不再出现无内容空白区域。
- 文档同步：根 README、`cqb_navi/README.md`；新增无窗口 GUI 测试覆盖帮助展示、字段、示例
  点击执行、帮助切换与本地非法查询错误。

## 关键设计结论

- GUI 不复制查询语法规则，只通过 `cqb_query` 展示 schema 并校验；服务端仍是最终执行者。
- 搜索输入仍是一行表达式，支持 `cqb_query` 的全部查询字段；`history`/`deps` 是 `cqb`
  的独立子命令与 `/history`、`/deps` 接口，本轮不新增专用结果视图（已在 Issue #10 明确）。
- 帮助默认仅在空查询时强制显示；查询后用户可主动查看，执行查询会收起。

## 已知限制与后续

- 搜索页暂不提供 `history`/`deps` 专用模式和 `/deps` 参数面板；`cqb` CLI 仍支持。
- 不提供 `--json-query` / 版本下拉；版本可用表达式中的 `rev:<commit|vN>` 指定。
- 帮助字段列表较长，位于可滚动区域；尚未做分组折叠或搜索字段过滤。
- 真实图形窗口人工验收尚未执行，目前由无窗口 GUI 测试覆盖。

## 验证

- `cargo test --workspace`：全部通过。
- `cargo test -p cqb_navi --features gui`：45 个单元/GUI 测试 + 2 个 CLI 测试通过。
- `cargo clippy --workspace --all-targets`、`cargo clippy -p cqb_navi --features gui
  --all-targets`：通过（仅既有 workspace manifest license 警告）。
- `python3 ../format_use_imports.py --check .`：通过。
