//! cidb 公共入口：后台 worker 线程与同步 API。

use std::{
    path::Path,
    sync::{Arc, mpsc},
    thread,
};

use cqb_core::indexing::{
    Delta, DepsRequest, DepsResponse, HealthResponse, HistoryRequest, HistoryResponse,
    IndexResponse, QueryResponse, QuerySpec, RelationQuery, Snapshot, TagGapRequest,
    TagGapResponse, TagListRequest, TagListResponse, TagOccurrenceRequest, TagOccurrenceResponse,
    TagReviewRequest, TagReviewResponse, TagVocabularyLockRequest, TagVocabularyLockResponse,
    VersionInfo,
};

use crate::{
    error::DbError,
    store::{WorkerState_, db_err_},
};

/// 发往 worker 的命令。
///
/// @ability indexing
/// @domain index
/// @layer persistence_layer
type Command_ = Box<dyn FnOnce(&mut WorkerState_) + Send + 'static>;

/// 共享句柄内部状态。
///
/// @ability indexing
/// @domain index
/// @layer persistence_layer
struct Inner_ {
    /// 命令发送端。
    sender_: mpsc::Sender<Command_>,
}

/// cidb 数据库句柄。
///
/// 所有方法都是同步阻塞的：句柄把请求交给独占 Turso 连接的 worker 线程，等待结果
/// 后返回。这样 SQL、表与 Turso 类型都留在 cidb 内部，异步调用方（如 cqb_svr）可以
/// 用 `spawn_blocking` 调用而不必在异步任务中持有数据库锁。
///
/// @ability indexing
/// @domain index
/// @layer persistence_layer
#[derive(Clone)]
pub struct IndexDb {
    /// 共享 worker 句柄。
    inner_: Arc<Inner_>,
}

impl core::fmt::Debug for IndexDb {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("IndexDb").finish_non_exhaustive()
    }
}

impl IndexDb {
    /// 打开（或创建）磁盘数据库文件。
    pub fn open(path: impl AsRef<Path>) -> Result<Self, DbError> {
        Self::open_path_(&path.as_ref().to_string_lossy())
    }

    /// 打开内存数据库，主要用于测试。
    pub fn open_in_memory() -> Result<Self, DbError> {
        Self::open_path_(":memory:")
    }

    /// 启动 worker 并打开数据库。
    fn open_path_(path: &str) -> Result<Self, DbError> {
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), DbError>>();
        let (command_tx, command_rx) = mpsc::channel::<Command_>();
        let path = path.to_string();
        thread::Builder::new()
            .name("cidb-worker".to_string())
            .spawn(move || {
                let result = (|| -> Result<WorkerState_, DbError> {
                    let db = futures::executor::block_on(
                        turso::Builder::new_local(&path)
                            .experimental_index_method(true)
                            .build(),
                    )
                    .map_err(db_err_)?;
                    let conn = db.connect().map_err(db_err_)?;
                    let state = WorkerState_ {
                        _db_: db,
                        conn_: conn,
                    };
                    state.ensure_schema_()?;
                    Ok(state)
                })();
                match result {
                    Ok(mut state) => {
                        let _ = ready_tx.send(Ok(()));
                        while let Ok(command) = command_rx.recv() {
                            command(&mut state);
                        }
                    }
                    Err(error) => {
                        let _ = ready_tx.send(Err(error));
                    }
                }
            })
            .map_err(|error| DbError::database(format!("启动 cidb worker 失败：{error}")))?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                inner_: Arc::new(Inner_ {
                    sender_: command_tx,
                }),
            }),
            Ok(Err(error)) => Err(error),
            Err(_) => Err(DbError::Closed),
        }
    }

    /// 把工作交给 worker 并等待结果。
    fn call_<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut WorkerState_) -> Result<T, DbError> + Send + 'static,
    ) -> Result<T, DbError> {
        let (result_tx, result_rx) = mpsc::channel::<Result<T, DbError>>();
        let command: Command_ = Box::new(move |state| {
            let result = work(state);
            let _ = result_tx.send(result);
        });
        self.inner_
            .sender_
            .send(command)
            .map_err(|_| DbError::Closed)?;
        result_rx.recv().map_err(|_| DbError::Closed)?
    }

    /// 重新确保 schema 存在（幂等迁移入口）。
    pub fn migrate(&self) -> Result<(), DbError> {
        self.call_(|state| state.ensure_schema_())
    }

    /// 应用完整快照并原子切换当前版本。
    pub fn apply_snapshot(&self, snapshot: Snapshot) -> Result<IndexResponse, DbError> {
        self.call_(move |state| {
            let (version, applied) = state.apply_snapshot_(&snapshot)?;
            let version_id =
                i64::try_from(version.id).unwrap_or(i64::MAX);
            Ok(IndexResponse {
                applied,
                symbols: state.count_symbols_(version_id)?,
                relations: state.count_relations_(version_id)?,
                version,
            })
        })
    }

    /// 应用增量并原子切换当前版本。
    pub fn apply_delta(&self, delta: Delta) -> Result<IndexResponse, DbError> {
        self.call_(move |state| {
            let (version, applied) = state.apply_delta_(&delta)?;
            let version_id =
                i64::try_from(version.id).unwrap_or(i64::MAX);
            Ok(IndexResponse {
                applied,
                symbols: state.count_symbols_(version_id)?,
                relations: state.count_relations_(version_id)?,
                version,
            })
        })
    }

    /// 执行类型化查询。
    pub fn search(&self, spec: QuerySpec) -> Result<QueryResponse, DbError> {
        self.call_(move |state| state.search_(&spec))
    }

    /// 执行关系查询。
    pub fn relations(&self, query: RelationQuery) -> Result<QueryResponse, DbError> {
        self.call_(move |state| state.relations_(&query))
    }

    /// 执行任意度数依赖查询（BFS 最短路径）。
    pub fn deps(&self, request: DepsRequest) -> Result<DepsResponse, DbError> {
        self.call_(move |state| state.deps_(&request))
    }

    /// 查询符号历史。
    pub fn history(&self, request: HistoryRequest) -> Result<HistoryResponse, DbError> {
        self.call_(move |state| state.history_(&request))
    }

    /// 计算任意两个版本之间的差异。
    pub fn diff(&self, base: &str, head: &str) -> Result<Delta, DbError> {
        let base = base.to_string();
        let head = head.to_string();
        self.call_(move |state| state.diff_(&base, &head))
    }

    /// 列出用户标签词汇表、锁定状态与未收录标签。
    pub fn tag_list(&self, request: TagListRequest) -> Result<TagListResponse, DbError> {
        self.call_(move |state| state.tag_list_(&request))
    }

    /// 批准或删除一个用户标签词汇表条目。
    pub fn tag_review(&self, request: TagReviewRequest) -> Result<TagReviewResponse, DbError> {
        self.call_(move |state| state.tag_review_(&request))
    }

    /// 锁定或解锁用户标签词汇表。
    pub fn tag_vocabulary_lock(
        &self,
        request: TagVocabularyLockRequest,
    ) -> Result<TagVocabularyLockResponse, DbError> {
        self.call_(move |state| state.tag_vocabulary_lock_(&request))
    }

    /// 查询用户标签在指定版本中的出现位置。
    pub fn tag_occurrences(
        &self,
        request: TagOccurrenceRequest,
    ) -> Result<TagOccurrenceResponse, DbError> {
        self.call_(move |state| state.tag_occurrences_(&request))
    }

    /// 查找缺少要求元标签的符号。
    pub fn tag_gaps(&self, request: TagGapRequest) -> Result<TagGapResponse, DbError> {
        self.call_(move |state| state.tag_gaps_(&request))
    }

    /// 返回索引健康与当前版本信息。
    pub fn health(&self) -> Result<HealthResponse, DbError> {
        self.call_(|state| state.health_())
    }

    /// 读取指定版本的完整符号与关系快照。
    ///
    /// `revision` 缺省取当前版本；支持提交号与 `v<编号>`，语义与 [`IndexDb::version`]
    /// 一致。关系与符号使用有效标签视图，与查询接口保持一致。
    pub fn snapshot(&self, revision: Option<&str>) -> Result<Snapshot, DbError> {
        let revision = revision.map(str::to_string);
        self.call_(move |state| {
            let version = state.version_by_revision_(revision.as_deref())?;
            state.load_snapshot_(version.id_)
        })
    }

    /// 按提交号或 `v<编号>` 解析版本；缺省返回当前版本信息。
    pub fn version(&self, revision: Option<&str>) -> Result<VersionInfo, DbError> {
        let revision = revision.map(str::to_string);
        self.call_(move |state| state.version_info_(revision.as_deref()))
    }
}


#[cfg(test)]
mod tests_ {
    use std::alloc::Global;

    use abs_str::String as AbsString;
    use cqb_core::indexing::{
        CfgCondition, CheckStatus, DeclKind, RelationKind, RelationResolution, RelationSnapshot,
        RelationTarget, Snapshot, SourcePos, SourceSpan, SymbolId, SymbolSnapshot, TextRange,
        VersionMeta, Visibility,
    };

    use super::*;

    /// 构造测试用版本元数据。
    fn meta_(commit: &str) -> VersionMeta {
        VersionMeta {
            repo: AbsString::from_str_in("demo", Global),
            branch: AbsString::from_str_in("main", Global),
            commit: Some(AbsString::from_str_in(commit, Global)),
            parent: None,
            created_at: 0u64,
            workspace: false,
            check: CheckStatus::Passed,
        }
    }

    /// 构造测试用源码位置。
    fn span_() -> SourceSpan {
        SourceSpan {
            file: AbsString::from_str_in("src/lib.rs", Global),
            range: TextRange { start: 0u64, end: 10u64 },
            start: SourcePos { line: 1u32, column: 1u32 },
            end: SourcePos { line: 1u32, column: 10u32 },
        }
    }

    /// 构造测试用符号快照。
    fn symbol_(name: &str, kind: DeclKind) -> SymbolSnapshot {
        SymbolSnapshot {
            id: SymbolId {
                file: AbsString::from_str_in("src/lib.rs", Global),
                kind,
                path: vec![AbsString::from_str_in(name, Global)],
            },
            name: AbsString::from_str_in(name, Global),
            full_path: AbsString::from_str_in(&format!("demo::{name}"), Global),
            crate_name: Some(AbsString::from_str_in("demo", Global)),
            module_path: Vec::new(),
            cfg: None,
            visibility: Visibility::Public,
            signature: AbsString::from_str_in(&format!("pub {name}"), Global),
            doc: AbsString::from_str_in("文档", Global),
            span: span_(),
            tags: Vec::new(),
            fingerprint: 1u64,
        }
    }

    /// 构造包含若干类型与一条包含关系的测试快照。
    fn snapshot_(commit: &str, extra: &str) -> Snapshot {
        let demo = symbol_("Demo", DeclKind::Struct);
        let extra_symbol = symbol_(extra, DeclKind::Struct);
        let relation = RelationSnapshot {
            source: demo.id.clone(),
            target: RelationTarget::Symbol(extra_symbol.id.clone()),
            kind: RelationKind::TypeContains,
            resolution: RelationResolution::Resolved,
            span: span_(),
        };
        Snapshot {
            meta: meta_(commit),
            symbols: vec![demo, extra_symbol],
            relations: vec![relation],
            diagnostics: Vec::new(),
        }
    }

    /// 测试目标：`snapshot` 按当前版本、提交号与 `v<编号>` 读取完整快照，并在版本
    /// 不存在时返回版本错误。
    /// Test goal: `snapshot` reads complete snapshots for the current version, a commit id
    /// and `v<n>`, and reports a version error for missing revisions.
    ///
    /// - 手段：内存数据库依次应用两个快照，分别以 `None`、提交号、`v1` 与未知提交号调用
    ///   `snapshot`。
    /// - 判定：返回的符号/关系数量与对应版本一致，未知版本返回 `VersionNotFound`。
    /// - Method: apply two snapshots to an in-memory database and call `snapshot` with
    ///   `None`, a commit id, `v1` and an unknown revision.
    /// - Verdict: symbol/relation counts match the requested version and the unknown
    ///   revision returns `VersionNotFound`.
    #[test]
    fn snapshot_reads_versions_() {
        let db = IndexDb::open_in_memory().expect("内存数据库应可创建");
        db.apply_snapshot(snapshot_("c1", "First"))
            .expect("第一个快照应可应用");
        db.apply_snapshot(snapshot_("c2", "Second"))
            .expect("第二个快照应可应用");

        let current = db.snapshot(None).expect("当前版本快照应可读");
        assert_eq!(current.meta.commit.as_deref(), Some("c2"));
        assert_eq!(current.symbols.len(), 2usize);
        assert_eq!(current.relations.len(), 1usize);

        let first = db.snapshot(Some("c1")).expect("提交号快照应可读");
        assert_eq!(first.meta.commit.as_deref(), Some("c1"));
        assert_eq!(first.symbols[1].name.as_str(), "First");

        let by_id = db.snapshot(Some("v1")).expect("v1 快照应可读");
        assert_eq!(by_id.meta.commit.as_deref(), Some("c1"));

        assert!(matches!(
            db.snapshot(Some("missing")),
            Err(DbError::VersionNotFound(_))
        ));
    }

    /// 测试目标：快照中的 cfg 条件与测试入口标记可持久化并回读。
    /// Test goal: cfg conditions and test-entry flags in a snapshot persist and round-trip.
    ///
    /// - 手段：应用一个给第二个符号写入 `test` cfg 条件与 `test_entry=true` 的快照，再用
    ///   `snapshot(None)` 读取。
    /// - 判定：回读符号的 `cfg` 为 `Some`，条件包含 `test` 且 `test_entry` 为 true。
    /// - Method: apply a snapshot writing a `test` cfg condition and test_entry=true on the
    ///   second symbol, then read it back with `snapshot(None)`.
    /// - Verdict: the read symbol has `Some` cfg with the `test` condition and test_entry=true.
    #[test]
    fn snapshot_preserves_cfg_conditions_() {
        let db = IndexDb::open_in_memory().expect("内存数据库应可创建");
        let mut snapshot = snapshot_("c1", "First");
        snapshot.symbols[1].cfg = Some(CfgCondition {
            conditions: vec![AbsString::from_str_in("test", Global)],
            test_entry: true,
        });
        db.apply_snapshot(snapshot).expect("快照应可应用");
        let read = db.snapshot(None).expect("快照应可读");
        let cfg = read.symbols[1].cfg.as_ref().expect("cfg 应可回读");
        assert_eq!(cfg.conditions.len(), 1usize);
        assert_eq!(cfg.conditions[0].as_str(), "test");
        assert!(cfg.test_entry);
        assert!(read.symbols[0].cfg.is_none());
    }

}
