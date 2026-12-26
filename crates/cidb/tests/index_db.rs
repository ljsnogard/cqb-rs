//! cidb 集成测试：快照/增量应用、FTS 查询、关系、历史与版本差异。

use std::alloc::Global;

use abs_str::String as AbsString;
use cidb::IndexDb;
use cqb_core::{
    indexing::{
        CheckStatus, DeclKind, DepsRequest, HistoryChange, HistoryRequest, QueryExpr, QueryField,
        QueryResult, QuerySpec, RelationDirection, RelationKind, RelationQuery, RelationResolution,
        RelationSnapshot, RelationTarget, Snapshot, SourcePos, SourceSpan, SymbolSnapshot, TagAction,
        TagGapRequest, TagKind, TagListRequest, TagOccurrence, TagReviewRequest, TagStatus, TextRange,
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

/// 批准快照中的全部标签，便于验证有效标签查询。
fn approve_tags_(db: &IndexDb, snapshot: &Snapshot) {
    for symbol in &snapshot.symbols {
        for tag in &symbol.tags {
            db.tag_review(TagReviewRequest {
                revision: None,
                symbol: symbol.id.clone(),
                tag: tag.clone(),
                action: TagAction::Approve,
            })
            .expect("批准标签应成功");
        }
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

/// 构造多个字段以 AND 组合的查询规格。
fn fields_spec_(fields: &[(QueryField, &str)]) -> QuerySpec {
    let mut nodes = Vec::new();
    for (field, value) in fields {
        nodes.push(QueryExpr::Field {
            field: *field,
            value: AbsString::from_str_in(value, Global),
            prefix: false,
        });
    }
    let root = if nodes.len() == 1usize {
        0u32
    } else {
        let index = nodes.len() as u32;
        let children = (0u32..index).collect();
        nodes.push(QueryExpr::And {
            children,
        });
        index
    };
    QuerySpec {
        nodes,
        root,
        revision: None,
        limit: None,
        offset: None,
    }
}

/// 在 deps 响应中查找指定终点。
fn deps_entry_<'a>(
    response: &'a cqb_core::indexing::DepsResponse,
    symbol: &str,
) -> &'a cqb_core::indexing::DepsEntry {
    response
        .entries
        .iter()
        .find(|entry| entry.symbol.as_str() == symbol)
        .unwrap_or_else(|| panic!("缺少依赖条目：{symbol}"))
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
    let response = db.apply_snapshot(snapshot.clone()).expect("应用快照应成功");
    assert_eq!(response.symbols, 3u64);
    approve_tags_(&db, &snapshot);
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
    approve_tags_(&db, &first);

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
    approve_tags_(&db, &second);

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

/// 测试目标：扫描标签默认待审，批准/锁定/删除后的有效标签行为符合约定。
/// Test goal: scanned tags start pending and approve/lock/delete follow the effective-tag rules.
///
/// - 手段：应用带 ability/domain/layer 标签的快照，确认标签不可查询且列表全部为待审；批准
///   ability、锁定 domain 后查询与符号标签；再应用不带标签的新版本；最后删除锁定标签。
/// - 判定：待审标签不命中查询；批准需当前版本仍有原始标签，锁定在标签消失后仍生效并出现在
///   符号标签与锁定列表中，删除后当前与历史版本都不再命中。
/// - Method: apply a snapshot with ability/domain/layer tags and confirm they are not
///   queryable and all list as pending; approve ability, lock domain, inspect queries and
///   symbol tags; apply a newer version without tags; finally delete the locked tag.
/// - Verdict: pending tags never match; approved tags require a raw occurrence while locked
///   tags survive removal and appear in symbol tags and the locked list; after deletion
///   neither current nor historical queries match.
#[test]
fn tag_review_controls_effective_tags_() {
    let db = IndexDb::open_in_memory().expect("打开内存数据库应成功");
    let tags = vec![
        tag_(
            TagKind::User,
            MetaLabel::Arch(ArchLabel::Ability),
            Some("model"),
            "src/lib.rs",
            1,
        ),
        tag_(
            TagKind::User,
            MetaLabel::Arch(ArchLabel::Domain),
            Some("label"),
            "src/lib.rs",
            2,
        ),
        tag_(
            TagKind::User,
            MetaLabel::Arch(ArchLabel::Layer),
            Some("model_layer"),
            "src/lib.rs",
            3,
        ),
    ];
    let demo = symbol_(DeclKind::Struct, "Demo", 10, 1, tags.clone());
    let snapshot = Snapshot {
        meta: meta_("tag1"),
        symbols: vec![demo.clone()],
        relations: Vec::new(),
        diagnostics: Vec::new(),
    };
    db.apply_snapshot(snapshot.clone()).expect("应用快照应成功");

    let ability = field_spec_(QueryField::Tag, "@ability model");
    assert_eq!(
        db.search(ability.clone()).expect("待审标签查询应成功").total,
        0u64,
        "待审标签不应命中"
    );
    let listed = db
        .tag_list(TagListRequest {
            revision: None,
            status: Some(TagStatus::Pending),
            limit: None,
            offset: None,
        })
        .expect("待审列表应成功");
    assert_eq!(listed.total, 3u64);
    assert!(
        listed
            .entries
            .iter()
            .all(|entry| entry.status == TagStatus::Pending)
    );

    let approve = tags[0].clone();
    let lock = tags[1].clone();
    db.tag_review(TagReviewRequest {
        revision: None,
        symbol: demo.id.clone(),
        tag: approve,
        action: TagAction::Approve,
    })
    .expect("批准标签应成功");
    db.tag_review(TagReviewRequest {
        revision: None,
        symbol: demo.id.clone(),
        tag: lock.clone(),
        action: TagAction::Lock,
    })
    .expect("锁定标签应成功");
    assert_eq!(
        db.search(ability.clone()).expect("批准标签查询应成功").total,
        1u64
    );
    let domain_query = field_spec_(QueryField::Tag, "@domain label");
    assert_eq!(
        db.search(domain_query.clone())
            .expect("锁定标签查询应成功")
            .total,
        1u64
    );
    let current = db
        .search(field_spec_(QueryField::Name, "Demo"))
        .expect("符号查询应成功");
    let tags_now = match &current.results[0] {
        QueryResult::Symbol(hit) => hit.symbol.tags.clone(),
        QueryResult::Relation(_) => panic!("应返回符号结果"),
    };
    assert_eq!(tags_now.len(), 2usize, "只有批准与锁定的标签有效");

    let mut second = snapshot.clone();
    second.meta = meta_("tag2");
    let demo_second = second
        .symbols
        .first_mut()
        .expect("快照应包含 Demo");
    demo_second.tags.clear();
    demo_second.fingerprint = 2u64;
    let delta = delta_from_snapshots(&snapshot, &second, &Global);
    db.apply_delta(delta).expect("应用增量应成功");

    assert_eq!(
        db.search(ability).expect("批准标签查询应成功").total,
        0u64,
        "批准标签在原始标签消失后不再有效"
    );
    assert_eq!(
        db.search(domain_query.clone())
            .expect("锁定标签查询应成功")
            .total,
        1u64,
        "锁定标签在原始标签消失后仍有效"
    );
    let locked = db
        .tag_list(TagListRequest {
            revision: None,
            status: Some(TagStatus::Locked),
            limit: None,
            offset: None,
        })
        .expect("锁定列表应成功");
    assert_eq!(locked.total, 1u64);
    assert_eq!(
        locked.entries[0].tag.meta,
        MetaLabel::Arch(ArchLabel::Domain)
    );
    let current = db
        .search(field_spec_(QueryField::Name, "Demo"))
        .expect("符号查询应成功");
    let tags_now = match &current.results[0] {
        QueryResult::Symbol(hit) => hit.symbol.tags.clone(),
        QueryResult::Relation(_) => panic!("应返回符号结果"),
    };
    assert!(
        tags_now
            .iter()
            .any(|tag| tag.meta == MetaLabel::Arch(ArchLabel::Domain)),
        "符号快照应包含锁定叠加的标签"
    );

    db.tag_review(TagReviewRequest {
        revision: None,
        symbol: demo.id.clone(),
        tag: lock,
        action: TagAction::Delete,
    })
    .expect("删除标签应成功");
    assert_eq!(
        db.search(domain_query.clone())
            .expect("删除后查询应成功")
            .total,
        0u64
    );
    let mut old_spec = domain_query;
    old_spec.revision = Some(AbsString::from_str_in("tag1", Global));
    assert_eq!(
        db.search(old_spec).expect("历史版本查询应成功").total,
        0u64,
        "删除决策同时抑制历史版本中的标签"
    );
}

/// 测试目标：缺失标签查询按符号种类与要求元标签过滤、分页并只计入有效标签。
/// Test goal: missing-tag queries filter by symbol kind and required metas, paginate, and
/// count only effective tags.
///
/// - 手段：应用含结构体（带 3 个待审标签）、函数与模块的快照；用默认参数查询，再批准结构体
///   全部标签并重查；然后分别用函数种类、单个要求元标签、limit/offset 与模块种类查询。
/// - 判定：默认只列出结构体与函数；批准后只剩函数；过滤、缺失类别、总数与偏移行为正确；
///   模块仅在显式要求时出现。
/// - Method: apply a snapshot with a struct carrying three pending tags, a function and a
///   module; query with defaults, approve the struct tags and query again; then query with
///   function kind, one required meta, limit/offset and module kind.
/// - Verdict: defaults list only struct and function; after approval only function remains;
///   filters, missing metas, totals and offset behave correctly; module appears only when
///   explicitly requested.
#[test]
fn tag_gaps_report_missing_required_tags_() {
    let db = IndexDb::open_in_memory().expect("打开内存数据库应成功");
    let struct_tags = vec![
        tag_(
            TagKind::User,
            MetaLabel::Arch(ArchLabel::Ability),
            Some("model"),
            "src/lib.rs",
            1,
        ),
        tag_(
            TagKind::User,
            MetaLabel::Arch(ArchLabel::Domain),
            Some("demo"),
            "src/lib.rs",
            2,
        ),
        tag_(
            TagKind::User,
            MetaLabel::Arch(ArchLabel::Layer),
            Some("model_layer"),
            "src/lib.rs",
            3,
        ),
    ];
    let demo = symbol_(DeclKind::Struct, "Demo", 10, 1, struct_tags.clone());
    let work = symbol_(DeclKind::Function, "work", 20, 2, Vec::new());
    let module = symbol_(DeclKind::Module, "demo", 30, 3, Vec::new());
    let snapshot = Snapshot {
        meta: meta_("gap1"),
        symbols: vec![demo.clone(), work, module],
        relations: Vec::new(),
        diagnostics: Vec::new(),
    };
    db.apply_snapshot(snapshot).expect("应用快照应成功");

    let gaps = db
        .tag_gaps(TagGapRequest {
            revision: None,
            kinds: Vec::new(),
            required: Vec::new(),
            limit: None,
            offset: None,
        })
        .expect("缺失标签查询应成功");
    assert_eq!(gaps.total, 2u64, "默认只包含结构体与函数");
    assert!(
        gaps.entries
            .iter()
            .all(|entry| entry.missing.len() == 3usize),
        "待审标签不作为已有标签"
    );

    for tag in &struct_tags {
        db.tag_review(TagReviewRequest {
            revision: None,
            symbol: demo.id.clone(),
            tag: tag.clone(),
            action: TagAction::Approve,
        })
        .expect("批准标签应成功");
    }
    let gaps = db
        .tag_gaps(TagGapRequest {
            revision: None,
            kinds: Vec::new(),
            required: Vec::new(),
            limit: None,
            offset: None,
        })
        .expect("缺失标签查询应成功");
    assert_eq!(gaps.total, 1u64);
    assert_eq!(gaps.entries[0].symbol.name.as_str(), "work");

    let ability_only = db
        .tag_gaps(TagGapRequest {
            revision: None,
            kinds: vec![DeclKind::Function],
            required: vec![MetaLabel::Arch(ArchLabel::Ability)],
            limit: Some(1),
            offset: Some(0),
        })
        .expect("单类别查询应成功");
    assert_eq!(ability_only.total, 1u64);
    assert_eq!(
        ability_only.entries[0].missing,
        vec![MetaLabel::Arch(ArchLabel::Ability)]
    );
    let offset_past_end = db
        .tag_gaps(TagGapRequest {
            revision: None,
            kinds: vec![DeclKind::Function],
            required: vec![MetaLabel::Arch(ArchLabel::Ability)],
            limit: Some(1),
            offset: Some(1),
        })
        .expect("偏移查询应成功");
    assert_eq!(offset_past_end.total, 1u64);
    assert!(offset_past_end.entries.is_empty());

    let modules = db
        .tag_gaps(TagGapRequest {
            revision: None,
            kinds: vec![DeclKind::Module],
            required: Vec::new(),
            limit: None,
            offset: None,
        })
        .expect("模块查询应成功");
    assert_eq!(modules.total, 1u64);
    assert_eq!(modules.entries[0].symbol.name.as_str(), "demo");
}

/// 测试目标：语义关系查询字段、方向、解析状态、外部目标与关系种类过滤在 cidb 中工作。
/// Test goal: semantic relation query fields, direction, resolution status, external target
/// and relation-kind filters work in cidb.
///
/// - 手段：应用含 TypeA/TypeB/FnF 与 TypeContains（resolved、external、unresolved）、
///   SignatureDepends、TypeDepends（resolved、external）、ExternalDepends、Contains 及
///   原始 TypeRef（external、unresolved）的快照，执行 contains/contained-by/depends/
///   depended-by/nests/nested-by/external-depends 与 resolution/external/relation-kind 过滤。
/// - 判定：语义字段默认排除 unresolved；external 目标只保留 crate 名且不泄漏具体符号；
///   contains 命中外部 crate 与项目类型、depends 含两种语义关系、关系种类/方向过滤精确。
/// - Method: apply a snapshot with TypeA/TypeB/FnF and TypeContains (resolved, external,
///   unresolved), SignatureDepends, TypeDepends (resolved, external), ExternalDepends, Contains
///   and raw TypeRef (external, unresolved), then query the semantic fields and filters.
/// - Verdict: semantic fields exclude unresolved by default; external targets keep only crate
///   names and leak no concrete symbols; contains matches external crates and project types,
///   depends covers both semantic kinds, and kind/direction filters are exact.
#[test]
fn semantic_relation_fields_and_filters_() {
    let db = IndexDb::open_in_memory().expect("打开内存数据库应成功");
    let a = symbol_(DeclKind::Struct, "TypeA", 10, 1, Vec::new());
    let b = symbol_(DeclKind::Struct, "TypeB", 20, 2, Vec::new());
    let f = symbol_(DeclKind::Function, "FnF", 30, 3, Vec::new());
    let relation = |source: &SymbolSnapshot,
                    target: RelationTarget,
                    kind: RelationKind,
                    resolution: RelationResolution,
                    line: u32| RelationSnapshot {
        source: source.id.clone(),
        target,
        kind,
        resolution,
        span: span_("src/lib.rs", line),
    };
    let external = |name: &str| {
        RelationTarget::External(AbsString::from_str_in(name, Global))
    };
    let relations = vec![
        relation(
            &a,
            RelationTarget::Symbol(b.id.clone()),
            RelationKind::TypeContains,
            RelationResolution::Resolved,
            40,
        ),
        relation(
            &a,
            external("std"),
            RelationKind::TypeContains,
            RelationResolution::External,
            41,
        ),
        relation(
            &a,
            external("Missing"),
            RelationKind::TypeContains,
            RelationResolution::Unresolved,
            42,
        ),
        relation(
            &f,
            RelationTarget::Symbol(b.id.clone()),
            RelationKind::SignatureDepends,
            RelationResolution::Resolved,
            43,
        ),
        relation(
            &a,
            RelationTarget::Symbol(b.id.clone()),
            RelationKind::TypeDepends,
            RelationResolution::Resolved,
            44,
        ),
        relation(
            &a,
            external("serde"),
            RelationKind::TypeDepends,
            RelationResolution::External,
            45,
        ),
        relation(
            &a,
            external("serde"),
            RelationKind::ExternalDepends,
            RelationResolution::External,
            46,
        ),
        relation(
            &a,
            external("std"),
            RelationKind::TypeRef,
            RelationResolution::External,
            47,
        ),
        relation(
            &a,
            external("Undeclared"),
            RelationKind::TypeRef,
            RelationResolution::Unresolved,
            48,
        ),
        relation(
            &a,
            RelationTarget::Symbol(b.id.clone()),
            RelationKind::Contains,
            RelationResolution::Resolved,
            49,
        ),
    ];
    db.apply_snapshot(Snapshot {
        meta: meta_("commit-semantic"),
        symbols: vec![a.clone(), b.clone(), f.clone()],
        relations,
        diagnostics: Vec::new(),
    })
    .expect("应用语义关系快照应成功");

    let contains = db
        .search(field_spec_(QueryField::Contains, "TypeA"))
        .expect("contains 查询应成功");
    assert_eq!(contains.total, 2u64, "contains 应命中项目类型与外部 crate");
    assert!(contains.results.iter().all(|result| match result {
        QueryResult::Relation(hit) => {
            hit.relation.kind == RelationKind::TypeContains
                && hit.relation.resolution != RelationResolution::Unresolved
        }
        QueryResult::Symbol(_) => false,
    }));
    assert!(contains.results.iter().any(|result| match result {
        QueryResult::Relation(hit) => {
            matches!(&hit.relation.target, RelationTarget::External(path) if path.as_str() == "std")
                && hit.target.is_none()
        }
        QueryResult::Symbol(_) => false,
    }));
    assert!(contains.results.iter().any(|result| match result {
        QueryResult::Relation(hit) => hit
            .target
            .as_ref()
            .is_some_and(|target| target.name.as_str() == "TypeB"),
        QueryResult::Symbol(_) => false,
    }));
    assert!(
        contains.results.iter().all(|result| match result {
            QueryResult::Relation(hit) => !matches!(
                &hit.relation.target,
                RelationTarget::External(path) if path.as_str().contains("::")
            ),
            QueryResult::Symbol(_) => true,
        }),
        "外部目标不应泄漏具体类型路径"
    );

    let external_true = db
        .search(fields_spec_(&[
            (QueryField::Contains, "TypeA"),
            (QueryField::External, "true"),
        ]))
        .expect("contains+external 查询应成功");
    assert_eq!(external_true.total, 1u64);
    let external_false = db
        .search(fields_spec_(&[
            (QueryField::Contains, "TypeA"),
            (QueryField::External, "false"),
        ]))
        .expect("contains+!external 查询应成功");
    assert_eq!(external_false.total, 1u64);
    let kind_filtered = db
        .search(fields_spec_(&[
            (QueryField::Contains, "TypeA"),
            (QueryField::RelationKind, "type_contains"),
        ]))
        .expect("relation-kind 查询应成功");
    assert_eq!(kind_filtered.total, 2u64);

    let contained_by = db
        .search(field_spec_(QueryField::ContainedBy, "TypeB"))
        .expect("contained-by 查询应成功");
    assert_eq!(contained_by.total, 1u64);

    let depends_f = db
        .search(field_spec_(QueryField::Depends, "FnF"))
        .expect("depends 查询应成功");
    assert_eq!(depends_f.total, 1u64);
    assert!(matches!(
        &depends_f.results[0],
        QueryResult::Relation(hit) if hit.relation.kind == RelationKind::SignatureDepends
    ));
    let depends_a = db
        .search(field_spec_(QueryField::Depends, "TypeA"))
        .expect("depends 查询应成功");
    assert_eq!(depends_a.total, 2u64, "depends 应包含项目类型与外部 crate");
    assert!(depends_a.results.iter().any(|result| match result {
        QueryResult::Relation(hit) => hit.relation.kind == RelationKind::TypeDepends
            && matches!(
                &hit.relation.target,
                RelationTarget::External(path) if path.as_str() == "serde"
            ),
        QueryResult::Symbol(_) => false,
    }));
    let depended_by = db
        .search(field_spec_(QueryField::DependedBy, "TypeB"))
        .expect("depended-by 查询应成功");
    assert_eq!(depended_by.total, 2u64);

    let nests = db
        .search(field_spec_(QueryField::Nests, "TypeA"))
        .expect("nests 查询应成功");
    assert_eq!(nests.total, 1u64);
    assert!(matches!(
        &nests.results[0],
        QueryResult::Relation(hit) if hit.relation.kind == RelationKind::Contains
    ));
    let nested_by = db
        .search(field_spec_(QueryField::NestedBy, "TypeB"))
        .expect("nested-by 查询应成功");
    assert_eq!(nested_by.total, 1u64);

    let external_depends = db
        .search(field_spec_(QueryField::ExternalDepends, "TypeA"))
        .expect("external-depends 查询应成功");
    assert_eq!(external_depends.total, 1u64);
    assert!(matches!(
        &external_depends.results[0],
        QueryResult::Relation(hit) if hit.relation.kind == RelationKind::ExternalDepends
            && matches!(
                &hit.relation.target,
                RelationTarget::External(path) if path.as_str() == "serde"
            )
    ));
    let external_depended_by = db
        .search(field_spec_(QueryField::ExternalDependedBy, "serde"))
        .expect("external-depended-by 查询应成功");
    assert_eq!(external_depended_by.total, 1u64);

    let unresolved_refs = db
        .search(fields_spec_(&[
            (QueryField::References, "TypeA"),
            (QueryField::Resolution, "unresolved"),
        ]))
        .expect("resolution 过滤查询应成功");
    assert_eq!(unresolved_refs.total, 1u64);
    assert!(matches!(
        &unresolved_refs.results[0],
        QueryResult::Relation(hit) if hit.relation.resolution == RelationResolution::Unresolved
            && matches!(
                &hit.relation.target,
                RelationTarget::External(path) if path.as_str() == "Undeclared"
            )
    ));
    let external_refs = db
        .search(fields_spec_(&[
            (QueryField::References, "TypeA"),
            (QueryField::Resolution, "external"),
        ]))
        .expect("resolution:external 查询应成功");
    assert_eq!(external_refs.total, 1u64);

    let by_kind = db
        .relations(RelationQuery {
            symbol: AbsString::from_str_in("FnF", Global),
            direction: RelationDirection::Outgoing,
            kind: Some(RelationKind::SignatureDepends),
            revision: None,
            limit: None,
            offset: None,
        })
        .expect("关系种类查询应成功");
    assert_eq!(by_kind.total, 1u64);
    assert!(matches!(
        &by_kind.results[0],
        QueryResult::Relation(hit) if hit.relation.kind == RelationKind::SignatureDepends
    ));
    let contains_kind = db
        .relations(RelationQuery {
            symbol: AbsString::from_str_in("TypeA", Global),
            direction: RelationDirection::Outgoing,
            kind: Some(RelationKind::TypeContains),
            revision: None,
            limit: None,
            offset: None,
        })
        .expect("TypeContains 关系查询应成功");
    assert_eq!(contains_kind.total, 2u64);
}

/// 测试目标：`/deps` 的 BFS 最短度数、路径、方向、深度、关系种类、外部终止与环处理。
/// Test goal: `/deps` BFS shortest degrees, paths, direction, depth, relation kinds,
/// external termination and cycle handling.
///
/// - 手段：应用含 A→B（TypeContains）、B→C（SignatureDepends）、C→A（TypeDepends 环）、
///   A 自环、A→std（external）、A→Missing（unresolved）、A→D（Calls）、A→serde
///   （TypeRef/ExternalDepends）的快照，分别执行默认、include_external、max_depth、
///   incoming、kind 过滤与非法参数查询。
/// - 判定：默认返回 B 1 度、C 2 度且路径正确；自环/环不重复；external 模式下 std/serde
///   为 1 度终点且不展开；max_depth=1 截断 C；incoming 返回 B 1 度、A 2 度；kind=Calls
///   只返回 D；unresolved 不参与；非法深度与未知起点返回 Err。
/// - Method: apply a snapshot with A→B (TypeContains), B→C (SignatureDepends), C→A
///   (TypeDepends cycle), A self-loop, A→std (external), A→Missing (unresolved), A→D (Calls)
///   and A→serde (TypeRef/ExternalDepends), then run default, include_external, max_depth,
///   incoming, kind-filtered and invalid queries.
/// - Verdict: default returns B at degree 1 and C at degree 2 with correct paths; self-loops
///   and cycles do not repeat; external mode returns std/serde as terminal degree-1 entries;
///   max_depth=1 truncates C; incoming returns B degree 1 and A degree 2; kind=Calls returns
///   only D; unresolved is excluded; invalid depth and unknown start return Err.
#[test]
fn deps_bfs_shortest_paths_() {
    let db = IndexDb::open_in_memory().expect("打开内存数据库应成功");
    let a = symbol_(DeclKind::Struct, "A", 10, 1, Vec::new());
    let b = symbol_(DeclKind::Struct, "B", 20, 2, Vec::new());
    let c = symbol_(DeclKind::Struct, "C", 30, 3, Vec::new());
    let d = symbol_(DeclKind::Function, "D", 40, 4, Vec::new());
    let relation = |source: &SymbolSnapshot,
                    target: RelationTarget,
                    kind: RelationKind,
                    resolution: RelationResolution,
                    line: u32| RelationSnapshot {
        source: source.id.clone(),
        target,
        kind,
        resolution,
        span: span_("src/lib.rs", line),
    };
    let external = |name: &str| {
        RelationTarget::External(AbsString::from_str_in(name, Global))
    };
    let relations = vec![
        relation(
            &a,
            RelationTarget::Symbol(b.id.clone()),
            RelationKind::TypeContains,
            RelationResolution::Resolved,
            50,
        ),
        relation(
            &b,
            RelationTarget::Symbol(c.id.clone()),
            RelationKind::SignatureDepends,
            RelationResolution::Resolved,
            51,
        ),
        relation(
            &c,
            RelationTarget::Symbol(a.id.clone()),
            RelationKind::TypeDepends,
            RelationResolution::Resolved,
            52,
        ),
        relation(
            &a,
            RelationTarget::Symbol(a.id.clone()),
            RelationKind::TypeContains,
            RelationResolution::Resolved,
            53,
        ),
        relation(
            &a,
            external("std"),
            RelationKind::TypeContains,
            RelationResolution::External,
            54,
        ),
        relation(
            &a,
            external("Missing"),
            RelationKind::TypeContains,
            RelationResolution::Unresolved,
            55,
        ),
        relation(
            &a,
            RelationTarget::Symbol(d.id.clone()),
            RelationKind::Calls,
            RelationResolution::Resolved,
            56,
        ),
        relation(
            &a,
            external("serde"),
            RelationKind::TypeRef,
            RelationResolution::External,
            57,
        ),
        relation(
            &a,
            external("serde"),
            RelationKind::ExternalDepends,
            RelationResolution::External,
            58,
        ),
    ];
    db.apply_snapshot(Snapshot {
        meta: meta_("commit-deps"),
        symbols: vec![a.clone(), b.clone(), c.clone(), d.clone()],
        relations,
        diagnostics: Vec::new(),
    })
    .expect("应用 deps 快照应成功");
    let request = |symbol: &str,
                   direction: Option<RelationDirection>,
                   kinds: Option<Vec<RelationKind>>,
                   max_depth: Option<u32>,
                   include_external: Option<bool>| DepsRequest {
        symbol: AbsString::from_str_in(symbol, Global),
        direction,
        kinds,
        max_depth,
        include_external,
        revision: None,
    };

    let default = db
        .deps(request("demo::A", None, None, None, None))
        .expect("默认 deps 查询应成功");
    assert_eq!(default.direction, RelationDirection::Outgoing);
    assert_eq!(default.max_depth, 5u32);
    assert!(!default.include_external);
    assert_eq!(default.total, 2u64, "默认应只返回 B 与 C");
    let b_entry = deps_entry_(&default, "demo::B");
    assert_eq!(b_entry.degree, 1u32);
    assert_eq!(
        b_entry
            .path
            .iter()
            .map(|part| part.as_str())
            .collect::<Vec<_>>(),
        vec!["demo::A", "demo::B"]
    );
    assert_eq!(b_entry.kind, RelationKind::TypeContains);
    let c_entry = deps_entry_(&default, "demo::C");
    assert_eq!(c_entry.degree, 2u32);
    assert_eq!(
        c_entry
            .path
            .iter()
            .map(|part| part.as_str())
            .collect::<Vec<_>>(),
        vec!["demo::A", "demo::B", "demo::C"]
    );
    assert_eq!(c_entry.kind, RelationKind::SignatureDepends);
    assert!(default
        .entries
        .iter()
        .all(|entry| entry.symbol.as_str() != "demo::A"));
    assert!(default
        .entries
        .iter()
        .all(|entry| entry.symbol.as_str() != "Missing"));

    let with_external = db
        .deps(request("demo::A", None, None, Some(5u32), Some(true)))
        .expect("include_external deps 查询应成功");
    assert!(with_external.include_external);
    assert_eq!(with_external.total, 4u64);
    let std_entry = deps_entry_(&with_external, "std");
    assert_eq!(std_entry.degree, 1u32);
    assert_eq!(std_entry.resolution, RelationResolution::External);
    let serde_entry = deps_entry_(&with_external, "serde");
    assert_eq!(serde_entry.degree, 1u32);
    assert_eq!(serde_entry.resolution, RelationResolution::External);
    assert!(with_external
        .entries
        .iter()
        .all(|entry| entry.symbol.as_str() != "Missing"));

    let shallow = db
        .deps(request("demo::A", None, None, Some(1u32), Some(false)))
        .expect("max_depth=1 查询应成功");
    assert_eq!(shallow.total, 1u64);
    assert_eq!(shallow.entries[0].symbol.as_str(), "demo::B");
    let shallow_external = db
        .deps(request("demo::A", None, None, Some(1u32), Some(true)))
        .expect("max_depth=1 external 查询应成功");
    assert_eq!(shallow_external.total, 3u64);
    assert!(shallow_external
        .entries
        .iter()
        .all(|entry| entry.symbol.as_str() != "demo::C"));

    let incoming = db
        .deps(request(
            "demo::C",
            Some(RelationDirection::Incoming),
            None,
            None,
            None,
        ))
        .expect("incoming deps 查询应成功");
    assert_eq!(incoming.direction, RelationDirection::Incoming);
    assert_eq!(incoming.total, 2u64);
    assert_eq!(deps_entry_(&incoming, "demo::B").degree, 1u32);
    let a_incoming = deps_entry_(&incoming, "demo::A");
    assert_eq!(a_incoming.degree, 2u32);
    assert_eq!(
        a_incoming
            .path
            .iter()
            .map(|part| part.as_str())
            .collect::<Vec<_>>(),
        vec!["demo::C", "demo::B", "demo::A"]
    );

    let calls_only = db
        .deps(request(
            "demo::A",
            None,
            Some(vec![RelationKind::Calls]),
            None,
            None,
        ))
        .expect("kind 过滤 deps 查询应成功");
    assert_eq!(calls_only.total, 1u64);
    assert_eq!(calls_only.entries[0].symbol.as_str(), "demo::D");
    assert_eq!(calls_only.entries[0].kind, RelationKind::Calls);

    let function_start = db
        .deps(request("demo::D", None, None, None, None))
        .expect("函数起点 deps 查询应成功");
    assert_eq!(function_start.total, 0u64);
    let incoming_calls = db
        .deps(request(
            "demo::D",
            Some(RelationDirection::Incoming),
            Some(vec![RelationKind::Calls]),
            None,
            None,
        ))
        .expect("函数起点 incoming deps 查询应成功");
    assert_eq!(incoming_calls.total, 1u64);
    assert_eq!(incoming_calls.entries[0].symbol.as_str(), "demo::A");

    assert!(
        db.deps(request("demo::A", None, None, Some(0u32), None))
            .is_err(),
        "max_depth=0 应被拒绝"
    );
    assert!(
        db.deps(request("demo::A", None, None, Some(33u32), None))
            .is_err(),
        "超过上限的 max_depth 应被拒绝"
    );
    assert!(
        db.deps(request("demo::Missing", None, None, None, None))
            .is_err(),
        "未知起点应被拒绝"
    );
}
