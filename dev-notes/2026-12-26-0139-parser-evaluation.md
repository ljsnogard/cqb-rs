# 解析器评估：rust-analyzer / SCIP 与当前 rs_scan 事实来源

> 本文是 Issue #1 Phase 4 的解析器评估记录，作为后续 issue 的输入；不改动查询协议
> （`cqb_core` 查询/关系类型与 `/deps` 协议保持 Phase 2/3 已定稿的形态）。

## 评估目标与检查

比较以下两类事实来源在当前仓库的覆盖率、差异与风险：

1. 当前实现：`rs_scan` 的 tree-sitter 快速轮廓 + syn AST 解析 + 路径/唯一名启发式解析；
2. 候选升级：rust-analyzer 语义模型或 `rust-analyzer scip`（SCIP 索引器）生成 fully
   resolved 的符号/引用/crate graph 事实，再适配为 `Snapshot`/`RelationSnapshot`。

### 环境检查证据

```text
$ command -v rust-analyzer
/home/lino/.cargo/bin/rust-analyzer
$ rust-analyzer --version
error: Unknown binary 'rust-analyzer' in official toolchain 'nightly-x86_64-unknown-linux-gnu'.
$ command -v scip / rust-analyzer-scip / cargo scip
scip not found
rust-analyzer-scip not found
error: no such command: `scip`
```

当前环境没有可用的 rust-analyzer 组件，也没有 SCIP 索引器；以下覆盖率数字来自当前索引
（`.cqb` 版本 5，源码提交 `417e311` 的 workspace 快照：`cargo check` passed）。

## 当前解析器覆盖率与差异（实测）

- 索引规模：873 个符号、12837 条关系（`/health`）；`cqb_graph` 实跑：
  - 类型节点 148 个、外部 crate 节点 22 个、聚合关系边 813 条（1995 条映射关系命中）；
  - 关系抓取 11673 条；目标 unresolved 920 条、目标无类型归属 117 条；
   源无类型归属 7237 条（Function 6480、Module 755、Impl 1、Const 1）；
- 语义关系测试夹具覆盖：struct 字段、enum 变体、泛型实参、inherent impl / trait impl /
  trait 声明方法向 owner 类型提升、自由函数签名依赖、`std`/`core`/`alloc`/`serde`
  外部 crate 归一化、泛型参数/primitive 排除、未解析本地名称诊断；
- 当前解析器的已知差异/缺口：
  1. **名称/路径启发式**：没有 rustc/SCIP 的 fully resolved 绑定；本地同名符号按
     “全路径 → crate/module 前缀 → 唯一名”消歧，泛型替换、trait 方法归属、关联类型
     与重导出链只能保守处理或保留 unresolved；
  2. **跨文件/作用域**：use 导入别名按文件收集后展开，未实现逐模块作用域与 glob/重命名
     的完整解析；`super::`/`self::` 路径仍可能落入 unresolved；
  3. **调用目标**：方法调用只记录方法名并按函数唯一名回退，无法区分同名 receiver
     方法、trait 默认方法与宏展开生成的调用；
  4. **宏与 cfg**：syn/tree-sitter 不展开宏，`#[cfg]` 分支按源码全部扫描；
  5. **外部 crate**：按路径首段/prelude 固定表归一化，不读取 Cargo.lock 的完整依赖图与
     crate 重命名（`package = "..."` 的别名只能作为路径首段）；
  6. **覆盖率解释**：unresolved 与源无类型归属是保守诊断，不是已确认外部依赖；类型级图
     投影会丢弃自由函数/模块级的源关系，这是当前类型图口径的已知损失。

## rust-analyzer / SCIP 预期差异与风险

预期收益：

- fully resolved 引用绑定、符号定义/引用分离与 crate graph，可直接给出类型/函数真实
  归属、trait 实现方法与关联项；
- 泛型参数、primitive、本地未解析名称可在语义层区分，不需要 prelude 猜测表；
- 跨 crate/模块路径、重导出、宏展开与 cfg 语义更接近编译器事实。

风险与成本：

- 需要 rust-analyzer 组件或 `scip` 可执行文件及 protobuf/SCIP 解码依赖；当前工具链未安装，
  CI/开发者环境需要额外准备与版本固定；
- 需要构建/加载整个 workspace（含依赖）的语义数据库，初始化时间与内存显著高于
  tree-sitter/syn 快速路径，可能影响 `rs_scan` 初始化/增量延迟；
- SCIP 输出是版本化的外部格式，字段与位置编码需要适配层与回归测试；增量更新需要额外
  设计，不能直接替换当前 os 级快照/增量协议；
- 查询协议必须保持解析器无关：`RelationSnapshot`/`QueryField`/`DepsRequest` 不需要感知
  解析器来源，只增加解析状态/证据即可。

## 结论与后续输入

- **本期不切换事实来源**：保留 `rs_scan` 的 syn/tree-sitter 快速路径与现有语义关系/
  外部归一化/解析状态；查询与 `/deps` 协议保持不变，继续由 `cqb_core` 定义。
- **建议后续 issue**：在独立 issue 中评估并实现可选的 rust-analyzer SCIP 事实适配层
  （manifest：解析器版本、SCIP 输入、crate graph、符号/引用/关系映射、增量策略、
  覆盖率/延迟基准与回退到当前扫描器的开关）；验收标准应复用 Issue #1 的
  `TypeContains`/`SignatureDepends`/`TypeDepends`/`ExternalDepends` 语义，并比较
  unresolved 率、外部 crate 归一化准确率、类型/关系数量与构建耗时。
