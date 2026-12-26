# cqb_navi

`cqb_navi` 是 `cqb_graph` 的后继：默认保持兼容的无头类型图/架构分析 CLI，并在 Cargo
feature `gui` 下提供 nsh 图形界面（工作区浏览、代码搜索、只读文档与 SVG 查看）。
`cqb_graph` 在验收切换前冻结保留；无头模式参数、默认输出与退出码沿用原 CLI，完整
参数说明见 [cqb_graph README](../cqb_graph/README.md)。

## 构建与运行

无头（默认，不启用 GUI feature）：

```bash
cargo build -p cqb_navi
./target/debug/cqb_navi --socket .cqb/cqb_svr.http.uds --output type-graph.svg
```

CLI 集成测试检查 `--help` 列出全部 12 个无头选项，以及非法参数以非零退出码失败。在小型
工作区对 `cqb_graph` 与 `cqb_navi` 使用相同参数（覆盖 architecture/radial、color-by、
cluster scc/component、`--rev`、`--no-svg` 与 `--format both`）生成的 SVG/JSON/SARIF
文件做过字节比较，结果一致且退出码相同。

GUI（Linux；需要 GTK 4.14+ 与 WebKitGTK 6.0；nsh 锁定为 0.11.0）：

```bash
cargo run -p cqb_navi --features gui -- --gui [DIR]
```

- `DIR` 省略时打开最近一次仍然存在的工作区；没有有效历史时显示最近工作区列表。
- GUI 只接受 `--gui [DIR]`，不能与 CLI-only 选项混用。
- 未启用 `gui` feature 时传入 `--gui` 会明确报错。
- 关闭 `gui` feature 的构建不引入 nsh/GTK。`tokio` 在本次改动之前已由
  `cqb_http`/hyper 依赖链带入，与 `gui` feature 无关。
- 无窗口 GUI 测试使用 Linux-only 开发依赖 nsh-testing / nsh-engine，不进入默认构建。

## GUI 行为

- **应用菜单**：顶部左上角的菜单按钮默认隐藏 `File`、`Edit`、`View`、`Help`，点击后展开。
  `File` 收纳 `Open Folder…`、`Recent Workspaces`（切换侧栏最近历史列表）与 `Quit`；
  `Edit` 对当前只读代码/文本查看器提供 `Copy`、`Select All`（撤销、重做、剪切、粘贴在
  只读查看器中禁用）；`View` 提供 WebKit 兼容模式开关；`Help` 显示关于对话框。顶部栏
  显示当前工作区名称。
- **工作区**：根为 `.cqb` 的父目录，传入 `.cqb` 本身或其父目录都可打开。访问历史记录
  MRU，支持切换、移除与清空；无参数启动时优先打开上次有效工作区。
- **用户数据**：历史与设置保存在用户级数据目录（Linux 通常为
  `~/.local/share/cqb_navi/`，尊重 `XDG_DATA_HOME`）：`workspaces.json`、`settings.json`。
- **服务生命周期**：打开工作区时若 `cqb_svr` 未运行，提示并可在确认后由 `cqb_navi`
  托管启动；托管服务以 `--no-initial-scan` 启动，已有服务只连接不终止。退出应用时结束
  本进程启动的 `cqb_svr` 与 `rs_scan`；切换工作区时保留已托管服务直到退出。
- **索引**：没有 `.cqb` 但存在 `Cargo.toml` 时提示建立索引。初始索引、增量索引与全量
  索引都由 `cqb_navi` 启动 `rs_scan --once` 并跟踪；增量以 `/health` 返回的当前版本
  commit 为 base，缺失时退化为全量。侧栏显示服务状态、版本与 commit，并提供“增量索引”
  “全量索引”按钮。
- **搜索**：搜索框把查询提交到 `cqb_svr /query`（上限 100 条），展示符号与关系结果；
  点击结果打开对应文件并跳到符号源位置。不索引源码正文，不提供历史 revision 选择。
- **文件树**：基于 nsh 官方 `Tree` 组件，行内容通过其 `render_item` 按深度缩进并按目录
  展开状态旋转箭头，带悬停、选中与键盘焦点样式；遵循 `.gitignore`、隐藏 `.git`/`.cqb`、
  按需加载子目录，单击文件打开。
- **查看器**：右侧多标签、单文档、不支持分屏；`.rs` 用 nsh Editor 只读高亮，其他 UTF-8
  文本以纯文本只读显示，二进制显示说明而不预览，SVG 在 WebView 中渲染。
- **SVG 视口**：SVG 源码内联到 WebView 内的通用 HTML 视口页，保留 hover、点击、SVG
  脚本与工作区内相对资源；Ctrl+滚轮缩放，中键拖动平移，Ctrl+0 复位。XML 声明与
  DOCTYPE 不会带入视口页；`<script>`/`<style>` 的 CDATA 包装会去掉。
- **WebKit 兼容模式**：默认保持 WebKit 沙箱；侧栏开关默认关闭、持久化，修改后需重启
  `cqb_navi` 生效。开启时在创建 WebView 前设置
  `WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1`（当前环境 WebKitGTK 6.0 的已验证规避）。

本阶段不包含编辑、LSP、终端、Git 集成、分屏或 CQB 图形节点点击跳源码；标签页和滚动位置
不跨重启/工作区切换保存。`nsh run`/`nsh package` 与发行打包尚未纳入本轮。

## 测试

```bash
cargo test -p cqb_navi
cargo test -p cqb_navi --features gui
cargo test -p cqb_svr
python3 ../format_use_imports.py --check .
```

`--features gui` 下的 `gui::window_tests_` 用 nsh-testing 无窗口引擎驱动真实 App，覆盖
顶部主菜单与 File 入口、从 File 菜单打开历史并切换工作区、嵌套文件树缩进与懒加载、
Edit 菜单的 Select All / Copy、空历史启动以及 WebKit 兼容模式持久化。Linux 人工验证
覆盖服务托管与退出清理、初始/增量/全量索引、搜索符号与关系跳转、文件树、多标签查看
以及 SVG 渲染/交互/缩放/平移。设计定稿与待办事项见
[Issue #7](https://github.com/ljsnogard/cqb-rs/issues/7)。
