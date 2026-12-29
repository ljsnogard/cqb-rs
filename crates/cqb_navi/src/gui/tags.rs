//! GUI 的用户标签词汇表、出现位置与缺失标签请求及结果转换。

use std::{
    alloc::Global,
    path::{Path, PathBuf},
};

use cqb_core::{
    indexing::{
        DeclKind, TagAction, TagGapRequest, TagGapResponse, TagListRequest, TagListResponse,
        TagOccurrenceEntry, TagOccurrenceRequest, TagOccurrenceResponse, TagReviewRequest,
        TagReviewResponse, TagStatus, TagVocabularyLockRequest, TagVocabularyLockResponse,
    },
    labels::MetaLabel,
};
use cqb_http::client::UdsClient;

use super::search::{decode_error_, resolve_file_};

/// 当前选中的用户标签，用于查看出现位置。
#[derive(Clone, PartialEq, Eq)]
pub(super) struct TagSelection_ {
    /// 元标签类别。
    pub(super) meta_: MetaLabel,
    /// 用户标签名。
    pub(super) label_: String,
}

/// 列表中的一个唯一用户标签。
#[derive(Clone)]
pub(super) struct TagItem_ {
    /// 列表稳定编号。
    pub(super) id_: u64,
    /// 元标签类别。
    pub(super) meta_: MetaLabel,
    /// 用户标签名。
    pub(super) label_: String,
    /// 标签显示文本。
    pub(super) tag_text_: String,
    /// 批准状态。
    pub(super) status_: TagStatus,
    /// 所查版本中的出现次数。
    pub(super) occurrences_: u64,
    /// 是否已经收录在用户标签词汇表中。
    pub(super) in_vocabulary_: bool,
}

impl PartialEq for TagItem_ {
    fn eq(&self, other: &Self) -> bool {
        self.id_ == other.id_
            && self.meta_ == other.meta_
            && self.label_ == other.label_
            && self.tag_text_ == other.tag_text_
            && self.status_ == other.status_
            && self.occurrences_ == other.occurrences_
            && self.in_vocabulary_ == other.in_vocabulary_
    }
}

/// 列表中的一条标签出现位置。
#[derive(Clone)]
pub(super) struct OccurrenceItem_ {
    /// 列表稳定编号。
    pub(super) id_: u64,
    /// 符号全路径。
    pub(super) title_: String,
    /// 符号种类名。
    pub(super) kind_: String,
    /// 该标签当前批准状态。
    pub(super) status_: TagStatus,
    /// 点击后打开的绝对文件路径。
    pub(super) file_: PathBuf,
    /// 标签起始行号。
    pub(super) line_: u32,
}

impl PartialEq for OccurrenceItem_ {
    fn eq(&self, other: &Self) -> bool {
        self.id_ == other.id_
            && self.title_ == other.title_
            && self.kind_ == other.kind_
            && self.status_ == other.status_
            && self.file_ == other.file_
            && self.line_ == other.line_
    }
}

/// 列表中的一条缺失标签记录。
#[derive(Clone)]
pub(super) struct GapItem_ {
    /// 列表稳定编号。
    pub(super) id_: u64,
    /// 符号全路径。
    pub(super) title_: String,
    /// 符号种类名。
    pub(super) kind_: String,
    /// 缺少的标签类别说明。
    pub(super) missing_: String,
    /// 点击后打开的绝对文件路径。
    pub(super) file_: PathBuf,
    /// 符号起始行号。
    pub(super) line_: u32,
}

impl PartialEq for GapItem_ {
    fn eq(&self, other: &Self) -> bool {
        self.id_ == other.id_
            && self.title_ == other.title_
            && self.kind_ == other.kind_
            && self.missing_ == other.missing_
            && self.file_ == other.file_
            && self.line_ == other.line_
    }
}

/// 标签词汇表响应摘要。
pub(super) struct TagListResult_ {
    /// 当前页条目。
    pub(super) items_: Vec<TagItem_>,
    /// 满足条件的总数。
    pub(super) total_: u64,
    /// 词汇表是否锁定。
    pub(super) locked_: bool,
}

/// 标签审核响应摘要。
pub(super) struct TagReviewResult_ {
    /// 审核后的状态；删除后为空。
    pub(super) status_: Option<TagStatus>,
    /// 词汇表是否锁定。
    pub(super) locked_: bool,
}

/// 出现位置响应摘要。
pub(super) struct OccurrenceResult_ {
    /// 当前页条目。
    pub(super) items_: Vec<OccurrenceItem_>,
    /// 满足条件的总数。
    pub(super) total_: u64,
}

/// 缺失标签响应摘要。
pub(super) struct TagGapResult_ {
    /// 当前页条目。
    pub(super) items_: Vec<GapItem_>,
    /// 满足条件的总数。
    pub(super) total_: u64,
}

/// 返回标签状态的界面显示文本。
pub(super) fn status_label_(status: TagStatus) -> &'static str {
    match status {
        TagStatus::Pending => "待审",
        TagStatus::Approved => "已批准",
    }
}

/// 把用户标签格式化为界面显示文本。
pub(super) fn tag_text_(meta: MetaLabel, label: &str) -> String {
    if meta.category_name() == "arch" {
        format!("@{} {}", meta.value_name(), label)
    } else {
        format!("@{} {}", meta.meta_tag_name(), label)
    }
}

/// 把元标签类别格式化为界面显示文本（用于缺失标签）。
fn meta_text_(meta: MetaLabel) -> String {
    if meta.category_name() == "arch" {
        format!("@{}", meta.value_name())
    } else {
        format!("@{}", meta.meta_tag_name())
    }
}

/// 通过 `/tags` 读取用户标签词汇表与未收录标签。
pub(super) fn list_(
    socket: &Path,
    workspace: &Path,
    status: Option<TagStatus>,
    limit: u64,
) -> Result<TagListResult_, String> {
    let runtime = compio::runtime::Runtime::new()
        .map_err(|error| format!("创建 compio 运行时失败：{error}"))?;
    runtime.block_on(async {
        let request = TagListRequest::<Global> {
            revision: None,
            status,
            limit: Some(limit),
            offset: None,
        };
        let body = cqb_http::wire::encode_json(&request)
            .map_err(|error| format!("编码标签列表请求失败：{error}"))?;
        let client = UdsClient::new(socket);
        let response = client
            .post("/tags", &body)
            .await
            .map_err(|error| format!("连接 cqb_svr 失败：{error}"))?;
        if !(200u16..300u16).contains(&response.status) {
            return Err(decode_error_(&response.body, response.status));
        }
        let response: TagListResponse<Global> =
            cqb_http::wire::decode_json(&response.body, Global)
                .map_err(|error| format!("解析标签列表响应失败：{error}"))?;
        Ok(tag_list_result_(response, workspace))
    })
}

/// 通过 `/tags/review` 批准或删除一个词汇表标签。
pub(super) fn review_(
    socket: &Path,
    meta: MetaLabel,
    label: &str,
    action: TagAction,
) -> Result<TagReviewResult_, String> {
    let runtime = compio::runtime::Runtime::new()
        .map_err(|error| format!("创建 compio 运行时失败：{error}"))?;
    runtime.block_on(async {
        let request = TagReviewRequest::<Global> {
            meta,
            label: abs_str::String::from_str_in(label, Global),
            action,
        };
        let body = cqb_http::wire::encode_json(&request)
            .map_err(|error| format!("编码标签审核请求失败：{error}"))?;
        let client = UdsClient::new(socket);
        let response = client
            .post("/tags/review", &body)
            .await
            .map_err(|error| format!("连接 cqb_svr 失败：{error}"))?;
        if !(200u16..300u16).contains(&response.status) {
            return Err(decode_error_(&response.body, response.status));
        }
        let response: TagReviewResponse<Global> =
            cqb_http::wire::decode_json(&response.body, Global)
                .map_err(|error| format!("解析标签审核响应失败：{error}"))?;
        Ok(TagReviewResult_ {
            status_: response.status,
            locked_: response.locked,
        })
    })
}

/// 通过 `/tags/lock` 锁定或解锁用户标签词汇表。
pub(super) fn lock_(socket: &Path, locked: bool) -> Result<bool, String> {
    let runtime = compio::runtime::Runtime::new()
        .map_err(|error| format!("创建 compio 运行时失败：{error}"))?;
    runtime.block_on(async {
        let request = TagVocabularyLockRequest { locked };
        let body = cqb_http::wire::encode_json(&request)
            .map_err(|error| format!("编码词汇表锁定请求失败：{error}"))?;
        let client = UdsClient::new(socket);
        let response = client
            .post("/tags/lock", &body)
            .await
            .map_err(|error| format!("连接 cqb_svr 失败：{error}"))?;
        if !(200u16..300u16).contains(&response.status) {
            return Err(decode_error_(&response.body, response.status));
        }
        let response: TagVocabularyLockResponse =
            cqb_http::wire::decode_json(&response.body, Global)
                .map_err(|error| format!("解析词汇表锁定响应失败：{error}"))?;
        Ok(response.locked)
    })
}

/// 通过 `/tags/occurrences` 读取某个用户标签的出现位置。
pub(super) fn occurrences_(
    socket: &Path,
    workspace: &Path,
    meta: MetaLabel,
    label: &str,
    limit: u64,
) -> Result<OccurrenceResult_, String> {
    let runtime = compio::runtime::Runtime::new()
        .map_err(|error| format!("创建 compio 运行时失败：{error}"))?;
    runtime.block_on(async {
        let request = TagOccurrenceRequest::<Global> {
            revision: None,
            meta,
            label: abs_str::String::from_str_in(label, Global),
            limit: Some(limit),
            offset: None,
        };
        let body = cqb_http::wire::encode_json(&request)
            .map_err(|error| format!("编码出现位置请求失败：{error}"))?;
        let client = UdsClient::new(socket);
        let response = client
            .post("/tags/occurrences", &body)
            .await
            .map_err(|error| format!("连接 cqb_svr 失败：{error}"))?;
        if !(200u16..300u16).contains(&response.status) {
            return Err(decode_error_(&response.body, response.status));
        }
        let response: TagOccurrenceResponse<Global> =
            cqb_http::wire::decode_json(&response.body, Global)
                .map_err(|error| format!("解析出现位置响应失败：{error}"))?;
        Ok(occurrence_result_(response, workspace))
    })
}

/// 通过 `/tags/gaps` 查询缺失标签。
pub(super) fn gaps_(
    socket: &Path,
    workspace: &Path,
    kinds: Vec<DeclKind>,
    required: Vec<MetaLabel>,
    limit: u64,
) -> Result<TagGapResult_, String> {
    let runtime = compio::runtime::Runtime::new()
        .map_err(|error| format!("创建 compio 运行时失败：{error}"))?;
    runtime.block_on(async {
        let request = TagGapRequest::<Global> {
            revision: None,
            kinds,
            required,
            limit: Some(limit),
            offset: None,
        };
        let body = cqb_http::wire::encode_json(&request)
            .map_err(|error| format!("编码缺失标签请求失败：{error}"))?;
        let client = UdsClient::new(socket);
        let response = client
            .post("/tags/gaps", &body)
            .await
            .map_err(|error| format!("连接 cqb_svr 失败：{error}"))?;
        if !(200u16..300u16).contains(&response.status) {
            return Err(decode_error_(&response.body, response.status));
        }
        let response: TagGapResponse<Global> =
            cqb_http::wire::decode_json(&response.body, Global)
                .map_err(|error| format!("解析缺失标签响应失败：{error}"))?;
        Ok(gap_result_(response, workspace))
    })
}

/// 把标签词汇表响应转换为界面条目。
fn tag_list_result_(response: TagListResponse<Global>, _workspace: &Path) -> TagListResult_ {
    let total_ = response.total;
    let locked_ = response.locked;
    let items_ = response
        .entries
        .into_iter()
        .enumerate()
        .map(|(index, entry)| {
            let label_ = entry.label.as_str().to_owned();
            let tag_text_ = tag_text_(entry.meta, &label_);
            TagItem_ {
                id_: index as u64,
                meta_: entry.meta,
                label_,
                tag_text_,
                status_: entry.status,
                occurrences_: entry.occurrences,
                in_vocabulary_: entry.in_vocabulary,
            }
        })
        .collect();
    TagListResult_ {
        items_,
        total_,
        locked_,
    }
}

/// 把出现位置响应转换为界面条目。
fn occurrence_result_(
    response: TagOccurrenceResponse<Global>,
    workspace: &Path,
) -> OccurrenceResult_ {
    let total_ = response.total;
    let items_ = response
        .entries
        .into_iter()
        .enumerate()
        .map(|(index, entry): (usize, TagOccurrenceEntry<Global>)| {
            let kind_ = entry.symbol.id.kind.name().to_owned();
            let file_ = resolve_file_(workspace, entry.tag.span.file.as_str());
            let line_ = entry.tag.span.start.line;
            OccurrenceItem_ {
                id_: index as u64,
                title_: entry.symbol.full_path.as_str().to_owned(),
                kind_,
                status_: entry.status,
                file_,
                line_,
            }
        })
        .collect();
    OccurrenceResult_ { items_, total_ }
}

/// 把缺失标签响应转换为界面条目。
fn gap_result_(response: TagGapResponse<Global>, workspace: &Path) -> TagGapResult_ {
    let total_ = response.total;
    let items_ = response
        .entries
        .into_iter()
        .enumerate()
        .map(|(index, entry)| {
            let missing_ = entry
                .missing
                .iter()
                .map(|meta| meta_text_(*meta))
                .collect::<Vec<_>>()
                .join(", ");
            let kind_ = entry.symbol.id.kind.name().to_owned();
            GapItem_ {
                id_: index as u64,
                title_: entry.symbol.full_path.as_str().to_owned(),
                kind_,
                missing_,
                file_: resolve_file_(workspace, entry.symbol.span.file.as_str()),
                line_: entry.symbol.span.start.line,
            }
        })
        .collect();
    TagGapResult_ { items_, total_ }
}

#[cfg(test)]
mod tests_ {
    use std::alloc::Global as StdGlobal;

    use abs_str::String as AbsString;
    use cqb_core::{
        indexing::{
            DeclKind, SourcePos, SourceSpan, SymbolId, SymbolSnapshot, TagGapEntry, TagGapRequest,
            TagGapResponse, TagKind, TagListRequest, TagListResponse, TagOccurrence,
            TagOccurrenceEntry, TagOccurrenceRequest, TagOccurrenceResponse, TagReviewRequest,
            TagReviewResponse, TagStatus, TagVocabularyEntry, TagVocabularyLockRequest,
            TagVocabularyLockResponse, TextRange, Visibility,
        },
        labels::{ArchLabel, MetaLabel},
    };

    use super::*;

    /// 构造一个用于转换测试的符号快照。
    fn symbol_fixture_(line: u32) -> SymbolSnapshot<StdGlobal> {
        let file = AbsString::from_str_in("src/lib.rs", StdGlobal);
        SymbolSnapshot {
            id: SymbolId {
                file: file.clone(),
                kind: DeclKind::Struct,
                path: vec![AbsString::from_str_in("demo", StdGlobal)],
            },
            name: AbsString::from_str_in("demo", StdGlobal),
            full_path: AbsString::from_str_in("demo::demo", StdGlobal),
            crate_name: None,
            module_path: Vec::new(),
            cfg: None,
            visibility: Visibility::Public,
            signature: AbsString::from_str_in("pub struct demo", StdGlobal),
            doc: AbsString::from_str_in("", StdGlobal),
            span: SourceSpan {
                file,
                range: TextRange { start: 0, end: 1 },
                start: SourcePos { line, column: 3 },
                end: SourcePos { line, column: 4 },
            },
            tags: Vec::new(),
            fingerprint: 1,
        }
    }

    /// 创建当前测试专属的临时 UDS 路径。
    fn socket_path_(label: &str) -> PathBuf {
        static NEXT_: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0u64);
        let id = NEXT_.fetch_add(1u64, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "cqb_navi_tag_{label}_{}_{id}.sock",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        path
    }

    /// 启动一个只响应一次的 UDS HTTP 服务线程，返回请求路径与请求体。
    fn serve_once_(
        socket: PathBuf,
        response_body: Vec<u8>,
    ) -> std::thread::JoinHandle<(String, Vec<u8>)> {
        use std::{
            io::{Read, Write},
            os::unix::net::UnixListener,
        };

        let listener = UnixListener::bind(&socket).expect("绑定测试 socket 应成功");
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("接受连接应成功");
            let mut data = Vec::new();
            let mut buf = [0u8; 4096];
            let mut header_end = None;
            let mut content_length = 0usize;
            loop {
                let read = stream.read(&mut buf).expect("读取请求应成功");
                if read == 0usize {
                    break;
                }
                data.extend_from_slice(&buf[..read]);
                if header_end.is_none()
                    && let Some(pos) = data
                        .windows(4usize)
                        .position(|window| window == b"\r\n\r\n")
                {
                    header_end = Some(pos);
                    let headers = String::from_utf8_lossy(&data[..pos]);
                    for line in headers.lines() {
                        if let Some((name, value)) = line.split_once(':')
                            && name.trim().eq_ignore_ascii_case("content-length")
                        {
                            content_length = value.trim().parse::<usize>().unwrap_or(0usize);
                        }
                    }
                }
                if let Some(pos) = header_end
                    && data.len() >= pos + 4usize + content_length
                {
                    break;
                }
            }
            let pos = header_end.expect("请求应包含头部结束标记");
            let head = String::from_utf8_lossy(&data[..pos]).to_string();
            let path = head
                .lines()
                .next()
                .and_then(|line| line.split_whitespace().nth(1usize))
                .unwrap_or("/")
                .to_string();
            let body_start = pos + 4usize;
            let body_end = (body_start + content_length).min(data.len());
            let body = data[body_start..body_end].to_vec();
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                response_body.len()
            );
            stream.write_all(header.as_bytes()).expect("写响应头应成功");
            stream.write_all(&response_body).expect("写响应体应成功");
            stream.flush().expect("刷新响应应成功");
            (path, body)
        })
    }

    /// 测试目标：标签词汇表响应转换为界面条目时保留唯一标签、状态、次数与锁定状态。
    /// Test goal: vocabulary responses convert to UI items preserving unique tag, status,
    /// count and lock state.
    ///
    /// - 手段：构造含一个待审词汇表条目的 `TagListResponse`，调用转换。
    /// - 判定：条目编号、标签文本、状态、出现次数、是否收录与锁定状态均与输入一致。
    /// - Method: build a `TagListResponse` with one pending vocabulary entry and convert it.
    /// - Verdict: item id, tag text, status, occurrence count, membership and lock state match.
    #[test]
    fn tag_list_result_maps_entries_() {
        let workspace = std::env::temp_dir();
        let response = TagListResponse::<StdGlobal> {
            revision: Some(AbsString::from_str_in("v1", StdGlobal)),
            locked: true,
            entries: vec![TagVocabularyEntry {
                meta: MetaLabel::Arch(ArchLabel::Domain),
                label: AbsString::from_str_in("label", StdGlobal),
                status: TagStatus::Pending,
                occurrences: 2,
                in_vocabulary: true,
            }],
            total: 1,
        };
        let result = tag_list_result_(response, &workspace);
        assert_eq!(result.total_, 1);
        assert!(result.locked_);
        assert_eq!(result.items_.len(), 1);
        let item = &result.items_[0];
        assert_eq!(item.id_, 0);
        assert_eq!(item.tag_text_, "@domain label");
        assert_eq!(item.status_, TagStatus::Pending);
        assert_eq!(item.occurrences_, 2);
        assert!(item.in_vocabulary_);
    }

    /// 测试目标：缺失标签响应转换为界面条目时把缺失元标签格式化为显示文本。
    /// Test goal: missing-tag responses convert to UI items formatting missing meta labels.
    ///
    /// - 手段：构造缺少 `@ability` 与 `@domain` 的 `TagGapResponse` 并调用转换。
    /// - 判定：条目标题、种类、缺失说明与源位置与输入一致。
    /// - Method: build a `TagGapResponse` missing `@ability` and `@domain` and convert it.
    /// - Verdict: the item title, kind, missing text and source position match the input.
    #[test]
    fn gap_result_maps_missing_metas_() {
        let workspace = std::env::temp_dir();
        let response = TagGapResponse::<StdGlobal> {
            revision: Some(AbsString::from_str_in("v2", StdGlobal)),
            entries: vec![TagGapEntry {
                symbol: symbol_fixture_(9u32),
                missing: vec![
                    MetaLabel::Arch(ArchLabel::Ability),
                    MetaLabel::Arch(ArchLabel::Domain),
                ],
            }],
            total: 1,
        };
        let result = gap_result_(response, &workspace);
        assert_eq!(result.total_, 1);
        assert_eq!(result.items_[0].title_, "demo::demo");
        assert_eq!(result.items_[0].kind_, "struct");
        assert_eq!(result.items_[0].missing_, "@ability, @domain");
        assert_eq!(result.items_[0].line_, 9);
    }

    /// 测试目标：出现位置响应转换为界面条目时保留符号、状态与源位置。
    /// Test goal: occurrence responses convert to UI items preserving symbol, status and
    /// source position.
    ///
    /// - 手段：构造含一个符号与用户标签出现的 `TagOccurrenceResponse` 并调用转换。
    /// - 判定：条目标题、种类、状态、文件与行号与输入一致。
    /// - Method: build a `TagOccurrenceResponse` with one symbol and user-tag occurrence and
    ///   convert it.
    /// - Verdict: item title, kind, status, file and line match the input.
    #[test]
    fn occurrence_result_maps_entries_() {
        let workspace = std::env::temp_dir();
        let symbol = symbol_fixture_(5u32);
        let tag = TagOccurrence::<StdGlobal> {
            kind: TagKind::User,
            meta: MetaLabel::Arch(ArchLabel::Domain),
            label: Some(AbsString::from_str_in("label", StdGlobal)),
            span: symbol.span.clone(),
        };
        let response = TagOccurrenceResponse::<StdGlobal> {
            revision: Some(AbsString::from_str_in("v1", StdGlobal)),
            entries: vec![TagOccurrenceEntry {
                symbol,
                tag,
                status: TagStatus::Approved,
            }],
            total: 1,
        };
        let result = occurrence_result_(response, &workspace);
        assert_eq!(result.total_, 1);
        assert_eq!(result.items_[0].title_, "demo::demo");
        assert_eq!(result.items_[0].kind_, "struct");
        assert_eq!(result.items_[0].status_, TagStatus::Approved);
        assert_eq!(result.items_[0].file_, workspace.join("src/lib.rs"));
        assert_eq!(result.items_[0].line_, 5);
    }

    /// 测试目标：标签文本与状态显示文本符合界面约定。
    /// Test goal: tag text and status labels follow the UI conventions.
    ///
    /// - 手段：对用户标签与两种状态分别调用格式化函数。
    /// - 判定：用户标签显示 `@domain label`，状态为“待审/已批准”。
    /// - Method: format a user tag and the two statuses.
    /// - Verdict: the user tag shows `@domain label`, and statuses use the Chinese labels.
    #[test]
    fn tag_and_status_text_formats_() {
        assert_eq!(
            tag_text_(MetaLabel::Arch(ArchLabel::Domain), "label"),
            "@domain label"
        );
        assert_eq!(status_label_(TagStatus::Pending), "待审");
        assert_eq!(status_label_(TagStatus::Approved), "已批准");
    }

    /// 测试目标：GUI 标签客户端向正确端点发送词汇表、审核、锁定、位置与缺失标签请求。
    /// Test goal: the GUI tag clients send vocabulary, review, lock, occurrence and missing-tag
    /// requests to the right endpoints.
    ///
    /// - 手段：为 `/tags`、`/tags/review`、`/tags/lock`、`/tags/occurrences`、`/tags/gaps`
    ///   各启动一个只响应一次的 UDS HTTP 服务，调用对应客户端函数并解码服务收到的请求体。
    /// - 判定：路径与请求字段符合参数；响应转换后的条目、状态、锁定与缺失标签符合输入。
    /// - Method: start a single-response UDS HTTP server for each of `/tags`,
    ///   `/tags/review`, `/tags/lock`, `/tags/occurrences` and `/tags/gaps`, call the matching
    ///   client function and decode the received request bodies.
    /// - Verdict: paths and request fields match the arguments; converted items, status, lock
    ///   state and missing labels match the responses.
    #[test]
    fn tag_clients_call_endpoints_and_encode_requests_() {
        let workspace = std::env::temp_dir();
        let symbol = symbol_fixture_(5u32);
        let tag = TagOccurrence::<StdGlobal> {
            kind: TagKind::User,
            meta: MetaLabel::Arch(ArchLabel::Domain),
            label: Some(AbsString::from_str_in("label", StdGlobal)),
            span: symbol.span.clone(),
        };

        let list_body = cqb_http::wire::encode_json(&TagListResponse::<StdGlobal> {
            revision: Some(AbsString::from_str_in("v1", StdGlobal)),
            locked: true,
            entries: vec![TagVocabularyEntry {
                meta: MetaLabel::Arch(ArchLabel::Domain),
                label: AbsString::from_str_in("label", StdGlobal),
                status: TagStatus::Pending,
                occurrences: 2,
                in_vocabulary: true,
            }],
            total: 1,
        })
        .expect("列表响应应可编码");
        let socket = socket_path_("list");
        let handle = serve_once_(socket.clone(), list_body);
        let result = list_(&socket, &workspace, Some(TagStatus::Pending), 50)
            .expect("标签列表请求应成功");
        let (path, body) = handle.join().expect("测试服务线程应正常退出");
        let _ = std::fs::remove_file(&socket);
        assert_eq!(path, "/tags");
        let request: TagListRequest<StdGlobal> =
            cqb_http::wire::decode_json(&body, StdGlobal).expect("列表请求应可解码");
        assert_eq!(request.status, Some(TagStatus::Pending));
        assert_eq!(request.limit, Some(50));
        assert_eq!(result.total_, 1);
        assert!(result.locked_);
        assert_eq!(result.items_[0].tag_text_, "@domain label");

        let review_body = cqb_http::wire::encode_json(&TagReviewResponse::<StdGlobal> {
            meta: MetaLabel::Arch(ArchLabel::Domain),
            label: AbsString::from_str_in("label", StdGlobal),
            status: Some(TagStatus::Approved),
            locked: false,
        })
        .expect("审核响应应可编码");
        let socket = socket_path_("review");
        let handle = serve_once_(socket.clone(), review_body);
        let result = review_(
            &socket,
            MetaLabel::Arch(ArchLabel::Domain),
            "label",
            TagAction::Approve,
        )
        .expect("标签审核请求应成功");
        let (path, body) = handle.join().expect("测试服务线程应正常退出");
        let _ = std::fs::remove_file(&socket);
        assert_eq!(path, "/tags/review");
        let request: TagReviewRequest<StdGlobal> =
            cqb_http::wire::decode_json(&body, StdGlobal).expect("审核请求应可解码");
        assert_eq!(request.action, TagAction::Approve);
        assert_eq!(request.meta, MetaLabel::Arch(ArchLabel::Domain));
        assert_eq!(request.label.as_str(), "label");
        assert_eq!(result.status_, Some(TagStatus::Approved));

        let lock_body = cqb_http::wire::encode_json(&TagVocabularyLockResponse { locked: true })
            .expect("锁定响应应可编码");
        let socket = socket_path_("lock");
        let handle = serve_once_(socket.clone(), lock_body);
        let locked = lock_(&socket, true).expect("锁定请求应成功");
        let (path, body) = handle.join().expect("测试服务线程应正常退出");
        let _ = std::fs::remove_file(&socket);
        assert_eq!(path, "/tags/lock");
        let request: TagVocabularyLockRequest =
            cqb_http::wire::decode_json(&body, StdGlobal).expect("锁定请求应可解码");
        assert!(request.locked);
        assert!(locked);

        let occurrence_body = cqb_http::wire::encode_json(&TagOccurrenceResponse::<StdGlobal> {
            revision: None,
            entries: vec![TagOccurrenceEntry {
                symbol,
                tag,
                status: TagStatus::Approved,
            }],
            total: 1,
        })
        .expect("出现位置响应应可编码");
        let socket = socket_path_("occurrences");
        let handle = serve_once_(socket.clone(), occurrence_body);
        let result = occurrences_(
            &socket,
            &workspace,
            MetaLabel::Arch(ArchLabel::Domain),
            "label",
            25,
        )
        .expect("出现位置请求应成功");
        let (path, body) = handle.join().expect("测试服务线程应正常退出");
        let _ = std::fs::remove_file(&socket);
        assert_eq!(path, "/tags/occurrences");
        let request: TagOccurrenceRequest<StdGlobal> =
            cqb_http::wire::decode_json(&body, StdGlobal).expect("出现位置请求应可解码");
        assert_eq!(request.meta, MetaLabel::Arch(ArchLabel::Domain));
        assert_eq!(request.label.as_str(), "label");
        assert_eq!(request.limit, Some(25));
        assert_eq!(result.total_, 1);
        assert_eq!(result.items_[0].title_, "demo::demo");

        let gaps_body = cqb_http::wire::encode_json(&TagGapResponse::<StdGlobal> {
            revision: None,
            entries: vec![TagGapEntry {
                symbol: symbol_fixture_(9u32),
                missing: vec![MetaLabel::Arch(ArchLabel::Layer)],
            }],
            total: 1,
        })
        .expect("缺失标签响应应可编码");
        let socket = socket_path_("gaps");
        let handle = serve_once_(socket.clone(), gaps_body);
        let result = gaps_(&socket, &workspace, Vec::new(), Vec::new(), 25)
            .expect("缺失标签请求应成功");
        let (path, body) = handle.join().expect("测试服务线程应正常退出");
        let _ = std::fs::remove_file(&socket);
        assert_eq!(path, "/tags/gaps");
        let request: TagGapRequest<StdGlobal> =
            cqb_http::wire::decode_json(&body, StdGlobal).expect("缺失标签请求应可解码");
        assert!(request.kinds.is_empty());
        assert!(request.required.is_empty());
        assert_eq!(request.limit, Some(25));
        assert_eq!(result.total_, 1);
        assert_eq!(result.items_[0].missing_, "@layer");
    }
}
