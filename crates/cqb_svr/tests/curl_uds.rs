//! `cqb_svr` 的 curl over UDS 集成测试：验证新索引协议、查询语法与历史接口。

use std::{
    alloc::Global,
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use abs_denco::message::TrEncode;
use abs_str::String as AbsString;
use cqb_core::{
    indexing::{
        CfgCondition, CheckStatus, DeclKind, DepsRequest, HistoryRequest, IndexRequest, QueryExpr,
        QueryField, QueryRequest, QuerySpec, RelationKind, RelationResolution, RelationSnapshot,
        RelationTarget, Snapshot, SourcePos, SourceSpan, SymbolId, SymbolSnapshot, TagAction,
        TagGapRequest, TagGapResponse, TagKind, TagListRequest, TagListResponse, TagOccurrence,
        TagOccurrenceRequest, TagOccurrenceResponse, TagReviewRequest, TagReviewResponse,
        TagStatus, TagVocabularyLockRequest, TagVocabularyLockResponse, TargetCategory,
        TargetFormula, TargetProfile, TargetScope, TargetsRequest, TargetsResponse,
        TargetThresholdOverrides, TextRange, VersionMeta, Visibility, delta_from_snapshots,
    },
    labels::{ArchLabel, MetaLabel, RoleLabel},
};

/// 测试临时仓库目录。
struct TestRepo {
    /// 仓库根目录。
    path_: PathBuf,
}

impl TestRepo {
    /// 创建一个带 `.git` 目录的临时仓库。
    fn new_() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path_ =
            std::env::temp_dir().join(format!("cqb_svr_curl_test_{}_{}", std::process::id(), id));
        std::fs::create_dir_all(path_.join(".git")).expect("创建临时仓库应当成功");
        Self { path_ }
    }

    /// 返回仓库根目录。
    fn path_(&self) -> &Path {
        &self.path_
    }

    /// 返回 UDS 路径。
    fn socket_(&self) -> PathBuf {
        self.path_.join(".cqb").join("cqb_svr.http.uds")
    }
}

impl Drop for TestRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path_);
    }
}

/// 已启动的 cqb_svr 子进程。
struct Server {
    /// 子进程句柄。
    child_: Child,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child_.kill();
        let _ = self.child_.wait();
    }
}

/// 等待 UDS 文件出现。
fn wait_socket_(socket: &Path) {
    for _ in 0..200usize {
        if socket.exists() {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("等待 socket 超时：{}", socket.display());
}

/// 用 curl 向 UDS 发一个请求，返回 HTTP 状态码与响应体。
fn curl_(
    socket: &Path,
    method: &str,
    path: &str,
    body: Option<&str>,
    extra: &[&str],
) -> (u16, String) {
    let mut command = Command::new("curl");
    command
        .arg("--unix-socket")
        .arg(socket)
        .arg("-sS")
        .arg("-w")
        .arg("\n%{http_code}")
        .arg("-X")
        .arg(method)
        .arg(format!("http://localhost{path}"));
    if let Some(body) = body {
        command
            .arg("-H")
            .arg("Content-Type: application/json")
            .arg("--data-binary")
            .arg(body);
    }
    command.args(extra);
    let output = command.output().expect("curl 应当可执行");
    assert!(
        output.status.success(),
        "curl 失败：{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8_lossy(&output.stdout).to_string();
    let (body, status) = text.rsplit_once('\n').expect("curl 输出应包含状态码");
    (
        status.parse::<u16>().expect("状态码应为数字"),
        body.to_string(),
    )
}

/// 用共享 wire 辅助把协议值编码为 JSON 文本。
fn encode_json_<T: TrEncode>(value: &T) -> String {
    let out = cqb_http::wire::encode_json(value).expect("JSON 编码应成功");
    String::from_utf8(out).expect("JSON 应为 UTF-8")
}

/// 构造版本元数据。
fn meta_(commit: &str) -> VersionMeta<Global> {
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
fn span_(file: &str, line: u32) -> SourceSpan<Global> {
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

/// 构造一条标签出现。
fn tag_(
    kind: TagKind,
    meta: MetaLabel,
    label: Option<&str>,
    line: u32,
) -> TagOccurrence<Global> {
    TagOccurrence {
        kind,
        meta,
        label: label.map(|text| AbsString::from_str_in(text, Global)),
        span: span_("src/lib.rs", line),
    }
}

/// 构造一条符号快照。
fn symbol_(
    kind: DeclKind,
    name: &str,
    line: u32,
    fingerprint: u64,
    tags: Vec<TagOccurrence<Global>>,
) -> SymbolSnapshot<Global> {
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
        span: span_("src/lib.rs", line),
        tags,
        fingerprint,
    }
}

/// 构造基础快照（两个符号与一条调用关系）。
fn snapshot_one_() -> Snapshot<Global> {
    let demo = symbol_(
        DeclKind::Struct,
        "Demo",
        10,
        1,
        vec![
            tag_(
                TagKind::Meta,
                MetaLabel::Role(RoleLabel::Define),
                None,
                1,
            ),
            tag_(
                TagKind::User,
                MetaLabel::Arch(ArchLabel::Domain),
                Some("label"),
                2,
            ),
        ],
    );
    let show = symbol_(
        DeclKind::Function,
        "show",
        20,
        2,
        vec![
            tag_(
                TagKind::User,
                MetaLabel::Arch(ArchLabel::Ability),
                Some("display"),
                3,
            ),
            tag_(
                TagKind::User,
                MetaLabel::Arch(ArchLabel::Domain),
                Some("label"),
                4,
            ),
        ],
    );
    let relation = RelationSnapshot {
        source: show.id.clone(),
        target: RelationTarget::Symbol(demo.id.clone()),
        kind: RelationKind::Calls,
        resolution: RelationResolution::Resolved,
        span: span_("src/lib.rs", 5),
    };
    Snapshot {
        meta: meta_("aaaa"),
        symbols: vec![demo, show],
        relations: vec![relation],
        diagnostics: Vec::new(),
    }
}

/// 构造文本查询请求体。
fn query_text_(text: &str) -> String {
    encode_json_(&QueryRequest::<Global> {
        query: Some(AbsString::from_str_in(text, Global)),
        spec: None,
        revision: None,
        limit: None,
        offset: None,
    })
}

/// 通过 `/tags/review` 批准快照中出现的全部用户标签；元标签无需批准。
fn approve_user_tags_(socket: &Path, snapshot: &Snapshot<Global>) {
    let mut seen = BTreeSet::new();
    for symbol in &snapshot.symbols {
        for tag in &symbol.tags {
            if tag.kind != TagKind::User {
                continue;
            }
            let Some(label) = tag.label.as_ref() else {
                continue;
            };
            if !seen.insert((tag.meta, label.as_str().to_string())) {
                continue;
            }
            let request = TagReviewRequest::<Global> {
                meta: tag.meta,
                label: label.clone(),
                action: TagAction::Approve,
            };
            let (status, body) = curl_(
                socket,
                "POST",
                "/tags/review",
                Some(&encode_json_(&request)),
                &[],
            );
            assert_eq!(status, 200u16, "批准用户标签应成功：{body}");
        }
    }
}

/// 测试目标：新协议下 curl 通过 UDS 能提交快照/增量，并完成查询、历史与健康检查。
/// Test goal: under the new protocol curl over UDS can submit snapshots/deltas and run
/// queries, history and health checks.
///
/// - 手段：在带 `.git` 的临时仓库启动 cqb_svr（rs_scan 用 `/bin/true` 占位），用 curl
///   发送 `POST /index`（带 `Expect: 100-continue`）、多组 `POST /query`（含文本查询、
///   类型化 QuerySpec、关系与历史版本）、`POST /history` 与 `GET /health`，再提交增量。
/// - 判定：health 在索引前后反映版本数/符号数；标签、布尔、括号、关系与 `rev` 查询命中
///   符合预期；非法查询与非法字段返回 400；历史包含 Added/Unchanged；增量后符号数变为 3。
/// - Method: start cqb_svr in a temp repo with `.git` (rs_scan stubbed with `/bin/true`),
///   send `POST /index` with `Expect: 100-continue`, several `POST /query` requests
///   (text, typed QuerySpec, relation and old revision), `POST /history` and
///   `GET /health`, then submit a delta.
/// - Verdict: health reflects version/symbol counts before and after indexing; tag,
///   boolean, parenthesized, relation and `rev` queries return expected hits; malformed
///   queries and fields return 400; history includes Added/Unchanged; after the delta there
///   are 3 symbols.
#[test]
fn curl_over_uds_() {
    let repo = TestRepo::new_();
    let socket = repo.socket_();
    let server = Server {
        child_: Command::new(env!("CARGO_BIN_EXE_cqb_svr"))
            .arg("--rs-scan")
            .arg("/bin/true")
            .current_dir(repo.path_())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("cqb_svr 应当可以启动"),
    };
    wait_socket_(&socket);

    let (status, body) = curl_(&socket, "GET", "/health", None, &[]);
    assert_eq!(status, 200u16);
    assert!(body.contains("\"indexed\":false"), "初始状态应未索引：{body}");
    assert!(body.contains("\"symbols\":0"), "初始符号数应为 0：{body}");

    let first = snapshot_one_();
    let request = IndexRequest::Snapshot(first.clone());
    let (status, body) = curl_(
        &socket,
        "POST",
        "/index",
        Some(&encode_json_(&request)),
        &["-H", "Expect: 100-continue"],
    );
    assert_eq!(status, 200u16, "快照提交应成功：{body}");
    assert!(body.contains("\"symbols\":2"), "应索引 2 个符号：{body}");
    assert!(body.contains("\"relations\":1"), "应索引 1 条关系：{body}");
    approve_user_tags_(&socket, &first);

    let (status, body) = curl_(&socket, "GET", "/health", None, &[]);
    assert_eq!(status, 200u16);
    assert!(body.contains("\"indexed\":true"), "索引后应已索引：{body}");
    assert!(body.contains("\"symbols\":2"), "health 应报告 2 个符号：{body}");
    assert!(body.contains("\"versions\":1"), "health 应报告 1 个版本：{body}");

    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(&query_text_("define")),
        &[],
    );
    assert_eq!(status, 200u16, "define 查询应成功：{body}");
    assert!(body.contains("\"Demo\""), "define 应命中 Demo：{body}");
    assert!(
        !body.contains("\"show\""),
        "show 不应被 define 命中：{body}"
    );
    assert!(
        body.contains("\"kind\":\"struct\"") && body.contains("\"meta\":\"role::define\""),
        "响应应包含可读的声明种类与元标签：{body}"
    );

    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(&query_text_("domain label")),
        &[],
    );
    assert_eq!(status, 200u16);
    assert!(
        body.contains("\"Demo\"") && body.contains("\"show\""),
        "domain label 应同时命中 Demo 与 show：{body}"
    );

    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(&query_text_("display OR define")),
        &[],
    );
    assert_eq!(status, 200u16);
    assert!(
        body.contains("\"Demo\"") && body.contains("\"show\""),
        "display OR define 应同时命中 Demo 与 show：{body}"
    );

    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(&query_text_("domain -display")),
        &[],
    );
    assert_eq!(status, 200u16);
    assert!(body.contains("\"Demo\""), "domain -display 应命中 Demo：{body}");
    assert!(
        !body.contains("\"show\""),
        "show 含 display 应被排除：{body}"
    );

    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(&query_text_("(define OR display) AND label")),
        &[],
    );
    assert_eq!(status, 200u16);
    assert!(
        body.contains("\"Demo\"") && body.contains("\"show\""),
        "括号组合应命中两条声明：{body}"
    );

    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(&query_text_("calls:show")),
        &[],
    );
    assert_eq!(status, 200u16, "关系查询应成功：{body}");
    assert!(
        body.contains("\"kind\":\"calls\"") && body.contains("\"show\""),
        "calls:show 应返回 show 的调用边：{body}"
    );

    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(&query_text_("rev:aaaa tag:\"@role::define\"")),
        &[],
    );
    assert_eq!(status, 200u16, "历史版本查询应成功：{body}");
    assert!(
        body.contains("\"revision\":\"aaaa\"") && body.contains("\"Demo\""),
        "rev:aaaa 应返回旧版本命中：{body}"
    );

    let typed = QueryRequest::<Global> {
        query: None,
        spec: Some(QuerySpec {
            nodes: vec![QueryExpr::Field {
                field: QueryField::Tag,
                value: AbsString::from_str_in("@role::define", Global),
                prefix: false,
            }],
            root: 0u32,
            revision: None,
            limit: None,
            offset: None,
        }),
        revision: None,
        limit: Some(10),
        offset: None,
    };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(&encode_json_(&typed)),
        &[],
    );
    assert_eq!(status, 200u16, "类型化查询应成功：{body}");
    assert!(body.contains("\"Demo\""), "类型化 tag 查询应命中 Demo：{body}");

    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(&query_text_("define AND")),
        &[],
    );
    assert_eq!(status, 400u16, "语法错误应返回 400：{body}");
    assert!(body.contains("\"error\""), "错误响应应包含 error 字段：{body}");

    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(&query_text_("unknown:x")),
        &[],
    );
    assert_eq!(status, 400u16, "非法字段应返回 400：{body}");
    assert!(
        body.contains("kind") && body.contains("error"),
        "错误应提示候选字段：{body}"
    );

    let mut second = snapshot_one_();
    second.meta = meta_("bbbb");
    second.meta.parent = Some(AbsString::from_str_in("aaaa", Global));
    second
        .symbols
        .push(symbol_(DeclKind::Function, "extra", 40, 3, Vec::new()));
    let delta = delta_from_snapshots(&first, &second, &Global);
    let (status, body) = curl_(
        &socket,
        "POST",
        "/index",
        Some(&encode_json_(&IndexRequest::Delta(delta))),
        &[],
    );
    assert_eq!(status, 200u16, "增量提交应成功：{body}");
    assert!(body.contains("\"symbols\":3"), "增量后应索引 3 个符号：{body}");

    let history = HistoryRequest::<Global> {
        symbol: AbsString::from_str_in("Demo", Global),
        revision: None,
    };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/history",
        Some(&encode_json_(&history)),
        &[],
    );
    assert_eq!(status, 200u16, "历史查询应成功：{body}");
    assert!(
        body.contains("\"change\":\"added\"") && body.contains("\"change\":\"unchanged\""),
        "历史应包含 Added 与 Unchanged：{body}"
    );
    assert!(body.contains("\"total\":2"), "Demo 历史应有 2 条：{body}");

    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(&query_text_("kind:function")),
        &[],
    );
    assert_eq!(status, 200u16);
    assert!(
        body.contains("\"show\"") && body.contains("\"extra\"") && body.contains("\"total\":2"),
        "kind:function 应命中 show/extra 且总数为 2：{body}"
    );

    drop(server);
}

/// 测试目标：用户标签词汇表、锁定/解锁、批准/删除、出现位置与缺失标签接口通过 UDS 工作。
/// Test goal: user-tag vocabulary, lock/unlock, approve/delete, occurrence and missing-tag
/// endpoints work over UDS.
///
/// - 手段：提交含共享用户标签与元标签的快照，查询元标签/用户标签、`/tags` 与 `/tags/gaps`；
///   批准一个词汇表标签并检查两个符号的查询与出现位置；锁定词汇表后提交带新用户标签的增量；
///   检查未收录标签的列表/出现位置与批准失败；解锁并批准新标签；最后删除词汇表标签。
/// - 判定：词汇表每个用户标签只出现一次且带出现次数；元标签立即有效，未批准用户标签不
///   命中；批准使全部出现生效；锁定时新标签未收录但仍可查且不可批准；解锁后自动收录；
///   删除后查询不命中但出现记录保留；不存在版本返回 400。
/// - Method: index a snapshot with shared user tags and a meta tag, query meta/user tags,
///   `/tags` and `/tags/gaps`; approve one vocabulary tag and inspect both symbols and
///   occurrences; lock the vocabulary and apply a delta with a new user tag; check the
///   unlisted tag's listing, occurrences and approval failure; unlock and approve it; finally
///   delete the vocabulary tag.
/// - Verdict: each user tag appears once in the vocabulary with occurrence counts; meta tags
///   are effective immediately and unapproved user tags do not match; approval makes all
///   occurrences effective; while locked the new tag is unlisted yet visible and unapprovable;
///   unlocking collects it; deletion stops matches while occurrences remain; a missing
///   revision returns 400.
#[test]
fn tag_vocabulary_over_uds_() {
    let repo = TestRepo::new_();
    let socket = repo.socket_();
    let server = Server {
        child_: Command::new(env!("CARGO_BIN_EXE_cqb_svr"))
            .arg("--rs-scan")
            .arg("/bin/true")
            .current_dir(repo.path_())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("cqb_svr 应当可以启动"),
    };
    wait_socket_(&socket);

    let first = snapshot_one_();
    let (status, body) = curl_(
        &socket,
        "POST",
        "/index",
        Some(&encode_json_(&IndexRequest::Snapshot(first.clone()))),
        &[],
    );
    assert_eq!(status, 200u16, "快照提交应成功：{body}");

    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(&query_text_("tag:\"@role::define\"")),
        &[],
    );
    assert_eq!(status, 200u16, "元标签查询应成功：{body}");
    assert!(
        body.contains("\"total\":1"),
        "元标签不进入词汇表，应始终有效：{body}"
    );
    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(&query_text_("tag:\"@domain label\"")),
        &[],
    );
    assert_eq!(status, 200u16, "用户标签查询应成功：{body}");
    assert!(
        body.contains("\"total\":0"),
        "未批准用户标签不应被 tag: 命中：{body}"
    );

    let pending_request = TagListRequest::<Global> {
        revision: None,
        status: Some(TagStatus::Pending),
        limit: None,
        offset: None,
    };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/tags",
        Some(&encode_json_(&pending_request)),
        &[],
    );
    assert_eq!(status, 200u16, "标签列表应成功：{body}");
    let listed: TagListResponse<Global> =
        cqb_http::wire::decode_json(body.as_bytes(), Global).expect("标签列表应可解码");
    assert_eq!(listed.total, 2u64, "同一用户标签在词汇表中只出现一次");
    assert!(!listed.locked);
    let domain_entry = listed
        .entries
        .iter()
        .find(|entry| {
            entry.meta == MetaLabel::Arch(ArchLabel::Domain) && entry.label.as_str() == "label"
        })
        .expect("列表应包含 domain label");
    assert_eq!(domain_entry.occurrences, 2u64);
    assert!(domain_entry.in_vocabulary);

    let gap_request = TagGapRequest::<Global> {
        revision: None,
        kinds: Vec::new(),
        required: Vec::new(),
        limit: Some(10),
        offset: None,
    };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/tags/gaps",
        Some(&encode_json_(&gap_request)),
        &[],
    );
    assert_eq!(status, 200u16, "缺失标签查询应成功：{body}");
    let gaps: TagGapResponse<Global> =
        cqb_http::wire::decode_json(body.as_bytes(), Global).expect("缺失标签应可解码");
    assert_eq!(gaps.total, 2u64, "未批准用户标签不计入已有标签");

    let approve = TagReviewRequest::<Global> {
        meta: MetaLabel::Arch(ArchLabel::Domain),
        label: AbsString::from_str_in("label", Global),
        action: TagAction::Approve,
    };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/tags/review",
        Some(&encode_json_(&approve)),
        &[],
    );
    assert_eq!(status, 200u16, "批准词汇表标签应成功：{body}");
    let reviewed: TagReviewResponse<Global> =
        cqb_http::wire::decode_json(body.as_bytes(), Global).expect("审核响应应可解码");
    assert_eq!(reviewed.status, Some(TagStatus::Approved));
    assert!(!reviewed.locked);

    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(&query_text_("tag:\"@domain label\"")),
        &[],
    );
    assert_eq!(status, 200u16, "批准后查询应成功：{body}");
    assert!(
        body.contains("\"total\":2"),
        "批准一个词汇表标签应使两个符号的出现生效：{body}"
    );

    let occurrence_request = TagOccurrenceRequest::<Global> {
        revision: None,
        meta: MetaLabel::Arch(ArchLabel::Domain),
        label: AbsString::from_str_in("label", Global),
        limit: None,
        offset: None,
    };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/tags/occurrences",
        Some(&encode_json_(&occurrence_request)),
        &[],
    );
    assert_eq!(status, 200u16, "出现位置查询应成功：{body}");
    let occurrences: TagOccurrenceResponse<Global> =
        cqb_http::wire::decode_json(body.as_bytes(), Global).expect("出现位置应可解码");
    assert_eq!(occurrences.total, 2u64);
    assert!(
        occurrences
            .entries
            .iter()
            .all(|entry| entry.status == TagStatus::Approved)
    );

    let lock_request = TagVocabularyLockRequest { locked: true };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/tags/lock",
        Some(&encode_json_(&lock_request)),
        &[],
    );
    assert_eq!(status, 200u16, "锁定词汇表应成功：{body}");
    let locked: TagVocabularyLockResponse =
        cqb_http::wire::decode_json(body.as_bytes(), Global).expect("锁定响应应可解码");
    assert!(locked.locked);

    let mut second = snapshot_one_();
    second.meta = meta_("bbbb");
    second.meta.parent = Some(AbsString::from_str_in("aaaa", Global));
    let demo = second
        .symbols
        .iter_mut()
        .find(|symbol| symbol.name.as_str() == "Demo")
        .expect("快照应包含 Demo");
    demo.tags.push(tag_(
        TagKind::User,
        MetaLabel::Arch(ArchLabel::Ability),
        Some("model"),
        50,
    ));
    demo.fingerprint = 9u64;
    let delta = delta_from_snapshots(&first, &second, &Global);
    let (status, body) = curl_(
        &socket,
        "POST",
        "/index",
        Some(&encode_json_(&IndexRequest::Delta(delta))),
        &[],
    );
    assert_eq!(status, 200u16, "增量提交应成功：{body}");

    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(&query_text_("tag:\"@ability model\"")),
        &[],
    );
    assert_eq!(status, 200u16, "锁定时新标签查询应成功：{body}");
    assert!(
        body.contains("\"total\":0"),
        "锁定时未收录标签不应生效：{body}"
    );
    let (status, body) = curl_(
        &socket,
        "POST",
        "/tags",
        Some(&encode_json_(&pending_request)),
        &[],
    );
    assert_eq!(status, 200u16, "锁定期间待审列表应成功：{body}");
    let listed: TagListResponse<Global> =
        cqb_http::wire::decode_json(body.as_bytes(), Global).expect("标签列表应可解码");
    let unlisted = listed
        .entries
        .iter()
        .find(|entry| {
            entry.meta == MetaLabel::Arch(ArchLabel::Ability) && entry.label.as_str() == "model"
        })
        .expect("锁定时新扫描标签应作为未收录条目列出");
    assert!(!unlisted.in_vocabulary);
    assert_eq!(unlisted.occurrences, 1u64);
    let new_occurrences = TagOccurrenceRequest::<Global> {
        revision: None,
        meta: MetaLabel::Arch(ArchLabel::Ability),
        label: AbsString::from_str_in("model", Global),
        limit: None,
        offset: None,
    };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/tags/occurrences",
        Some(&encode_json_(&new_occurrences)),
        &[],
    );
    assert_eq!(status, 200u16, "未收录标签出现位置应可查：{body}");
    let occurrences: TagOccurrenceResponse<Global> =
        cqb_http::wire::decode_json(body.as_bytes(), Global).expect("出现位置应可解码");
    assert_eq!(occurrences.total, 1u64);
    assert_eq!(occurrences.entries[0].status, TagStatus::Pending);
    let approve_unlisted = TagReviewRequest::<Global> {
        meta: MetaLabel::Arch(ArchLabel::Ability),
        label: AbsString::from_str_in("model", Global),
        action: TagAction::Approve,
    };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/tags/review",
        Some(&encode_json_(&approve_unlisted)),
        &[],
    );
    assert_eq!(status, 400u16, "锁定时未收录标签不可批准：{body}");

    let unlock_request = TagVocabularyLockRequest { locked: false };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/tags/lock",
        Some(&encode_json_(&unlock_request)),
        &[],
    );
    assert_eq!(status, 200u16, "解锁词汇表应成功：{body}");
    let unlocked: TagVocabularyLockResponse =
        cqb_http::wire::decode_json(body.as_bytes(), Global).expect("解锁响应应可解码");
    assert!(!unlocked.locked);
    let (status, body) = curl_(
        &socket,
        "POST",
        "/tags/review",
        Some(&encode_json_(&approve_unlisted)),
        &[],
    );
    assert_eq!(status, 200u16, "解锁后批准应成功：{body}");
    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(&query_text_("tag:\"@ability model\"")),
        &[],
    );
    assert_eq!(status, 200u16, "解锁批准后查询应成功：{body}");
    assert!(
        body.contains("\"total\":1"),
        "解锁后批准的标签应生效：{body}"
    );

    let delete = TagReviewRequest::<Global> {
        meta: MetaLabel::Arch(ArchLabel::Domain),
        label: AbsString::from_str_in("label", Global),
        action: TagAction::Delete,
    };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/tags/review",
        Some(&encode_json_(&delete)),
        &[],
    );
    assert_eq!(status, 200u16, "删除词汇表标签应成功：{body}");
    let reviewed: TagReviewResponse<Global> =
        cqb_http::wire::decode_json(body.as_bytes(), Global).expect("删除响应应可解码");
    assert_eq!(reviewed.status, None);
    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(&query_text_("tag:\"@domain label\"")),
        &[],
    );
    assert_eq!(status, 200u16, "删除后查询应成功：{body}");
    assert!(
        body.contains("\"total\":0"),
        "删除词汇表标签后其出现不应命中：{body}"
    );
    let (status, body) = curl_(
        &socket,
        "POST",
        "/tags/occurrences",
        Some(&encode_json_(&occurrence_request)),
        &[],
    );
    assert_eq!(status, 200u16, "删除后出现位置仍应可查：{body}");
    let occurrences: TagOccurrenceResponse<Global> =
        cqb_http::wire::decode_json(body.as_bytes(), Global).expect("出现位置应可解码");
    assert_eq!(occurrences.total, 2u64);
    assert!(
        occurrences
            .entries
            .iter()
            .all(|entry| entry.status == TagStatus::Pending)
    );

    let bad_gaps = TagGapRequest::<Global> {
        revision: Some(AbsString::from_str_in("v999", Global)),
        kinds: Vec::new(),
        required: Vec::new(),
        limit: None,
        offset: None,
    };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/tags/gaps",
        Some(&encode_json_(&bad_gaps)),
        &[],
    );
    assert_eq!(status, 400u16, "不存在的版本应返回 400：{body}");

    drop(server);
}

/// 测试目标：通过 UDS 查询语义关系字段（contains/depends/external-depends）与状态/外部过滤。
/// Test goal: query semantic relation fields (contains/depends/external-depends) and
/// status/external filters over UDS.
///
/// - 手段：在临时仓库启动 cqb_svr，提交含 TypeA/TypeB/FnF 与 TypeContains、SignatureDepends、
///   TypeDepends、ExternalDepends、外部 TypeRef 关系的快照，再用 curl 发送多组字段查询文本。
/// - 判定：contains/contained-by 返回 TypeContains 边缘；depends 分别返回
///   SignatureDepends 与 TypeDepends；external-depends 与 external:true 返回指向 std 的
///   External 目标且不泄漏具体路径；所有请求状态为 200。
/// - Method: start cqb_svr in a temp repo, submit a snapshot with TypeA/TypeB/FnF and
///   TypeContains, SignatureDepends, TypeDepends, ExternalDepends, external TypeRef relations,
///   then send several field queries with curl.
/// - Verdict: contains/contained-by return TypeContains edges; depends returns
///   SignatureDepends and TypeDepends respectively; external-depends and external:true return
///   the External target std without leaking concrete paths; every request returns 200.
#[test]
fn semantic_query_fields_over_uds_() {
    let repo = TestRepo::new_();
    let socket = repo.socket_();
    let server = Server {
        child_: Command::new(env!("CARGO_BIN_EXE_cqb_svr"))
            .arg("--rs-scan")
            .arg("/bin/true")
            .current_dir(repo.path_())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("cqb_svr 应当可以启动"),
    };
    wait_socket_(&socket);

    let a = symbol_(DeclKind::Struct, "TypeA", 10, 1, Vec::new());
    let b = symbol_(DeclKind::Struct, "TypeB", 20, 2, Vec::new());
    let f = symbol_(DeclKind::Function, "FnF", 30, 3, Vec::new());
    let relation = |source: &SymbolSnapshot<Global>,
                    target: RelationTarget<Global>,
                    kind: RelationKind,
                    resolution: RelationResolution,
                    line: u32| RelationSnapshot {
        source: source.id.clone(),
        target,
        kind,
        resolution,
        span: span_("src/lib.rs", line),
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
            RelationTarget::External(AbsString::from_str_in("std", Global)),
            RelationKind::TypeContains,
            RelationResolution::External,
            41,
        ),
        relation(
            &f,
            RelationTarget::Symbol(b.id.clone()),
            RelationKind::SignatureDepends,
            RelationResolution::Resolved,
            42,
        ),
        relation(
            &a,
            RelationTarget::Symbol(b.id.clone()),
            RelationKind::TypeDepends,
            RelationResolution::Resolved,
            43,
        ),
        relation(
            &a,
            RelationTarget::External(AbsString::from_str_in("std", Global)),
            RelationKind::ExternalDepends,
            RelationResolution::External,
            44,
        ),
        relation(
            &a,
            RelationTarget::External(AbsString::from_str_in("std", Global)),
            RelationKind::TypeRef,
            RelationResolution::External,
            45,
        ),
    ];
    let snapshot = Snapshot {
        meta: meta_("cccc"),
        symbols: vec![a, b, f],
        relations,
        diagnostics: Vec::new(),
    };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/index",
        Some(&encode_json_(&IndexRequest::Snapshot(snapshot))),
        &[],
    );
    assert_eq!(status, 200u16, "快照提交应成功：{body}");
    assert!(body.contains("\"symbols\":3"), "应索引 3 个符号：{body}");

    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(&query_text_("contains:\"demo::TypeA\"")),
        &[],
    );
    assert_eq!(status, 200u16, "contains 查询应成功：{body}");
    assert!(
        body.contains("\"kind\":\"type_contains\"") && body.contains("\"name\":\"TypeB\""),
        "contains 应返回 TypeContains 边缘：{body}"
    );

    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(&query_text_("contained-by:\"demo::TypeB\"")),
        &[],
    );
    assert_eq!(status, 200u16, "contained-by 查询应成功：{body}");
    assert!(
        body.contains("\"kind\":\"type_contains\"") && body.contains("\"name\":\"TypeA\""),
        "contained-by 应命中 TypeA：{body}"
    );

    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(&query_text_("depends:\"demo::FnF\"")),
        &[],
    );
    assert_eq!(status, 200u16, "depends 查询应成功：{body}");
    assert!(
        body.contains("\"kind\":\"signature_depends\"")
            && body.contains("\"name\":\"TypeB\""),
        "depends:FnF 应返回 SignatureDepends：{body}"
    );

    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(&query_text_("depends:\"demo::TypeA\"")),
        &[],
    );
    assert_eq!(status, 200u16, "depends 查询应成功：{body}");
    assert!(
        body.contains("\"kind\":\"type_depends\"") && body.contains("\"name\":\"TypeB\""),
        "depends:TypeA 应返回 TypeDepends：{body}"
    );

    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(&query_text_("external-depends:\"demo::TypeA\"")),
        &[],
    );
    assert_eq!(status, 200u16, "external-depends 查询应成功：{body}");
    assert!(
        body.contains("\"kind\":\"external_depends\"")
            && body.contains("[\"External\",\"std\"]"),
        "external-depends 应返回指向 std 的外部边：{body}"
    );
    assert!(!body.contains("std::"), "外部目标不应泄漏具体路径：{body}");

    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(&query_text_("contains:\"demo::TypeA\" external:true")),
        &[],
    );
    assert_eq!(status, 200u16, "contains+external 查询应成功：{body}");
    assert!(
        body.contains("\"kind\":\"type_contains\"")
            && body.contains("[\"External\",\"std\"]")
            && !body.contains("\"name\":\"TypeB\""),
        "external:true 应只保留外部 crate 边：{body}"
    );

    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(&query_text_(
            "references:\"demo::TypeA\" resolution:external",
        )),
        &[],
    );
    assert_eq!(status, 200u16, "resolution 过滤查询应成功：{body}");
    assert!(
        body.contains("\"kind\":\"type_ref\"")
            && body.contains("[\"External\",\"std\"]"),
        "resolution:external 应返回外部 TypeRef：{body}"
    );

    drop(server);
}

/// 测试目标：通过 UDS 的 `POST /deps` 返回短度依赖路径、方向/深度/外部 crate 参数与错误。
/// Test goal: `POST /deps` over UDS returns shortest dependency paths, honors
/// direction/depth/include-external parameters and reports errors.
///
/// - 手段：在临时仓库启动 cqb_svr，提交含 TypeA→TypeB、FnF→TypeB 与 TypeA→std 关系的快照，
///   发送 outgoing、incoming 与非法 max_depth 的 /deps 请求。
/// - 判定：outgoing 请求返回 `"degree":1`、TypeB 路径、std 外部终点与 total=2；incoming 请求
///   返回 TypeA；非法深度返回 400。
/// - Method: start cqb_svr in a temp repo, submit a snapshot with TypeA→TypeB, FnF→TypeB and
///   TypeA→std relations, then send outgoing, incoming and invalid-max-depth /deps requests.
/// - Verdict: the outgoing request returns degree 1, a TypeB path, the std external target
///   and total 2; the incoming request returns TypeA; invalid depth returns 400.
#[test]
fn deps_over_uds_() {
    let repo = TestRepo::new_();
    let socket = repo.socket_();
    let server = Server {
        child_: Command::new(env!("CARGO_BIN_EXE_cqb_svr"))
            .arg("--rs-scan")
            .arg("/bin/true")
            .current_dir(repo.path_())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("cqb_svr 应当可以启动"),
    };
    wait_socket_(&socket);

    let a = symbol_(DeclKind::Struct, "TypeA", 10, 1, Vec::new());
    let b = symbol_(DeclKind::Struct, "TypeB", 20, 2, Vec::new());
    let f = symbol_(DeclKind::Function, "FnF", 30, 3, Vec::new());
    let relation = |source: &SymbolSnapshot<Global>,
                    target: RelationTarget<Global>,
                    kind: RelationKind,
                    resolution: RelationResolution,
                    line: u32| RelationSnapshot {
        source: source.id.clone(),
        target,
        kind,
        resolution,
        span: span_("src/lib.rs", line),
    };
    let snapshot = Snapshot {
        meta: meta_("dddd"),
        symbols: vec![a.clone(), b.clone(), f.clone()],
        relations: vec![
            relation(
                &a,
                RelationTarget::Symbol(b.id.clone()),
                RelationKind::TypeContains,
                RelationResolution::Resolved,
                40,
            ),
            relation(
                &f,
                RelationTarget::Symbol(b.id.clone()),
                RelationKind::SignatureDepends,
                RelationResolution::Resolved,
                41,
            ),
            relation(
                &a,
                RelationTarget::External(AbsString::from_str_in("std", Global)),
                RelationKind::TypeContains,
                RelationResolution::External,
                42,
            ),
        ],
        diagnostics: Vec::new(),
    };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/index",
        Some(&encode_json_(&IndexRequest::Snapshot(snapshot))),
        &[],
    );
    assert_eq!(status, 200u16, "快照提交应成功：{body}");

    let outgoing = DepsRequest::<Global> {
        symbol: AbsString::from_str_in("demo::TypeA", Global),
        direction: Some(cqb_core::indexing::RelationDirection::Outgoing),
        kinds: Some(vec![RelationKind::TypeContains]),
        max_depth: Some(2u32),
        include_external: Some(true),
        revision: None,
    };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/deps",
        Some(&encode_json_(&outgoing)),
        &[],
    );
    assert_eq!(status, 200u16, "/deps outgoing 应成功：{body}");
    assert!(
        body.contains("\"symbol\":\"demo::TypeA\"")
            && body.contains("\"symbol\":\"demo::TypeB\"")
            && body.contains("\"degree\":1")
            && body.contains("\"path\":[\"demo::TypeA\",\"demo::TypeB\"]"),
        "应返回 TypeB 的一度路径：{body}"
    );
    assert!(
        body.contains("\"symbol\":\"std\"") && body.contains("\"total\":2"),
        "应返回 std 外部终点与 total=2：{body}"
    );
    assert!(
        body.contains("\"direction\":\"outgoing\"")
            && body.contains("\"max_depth\":2")
            && body.contains("\"include_external\":true"),
        "响应应回显遍历参数：{body}"
    );

    let incoming = DepsRequest::<Global> {
        symbol: AbsString::from_str_in("demo::TypeB", Global),
        direction: Some(cqb_core::indexing::RelationDirection::Incoming),
        kinds: Some(vec![RelationKind::TypeContains]),
        max_depth: Some(1u32),
        include_external: Some(false),
        revision: None,
    };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/deps",
        Some(&encode_json_(&incoming)),
        &[],
    );
    assert_eq!(status, 200u16, "/deps incoming 应成功：{body}");
    assert!(
        body.contains("\"direction\":\"incoming\"")
            && body.contains("\"symbol\":\"demo::TypeA\"")
            && body.contains("\"degree\":1"),
        "incoming 应返回 TypeA：{body}"
    );

    let invalid = DepsRequest::<Global> {
        symbol: AbsString::from_str_in("demo::TypeA", Global),
        direction: None,
        kinds: None,
        max_depth: Some(0u32),
        include_external: None,
        revision: None,
    };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/deps",
        Some(&encode_json_(&invalid)),
        &[],
    );
    assert_eq!(status, 400u16, "非法 max_depth 应返回 400：{body}");
    assert!(body.contains("\"error\""), "错误响应应包含 error：{body}");

    drop(server);
}

/// 测试目标：`POST /targets` 通过 UDS 返回四象限高价值目标，并支持自定义权重、阈值、
/// 分页、指定版本与非法参数。
/// Test goal: `POST /targets` over UDS returns four-quadrant high-value targets and
/// supports custom weights, thresholds, pagination, revision selection and invalid params.
///
/// - 手段：在临时仓库启动 cqb_svr，提交含类型包含/引用、函数调用与签名依赖的快照；
///   依次发送默认请求、自定义权重与阈值并分页的请求、offset 请求、指定历史版本请求与
///   多种非法参数请求，再提交第二个版本验证缺省为当前版本。
/// - 判定：默认请求返回 Root 双高、Leaf 高扇入低扇出、Entry 低扇入高扇出、Isolated
///   双低，Helper 落在中段；自定义请求回显权重/阈值，高扇入低扇出 total=2 且 limit=1
///   只返回一个条目，offset=1 返回另一个条目；历史版本 stats 为 5 个符号、当前版本为
///   1 个符号；非法参数返回 400。
/// - Method: start cqb_svr in a temp repo, submit a snapshot with type contains/type ref,
///   function calls and signature dependencies; then send a default request, a custom
///   weight/threshold paginated request, an offset request, an old-revision request and
///   several invalid-parameter requests, and finally submit a second version to verify the
///   default current-version behavior.
/// - Verdict: the default request returns Root double-high, Leaf high-in/low-out, Entry
///   low-in/high-out and Isolated double-low while Helper is mid-range; the custom request
///   echoes weights/thresholds, high-in/low-out has total=2 with only one entry at limit=1,
///   and offset=1 returns the other entry; the historical revision has 5 symbols while the
///   current version has 1; invalid parameters return 400.
#[test]
fn targets_over_uds_() {
    let repo = TestRepo::new_();
    let socket = repo.socket_();
    let server = Server {
        child_: Command::new(env!("CARGO_BIN_EXE_cqb_svr"))
            .arg("--rs-scan")
            .arg("/bin/true")
            .current_dir(repo.path_())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("cqb_svr 应当可以启动"),
    };
    wait_socket_(&socket);

    let mut root = symbol_(DeclKind::Struct, "Root", 10, 1, Vec::new());
    root.visibility = Visibility::Crate;
    let mut leaf = symbol_(DeclKind::Struct, "Leaf", 20, 2, Vec::new());
    leaf.visibility = Visibility::Crate;
    let mut entry = symbol_(DeclKind::Function, "Entry", 30, 3, Vec::new());
    entry.visibility = Visibility::Crate;
    // Helper 保持 Public：内部扇入不足时进入 external_surface。
    let helper = symbol_(DeclKind::Function, "Helper", 40, 4, Vec::new());
    let mut isolated = symbol_(DeclKind::Function, "Isolated", 50, 5, Vec::new());
    isolated.visibility = Visibility::Crate;
    let relation = |source: &SymbolSnapshot<Global>,
                    target: &SymbolSnapshot<Global>,
                    kind: RelationKind,
                    line: u32| RelationSnapshot {
        source: source.id.clone(),
        target: RelationTarget::Symbol(target.id.clone()),
        kind,
        resolution: RelationResolution::Resolved,
        span: span_("src/lib.rs", line),
    };
    let snapshot = Snapshot {
        meta: meta_("targets-a"),
        symbols: vec![
            root.clone(),
            leaf.clone(),
            entry.clone(),
            helper.clone(),
            isolated.clone(),
        ],
        relations: vec![
            relation(&root, &leaf, RelationKind::TypeContains, 60),
            relation(&root, &leaf, RelationKind::TypeRef, 61),
            relation(&entry, &helper, RelationKind::Calls, 62),
            relation(&entry, &root, RelationKind::SignatureDepends, 63),
            relation(&entry, &root, RelationKind::TypeRef, 64),
        ],
        diagnostics: Vec::new(),
    };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/index",
        Some(&encode_json_(&IndexRequest::Snapshot(snapshot))),
        &[],
    );
    assert_eq!(status, 200u16, "快照提交应成功：{body}");

    let decode_targets_ = |body: &str| -> TargetsResponse<Global> {
        cqb_http::wire::decode_json::<TargetsResponse<Global>>(body.as_bytes(), Global)
            .expect("响应应为 TargetsResponse")
    };
    let post_targets_ = |request_json: &str| -> (u16, String) {
        curl_(&socket, "POST", "/targets", Some(request_json), &[])
    };
    let find_entry_ = |response: &TargetsResponse<Global>, path: &str| {
        response
            .groups
            .iter()
            .flat_map(|group| group.entries.iter())
            .find(|entry| entry.hit.symbol.full_path.as_str() == path)
            .cloned()
    };

    let default_request = TargetsRequest::<Global> {
        revision: None,
        scope: None,
        formula: None,
        profiles: None,
        weights: None,
        kinds: None,
        thresholds: None,
        limit: None,
        offset: None,
    };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/targets",
        Some(&encode_json_(&default_request)),
        &[],
    );
    assert_eq!(status, 200u16, "默认 /targets 应成功：{body}");
    let response = decode_targets_(&body);
    assert_eq!(response.algorithm_version.as_str(), "cqb-rs-analyze/targets/2");
    assert_eq!(response.params.formula, TargetFormula::Weighted);
    assert_eq!(response.params.limit, 100u64);
    assert_eq!(response.params.offset, 0u64);
    assert_eq!(response.params.thresholds.fan_in_low, 0.0);
    assert_eq!(response.params.thresholds.fan_in_high, 4.5);
    assert_eq!(response.params.thresholds.fan_out_low, 0.0);
    assert_eq!(response.params.thresholds.fan_out_high, 5.0);
    assert_eq!(response.stats.symbols, 5u64);
    assert_eq!(response.stats.candidates, 5u64);
    assert_eq!(response.stats.resolved_edges, 5u64);
    assert_eq!(response.stats.external_edges, 0u64);
    assert_eq!(response.groups.len(), 5usize);
    assert_eq!(response.groups[0].category, TargetCategory::HighInLowOut);
    assert_eq!(response.groups[0].total, 1u64);
    assert_eq!(response.groups[0].entries.len(), 1usize);
    assert_eq!(
        response.groups[0].entries[0].hit.symbol.full_path.as_str(),
        "demo::Leaf"
    );
    assert_eq!(response.groups[1].category, TargetCategory::LowInHighOut);
    assert_eq!(
        response.groups[1].entries[0].hit.symbol.full_path.as_str(),
        "demo::Entry"
    );
    assert_eq!(response.groups[2].category, TargetCategory::HighInHighOut);
    assert_eq!(
        response.groups[2].entries[0].hit.symbol.full_path.as_str(),
        "demo::Root"
    );
    assert_eq!(response.groups[3].category, TargetCategory::LowInLowOut);
    assert_eq!(
        response.groups[3].entries[0].hit.symbol.full_path.as_str(),
        "demo::Isolated"
    );
    assert_eq!(response.groups[4].category, TargetCategory::ExternalSurface);
    assert_eq!(response.groups[4].total, 1u64);
    assert_eq!(
        response.groups[4].entries[0].hit.symbol.full_path.as_str(),
        "demo::Helper"
    );
    assert!(matches!(
        &response.groups[4].entries[0].hit.symbol.visibility,
        Visibility::Public
    ));
    let root_entry = find_entry_(&response, "demo::Root").expect("Root 应存在");
    assert_eq!(root_entry.fan_in, 4.5);
    assert_eq!(root_entry.fan_out, 5.0);
    assert_eq!(root_entry.fan_in_by_kind["signature_depends"], 3.5);
    assert_eq!(root_entry.fan_in_by_kind["type_ref"], 1.0);

    let mut weights = BTreeMap::new();
    weights.insert(AbsString::from_str_in("calls", Global), 3.0f64);
    let custom_request = TargetsRequest::<Global> {
        revision: None,
        scope: None,
        formula: Some(TargetFormula::Weighted),
        profiles: None,
        weights: Some(weights.clone()),
        kinds: None,
        thresholds: Some(TargetThresholdOverrides {
            fan_in_low: Some(0.0),
            fan_in_high: Some(2.0),
            fan_out_low: Some(0.0),
            fan_out_high: Some(2.0),
        }),
        limit: Some(1u64),
        offset: Some(0u64),
    };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/targets",
        Some(&encode_json_(&custom_request)),
        &[],
    );
    assert_eq!(status, 200u16, "自定义参数 /targets 应成功：{body}");
    let response = decode_targets_(&body);
    assert_eq!(response.params.weights["calls"], 3.0);
    assert_eq!(response.params.thresholds.fan_in_high, 2.0);
    assert_eq!(response.params.thresholds.fan_out_high, 2.0);
    assert_eq!(response.params.limit, 1u64);
    assert_eq!(response.groups[0].category, TargetCategory::HighInLowOut);
    assert_eq!(response.groups[0].total, 2u64);
    assert_eq!(response.groups[0].entries.len(), 1usize);
    assert_eq!(
        response.groups[0].entries[0].hit.symbol.full_path.as_str(),
        "demo::Leaf"
    );
    let entry_target = response
        .groups
        .iter()
        .flat_map(|group| group.entries.iter())
        .find(|entry| entry.hit.symbol.full_path.as_str() == "demo::Entry")
        .expect("Entry 应存在");
    assert_eq!(entry_target.fan_out_by_kind["calls"], 3.0);

    let offset_request = TargetsRequest::<Global> {
        offset: Some(1u64),
        ..custom_request
    };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/targets",
        Some(&encode_json_(&offset_request)),
        &[],
    );
    assert_eq!(status, 200u16, "offset /targets 应成功：{body}");
    let response = decode_targets_(&body);
    assert_eq!(response.groups[0].total, 2u64);
    assert_eq!(response.groups[0].entries.len(), 1usize);
    assert_eq!(
        response.groups[0].entries[0].hit.symbol.full_path.as_str(),
        "demo::Helper"
    );

    let old_request = TargetsRequest::<Global> {
        revision: Some(AbsString::from_str_in("targets-a", Global)),
        scope: None,
        formula: None,
        profiles: None,
        weights: None,
        kinds: None,
        thresholds: None,
        limit: None,
        offset: None,
    };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/targets",
        Some(&encode_json_(&old_request)),
        &[],
    );
    assert_eq!(status, 200u16, "指定版本 /targets 应成功：{body}");
    let response = decode_targets_(&body);
    assert_eq!(response.revision.as_deref(), Some("targets-a"));
    assert_eq!(response.stats.symbols, 5u64);

    let only = symbol_(DeclKind::Function, "Only", 70, 6, Vec::new());
    let second_snapshot = Snapshot {
        meta: meta_("targets-b"),
        symbols: vec![only],
        relations: Vec::new(),
        diagnostics: Vec::new(),
    };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/index",
        Some(&encode_json_(&IndexRequest::Snapshot(second_snapshot))),
        &[],
    );
    assert_eq!(status, 200u16, "第二版快照提交应成功：{body}");
    let current = post_targets_(&encode_json_(&default_request));
    assert_eq!(current.0, 200u16, "当前版本 /targets 应成功：{}", current.1);
    let response = decode_targets_(&current.1);
    assert_eq!(response.stats.symbols, 1u64);
    assert_eq!(response.stats.candidates, 1u64);

    for (invalid, expected) in [
        (
            r#"{"weights":{"bogus":1.0}}"#,
            "weights 包含未知关系种类",
        ),
        (r#"{"weights":{"calls":-1.0}}"#, "权重"),
        (r#"{"kinds":["bogus"]}"#, "error"),
        (r#"{"formula":"bogus"}"#, "error"),
        (
            r#"{"thresholds":{"fan_in_low":2.0,"fan_in_high":1.0}}"#,
            "阈值 fan_in",
        ),
    ] {
        let (status, body) = post_targets_(invalid);
        assert_eq!(status, 400u16, "非法 /targets 请求应返回 400：{body}");
        assert!(
            body.contains(expected),
            "错误响应应包含 {expected:?}：{body}"
        );
    }

    drop(server);
}

/// 测试目标：`/targets` 的作用域（production/test/all）、cfg 条件持久化、external_surface
/// 与多档位共识字段通过 UDS 正确工作。
/// Test goal: `/targets` scopes (production/test/all), persisted cfg conditions,
/// external_surface and multi-profile consensus fields work over UDS.
///
/// - 手段：提交含 `#[cfg(test)]` 条件（TestFn）、测试入口（TestEntry）、生产函数（Prod）
///   与公开无引用函数（PubSurface）的快照；分别以 production/test/all 与
///   default/structural/call_usage 档位请求，并发送非法 scope/profile/空 profiles 请求。
/// - 判定：production 排除测试边且 PubSurface 进入 external_surface；test 只把 test-only
///   符号列为候选，TestEntry 进入 external_surface；各档位 measures 数量为 3、infra
///   字段与 instability 存在；未知 scope/profile 与空 profiles 返回 400。
/// - Method: submit a snapshot with `#[cfg(test)]` TestFn, test entry TestEntry,
///   production Prod and public unreferenced PubSurface; request production/test/all and
///   profile combinations, plus invalid scope/profile/empty-profiles requests.
/// - Verdict: production excludes test edges and places PubSurface in external_surface;
///   test lists only test-only candidates and places TestEntry in external_surface; each
///   entry has 3 profile measures and instability; invalid scope/profile and empty
///   profiles return 400.
#[test]
fn targets_scopes_and_profiles_over_uds_() {
    let repo = TestRepo::new_();
    let socket = repo.socket_();
    let server = Server {
        child_: Command::new(env!("CARGO_BIN_EXE_cqb_svr"))
            .arg("--rs-scan")
            .arg("/bin/true")
            .current_dir(repo.path_())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("cqb_svr 应当可以启动"),
    };
    wait_socket_(&socket);

    let mut prod = symbol_(DeclKind::Function, "Prod", 10, 1, Vec::new());
    prod.visibility = Visibility::Crate;
    let mut test_fn = symbol_(DeclKind::Function, "TestFn", 20, 2, Vec::new());
    test_fn.visibility = Visibility::Private;
    test_fn.cfg = Some(CfgCondition {
        conditions: vec![AbsString::from_str_in("test", Global)],
        test_entry: false,
    });
    let mut test_entry = symbol_(DeclKind::Function, "TestEntry", 30, 3, Vec::new());
    test_entry.visibility = Visibility::Private;
    test_entry.cfg = Some(CfgCondition {
        conditions: vec![AbsString::from_str_in("test", Global)],
        test_entry: true,
    });
    let pub_surface = symbol_(DeclKind::Function, "PubSurface", 40, 4, Vec::new());
    let relation = |source: &SymbolSnapshot<Global>,
                    target: &SymbolSnapshot<Global>,
                    line: u32| RelationSnapshot {
        source: source.id.clone(),
        target: RelationTarget::Symbol(target.id.clone()),
        kind: RelationKind::Calls,
        resolution: RelationResolution::Resolved,
        span: span_("src/lib.rs", line),
    };
    let snapshot = Snapshot {
        meta: meta_("targets-scope-a"),
        symbols: vec![
            prod.clone(),
            test_fn.clone(),
            test_entry.clone(),
            pub_surface.clone(),
        ],
        relations: vec![
            relation(&test_fn, &prod, 50),
            relation(&test_entry, &prod, 51),
        ],
        diagnostics: Vec::new(),
    };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/index",
        Some(&encode_json_(&IndexRequest::Snapshot(snapshot))),
        &[],
    );
    assert_eq!(status, 200u16, "快照提交应成功：{body}");

    let decode_targets_ = |body: &str| -> TargetsResponse<Global> {
        cqb_http::wire::decode_json::<TargetsResponse<Global>>(body.as_bytes(), Global)
            .expect("响应应为 TargetsResponse")
    };
    let thresholds = Some(TargetThresholdOverrides {
        fan_in_low: Some(0.0),
        fan_in_high: Some(1.0),
        fan_out_low: Some(0.0),
        fan_out_high: Some(1.0),
    });
    let request = |scope: TargetScope, profiles: Option<Vec<TargetProfile>>| TargetsRequest::<Global> {
        revision: None,
        scope: Some(scope),
        formula: None,
        profiles,
        weights: None,
        kinds: None,
        thresholds,
        limit: None,
        offset: None,
    };
    let post_targets_ = |request: &TargetsRequest<Global>| -> (u16, String) {
        curl_(
            &socket,
            "POST",
            "/targets",
            Some(&encode_json_(request)),
            &[],
        )
    };
    let find_category_ = |response: &TargetsResponse<Global>, path: &str| {
        response
            .groups
            .iter()
            .find(|group| {
                group
                    .entries
                    .iter()
                    .any(|entry| entry.hit.symbol.full_path.as_str() == path)
            })
            .map(|group| group.category)
    };

    let production = request(TargetScope::Production, None);
    let (status, body) = post_targets_(&production);
    assert_eq!(status, 200u16, "production 请求应成功：{body}");
    let response = decode_targets_(&body);
    assert_eq!(response.params.scope, TargetScope::Production);
    assert_eq!(response.params.profiles.len(), 1usize);
    assert_eq!(response.params.profiles[0], TargetProfile::Default);
    assert_eq!(response.stats.symbols, 2u64);
    assert_eq!(response.stats.candidates, 2u64);
    assert_eq!(response.stats.resolved_edges, 0u64);
    assert_eq!(
        find_category_(&response, "demo::PubSurface"),
        Some(TargetCategory::ExternalSurface)
    );
    assert_eq!(
        find_category_(&response, "demo::Prod"),
        Some(TargetCategory::LowInLowOut)
    );
    assert!(find_category_(&response, "demo::TestFn").is_none());

    let test = request(TargetScope::Test, None);
    let (status, body) = post_targets_(&test);
    assert_eq!(status, 200u16, "test 请求应成功：{body}");
    let response = decode_targets_(&body);
    assert_eq!(response.params.scope, TargetScope::Test);
    assert_eq!(response.stats.candidates, 2u64);
    assert_eq!(
        find_category_(&response, "demo::TestFn"),
        Some(TargetCategory::LowInHighOut)
    );
    assert_eq!(
        find_category_(&response, "demo::TestEntry"),
        Some(TargetCategory::ExternalSurface)
    );
    assert!(find_category_(&response, "demo::Prod").is_none());

    let all = request(TargetScope::All, None);
    let (status, body) = post_targets_(&all);
    assert_eq!(status, 200u16, "all 请求应成功：{body}");
    let response = decode_targets_(&body);
    assert_eq!(response.stats.candidates, 4u64);
    assert_eq!(
        find_category_(&response, "demo::Prod"),
        Some(TargetCategory::HighInLowOut)
    );

    let profiles = request(
        TargetScope::Production,
        Some(vec![
            TargetProfile::Default,
            TargetProfile::Structural,
            TargetProfile::CallUsage,
        ]),
    );
    let (status, body) = post_targets_(&profiles);
    assert_eq!(status, 200u16, "多档位请求应成功：{body}");
    let response = decode_targets_(&body);
    assert_eq!(response.params.profiles.len(), 3usize);
    let entry = response
        .groups
        .iter()
        .flat_map(|group| group.entries.iter())
        .find(|entry| entry.hit.symbol.full_path.as_str() == "demo::Prod")
        .expect("Prod 应存在");
    assert_eq!(entry.profile_measures.len(), 3usize);
    assert!(entry.instability.is_finite());
    assert!(entry.category_support >= 0.0 && entry.category_support <= 1.0);
    assert!(entry.consensus_rank >= 1u64);

    for invalid in [
        r#"{"scope":"bogus"}"#,
        r#"{"profiles":["bogus"]}"#,
        r#"{"profiles":[]}"#,
    ] {
        let (status, body) = curl_(
            &socket,
            "POST",
            "/targets",
            Some(invalid),
            &[],
        );
        assert_eq!(status, 400u16, "非法 /targets 参数应返回 400：{body}");
        assert!(body.contains("\"error\""), "错误响应应包含 error：{body}");
    }

    drop(server);
}

/// 测试目标：异步分析任务接口支持提交、轮询、结果读取、版本级缓存、latest 与取消/错误路径。
/// Test goal: the async analysis job API supports submission, polling, result retrieval,
/// version-based caching, latest and cancel/error paths.
///
/// - 手段：启动 cqb_svr（指定 cqb_graph），提交带语义关系/标签的快照，POST `/analysis/jobs`
///   并轮询状态，读取 JSON/SARIF，重复提交验证缓存命中，`/analysis/latest` 读取缓存，再提交新
///   版本验证缓存失效；同时检查 malformed 请求、未知任务与 DELETE。
/// - 判定：任务成功完成且报告含 v2 schema/leiden/clusters/suggested_domain；重复请求返回
///   cached=true；新版本返回 cached=false；latest 返回报告；JSON/SARIF HTTP 200；错误路径
///   返回 400/404；DELETE 已完成任务返回 200。
/// - Method: start cqb_svr with an explicit cqb_graph, submit a snapshot with semantic
///   relations/tags, POST `/analysis/jobs` and poll, read JSON/SARIF, resubmit to verify cache
///   hit, read `/analysis/latest`, then submit a new version to verify cache invalidation; also
///   check malformed requests, unknown jobs and DELETE.
/// - Verdict: the job succeeds and the report contains v2 schema/leiden/clusters/suggested_domain;
///   repeated requests return cached=true; a new version returns cached=false; latest returns
///   the report; JSON/SARIF return HTTP 200; error paths return 400/404; DELETE of a completed
///   job returns 200.
#[test]
fn analysis_jobs_over_uds_() {
    let repo = TestRepo::new_();
    let socket = repo.socket_();
    let server_bin = PathBuf::from(env!("CARGO_BIN_EXE_cqb_svr"));
    let cqb_navi_bin = server_bin
        .parent()
        .expect("服务二进制应有父目录")
        .join("cqb_navi");
    assert!(
        cqb_navi_bin.exists(),
        "cqb_navi 应存在于服务二进制同目录：{}",
        cqb_navi_bin.display()
    );
    let server = Server {
        child_: Command::new(&server_bin)
            .arg("--rs-scan")
            .arg("/bin/true")
            .arg("--cqb-navi")
            .arg(&cqb_navi_bin)
            .current_dir(repo.path_())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("cqb_svr 应当可以启动"),
    };
    wait_socket_(&socket);

    let a = symbol_(
        DeclKind::Struct,
        "TypeA",
        10,
        1,
        vec![
            tag_(
                TagKind::User,
                MetaLabel::Arch(ArchLabel::Layer),
                Some("model_layer"),
                1,
            ),
            tag_(
                TagKind::User,
                MetaLabel::Arch(ArchLabel::Domain),
                Some("core"),
                2,
            ),
            tag_(
                TagKind::User,
                MetaLabel::Arch(ArchLabel::Ability),
                Some("flow"),
                3,
            ),
        ],
    );
    let b = symbol_(
        DeclKind::Struct,
        "TypeB",
        20,
        2,
        vec![tag_(
            TagKind::User,
            MetaLabel::Arch(ArchLabel::Domain),
            Some("core"),
            4,
        )],
    );
    let c = symbol_(DeclKind::Struct, "TypeC", 25, 5, Vec::new());
    let f = symbol_(DeclKind::Function, "FnF", 30, 3, Vec::new());
    let relation = |source: &SymbolSnapshot<Global>,
                    target: RelationTarget<Global>,
                    kind: RelationKind,
                    resolution: RelationResolution,
                    line: u32| RelationSnapshot {
        source: source.id.clone(),
        target,
        kind,
        resolution,
        span: span_("src/lib.rs", line),
    };
    let snapshot = Snapshot {
        meta: meta_("eeee"),
        symbols: vec![a.clone(), b.clone(), c.clone(), f.clone()],
        relations: vec![
            relation(
                &a,
                RelationTarget::Symbol(b.id.clone()),
                RelationKind::TypeContains,
                RelationResolution::Resolved,
                40,
            ),
            relation(
                &a,
                RelationTarget::Symbol(c.id.clone()),
                RelationKind::TypeContains,
                RelationResolution::Resolved,
                41,
            ),
            relation(
                &f,
                RelationTarget::Symbol(b.id.clone()),
                RelationKind::SignatureDepends,
                RelationResolution::Resolved,
                42,
            ),
        ],
        diagnostics: Vec::new(),
    };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/index",
        Some(&encode_json_(&IndexRequest::Snapshot(snapshot))),
        &[],
    );
    assert_eq!(status, 200u16, "快照提交应成功：{body}");

    let request_json = serde_json::json!({
        "revision": null,
        "params": {
            "cluster": "leiden",
            "seed": 7,
            "cochange_commits": 0,
            "entry_symbols": ["demo::TypeA"],
        },
        "contract": null,
    });
    let request_body = serde_json::to_string(&request_json).expect("请求应可编码");
    let (status, body) = curl_(
        &socket,
        "POST",
        "/analysis/jobs",
        Some(&request_body),
        &[],
    );
    assert_eq!(status, 202u16, "任务提交应返回 202：{body}");
    let submitted: serde_json::Value =
        serde_json::from_str(&body).expect("提交响应应为 JSON");
    let job_id = submitted["job_id"]
        .as_str()
        .expect("提交响应应包含 job_id")
        .to_string();
    assert_eq!(submitted["status"], "queued");
    assert_eq!(submitted["cached"], false);
    assert_eq!(submitted["algorithm_version"], "cqb-analysis/2");

    let mut current = submitted;
    for _ in 0..300usize {
        let status_name = current["status"].as_str().unwrap_or("");
        if status_name == "succeeded" {
            break;
        }
        assert!(
            !matches!(status_name, "failed" | "cancelled"),
            "任务不应失败：{current}"
        );
        std::thread::sleep(Duration::from_millis(50));
        let (code, body) = curl_(
            &socket,
            "GET",
            &format!("/analysis/jobs/{job_id}"),
            None,
            &[],
        );
        assert_eq!(code, 200u16, "任务状态查询应成功：{body}");
        current = serde_json::from_str(&body).expect("任务状态应为 JSON");
    }
    assert_eq!(current["status"], "succeeded", "任务应完成：{current}");

    let (status, body) = curl_(
        &socket,
        "GET",
        &format!("/analysis/jobs/{job_id}/result?format=json"),
        None,
        &[],
    );
    assert_eq!(status, 200u16, "JSON 结果应可读取：{body}");
    let report: serde_json::Value =
        serde_json::from_str(&body).expect("结果应为 JSON");
    assert_eq!(report["schema"], "cqb-architecture-report/v2");
    assert_eq!(report["community"]["algorithm"], "leiden");
    assert_eq!(report["cluster_algorithm"], "leiden");
    assert_eq!(report["revision"], "v1");
    assert!(
        report["clusters"]
            .as_array()
            .is_some_and(|clusters| !clusters.is_empty())
    );
    assert!(
        report["suggested_domain"]
            .as_array()
            .is_some_and(|items| {
                items
                    .iter()
                    .any(|item| item["type"].as_str() == Some("demo::TypeC"))
            }),
        "无标签类型应出现在 suggested_domain：{}",
        report["suggested_domain"]
    );
    let (status, body) = curl_(
        &socket,
        "GET",
        &format!("/analysis/jobs/{job_id}/result?format=sarif"),
        None,
        &[],
    );
    assert_eq!(status, 200u16, "SARIF 结果应可读取：{body}");
    let sarif: serde_json::Value =
        serde_json::from_str(&body).expect("SARIF 结果应为 JSON");
    assert_eq!(sarif["version"], "2.1.0");

    let (status, body) = curl_(
        &socket,
        "POST",
        "/analysis/jobs",
        Some(&request_body),
        &[],
    );
    assert_eq!(status, 200u16, "同版本同参数应命中缓存：{body}");
    let cached: serde_json::Value =
        serde_json::from_str(&body).expect("缓存响应应为 JSON");
    assert_eq!(cached["cached"], true);
    assert_eq!(cached["status"], "succeeded");
    assert_eq!(cached["version_id"], 1);

    let (status, body) = curl_(
        &socket,
        "GET",
        "/analysis/latest",
        None,
        &[],
    );
    assert_eq!(status, 200u16, "latest 应返回缓存报告：{body}");
    assert!(body.contains("cqb-architecture-report/v2"));

    let params_path = repo.path_().join("params.json");
    std::fs::write(
        &params_path,
        serde_json::to_string(&request_json["params"]).expect("参数应可编码"),
    )
    .expect("写入参数文件应成功");
    let async_report = repo.path_().join("async-report.json");
    let output = Command::new(&cqb_navi_bin)
        .arg("--socket")
        .arg(&socket)
        .arg("--async")
        .arg("--report")
        .arg(&async_report)
        .arg("--params")
        .arg(&params_path)
        .arg("--format")
        .arg("json")
        .output()
        .expect("cqb_navi 应可执行");
    assert!(
        output.status.success(),
        "cqb_navi --async 应成功：{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let async_text =
        std::fs::read_to_string(&async_report).expect("异步报告应写入文件");
    let async_report: serde_json::Value =
        serde_json::from_str(&async_text).expect("异步报告应为 JSON");
    assert_eq!(async_report["schema"], "cqb-architecture-report/v2");
    assert_eq!(async_report["community"]["algorithm"], "leiden");

    let (status, body) = curl_(
        &socket,
        "GET",
        &format!("/analysis/jobs/{job_id}/result?format=xml"),
        None,
        &[],
    );
    assert_eq!(status, 400u16, "非法 format 应返回 400：{body}");
    let (status, body) = curl_(
        &socket,
        "POST",
        "/analysis/jobs",
        Some("{\"params\":[]}"),
        &[],
    );
    assert_eq!(status, 400u16, "非法 params 应返回 400：{body}");
    let (status, _) = curl_(
        &socket,
        "GET",
        "/analysis/jobs/missing",
        None,
        &[],
    );
    assert_eq!(status, 404u16, "未知任务应返回 404");
    let (status, body) = curl_(
        &socket,
        "DELETE",
        &format!("/analysis/jobs/{job_id}"),
        None,
        &[],
    );
    assert_eq!(status, 200u16, "DELETE 应成功：{body}");

    let second = Snapshot {
        meta: meta_("ffff"),
        symbols: vec![a, b, c, f],
        relations: Vec::new(),
        diagnostics: Vec::new(),
    };
    let (status, body) = curl_(
        &socket,
        "POST",
        "/index",
        Some(&encode_json_(&IndexRequest::Snapshot(second))),
        &[],
    );
    assert_eq!(status, 200u16, "第二版本快照提交应成功：{body}");
    let (status, body) = curl_(
        &socket,
        "POST",
        "/analysis/jobs",
        Some(&request_body),
        &[],
    );
    assert_eq!(status, 202u16, "新版本应重新计算：{body}");
    let fresh: serde_json::Value =
        serde_json::from_str(&body).expect("新任务响应应为 JSON");
    assert_eq!(fresh["cached"], false);
    assert_ne!(fresh["version_id"], cached["version_id"]);

    drop(server);
}
