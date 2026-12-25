# cidb

CQB 的代码索引数据库，是 Turso 的唯一入口：SQL、表、FTS 索引、事务、迁移与历史查询
全部封装在本库。`cqb_svr` 只调用 cidb 的 Rust API，不依赖 Turso 类型、不持有数据库句柄、
不写 SQL。

## 存储模型

- `versions`：repo、branch、commit_id（兼容 SHA-256 64 位提交号）、parent_commit、
  created_at、workspace、check_status、`is_current` 当前指针；
- `symbols`：每个版本一行，键为 `(file, kind, path)` 的稳定编码，含 name、full_path、
  crate/module 路径、visibility、signature、doc、tags_text、fingerprint 与完整位置；
- `tags`：符号关联的标签类别、MetaLabel、用户标签名与标签位置；
- `relations`：source、kind、target（内部符号或外部路径）、resolution 与关系位置；
- FTS：`CREATE INDEX symbols_fts ON symbols USING fts (name, full_path, signature, doc,
  tags_text)`，使用 Turso 的 FTS 索引方法（非 SQLite FTS5 虚拟表）。标签文本折叠进
  `tags_text` 参与全文搜索，`tag:` 过滤仍走结构化 `tags` 表。
- 每个版本保存完整行集；增量通过克隆父版本行再应用键级幂等的 Added/Removed/Updated/
  Moved/Renamed 变化实现，事务内原子切换当前版本。

## API

- 生命周期：`IndexDb::open(path)`（自动建表/迁移）、`open_in_memory()`、`migrate()`；
- 写入：`apply_snapshot(Snapshot)`、`apply_delta(Delta)`（校验 base 提交号，事务内应用）；
- 查询：`search(QuerySpec)`、`relations(RelationQuery)`、`history(HistoryRequest)`、
  `deps(DepsRequest)`、`diff(base, head)`、`health()`；
- 关系查询字段覆盖 `references`、`calls`、`implements`、`contains`（TypeContains）、
  `depends`（SignatureDepends+TypeDepends）、`nests`（Contains）、`external-depends`
  （ExternalDepends）及对应入向字段，并支持 `resolution`、`external`、`relation-kind`
  过滤；语义字段默认排除 unresolved；外部目标在存储与响应中只保留 crate 根名；
- `deps` 在已加载的当前/指定版本快照上执行 BFS：返回最短度数、确定的最短路径、方向
  （outgoing/incoming）、关系种类、最大深度（默认 5、上限 32）与 include_external；
  外部 crate 是遍历终点，unresolved 不参与，环/自环通过访问集合去重；
- 公共方法同步阻塞，由独占 Turso 连接的 worker 线程串行执行，避免异步调用方长持锁；
  cqb_svr 应通过 `spawn_blocking` 调用。
- 查询默认 `limit=100`、上限 1000，按文件/行列稳定排序；分页返回 `total`。

## 依赖说明

- `turso = =0.9.0-pre.10`，关闭默认特性并开启 `fts`。0.8.4 在当前 nightly 工具链上因
  FTS 代码的 allocator API 用法无法编译，0.9.0-pre.10 是当前可编译且提供 `USING fts`
  索引方法的版本；它是预发布版本，升级前应复核行为。
- 仓库根 `vendor/branches` 是对 `branches` 0.5.2 的厂商兼容补丁（改版本号为 0.4.7），
  因为 `turso_core` 依赖 `^0.4.3` 而 0.4.6 在新 nightly 上编译失败；依赖许可证均为 MIT。
- 已知限制：FTS 固定查询模式不允许直接与版本过滤组合，因此通过 FTS 子查询过滤后再由
  外层 SQL 做版本/结构化条件，暂未实现 FTS 分值排序；读写单 worker 串行。

## 测试

```bash
cargo test -p cidb
```

集成测试覆盖快照/增量应用、字段/标签/全文/关系/历史版本查询、健康信息、符号历史、
版本 diff 与错误基线拒绝。
