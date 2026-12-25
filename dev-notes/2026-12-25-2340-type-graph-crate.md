# 类型关系图 crate（cqb_graph）与客观关系数据缺口

> 2026-12-26 更新：声明架构单图布局（layer 环 × ability 扇区 × domain 着色）定稿于 Issue #5；
> 默认 `--layout architecture`，`--layout radial` 保留旧径向事实图。

## 产物

- crate：`crates/cqb_graph`（二进制 `cqb_graph`）
- 示例 SVG：`docs/type-graph.svg`（单张声明架构图：按 layer 分环、ability 分扇区、
  domain 着色；旧的三份 kind/layer/domain 着色 SVG 已于 2026-12-26 由单图取代）
- 使用：

```bash
# 先启动 cqb_svr（默认连接仓库根 .cqb/cqb_svr.http.uds）
cargo run -p cqb_graph -- --output docs/type-graph.svg
# 旧版径向事实图仍可用 --layout radial 生成
cargo run -p cqb_graph -- --output /tmp/type-graph-radial.svg --layout radial --color-by domain
```

## 图的语义

- 节点：cidb 中的类型符号（`struct` / `enum` / `union` / `trait` / `type_alias`），
  当前索引共 **134 个**（包含测试辅助类型与关联类型项；它们通常无 layer/domain 标签）。
- 边：从 `references`（Uses/Calls/TypeRef）与 `implemented-by`/`implements`（Impl）获取的
  关系，按颜色区分：
  - Calls 红、TypeRef 蓝、Uses 绿、Impl 紫。
- 函数/impl 等符号通过“所属类型”投影到类型级边：
  先找最长类型全路径前缀（如 `IndexDb::search` → `IndexDb`），再以唯一类型名做 fallback
  （处理 impl 所在模块与类型定义模块不同的情况）；同一 `(源类型, 目标类型, 关系类型)`
  聚合为一条边，边的宽度随次数增加；节点/边 `<title>` 保留完整路径、标签与次数。
- 布局（2026-12-26 起默认）：**声明架构布局**，按 layer 深度分环、ability 分扇区、
  domain 着色，外部 crate 位于最外环；主 ability 由 domain 内类型/函数多数决定。
  旧版是**径向 BFS 树/森林布局**：每个连通分量选度数最高的类型为根，按 BFS 深度
  放同心环；多个分量时中心画一个只用于布局的 `ROOT`；无类型级边的类型放在外圈孤立环。
  BFS 树只决定节点位置，所有跨树边、跨分量边、自环仍绘制。

## 当前索引上的实测数据

索引：源码提交 `5b85715`，790 个符号、`/health` 报告 8973 条关系。

- 类型节点：134；边聚合后：**219 条**（对应 **652** 条关系命中）。
- 可查询关系抓取：7957 条；`/health` 与查询接口的差额约 1016 条，来自当前查询接口
  未暴露的关系类别/路径（例如 Contains/Depends 等）。
- 丢弃统计：
  - 未解析外部目标：2126 条；
  - 源符号无类型归属：5095 条（Function 4362、Module 723、Const 9、Impl 1）；
  - 目标符号无类型归属：84 条（Function 84）；
  - 自环关系命中：263 条。
- 结构：25 个连通分量、16 个孤立类型、最大 BFS 深度 6。
- 映射关系命中中：
  - layer 内部 445 / 跨 layer 164 / 无 layer 标签 43；
  - domain 内部 392 / 跨 domain 217 / 无 domain 标签 43。

## 技术难点与信息量缺口

1. **关系图不是树，radial tree/dendrogram 只能做布局骨架**
   - 类型引用/调用有环、多父节点、共享节点、自环和孤立点；BFS 树是人为选择的层级，
     不是数据中客观存在的父子关系。
   - 本工具保留所有跨树边（不同颜色），因此它不是纯 dendrogram；若强行画成纯树，
     必须删边或改变关系语义，会造成信息损失。
2. **函数不是边，而是符号；投影到类型有损**
   - 只有能映射到所属类型的函数关系才落到类型图；自由函数（4362 条源关系）、模块级
     use（723 条）、const/impl 源、未解析目标全部被跳过。
   - 这也解释了为什么 7957 条可查询关系最后只变成 219 条类型级边。
3. **查询接口不是全量关系枚举**
   - 需要按符号种类取符号，再按 crate 前缀查询 `references:<prefix>*` 与
     `implements:<prefix>*`，分页、去重；本项目一次运行约 1 分钟。
   - `/health` 8973 条关系中有约 1016 条不在当前查询字段覆盖之内；Contains/Depends
     等关系类型无法通过现有 QueryField 直接枚举。
4. **domain/layer 只能覆盖已有标签的类型**
   - 类型标签目前只覆盖 121 个建模类型；134 个类型图节点中测试/关联类型无标签；
     函数尚无 domain/layer 标签（第三步尚未执行），因此不能用这张图对函数级 domain
     做完整验证。
   - 从已映射的类型级关系看，layer 内部关系明显多于跨 layer，但 domain 的交叉比例
     也不低；考虑到上面的大量丢弃，这只能作为线索，不能直接当作分层/domain 合理性的
     最终证明。
5. **可视化可读性**
   - 134 个节点、219 条边（含自环）且角度按 BFS 子树分配，密集区域标签会重叠；当前用
     大画布、标签白描边、`<title>` 悬停信息和三种着色模式缓解，但更细的交互/过滤仍可
     改进（例如按关系类型过滤、缩放/平移、函数级节点模式）。

## Issue #1 后续实现（定稿于 #1）

2026-12-26 起 `cqb_graph` 已按 Issue #1 Phase 1–4 更新（详见各 crate README 与
issue #1 评论）：

- 消费 `TypeContains`/`SignatureDepends`/`TypeDepends`/`ExternalDepends` 新关系，并为
  外部 crate 创建深色方形终点节点；`references`/`implements` 之外还抓取
  `contains`/`depends`/`external-depends`；
- 新增 `--report <path>`、`--format json|sarif`、`--cluster scc|component`、
  `--contract <json>`：输出 clusters/domain_candidates/SCC、类型级与簇级 DSM、
  fan-in/out、外部依赖、层方向与垂直流/ability 候选、人工标签冲突证据、契约违规与
  SARIF 2.1.0；
- 上文“已知缺口”中的关系种类无法查询、外部目标未归一化、无全量关系枚举等问题已由
  Issue #1 的查询字段、归一化与报告能力解决；旧数字保留为 2026-12-25 的基线记录。
