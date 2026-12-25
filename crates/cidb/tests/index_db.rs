//! cidb 集成测试：快照/增量应用、FTS 查询、关系、历史与版本差异。

use std::alloc::Global;

use abs_str::String as AbsString;
use cidb::IndexDb;
use cqb_core::{
    indexing::{
        CheckStatus, DeclKind, HistoryChange, HistoryRequest, QueryExpr, QueryField,
        QueryResult, QuerySpec, RelationKind, RelationResolution, RelationSnapshot, RelationTarget,
        Snapshot, SourcePos, SourceSpan, SymbolSnapshot, TagKind, TagOccurrence, TextRange,
        VersionMeta, delta_from_snapshots,
    },
    labels::{ArchLabel, MetaLabel, RoleLabel},
};

/// 构造版本元数据。
fn meta_(commit: &str) -> VersionMeta {
    VersionMeta {
        repo: AbsString::from_str_in("test", Global),
        branch: AbsString::from_str_in("dev", Global),
        commit: Some(AbsString::from_str_in(commit, Global)),
        parent: None,
        created_at: 0,
        workspace: false,
        check: CheckStatus::Passed,
    }
}

/// 构造源码位置。
fn span_(file: &str, line: u32) -> SourceSpan {
    SourceSpan {
        file: AbsString::from_str_in(file, Global),
        range: TextRange {
            start: u64::from(line) * 10u64,
            end: u64::from(line) * 10u64 + 5u64,
        },
        start: SourcePos { line, column: 1 },
        end: SourcePos { line, column: 6 },
    }
}

/// 构造标签出现。
fn tag_(
    kind: TagKind,
    meta: MetaLabel,
    label: Option<&str>,
    file: &str,
    line: u32,
) -> TagOccurrence {
    TagOccurrence {
        kind,
        meta,
        label: label.map(|value| AbsString::from_str_in(value, Global)),
        span: span_(file, line),
    }
}

/// 构造符号快照。
fn symbol_(
    kind: DeclKind,
    name: &str,
    line: u32,
    fingerprint: u64,
    tags: Vec<TagOccurrence>,
) -> SymbolSnapshot {
    SymbolSnapshot {
        id: cqb_core::indexing::SymbolId {
            file: AbsString::from_str_in("src/lib.rs", Global),
            kind,
            path: vec![AbsString::from_str_in(name, Global)],
        },
        name: AbsString::from_str_in(name, Global),
        full_path: AbsString::from_str_in(&format!("demo::{name}"), Global),
        crate_name: Some(AbsString::from_str_in("demo", Global)),
        module_path: Vec::new(),
        visibility: cqb_core::indexing::Visibility::Public,
        signature: AbsString::from_str_in(&format!("pub {name}"), Global),
        doc: AbsString::from_str_in("文档", Global),
        span: span_("src/lib.rs", line),
        tags,
        fingerprint,
    }
}

/// 构造单个字段的查询规格。
fn field_spec_(field: QueryField, value: &str) -> QuerySpec {
    QuerySpec {
        nodes: vec![QueryExpr::Field {
            field,
            value: AbsString::from_str_in(value, Global),
            prefix: false,
        }],
        root: 0u32,
        revision: None,
        limit: None,
        offset: None,
    }
}

/// 构造基础快照。
fn snapshot_one_() -> Snapshot {
    let demo = symbol_(
        DeclKind::Struct,
        "Demo",
        10,
        1,
        vec![tag_(
            TagKind::Meta,
            MetaLabel::Role(RoleLabel::Define),
            None,
            "src/lib.rs",
            1,
        )],
    );
    let show = symbol_(
        DeclKind::Function,
        "show",
        20,
        2,
        vec![tag_(
            TagKind::User,
            MetaLabel::Arch(ArchLabel::Ability),
            Some("display"),
            "src/lib.rs",
            2,
        )],
    );
    let helper = symbol_(DeclKind::Function, "helper", 30, 3, Vec::new());
    let relation = RelationSnapshot {
        source: show.id.clone(),
        target: RelationTarget::Symbol(helper.id.clone()),
        kind: RelationKind::Calls,
        resolution: RelationResolution::Resolved,
        span: span_("src/lib.rs", 4),
    };
    Snapshot {
        meta: meta_("commit1"),
        symbols: vec![demo, show, helper],
        relations: vec![relation],
        diagnostics: Vec::new(),
    }
}

/// 测试目标：cidb 能应用快照并执行字段/标签/全文/关系查询与健康检查。
/// Test goal: cidb applies snapshots and executes field/tag/full-text/relation queries plus
/// health checks.
///
/// - 手段：在内存数据库应用含 3 个符号与 1 条调用关系的基础快照，分别查询 kind、tag、
///   name、裸词全文、关系字段与引用方向，并读取 health。
/// - 判定：每种查询命中预期符号/关系；health 报告当前版本、符号数 3 与关系数 1。
/// - Method: apply a base snapshot with 3 symbols and one call relation to an in-memory
///   database, then query kind, tag, name, bare full-text, relation fields, reverse
///   relations and health.
/// - Verdict: each query returns the expected symbol/relation; health reports the current
///   version, 3 symbols and 1 relation.
#[test]
fn apply_snapshot_and_query_() {
    let db = IndexDb::open_in_memory().expect("打开内存数据库应成功");
    let snapshot = snapshot_one_();
    let response = db.apply_snapshot(snapshot).expect("应用快照应成功");
    assert_eq!(response.symbols, 3u64);
    assert_eq!(response.relations, 1u64);
    assert_eq!(response.version.id, 1u64);

    let by_kind = db
        .search(field_spec_(QueryField::Kind, "struct"))
        .expect("kind 查询应成功");
    assert_eq!(by_kind.total, 1u64);
    assert!(matches!(
        &by_kind.results[0],
        QueryResult::Symbol(hit) if hit.symbol.name.as_str() == "Demo"
    ));

    let by_tag = db
        .search(field_spec_(QueryField::Tag, "@role::define"))
        .expect("tag 查询应成功");
    assert_eq!(by_tag.total, 1u64);
    assert!(matches!(
        &by_tag.results[0],
        QueryResult::Symbol(hit) if hit.symbol.name.as_str() == "Demo"
    ));

    let by_name = db
        .search(field_spec_(QueryField::Name, "show"))
        .expect("name 查询应成功");
    assert_eq!(by_name.total, 1u64);
    assert!(matches!(
        &by_name.results[0],
        QueryResult::Symbol(hit) if hit.symbol.name.as_str() == "show"
    ));

    let by_text = db
        .search(QuerySpec {
            nodes: vec![QueryExpr::Text {
                value: AbsString::from_str_in("display", Global),
                phrase: false,
                prefix: false,
            }],
            root: 0u32,
            revision: None,
            limit: None,
            offset: None,
        })
        .expect("全文查询应成功");
    assert_eq!(by_text.total, 1u64);
    assert!(matches!(
        &by_text.results[0],
        QueryResult::Symbol(hit) if hit.symbol.name.as_str() == "show"
    ));

    let calls = db
        .search(field_spec_(QueryField::Calls, "show"))
        .expect("calls 查询应成功");
    assert_eq!(calls.total, 1u64);
    assert!(matches!(
        &calls.results[0],
        QueryResult::Relation(hit)
            if hit.relation.kind == RelationKind::Calls
                && hit.source.name.as_str() == "show"
                && hit
                    .target
                    .as_ref()
                    .is_some_and(|target| target.name.as_str() == "helper")
    ));

    let referenced_by = db
        .search(field_spec_(QueryField::ReferencedBy, "helper"))
        .expect("referenced-by 查询应成功");
    assert_eq!(referenced_by.total, 1u64);
    assert!(matches!(
        &referenced_by.results[0],
        QueryResult::Relation(hit) if hit.source.name.as_str() == "show"
    ));

    let health = db.health().expect("health 应成功");
    assert!(health.indexed);
    assert_eq!(health.symbols, 3u64);
    assert_eq!(health.relations, 1u64);
    assert_eq!(health.versions, 1u64);
    assert_eq!(health.check, CheckStatus::Passed);
}

/// 测试目标：增量应用、历史版本查询、符号历史与版本 diff 均基于版本快照工作。
/// Test goal: delta application, historical revision queries, symbol history and version
/// diff all work on versioned snapshots.
///
/// - 手段：先应用 commit1 快照，再构造 commit2 快照（Demo 标签与指纹变化并新增 extra），
///   通过 `delta_from_snapshots` 得到增量并应用；随后按当前/旧 rev 查询，调用 history 与
///   diff，并测试错误基线被拒绝。
/// - 判定：增量后符号数为 4；旧版本仍可查到 define 标签；当前版本查到 operate 标签；
///   Demo 历史包含 Added 与 Updated；diff 含 Demo Updated 与 extra Added；基线不匹配返回 Err。
/// - Method: apply a commit1 snapshot, build a commit2 snapshot (Demo tag/fingerprint
///   changed plus a new extra symbol), derive and apply a delta, then query current/old
///   revisions, call history and diff, and verify a wrong base is rejected.
/// - Verdict: after the delta there are 4 symbols; the old revision still finds the define
///   tag and the current one finds operate; Demo history has Added and Updated; diff has
///   Demo Updated and extra Added; a mismatched base returns Err.
#[test]
fn delta_history_and_diff_() {
    let db = IndexDb::open_in_memory().expect("打开内存数据库应成功");
    let first = snapshot_one_();
    db.apply_snapshot(first.clone()).expect("应用首个快照应成功");

    let mut second = snapshot_one_();
    second.meta = meta_("commit2");
    second.meta.parent = Some(AbsString::from_str_in("commit1", Global));
    if let Some(demo) = second
        .symbols
        .iter_mut()
        .find(|symbol| symbol.name.as_str() == "Demo")
    {
        demo.fingerprint = 10;
        demo.tags = vec![tag_(
            TagKind::Meta,
            MetaLabel::Role(RoleLabel::Operate),
            None,
            "src/lib.rs",
            1,
        )];
    }
    second.symbols.push(symbol_(
        DeclKind::Function,
        "extra",
        40,
        4,
        Vec::new(),
    ));
    let delta = delta_from_snapshots(&first, &second, &Global);
    let response = db.apply_delta(delta.clone()).expect("应用增量应成功");
    assert_eq!(response.symbols, 4u64);
    assert_eq!(response.version.id, 2u64);

    let current = db
        .search(field_spec_(QueryField::Tag, "@role::operate"))
        .expect("当前操作标签查询应成功");
    assert_eq!(current.total, 1u64);
    let mut old_spec = field_spec_(QueryField::Tag, "@role::define");
    old_spec.revision = Some(AbsString::from_str_in("commit1", Global));
    let old = db.search(old_spec).expect("历史版本查询应成功");
    assert_eq!(old.total, 1u64);
    assert_eq!(
        old.revision.as_ref().map(|value| value.as_str()),
        Some("commit1")
    );

    let history = db
        .history(HistoryRequest {
            symbol: AbsString::from_str_in("Demo", Global),
            revision: None,
        })
        .expect("历史查询应成功");
    assert_eq!(history.total, 2u64);
    assert_eq!(history.entries[0].change, HistoryChange::Added);
    assert_eq!(history.entries[1].change, HistoryChange::Updated);

    let diff = db.diff("commit1", "commit2").expect("diff 应成功");
    assert!(diff.symbol_changes.iter().any(|change| matches!(
        change,
        cqb_core::indexing::SymbolChange::Updated { new, .. }
            if new.name.as_str() == "Demo"
    )));
    assert!(diff.symbol_changes.iter().any(|change| matches!(
        change,
        cqb_core::indexing::SymbolChange::Added(symbol)
            if symbol.name.as_str() == "extra"
    )));

    let mut wrong = delta;
    wrong.base = Some(AbsString::from_str_in("missing", Global));
    assert!(db.apply_delta(wrong).is_err(), "错误基线应被拒绝");
}
