# cqb_navi 菜单栏悬停展开与点击外部收起（2026-12-27 00:20）

> 分支：`feat/cqb-navi`。问题与验收以 GitHub Issue #12 为准；本文只做 issue 索引、
> 实现记录与验证摘要。

## Issue 索引

- **#12**：cqb_navi 菜单栏悬停展开与点击外部收起
  - 状态：实现完成，待用户验收
  - 链接：https://github.com/ljsnogard/cqb-rs/issues/12
  - 相关：#9（水平菜单栏与标签页）

## 实现记录

- 新增 `MenuId_` 与受控 `menu_open_` 状态；`File`/`Edit`/`View`/`Help` 四个顶级
  `menu()` 通过 `open`/`on_open_change` 同步开关。
- 一级菜单触发器增加 `on_mouse_enter`：菜单栏展开后悬停即打开；悬停另一个一级菜单时
  `menu_open_` 切换到新的菜单，旧下拉自动关闭。仍保留点击打开/关闭行为。
- 二级子菜单不改变，继续使用 nsh `Submenu` 的悬停展开语义。
- 菜单项被选中（`OpenChangeReason::Select`）后收起菜单栏；`menu_bar_visible_` 与
  `menu_open_` 同时清空。
- 菜单栏展开时在顶栏下方放置透明可点击遮罩（`id:menu-backdrop`），覆盖内容区；点击遮罩
  收起菜单栏。工作区名称和顶栏“搜索/词汇表/侧栏”快捷按钮也会先收起菜单栏；点击菜单栏
  空白之外不改变状态。仅移动指针（没有点击）不会收起。
- 顶部栏增加 `relative()` 定位以承载遮罩；新增无窗口桌面鼠标测试（`Os::Linux`
  环境）覆盖悬停 File→View 切换、移开不关、点击遮罩/工作区名称收起、再点汉堡按钮收起。

## 关键结论

- 悬停逻辑放在应用自己的触发器事件里，不依赖 nsh `MenuBar` 的全局应用菜单；因此可保留
  现有自定义菜单项动作。
- 点击外部使用内容区遮罩而不是 `MenuEvent::PressOutside` 统一处理，避免把点击其他一级
  菜单/汉堡按钮误判为“离开菜单栏”。
- 菜单栏展开时内容区暂时被遮罩阻挡，首次点击用于收起菜单；选择菜单项后菜单栏自动收起，
  不会持续挡住内容。

## 已知限制

- 菜单栏展开时，一级菜单下拉之外的顶栏空白极窄区域点击不会收起；主要交互区域（内容区、
  工作区名称、快捷按钮、汉堡按钮、一级菜单）均已覆盖。
- 本轮未新增二级子菜单；若后续增加，nsh `Submenu` 已具备悬停展开行为。
- 真实图形窗口人工验收尚未执行，目前由无窗口桌面鼠标测试覆盖。

## 验证

- `cargo test --workspace`：通过。
- `cargo test -p cqb_navi --features gui`：46 个单元/GUI 测试 + 2 个 CLI 测试通过。
- `cargo clippy --workspace --all-targets`、`cargo clippy -p cqb_navi --features gui
  --all-targets`、`python3 ../format_use_imports.py --check .`：通过。
