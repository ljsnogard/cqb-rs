//! `cqb_svr` 的 curl over UDS 集成测试：验证 curl 发出的 HTTP 请求可被正确处理。

use std::{
    alloc::Global,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

use abs_denco::{driver::sync::XtWriteEncode as _, message::TrEncode as _};
use abs_str::String as AbsString;
use cqb_core::{
    indexing::{
        DeclId, DeclKind, DeclSnapshot, IndexOp, IndexUpdate, SourcePos, SourceSpan, TagKind,
        TagOccurrence, TextRange,
    },
    labels::{ArchLabel, MetaLabel, RoleLabel},
};
use json_denco::message::{JsonEncoder, JsonFormatConfig};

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

/// 构造一个用于索引的源码位置。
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
    span: SourceSpan<Global>,
) -> TagOccurrence<Global> {
    TagOccurrence {
        kind,
        meta,
        label: label.map(|text| AbsString::from_str_in(text, Global)),
        span,
    }
}

/// 构造一条声明快照。
fn snapshot_(
    kind: DeclKind,
    name: &str,
    line: u32,
    fingerprint: u64,
    tags: Vec<TagOccurrence<Global>>,
) -> DeclSnapshot<Global> {
    DeclSnapshot {
        id: DeclId {
            file: AbsString::from_str_in("src/lib.rs", Global),
            kind,
            path: vec![AbsString::from_str_in(name, Global)],
        },
        name: Some(AbsString::from_str_in(name, Global)),
        span: span_("src/lib.rs", line),
        tags,
        fingerprint,
    }
}

/// 用 json_denco 编码索引更新为 JSON 文本。
fn encode_update_(update: &IndexUpdate<Global>) -> String {
    let config = JsonFormatConfig::compact_default();
    let generator = update.encoder_with_ctx(config.message);
    let mut encoder = JsonEncoder::new(generator, config);
    let mut out = Vec::new();
    let mut window = [0u8; 8192usize];
    out.encode::<IndexUpdate<Global>, _>(&mut encoder, &mut window)
        .expect("JSON 编码应当成功");
    String::from_utf8(out).expect("JSON 应为 UTF-8")
}

/// 测试目标：用真实 curl 通过 UDS 发送索引更新与查询，覆盖 AND/OR/NOT、错误处理与
/// Expect: 100-continue。
/// Test goal: use real curl over UDS for index updates and queries, covering AND/OR/NOT,
/// error handling and `Expect: 100-continue`.
///
/// - 手段：在带 `.git` 的临时仓库启动 cqb_svr（rs_scan 用 `/bin/true` 占位），用 curl
///   发送 `POST /index` 与多组 `POST /query`、`GET /health`，并显式带
///   `Expect: 100-continue` 头发送请求。
/// - 判定：索引前后 health 的 `items` 正确；`define`、`domain label`、
///   `display OR define`、`domain -display` 等查询命中符合预期；非法查询返回 400；
///   最后删除文件后命中清空。
/// - Method: start cqb_svr in a temp repo with `.git` (rs_scan stubbed by `/bin/true`),
///   send `POST /index`, several `POST /query` requests and `GET /health` via curl,
///   including a request with an explicit `Expect: 100-continue` header.
/// - Verdict: `health.items` is correct before and after indexing; queries such as
///   `define`, `domain label`, `display OR define` and `domain -display` return expected
///   hits; malformed queries return 400; removing the file clears hits.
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
    assert!(body.contains("\"items\":0"), "初始索引应为空：{body}");

    let demo = snapshot_(
        DeclKind::Struct,
        "Demo",
        10,
        1,
        vec![
            tag_(
                TagKind::Meta,
                MetaLabel::Role(RoleLabel::Define),
                None,
                span_("src/lib.rs", 1),
            ),
            tag_(
                TagKind::User,
                MetaLabel::Arch(ArchLabel::Domain),
                Some("label"),
                span_("src/lib.rs", 2),
            ),
        ],
    );
    let show = snapshot_(
        DeclKind::Function,
        "show",
        20,
        2,
        vec![
            tag_(
                TagKind::User,
                MetaLabel::Arch(ArchLabel::Ability),
                Some("display"),
                span_("src/lib.rs", 3),
            ),
            tag_(
                TagKind::User,
                MetaLabel::Arch(ArchLabel::Domain),
                Some("label"),
                span_("src/lib.rs", 4),
            ),
        ],
    );
    let update = IndexUpdate {
        ops: vec![IndexOp::Upsert(demo), IndexOp::Upsert(show)],
    };
    let update_json = encode_update_(&update);
    let (status, body) = curl_(
        &socket,
        "POST",
        "/index",
        Some(&update_json),
        &["-H", "Expect: 100-continue"],
    );
    assert_eq!(status, 200u16, "索引更新应成功：{body}");
    assert!(body.contains("\"applied\":2"), "应应用 2 条操作：{body}");

    let (status, body) = curl_(&socket, "GET", "/health", None, &[]);
    assert_eq!(status, 200u16);
    assert!(body.contains("\"items\":2"), "应索引 2 条声明：{body}");

    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(r#"{"query":"define"}"#),
        &[],
    );
    assert_eq!(status, 200u16);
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
        Some(r#"{"query":"domain label"}"#),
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
        Some(r#"{"query":"display OR define"}"#),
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
        Some(r#"{"query":"domain -display"}"#),
        &[],
    );
    assert_eq!(status, 200u16);
    assert!(
        body.contains("\"Demo\""),
        "domain -display 应命中 Demo：{body}"
    );
    assert!(
        !body.contains("\"show\""),
        "show 含 display 应被排除：{body}"
    );

    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(r#"{"query":"(define OR display) AND label"}"#),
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
        Some(r#"{"query":"define AND"}"#),
        &[],
    );
    assert_eq!(status, 400u16, "非法查询应返回 400：{body}");
    assert!(
        body.contains("\"error\""),
        "错误响应应包含 error 字段：{body}"
    );

    let remove = IndexUpdate {
        ops: vec![IndexOp::RemoveFile(AbsString::from_str_in(
            "src/lib.rs",
            Global,
        ))],
    };
    let remove_json = encode_update_(&remove);
    let (status, body) = curl_(&socket, "POST", "/index", Some(&remove_json), &[]);
    assert_eq!(status, 200u16, "删除文件应成功：{body}");
    let (status, body) = curl_(
        &socket,
        "POST",
        "/query",
        Some(r#"{"query":"define"}"#),
        &[],
    );
    assert_eq!(status, 200u16);
    assert!(body.contains("\"hits\":[]"), "删除后应无命中：{body}");

    drop(server);
}
