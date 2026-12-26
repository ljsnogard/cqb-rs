# cidb

CQB 的代码索引数据库，是 Turso 的唯一入口：SQL、表、FTS 索引、事务、迁移与历史查询
全部封装在本库。`cqb_svr` 只调用 cidb 的 Rust API，不依赖 Turso 类型、不持有数据库句柄、
不写 SQL。

## 存储模型

- `versions`：repo、branch、commit_id（兼容 SHA-256 64 位提交号）、parent_commit、
  created_at、workspace、check_status、`is_current` 当前指针；
- `symbols`：每个版本一行，键为 `(file, kind, path)` 的稳定编码，含 name、full_path、
  crate/module 路径、visibility、signature、doc、tags_text、fingerprint 与完整位置；
- `tags`：符号关联的原始扫描标签（类别、MetaLabel、用户标签名与标签位置）；元标签
  始终有效，用户标签默认未批准；
- `tag_vocabulary`：唯一用户标签词汇表（`(meta, label)` 一行、`approved` 标志）；
- `tag_vocabulary_state`：用户标签词汇表的锁定状态（锁定期间禁止新增词汇表条目）；
- `relations`：source、kind、target（内部符号或外部路径）、resolution 与关系位置；
- FTS：`CREATE INDEX symbols_fts ON symbols USING fts (name, full_path, signature, doc,
  tags_text)`，使用 Turso 的 FTS 索引方法（非 SQLite FTS5 虚拟表）。有效标签文本折叠进
  `tags_text` 参与全文搜索，`tag:` 过滤走结构化 `tags` 表与用户标签词汇表。
- 每个版本保存完整行集；增量通过克隆父版本行再应用键级幂等的 Added/Removed/Updated/
  Moved/Renamed 变化实现，事务内原子切换当前版本。

## Turso 表结构

schema 定义在 `crates/cidb/src/tables.rs` 的 `SCHEMA_SQL`，全部语句使用
`CREATE ... IF NOT EXISTS`；`IndexDb::open` 与 `migrate()` 会重复执行 `ensure_schema_()`。
当前共有 6 张表、1 个 FTS 索引和 6 个普通索引。

### `versions`

| 列 | 类型 | 说明 |
| --- | --- | --- |
| `id` | INTEGER | 自增版本号，主键 |
| `repo` | TEXT | 仓库标识 |
| `branch` | TEXT | 分支名 |
| `commit_id` | TEXT | 提交号；工作区快照可为 NULL |
| `parent_commit` | TEXT | 父提交号，可为 NULL |
| `created_at` | INTEGER | Unix 秒 |
| `workspace` | INTEGER | 是否工作区快照（0/1） |
| `check_status` | TEXT | `passed`/`failed`/`skipped` |
| `is_current` | INTEGER | 当前版本指针（0/1） |

### `symbols`

列：`version_id`、`key`、`file`、`kind`、`path`、`name`、`full_path`、`crate_name`、
`module_path`、`visibility`、`signature`、`doc`、`tags_text`、`fingerprint`、
`span_start_byte`、`span_end_byte`、`start_line`、`start_col`、`end_line`、`end_col`。
主键 `(version_id, key)`。

- `key` = `file \x1e kind \x1e path`；`path` 的段用 `\x1f` 连接，`kind` 使用声明种类线上名
  （`function`/`struct`/`enum`/`union`/`trait`/`type_alias`/`const`/`static`/`module`/
  `impl`/`macro`）；
- `module_path` 用 `::` 连接；`fingerprint` 以十进制文本保存 u64；
- `tags_text` 把该符号的标签文本折叠进 FTS，用于全文检索；结构化标签仍存 `tags` 表。

### `tags`

列：`version_id`、`symbol_key`、`tag_index`、`kind`、`meta`、`label`、`file`、
`start_byte`、`end_byte`、`start_line`、`start_col`、`end_line`、`end_col`。
主键 `(version_id, symbol_key, tag_index)`。

- `symbol_key` 引用 `symbols.key`；`kind` 为 `meta`（元标签）或 `user`（用户标签）；
- `meta` 是 `MetaLabel` 线上名（如 `role::define`、`arch::domain`）；
- `label` 是用户标签名（元标签为 NULL），位置列记录标签原文 span；
- 这些行保存扫描原始证据与位置；元标签立即有效，用户标签只有在词汇表中
  `approved = 1` 时才有效；
- 词汇表锁定期间新扫描到的用户标签只写在本表，不进入词汇表，仍为未批准。

### `tag_vocabulary`

列：`meta`、`label`、`approved`，主键 `(meta, label)`。

- 只收录用户标签（`@ability xxx`/`@domain xxx`/`@layer xxx` 等），每个
  `(元标签类别, 标签名)` 只出现一次；元标签是引擎内置枚举，不进入词汇表且始终有效；
- `approved` 为 0/1；批准是词汇表级的，批准后该标签在所有符号、所有版本中的出现一并
  生效，批准/删除会刷新受影响符号的 `symbols.tags_text`；
- 词汇表未锁定时，应用快照/增量后会把新版本中出现的用户标签自动收录为未批准；锁定期间
  跳过收录；解锁时补收 `tags` 表中已经记录的全部用户标签；
- 删除词汇表条目会移除该标签并使所有出现不再生效，但 `tags` 中的出现记录保留；锁定时
  不会因再次扫描重新收录，解锁后可由扫描/解锁重新收集；
- 首次创建该表的旧数据库会把既有用户标签收录为未批准，并按“元标签有效、未批准用户标签
  无效”重算 `symbols.tags_text`。

### `tag_vocabulary_state`

列：`id`（固定为 1）、`locked`（0/1）。无行或 `locked = 0` 表示词汇表未锁定；
锁定只阻止新增词汇表条目，不影响已有条目的批准/删除。

### `relations`

列：`version_id`、`relation_key`、`source_key`、`kind`、`target_kind`、`target_ref`、
`resolution`、`span_file`、`start_byte`、`end_byte`、`start_line`、`start_col`、
`end_line`、`end_col`。主键 `(version_id, relation_key)`。

- `source_key` 引用 `symbols.key`；
- `kind` 是关系种类线上名：`contains`/`impl`/`uses`/`calls`/`type_ref`/`depends`/
  `type_contains`/`signature_depends`/`type_depends`/`external_depends`；
- `target_kind` 为 `symbol` 或 `external`；`target_kind = symbol` 时 `target_ref` 是符号
  存储键，`external` 时是外部 crate 根名（resolution=external）或原始路径诊断文本
  （resolution=unresolved）；
- `resolution` 为 `resolved`（目标符号存在）、`external`（已归一化外部 crate）或
  `unresolved`（未解析诊断，不是正式依赖边）；
- `relation_key` 由 `source_key`、`kind`、`target_kind`、`target_ref`、`span_file` 与
  起止字节/行列组成，字段间以 `\x1d` 分隔，用于同版本内的去重与增量键；
- 表内**没有 weight/version 之外的额外元数据列**；分析时的边权重（如按关系种类加权、
  按 `(source,target,kind)` 聚合计数）由查询侧根据这些行计算。

### 索引

| 名称 | 定义 |
| --- | --- |
| `symbols_fts` | `symbols USING fts (name, full_path, signature, doc, tags_text)`（Turso FTS 索引，不是 SQLite FTS5 虚拟表） |
| `versions_current` | `versions (is_current)` |
| `symbols_full_path` | `symbols (version_id, full_path)` |
| `symbols_file` | `symbols (version_id, file)` |
| `tags_symbol` | `tags (version_id, symbol_key)` |
| `relations_source` | `relations (version_id, source_key)` |
| `tag_vocabulary_approved` | `tag_vocabulary (approved)` |

### 格式稳定性

当前 v0.1.0（Issue #1 后）的物理表列与索引没有变化：Issue #1 新增的关系种类与
`RelationResolution::External` 只是既有文本列的新枚举值；旧数据库可直接打开，旧版本的
快照仍按原样可读，重建索引后才会产生新语义关系。但当前没有 `schema_version` 表或
`PRAGMA user_version`，`migrate()` 等价于重复执行 `CREATE ... IF NOT EXISTS`，不会对
已有表做 `ALTER`。因此目前可把上述表结构/键编码视为当前版本的事实约定，但尚不是带版本
号与升级迁移承诺的稳定外部格式；若后续新增列、表或改变键编码，需要显式迁移与兼容性
说明。

## API

- 生命周期：`IndexDb::open(path)`（自动建表/迁移）、`open_in_memory()`、`migrate()`；
- 写入：`apply_snapshot(Snapshot)`、`apply_delta(Delta)`（校验 base 提交号，事务内应用）；
- 查询：`search(QuerySpec)`、`relations(RelationQuery)`、`history(HistoryRequest)`、
  `deps(DepsRequest)`、`diff(base, head)`、`health()`、`version(revision)`（按提交号或
  `v<编号>` 解析版本，供异步分析缓存键使用）；
- 标签词汇表：`tag_list(TagListRequest)`、`tag_review(TagReviewRequest)`、
  `tag_vocabulary_lock(TagVocabularyLockRequest)`、`tag_occurrences(TagOccurrenceRequest)`、
  `tag_gaps(TagGapRequest)`；返回的符号标签与 `tag:` 过滤均为有效标签；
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
版本 diff 与错误基线拒绝，以及用户标签词汇表唯一性、词汇表级批准/删除、锁定/解锁与
未收录标签、出现位置查询、缺失标签过滤与分页。
