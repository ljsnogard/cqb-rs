//! GUI 状态、工作区/索引行为与界面构建。

use std::{
    cell::RefCell,
    collections::HashSet,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use nsh_base::{
    Editor, EditorApi, EditorCommand, TreeEntry, TreeItem, TreeItemPress, alert_dialog, editor,
    input, menu, menu_item, menu_separator, submenu, theme, tree,
};
use nsh_core::{
    desktop::MenuRole,
    element::{
        StyleRefinement,
        desktop::{perform_menu_role, window as app_window},
    },
    prelude::*,
};

use cqb_core::indexing::{TagAction, TagStatus};

use super::{
    document::{LoadedDocument_, load_document_},
    process::{
        ProcessEvent_, Processes_, ScanKind_, processes_, reap_, running_scan_for_workspace_,
        server_managed_, start_scan_, start_server_,
    },
    search::{HealthInfo_, SearchItem_, SearchResponse_, health_, search_},
    settings::{Settings_, load_ as load_settings_, save_ as save_settings_},
    svg,
    tags::{
        GapItem_, OccurrenceItem_, OccurrenceResult_, TagGapResult_, TagItem_, TagListResult_,
        TagSelection_, gaps_ as tag_gaps_, list_ as tag_list_, lock_ as tag_lock_,
        occurrences_ as tag_occurrences_, review_ as tag_review_, status_label_, tag_text_,
    },
    tree::{TreeEntry_, list_dir_},
    workspace::{
        WorkspaceEntry_, WorkspaceHistory_, has_cargo_, has_index_, normalize_workspace_path_,
        workspace_name_,
    },
};

/// 每次查询最多显示的结果数。
const SEARCH_LIMIT_: u64 = 100u64;

/// 每次标签查询最多显示的条目数（服务端上限 1000）。
const TAG_LIMIT_: u64 = 1000u64;

/// 启动服务时等待 `/health` 的次数。
const SERVER_WAIT_TRIES_: u32 = 150u32;

/// 最近工作区的摘要。
#[derive(Debug, Clone, PartialEq, Eq)]
struct Workspace_ {
    /// 规范化后的绝对根目录。
    root_: PathBuf,
    /// 根目录显示名。
    name_: String,
    /// 是否已有 `.cqb`。
    has_index_: bool,
    /// 是否含 `Cargo.toml`。
    has_cargo_: bool,
}

/// 索引服务状态。
#[derive(Debug, Clone, PartialEq, Eq)]
enum ServerState_ {
    /// 未连接。
    Disconnected,
    /// 正在启动并等待健康检查。
    Starting,
    /// 已连接。
    Connected(HealthInfo_),
    /// 启动或运行失败。
    Failed(String),
}

/// 索引任务状态。
#[derive(Debug, Clone, PartialEq, Eq)]
enum IndexState_ {
    /// 没有正在执行的索引任务。
    Idle,
    /// 正在执行。
    Running {
        /// 托管任务编号。
        id_: u64,
        /// 任务种类。
        kind_: ScanKind_,
    },
}

/// 标签审查面板的显示模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TagPanelMode_ {
    /// 只显示待审标签。
    Pending,
    /// 显示全部标签状态。
    All,
    /// 显示缺失要求标签的符号。
    Gaps,
}

/// 标签面板一次请求的结果。
enum TagPanelResult_ {
    /// 标签列表。
    List(TagListResult_),
    /// 缺失标签列表。
    Gaps(TagGapResult_),
}

/// 文档类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DocKind_ {
    /// 代码/文本，使用 Editor。
    Code,
    /// SVG，使用 WebView。
    Svg,
    /// 不支持的二进制。
    Binary,
}

/// 一个打开的标签页。
#[derive(Clone, PartialEq)]
struct Tab_ {
    /// 标签页编号。
    id_: u64,
    /// 文档绝对路径。
    path_: PathBuf,
    /// 标签显示名。
    title_: SharedString,
    /// 查看方式。
    kind_: DocKind_,
    /// 文本内容。
    content_: SharedString,
    /// Editor 语法语言。
    language_: Option<SharedString>,
}

/// GUI 共享状态。
#[derive(Clone)]
struct AppState_ {
    /// App 根组件的 owner，长生命周期任务挂在这里。
    owner_: Owner,
    /// 用户数据目录。
    data_dir_: Option<PathBuf>,
    /// 工作区历史存储。
    history_store_: Rc<RefCell<WorkspaceHistory_>>,
    /// 工作区历史列表。
    history_: Signal<Vec<WorkspaceEntry_>>,
    /// GUI 设置。
    settings_: Signal<Settings_>,
    /// 当前工作区。
    workspace_: Signal<Option<Workspace_>>,
    /// 当前工作区代数。
    workspace_generation_: Signal<u64>,
    /// 索引服务状态。
    server_: Signal<ServerState_>,
    /// 索引任务状态。
    index_: Signal<IndexState_>,
    /// 文件树顶层项目。
    tree_items_: Signal<Vec<TreeItem>>,
    /// 已加载子项的目录。
    loaded_dirs_: Rc<RefCell<HashSet<PathBuf>>>,
    /// 搜索输入框。
    search_query_: Signal<String>,
    /// 搜索结果列表。
    search_items_: Signal<Vec<SearchItem_>>,
    /// 结果总数。
    search_total_: Signal<u64>,
    /// 是否正在查询。
    search_running_: Signal<bool>,
    /// 查询错误。
    search_error_: Signal<Option<String>>,
    /// 搜索请求代数，用于丢弃过期结果。
    search_generation_: Signal<u64>,
    /// 打开的标签页。
    tabs_: Signal<Vec<Tab_>>,
    /// 当前标签页编号。
    active_tab_: Signal<Option<u64>>,
    /// 下一个标签页编号。
    next_tab_: Signal<u64>,
    /// 是否在左侧显示最近工作区。
    show_history_: Signal<bool>,
    /// 是否显示标签审查面板。
    show_tags_: Signal<bool>,
    /// 标签面板当前模式。
    tag_mode_: Signal<TagPanelMode_>,
    /// 标签列表条目。
    tag_items_: Signal<Vec<TagItem_>>,
    /// 标签列表总数。
    tag_total_: Signal<u64>,
    /// 用户标签词汇表是否锁定。
    tag_locked_: Signal<bool>,
    /// 当前正在查看出现位置的用户标签。
    tag_selected_: Signal<Option<TagSelection_>>,
    /// 出现位置条目。
    tag_occurrences_: Signal<Vec<OccurrenceItem_>>,
    /// 出现位置总数。
    tag_occurrences_total_: Signal<u64>,
    /// 出现位置请求是否正在进行。
    tag_occurrences_running_: Signal<bool>,
    /// 缺失标签条目。
    gap_items_: Signal<Vec<GapItem_>>,
    /// 缺失标签总数。
    gap_total_: Signal<u64>,
    /// 标签请求是否正在进行。
    tag_running_: Signal<bool>,
    /// 标签请求错误。
    tag_error_: Signal<Option<String>>,
    /// 标签请求代数，用于丢弃过期结果。
    tag_generation_: Signal<u64>,
    /// 最近一次操作的提示或错误。
    status_: Signal<Option<String>>,
    /// 主 Editor 的组件引用。
    editor_ref_: ComponentRef<Editor>,
    /// 当前进程托管的子进程表。
    processes_: Processes_,
}

/// 创建 GUI 状态；历史与设置在这里读取。
fn new_state_() -> AppState_ {
    let owner = Owner::current();
    let data_dir = data_dir().or_else(super::settings::data_dir_);
    let history_path = data_dir.as_ref().map(|dir| dir.join("workspaces.json"));
    let mut errors = Vec::new();
    let history_store = match WorkspaceHistory_::load_(history_path.clone()) {
        Ok(store) => store,
        Err(error) => {
            errors.push(error);
            WorkspaceHistory_::empty_(history_path)
        }
    };
    let settings = match load_settings_(data_dir.as_deref()) {
        Ok(settings) => settings,
        Err(error) => {
            errors.push(error);
            Settings_::default()
        }
    };
    let history_entries = history_store.entries_().to_vec();
    let editor_ref = component_ref::<Editor>();
    AppState_ {
        owner_: owner,
        data_dir_: data_dir,
        history_store_: Rc::new(RefCell::new(history_store)),
        history_: signal(history_entries),
        settings_: signal(settings),
        workspace_: signal(None),
        workspace_generation_: signal(0u64),
        server_: signal(ServerState_::Disconnected),
        index_: signal(IndexState_::Idle),
        tree_items_: signal(Vec::<TreeItem>::new()),
        loaded_dirs_: Rc::new(RefCell::new(HashSet::new())),
        search_query_: signal(String::new()),
        search_items_: signal(Vec::<SearchItem_>::new()),
        search_total_: signal(0u64),
        search_running_: signal(false),
        search_error_: signal(None),
        search_generation_: signal(0u64),
        tabs_: signal(Vec::<Tab_>::new()),
        active_tab_: signal(None),
        next_tab_: signal(0u64),
        show_history_: signal(false),
        show_tags_: signal(false),
        tag_mode_: signal(TagPanelMode_::Pending),
        tag_items_: signal(Vec::<TagItem_>::new()),
        tag_total_: signal(0u64),
        tag_locked_: signal(false),
        tag_selected_: signal(None),
        tag_occurrences_: signal(Vec::<OccurrenceItem_>::new()),
        tag_occurrences_total_: signal(0u64),
        tag_occurrences_running_: signal(false),
        gap_items_: signal(Vec::<GapItem_>::new()),
        gap_total_: signal(0u64),
        tag_running_: signal(false),
        tag_error_: signal(None),
        tag_generation_: signal(0u64),
        status_: signal((!errors.is_empty()).then(|| errors.join("；"))),
        editor_ref_: editor_ref,
        processes_: processes_().clone(),
    }
}

/// 在后台阻塞线程上查询 `/health`。
async fn health_blocking_(socket: PathBuf) -> Result<HealthInfo_, String> {
    match blocking(move || health_(&socket)).await {
        Ok(result) => result,
        Err(error) => Err(format!("健康检查后台任务失败：{error}")),
    }
}

/// 在后台阻塞线程上发起一次搜索。
async fn search_blocking_(
    socket: PathBuf,
    workspace: PathBuf,
    query: String,
) -> Result<SearchResponse_, String> {
    match blocking(move || search_(&socket, &workspace, &query, SEARCH_LIMIT_)).await {
        Ok(result) => result,
        Err(error) => Err(format!("搜索后台任务失败：{error}")),
    }
}

/// 在后台阻塞线程上读取标签列表。
async fn tag_list_blocking_(
    socket: PathBuf,
    workspace: PathBuf,
    status: Option<TagStatus>,
) -> Result<TagListResult_, String> {
    match blocking(move || tag_list_(&socket, &workspace, status, TAG_LIMIT_)).await {
        Ok(result) => result,
        Err(error) => Err(format!("标签列表后台任务失败：{error}")),
    }
}

/// 在后台阻塞线程上查找缺失标签。
async fn tag_gaps_blocking_(
    socket: PathBuf,
    workspace: PathBuf,
) -> Result<TagGapResult_, String> {
    match blocking(move || {
        tag_gaps_(&socket, &workspace, Vec::new(), Vec::new(), TAG_LIMIT_)
    })
    .await
    {
        Ok(result) => result,
        Err(error) => Err(format!("缺失标签后台任务失败：{error}")),
    }
}

/// 在后台阻塞线程上读取用户标签的出现位置。
async fn tag_occurrences_blocking_(
    socket: PathBuf,
    workspace: PathBuf,
    meta: cqb_core::labels::MetaLabel,
    label: String,
) -> Result<OccurrenceResult_, String> {
    match blocking(move || {
        tag_occurrences_(&socket, &workspace, meta, &label, TAG_LIMIT_)
    })
    .await
    {
        Ok(result) => result,
        Err(error) => Err(format!("出现位置后台任务失败：{error}")),
    }
}

/// 在后台阻塞线程上读取文档。
async fn load_document_blocking_(path: PathBuf) -> Result<LoadedDocument_, String> {
    match blocking(move || load_document_(&path)).await {
        Ok(result) => result,
        Err(error) => Err(format!("读取文件后台任务失败：{error}")),
    }
}

/// 在后台阻塞线程上列出目录。
async fn list_dir_blocking_(dir: PathBuf) -> Result<Vec<TreeEntry_>, String> {
    match blocking(move || list_dir_(&dir)).await {
        Ok(result) => result,
        Err(error) => Err(format!("读取目录后台任务失败：{error}")),
    }
}

/// 设置一条提示。
fn set_status_(state: &AppState_, message: impl Into<String>) {
    state.status_.set(Some(message.into()));
}

/// 在 App 根 owner 下启动任务，避免触发任务的界面卸载时连带取消。
fn spawn_app_(owner: Owner, future: impl std::future::Future<Output = ()> + 'static) {
    owner.run(|| {
        std::mem::drop(spawn(future));
    });
}

/// 当前活动的标签页。
fn active_tab_(state: &AppState_) -> Option<Tab_> {
    let active = state.active_tab_.get()?;
    let tabs = state.tabs_.get();
    tabs.into_iter().find(|tab| tab.id_ == active)
}

/// 当前活动标签页的查看方式。
fn active_kind_(state: &AppState_) -> Option<DocKind_> {
    active_tab_(state).map(|tab| tab.kind_)
}

/// 当前活动代码标签页的文本。
fn active_code_text_(state: &AppState_) -> Option<SharedString> {
    let tab = active_tab_(state)?;
    (tab.kind_ == DocKind_::Code).then(|| tab.content_.clone())
}

/// 当前活动代码标签页的语言。
fn active_code_language_(state: &AppState_) -> Option<SharedString> {
    let tab = active_tab_(state)?;
    (tab.kind_ == DocKind_::Code)
        .then(|| tab.language_.clone())
        .flatten()
}

/// 当前活动 SVG 标签页的视口页面 HTML。
fn active_svg_html_(state: &AppState_) -> String {
    let Some(workspace) = state.workspace_.get() else {
        return svg::viewer_html_("", None);
    };
    let Some(tab) = active_tab_(state) else {
        return svg::viewer_html_("", None);
    };
    if tab.kind_ != DocKind_::Svg {
        return svg::viewer_html_("", None);
    }
    let base = svg::svg_url_(&workspace.root_, &tab.path_).ok();
    svg::viewer_html_(tab.content_.as_str(), base.as_deref())
}

/// 记录一次工作区访问并持久化。
fn record_workspace_(state: &AppState_, root: &Path) {
    let (entries, save_result) = {
        let mut store = state.history_store_.borrow_mut();
        store.record_(root);
        let entries = store.entries_().to_vec();
        let save_result = store.save_();
        (entries, save_result)
    };
    state.history_.set(entries);
    if let Err(error) = save_result {
        set_status_(state, error);
    }
}

/// 移除一条工作区历史并持久化。
fn remove_history_(state: &AppState_, root: &Path) {
    let (entries, save_result) = {
        let mut store = state.history_store_.borrow_mut();
        store.remove_(root);
        let entries = store.entries_().to_vec();
        let save_result = store.save_();
        (entries, save_result)
    };
    state.history_.set(entries);
    if let Err(error) = save_result {
        set_status_(state, error);
    }
}

/// 清空工作区历史并持久化。
fn clear_history_(state: &AppState_) {
    let (entries, save_result) = {
        let mut store = state.history_store_.borrow_mut();
        store.clear_();
        let entries = store.entries_().to_vec();
        let save_result = store.save_();
        (entries, save_result)
    };
    state.history_.set(entries);
    if let Err(error) = save_result {
        set_status_(state, error);
    }
}

/// 打开文件夹选择器并打开选中的工作区。
fn choose_workspace_(state: &AppState_) {
    let state = state.clone();
    spawn_app_(state.owner_, async move {
        let picked = file_dialog()
            .title("打开工作区")
            .button_label("打开")
            .open_folder()
            .await;
        match picked {
            Ok(Some(path)) => open_workspace_(&state, &path),
            Ok(None) => {}
            Err(error) => set_status_(&state, format!("打开文件夹失败：{error}")),
        }
    });
}

/// 显示关于对话框。
fn show_about_(state: &AppState_) {
    let state = state.clone();
    spawn_app_(state.owner_, async move {
        let _ = alert_dialog()
            .title("About CQB Navi")
            .description("CQB code search and browser GUI.\n\nCQB-rs · Issue #7")
            .action("ok", "OK")
            .show()
            .await;
    });
}

/// 打开或切换到最近历史中的工作区。
fn open_history_entry_(state: &AppState_, root: &Path) {
    if state
        .workspace_
        .get()
        .is_some_and(|workspace| workspace.root_ == root)
    {
        state.show_history_.set(false);
        return;
    }
    open_workspace_(state, root);
}

/// 在侧栏文件树与最近工作区列表之间切换。
fn toggle_history_(state: &AppState_) {
    let show = state.show_history_.get_untracked();
    state.show_history_.set(!show);
}

/// 规范化并打开一个工作区。
fn open_workspace_(state: &AppState_, path: &Path) {
    let root = match normalize_workspace_path_(path) {
        Ok(root) => root,
        Err(error) => {
            set_status_(state, error);
            return;
        }
    };
    let name = workspace_name_(&root);
    let has_index = has_index_(&root);
    let has_cargo = has_cargo_(&root);
    let generation = state.workspace_generation_.get_untracked() + 1u64;
    let search_generation = state.search_generation_.get_untracked() + 1u64;
    let tag_generation = state.tag_generation_.get_untracked() + 1u64;
    state.workspace_generation_.set(generation);
    state.search_generation_.set(search_generation);
    state.tag_generation_.set(tag_generation);
    state.workspace_.set(Some(Workspace_ {
        root_: root.clone(),
        name_: name,
        has_index_: has_index,
        has_cargo_: has_cargo,
    }));
    state.server_.set(ServerState_::Disconnected);
    state.index_.set(IndexState_::Idle);
    state.tabs_.set(Vec::new());
    state.active_tab_.set(None);
    state.next_tab_.set(0u64);
    state.search_query_.set(String::new());
    state.search_items_.set(Vec::new());
    state.search_total_.set(0u64);
    state.search_running_.set(false);
    state.search_error_.set(None);
    state.show_history_.set(false);
    state.show_tags_.set(false);
    state.tag_mode_.set(TagPanelMode_::Pending);
    state.tag_items_.set(Vec::new());
    state.tag_total_.set(0u64);
    state.tag_locked_.set(false);
    state.tag_selected_.set(None);
    state.tag_occurrences_.set(Vec::new());
    state.tag_occurrences_total_.set(0u64);
    state.tag_occurrences_running_.set(false);
    state.gap_items_.set(Vec::new());
    state.gap_total_.set(0u64);
    state.tag_running_.set(false);
    state.tag_error_.set(None);
    state.tree_items_.set(Vec::new());
    state.loaded_dirs_.borrow_mut().clear();
    state.status_.set(None);
    svg::register_workspace_(&root);
    record_workspace_(state, &root);
    spawn_tree_root_(state, root.clone(), generation);
    spawn_open_checks_(state, root, generation, has_index, has_cargo);
}

/// 更新当前工作区的 `.cqb` 标志。
fn set_workspace_index_flag_(state: &AppState_, root: &Path, value: bool) {
    let Some(mut workspace) = state.workspace_.get() else {
        return;
    };
    if workspace.root_ != root || workspace.has_index_ == value {
        return;
    }
    workspace.has_index_ = value;
    state.workspace_.set(Some(workspace));
}

/// 打开工作区后加载文件树顶层并检查索引服务状态。
fn spawn_open_checks_(
    state: &AppState_,
    root: PathBuf,
    generation: u64,
    has_index: bool,
    has_cargo: bool,
) {
    let state = state.clone();
    spawn_app_(state.owner_, async move {
        if has_index {
            reap_now_(&state);
            let result = health_blocking_(cqb_http::path::uds_path(&root)).await;
            if state.workspace_generation_.get_untracked() != generation {
                return;
            }
            match result {
                Ok(health) => {
                    state.server_.set(ServerState_::Connected(health));
                }
                Err(_) => {
                    state.server_.set(ServerState_::Disconnected);
                    if server_managed_(&state.processes_, &root) {
                        state.server_.set(ServerState_::Starting);
                        spawn_health_wait_(&state, root, generation, None);
                    } else {
                        prompt_start_service_(state, root, generation).await;
                    }
                }
            }
        } else if has_cargo {
            prompt_create_index_(state, root, generation).await;
        } else {
            set_status_(
                &state,
                "此工作区没有 .cqb 或 Cargo.toml，无法建立索引或搜索",
            );
        }
    });
}

/// 询问并启动索引服务。
async fn prompt_start_service_(state: AppState_, root: PathBuf, generation: u64) {
    let answer = alert_dialog()
        .title("启动索引服务")
        .description(format!(
            "工作区 {} 的 cqb_svr 尚未运行，是否启动并托管？",
            root.display()
        ))
        .cancel("cancel", "取消")
        .action("start", "启动")
        .show()
        .await;
    if state.workspace_generation_.get_untracked() != generation {
        return;
    }
    if match answer {
        Ok(result) => result.action.as_deref() == Some("start"),
        Err(error) => {
            set_status_(&state, format!("无法显示提示：{error}"));
            false
        }
    } {
        start_server_flow_(&state, root, generation, None);
    }
}

/// 询问并建立初始索引。
async fn prompt_create_index_(state: AppState_, root: PathBuf, generation: u64) {
    let answer = alert_dialog()
        .title("建立索引")
        .description(format!(
            "工作区 {} 没有 .cqb 索引，是否启动 cqb_svr 并执行初始扫描？",
            root.display()
        ))
        .cancel("cancel", "取消")
        .action("create", "建立索引")
        .show()
        .await;
    if state.workspace_generation_.get_untracked() != generation {
        return;
    }
    if match answer {
        Ok(result) => result.action.as_deref() == Some("create"),
        Err(error) => {
            set_status_(&state, format!("无法显示提示：{error}"));
            false
        }
    } {
        start_server_flow_(&state, root, generation, Some(ScanKind_::Initial));
    } else {
        set_status_(&state, "尚未建立索引，可在工作区信息栏点击“建立索引”");
    }
}

/// 回收已退出子进程并更新当前界面。
fn reap_now_(state: &AppState_) {
    let events = reap_(&state.processes_);
    handle_process_events_(state, events);
}

/// 启动 cqb_svr，可在服务就绪后继续执行索引任务。
fn start_server_flow_(
    state: &AppState_,
    root: PathBuf,
    generation: u64,
    then_scan: Option<ScanKind_>,
) {
    if state.workspace_generation_.get_untracked() != generation {
        return;
    }
    reap_now_(state);
    if state.workspace_generation_.get_untracked() != generation {
        return;
    }
    state.server_.set(ServerState_::Starting);
    state.status_.set(None);
    if server_managed_(&state.processes_, &root) {
        spawn_health_wait_(state, root, generation, then_scan);
        return;
    }
    if let Err(error) = start_server_(&state.processes_, &root) {
        state.server_.set(ServerState_::Failed(error.clone()));
        set_status_(state, error);
        return;
    }
    spawn_health_wait_(state, root, generation, then_scan);
}

/// 轮询 `/health` 直到服务就绪，随后按需启动索引任务。
fn spawn_health_wait_(
    state: &AppState_,
    root: PathBuf,
    generation: u64,
    then_scan: Option<ScanKind_>,
) {
    let state = state.clone();
    let socket = cqb_http::path::uds_path(&root);
    spawn_app_(state.owner_, async move {
        for _ in 0..SERVER_WAIT_TRIES_ {
            if state.workspace_generation_.get_untracked() != generation
                || !matches!(state.server_.get_untracked(), ServerState_::Starting)
            {
                return;
            }
            match health_blocking_(socket.clone()).await {
                Ok(health) => {
                    if state.workspace_generation_.get_untracked() != generation
                        || !matches!(state.server_.get_untracked(), ServerState_::Starting)
                    {
                        return;
                    }
                    let commit = health.commit_.clone();
                    state.server_.set(ServerState_::Connected(health));
                    set_workspace_index_flag_(&state, &root, true);
                    if state.show_tags_.get_untracked() {
                        request_tag_refresh_(&state);
                    }
                    if let Some(kind) = then_scan {
                        let (kind, base) = resolve_scan_(kind, commit.as_deref());
                        begin_scan_(&state, kind, base);
                    }
                    return;
                }
                Err(_) => {
                    let _ = timer(Duration::from_millis(100u64)).await;
                }
            }
        }
        if state.workspace_generation_.get_untracked() == generation
            && matches!(state.server_.get_untracked(), ServerState_::Starting)
        {
            state
                .server_
                .set(ServerState_::Failed("等待 cqb_svr 启动超时".to_owned()));
            set_status_(&state, "等待 cqb_svr 启动超时");
        }
    });
}

/// 刷新当前工作区的 `/health`。
fn spawn_health_refresh_(state: &AppState_, root: PathBuf, generation: u64) {
    let state = state.clone();
    spawn_app_(state.owner_, async move {
        let result = health_blocking_(cqb_http::path::uds_path(&root)).await;
        if state.workspace_generation_.get_untracked() != generation {
            return;
        }
        match result {
            Ok(health) => {
                if !matches!(state.server_.get_untracked(), ServerState_::Starting) {
                    state.server_.set(ServerState_::Connected(health));
                }
            }
            Err(_) => {
                if matches!(state.server_.get_untracked(), ServerState_::Connected(_)) {
                    state.server_.set(ServerState_::Disconnected);
                }
            }
        }
    });
}

/// 解析增量索引基准；没有提交号时回退到全量。
fn resolve_scan_(kind: ScanKind_, commit: Option<&str>) -> (ScanKind_, Option<String>) {
    match (kind, commit) {
        (ScanKind_::Incremental, Some(commit)) if !commit.is_empty() => {
            (ScanKind_::Incremental, Some(commit.to_owned()))
        }
        (ScanKind_::Incremental, _) => (ScanKind_::Full, None),
        (kind, _) => (kind, None),
    }
}

/// 启动一个索引任务。
fn begin_scan_(state: &AppState_, kind: ScanKind_, base: Option<String>) {
    let Some(workspace) = state.workspace_.get_untracked() else {
        return;
    };
    reap_now_(state);
    if let Some((id, kind)) = running_scan_for_workspace_(&state.processes_, &workspace.root_) {
        state.index_.set(IndexState_::Running {
            id_: id,
            kind_: kind,
        });
        set_status_(state, format!("{}任务正在运行", kind.label_()));
        return;
    }
    let socket = cqb_http::path::uds_path(&workspace.root_);
    match start_scan_(
        &state.processes_,
        &workspace.root_,
        &socket,
        kind,
        base.as_deref(),
    ) {
        Ok(id) => {
            state.index_.set(IndexState_::Running {
                id_: id,
                kind_: kind,
            });
            let message = match kind {
                ScanKind_::Initial | ScanKind_::Full => format!("正在{}…", kind.label_()),
                ScanKind_::Incremental => match base.as_deref() {
                    Some(base) => format!("正在增量索引（base {}）…", short_commit_(base)),
                    None => "正在增量索引…".to_owned(),
                },
            };
            set_status_(state, message);
        }
        Err(error) => {
            state.index_.set(IndexState_::Idle);
            set_status_(state, error);
        }
    }
}

/// 由界面按钮触发索引：服务未运行时按需先启动服务。
fn request_index_(state: &AppState_, kind: ScanKind_) {
    let Some(workspace) = state.workspace_.get_untracked() else {
        return;
    };
    let generation = state.workspace_generation_.get_untracked();
    reap_now_(state);
    match state.server_.get_untracked() {
        ServerState_::Connected(health) => {
            let (kind, base) = resolve_scan_(kind, health.commit_.as_deref());
            begin_scan_(state, kind, base);
        }
        ServerState_::Starting => {
            set_status_(state, "索引服务正在启动，请稍候");
        }
        ServerState_::Disconnected | ServerState_::Failed(_) => match kind {
            ScanKind_::Incremental => {
                set_status_(state, "请先启动索引服务，再进行增量索引");
            }
            ScanKind_::Initial | ScanKind_::Full => {
                if !workspace.has_cargo_ {
                    set_status_(state, "工作区没有 Cargo.toml，无法建立索引");
                    return;
                }
                start_server_flow_(state, workspace.root_, generation, Some(kind));
            }
        },
    }
}

/// 由界面按钮触发启动服务。
fn request_start_service_(state: &AppState_) {
    let Some(workspace) = state.workspace_.get_untracked() else {
        return;
    };
    let generation = state.workspace_generation_.get_untracked();
    start_server_flow_(state, workspace.root_, generation, None);
}

/// 处理子进程退出事件。
fn handle_process_events_(state: &AppState_, events: Vec<ProcessEvent_>) {
    let Some(workspace) = state.workspace_.get_untracked() else {
        return;
    };
    for event in events {
        match event {
            ProcessEvent_::ServerExited {
                workspace_: exited_workspace,
                success_,
                code_,
            } => {
                if exited_workspace != workspace.root_ {
                    continue;
                }
                let detail = exit_detail_(success_, code_);
                state
                    .server_
                    .set(ServerState_::Failed(format!("cqb_svr 已退出（{detail}）")));
                set_status_(state, format!("cqb_svr 已退出（{detail}）"));
            }
            ProcessEvent_::ScanExited {
                id_,
                workspace_: exited_workspace,
                kind_: kind,
                success_,
                code_,
            } => {
                if exited_workspace != workspace.root_ {
                    continue;
                }
                if let IndexState_::Running {
                    id_: running_id, ..
                } = state.index_.get_untracked()
                    && running_id == id_
                {
                    state.index_.set(IndexState_::Idle);
                }
                let detail = exit_detail_(success_, code_);
                if success_ {
                    set_status_(state, format!("{}完成", kind.label_()));
                    set_workspace_index_flag_(state, &workspace.root_, true);
                } else {
                    set_status_(state, format!("{}失败（{detail}）", kind.label_()));
                }
                spawn_health_refresh_(
                    state,
                    workspace.root_.clone(),
                    state.workspace_generation_.get_untracked(),
                );
                if state.show_tags_.get_untracked() {
                    request_tag_refresh_(state);
                }
            }
        }
    }
}

/// 子进程退出原因的可读文本。
fn exit_detail_(success: bool, code: Option<i32>) -> String {
    if success {
        return "成功".to_owned();
    }
    match code {
        Some(code) => format!("退出码 {code}"),
        None => "被信号终止".to_owned(),
    }
}

/// 更新搜索输入；清空时同时清除旧结果。
fn update_search_query_(state: &AppState_, value: String) {
    let empty = value.trim().is_empty();
    state.search_query_.set(value);
    if empty {
        let generation = state.search_generation_.get_untracked() + 1u64;
        state.search_generation_.set(generation);
        state.search_running_.set(false);
        state.search_items_.set(Vec::new());
        state.search_total_.set(0u64);
        state.search_error_.set(None);
    }
}

/// 判断当前是否可搜索。
fn can_search_(state: &AppState_) -> bool {
    matches!(
        state.server_.get(),
        ServerState_::Connected(health) if health.indexed_
    )
}

/// 执行一次搜索。
fn run_search_(state: &AppState_) {
    let query = state.search_query_.get_untracked().trim().to_owned();
    let generation = state.search_generation_.get_untracked() + 1u64;
    state.search_generation_.set(generation);
    if query.is_empty() {
        state.search_running_.set(false);
        state.search_items_.set(Vec::new());
        state.search_total_.set(0u64);
        state.search_error_.set(None);
        return;
    }
    let Some(workspace) = state.workspace_.get_untracked() else {
        return;
    };
    if !can_search_(state) {
        state.search_running_.set(false);
        state.search_items_.set(Vec::new());
        state.search_total_.set(0u64);
        state
            .search_error_
            .set(Some("索引尚未就绪或服务未运行".to_owned()));
        return;
    }
    let state = state.clone();
    let socket = cqb_http::path::uds_path(&workspace.root_);
    let workspace_root = workspace.root_.clone();
    let search_generation = state.search_generation_.get_untracked();
    let workspace_generation = state.workspace_generation_.get_untracked();
    state.search_running_.set(true);
    state.search_error_.set(None);
    state.search_items_.set(Vec::new());
    state.search_total_.set(0u64);
    spawn_app_(state.owner_, async move {
        let result = search_blocking_(socket, workspace_root, query).await;
        if state.search_generation_.get_untracked() != search_generation
            || state.workspace_generation_.get_untracked() != workspace_generation
        {
            return;
        }
        state.search_running_.set(false);
        match result {
            Ok(response) => {
                state.search_items_.set(response.items_);
                state.search_total_.set(response.total_);
            }
            Err(error) => {
                state.search_items_.set(Vec::new());
                state.search_total_.set(0u64);
                state.search_error_.set(Some(error));
            }
        }
    });
}

/// 切换标签审查面板的显示。
fn toggle_tags_panel_(state: &AppState_) {
    let show = !state.show_tags_.get_untracked();
    state.show_tags_.set(show);
    if show {
        state.show_history_.set(false);
        request_tag_refresh_(state);
    } else {
        let generation = state.tag_generation_.get_untracked() + 1u64;
        state.tag_generation_.set(generation);
        state.tag_running_.set(false);
        clear_tag_selection_(state);
    }
}

/// 切换标签面板模式并重新加载。
fn set_tag_mode_(state: &AppState_, mode: TagPanelMode_) {
    state.tag_mode_.set(mode);
    request_tag_refresh_(state);
}

/// 标签面板模式的中文名。
fn tag_mode_label_(mode: TagPanelMode_) -> &'static str {
    match mode {
        TagPanelMode_::Pending => "待审",
        TagPanelMode_::All => "全部",
        TagPanelMode_::Gaps => "缺失标签",
    }
}

/// 模式按钮文本：当前模式前加勾。
fn tag_mode_button_label_(state: &AppState_, mode: TagPanelMode_) -> String {
    if state.tag_mode_.get() == mode {
        format!("✓ {}", tag_mode_label_(mode))
    } else {
        tag_mode_label_(mode).to_owned()
    }
}

/// 清空当前出现位置视图。
fn clear_tag_selection_(state: &AppState_) {
    state.tag_selected_.set(None);
    state.tag_occurrences_.set(Vec::new());
    state.tag_occurrences_total_.set(0u64);
    state.tag_occurrences_running_.set(false);
}

/// 请求刷新标签词汇表面板。
fn request_tag_refresh_(state: &AppState_) {
    let Some(workspace) = state.workspace_.get_untracked() else {
        return;
    };
    let generation = state.tag_generation_.get_untracked() + 1u64;
    state.tag_generation_.set(generation);
    clear_tag_selection_(state);
    if !can_search_(state) {
        state.tag_running_.set(false);
        state.tag_items_.set(Vec::new());
        state.tag_total_.set(0u64);
        state.gap_items_.set(Vec::new());
        state.gap_total_.set(0u64);
        state
            .tag_error_
            .set(Some("索引尚未就绪或服务未运行".to_owned()));
        return;
    }
    let mode = state.tag_mode_.get_untracked();
    let socket = cqb_http::path::uds_path(&workspace.root_);
    let workspace_root = workspace.root_.clone();
    let workspace_generation = state.workspace_generation_.get_untracked();
    state.tag_running_.set(true);
    state.tag_error_.set(None);
    let state = state.clone();
    spawn_app_(state.owner_, async move {
        let result = match mode {
            TagPanelMode_::Pending => {
                tag_list_blocking_(socket, workspace_root, Some(TagStatus::Pending))
                    .await
                    .map(TagPanelResult_::List)
            }
            TagPanelMode_::All => {
                tag_list_blocking_(socket, workspace_root, None)
                    .await
                    .map(TagPanelResult_::List)
            }
            TagPanelMode_::Gaps => {
                tag_gaps_blocking_(socket, workspace_root)
                    .await
                    .map(TagPanelResult_::Gaps)
            }
        };
        if state.tag_generation_.get_untracked() != generation
            || state.workspace_generation_.get_untracked() != workspace_generation
        {
            return;
        }
        state.tag_running_.set(false);
        match result {
            Ok(TagPanelResult_::List(result)) => {
                state.tag_items_.set(result.items_);
                state.tag_total_.set(result.total_);
                state.tag_locked_.set(result.locked_);
                state.gap_items_.set(Vec::new());
                state.gap_total_.set(0u64);
                state.tag_error_.set(None);
            }
            Ok(TagPanelResult_::Gaps(result)) => {
                state.gap_items_.set(result.items_);
                state.gap_total_.set(result.total_);
                state.tag_items_.set(Vec::new());
                state.tag_total_.set(0u64);
                state.tag_error_.set(None);
            }
            Err(error) => {
                state.tag_items_.set(Vec::new());
                state.tag_total_.set(0u64);
                state.gap_items_.set(Vec::new());
                state.gap_total_.set(0u64);
                state.tag_error_.set(Some(error));
            }
        }
    });
}

/// 提交一次词汇表标签审核动作并在成功后刷新列表。
fn review_tag_(state: &AppState_, item: &TagItem_, action: TagAction) {
    let Some(workspace) = state.workspace_.get_untracked() else {
        return;
    };
    if !can_search_(state) {
        set_status_(state, "索引尚未就绪或服务未运行");
        return;
    }
    let socket = cqb_http::path::uds_path(&workspace.root_);
    let meta = item.meta_;
    let label = item.label_.clone();
    let workspace_generation = state.workspace_generation_.get_untracked();
    let state = state.clone();
    spawn_app_(state.owner_, async move {
        let result = match blocking(move || {
            tag_review_(&socket, meta, &label, action)
        })
        .await
        {
            Ok(result) => result,
            Err(error) => Err(format!("标签审核后台任务失败：{error}")),
        };
        if state.workspace_generation_.get_untracked() != workspace_generation {
            return;
        }
        match result {
            Ok(result) => {
                let message = if result.status_.is_some() {
                    "标签已批准"
                } else {
                    "标签已从词汇表删除"
                };
                state.tag_locked_.set(result.locked_);
                set_status_(&state, message);
                if state.show_tags_.get_untracked() {
                    request_tag_refresh_(&state);
                }
            }
            Err(error) => set_status_(&state, error),
        }
    });
}

/// 锁定或解锁用户标签词汇表。
fn set_tag_locked_(state: &AppState_, locked: bool) {
    let Some(workspace) = state.workspace_.get_untracked() else {
        return;
    };
    if !can_search_(state) {
        set_status_(state, "索引尚未就绪或服务未运行");
        return;
    }
    let socket = cqb_http::path::uds_path(&workspace.root_);
    let workspace_generation = state.workspace_generation_.get_untracked();
    let state = state.clone();
    spawn_app_(state.owner_, async move {
        let result = match blocking(move || tag_lock_(&socket, locked)).await {
            Ok(result) => result,
            Err(error) => Err(format!("词汇表锁定后台任务失败：{error}")),
        };
        if state.workspace_generation_.get_untracked() != workspace_generation {
            return;
        }
        match result {
            Ok(locked) => {
                state.tag_locked_.set(locked);
                set_status_(
                    &state,
                    if locked {
                        "用户标签词汇表已锁定"
                    } else {
                        "用户标签词汇表已解锁"
                    },
                );
                if state.show_tags_.get_untracked() {
                    request_tag_refresh_(&state);
                }
            }
            Err(error) => set_status_(&state, error),
        }
    });
}

/// 打开一个用户标签的出现位置列表。
fn view_tag_occurrences_(state: &AppState_, item: &TagItem_) {
    let Some(workspace) = state.workspace_.get_untracked() else {
        return;
    };
    if !can_search_(state) {
        set_status_(state, "索引尚未就绪或服务未运行");
        return;
    }
    let generation = state.tag_generation_.get_untracked() + 1u64;
    state.tag_generation_.set(generation);
    state.tag_running_.set(false);
    state.tag_selected_.set(Some(TagSelection_ {
        meta_: item.meta_,
        label_: item.label_.clone(),
    }));
    state.tag_occurrences_.set(Vec::new());
    state.tag_occurrences_total_.set(0u64);
    state.tag_occurrences_running_.set(true);
    state.tag_error_.set(None);
    let socket = cqb_http::path::uds_path(&workspace.root_);
    let workspace_root = workspace.root_.clone();
    let workspace_generation = state.workspace_generation_.get_untracked();
    let meta = item.meta_;
    let label = item.label_.clone();
    let state = state.clone();
    spawn_app_(state.owner_, async move {
        let result = tag_occurrences_blocking_(
            socket,
            workspace_root,
            meta,
            label,
        )
        .await;
        if state.tag_generation_.get_untracked() != generation
            || state.workspace_generation_.get_untracked() != workspace_generation
        {
            return;
        }
        state.tag_occurrences_running_.set(false);
        match result {
            Ok(result) => {
                state.tag_occurrences_.set(result.items_);
                state.tag_occurrences_total_.set(result.total_);
                state.tag_error_.set(None);
            }
            Err(error) => {
                state.tag_occurrences_.set(Vec::new());
                state.tag_occurrences_total_.set(0u64);
                state.tag_error_.set(Some(error));
            }
        }
    });
}

/// 返回标签词汇表列表。
fn back_to_tags_(state: &AppState_) {
    let generation = state.tag_generation_.get_untracked() + 1u64;
    state.tag_generation_.set(generation);
    clear_tag_selection_(state);
    state.tag_error_.set(None);
}

/// 把文件树条目转成 Tree 项目。
fn tree_items_from_entries_(entries: Vec<TreeEntry_>) -> Vec<TreeItem> {
    entries
        .into_iter()
        .map(|entry| {
            let id = SharedString::from(entry.path_.to_string_lossy().into_owned());
            let item = TreeItem::new(id, SharedString::from(entry.name_));
            if entry.is_dir_ {
                item.expandable(true)
            } else {
                item
            }
        })
        .collect()
}

/// 在树项目里按 id 找到可变节点。
fn find_tree_item_mut_<'a>(items: &'a mut [TreeItem], id: &str) -> Option<&'a mut TreeItem> {
    for item in items {
        if item.id.as_str() == id {
            return Some(item);
        }
        if let Some(found) = find_tree_item_mut_(&mut item.children, id) {
            return Some(found);
        }
    }
    None
}

/// 加载文件树根目录。
fn spawn_tree_root_(state: &AppState_, root: PathBuf, generation: u64) {
    let state = state.clone();
    spawn_app_(state.owner_, async move {
        let result = list_dir_blocking_(root).await;
        if state.workspace_generation_.get_untracked() != generation {
            return;
        }
        match result {
            Ok(entries) => {
                state.tree_items_.set(tree_items_from_entries_(entries));
            }
            Err(error) => set_status_(&state, error),
        }
    });
}

/// 展开目录时加载其直接子项。
fn expand_tree_dir_(state: &AppState_, id: &str) {
    let path = PathBuf::from(id);
    if !path.is_dir() {
        return;
    }
    if state.loaded_dirs_.borrow().contains(&path) {
        return;
    }
    state.loaded_dirs_.borrow_mut().insert(path.clone());
    let state = state.clone();
    let generation = state.workspace_generation_.get_untracked();
    let parent_id = id.to_owned();
    spawn_app_(state.owner_, async move {
        let result = list_dir_blocking_(path.clone()).await;
        if state.workspace_generation_.get_untracked() != generation {
            return;
        }
        match result {
            Ok(entries) => {
                let children = tree_items_from_entries_(entries);
                let mut items = state.tree_items_.get_untracked();
                if let Some(item) = find_tree_item_mut_(&mut items, &parent_id) {
                    item.children = children;
                    state.tree_items_.set(items);
                }
            }
            Err(error) => {
                state.loaded_dirs_.borrow_mut().remove(&path);
                set_status_(&state, error);
            }
        }
    });
}

/// 点击文件树中的文件。
fn open_tree_path_(state: &AppState_, id: &str) {
    let path = PathBuf::from(id);
    if path.is_dir() {
        return;
    }
    open_file_(state, path, None);
}

/// 激活一个标签页。
fn activate_tab_(state: &AppState_, id: u64) {
    if state.tabs_.get_untracked().iter().any(|tab| tab.id_ == id) {
        state.active_tab_.set(Some(id));
    }
}

/// 关闭一个标签页。
fn close_tab_(state: &AppState_, id: u64) {
    let mut tabs = state.tabs_.get_untracked();
    let Some(index) = tabs.iter().position(|tab| tab.id_ == id) else {
        return;
    };
    let was_active = state.active_tab_.get_untracked() == Some(id);
    tabs.remove(index);
    if was_active {
        let next_active = if tabs.is_empty() {
            None
        } else {
            let next_index = index.min(tabs.len() - 1);
            Some(tabs[next_index].id_)
        };
        state.active_tab_.set(next_active);
    }
    state.tabs_.set(tabs);
}

/// 打开文件；文本/二进制在后台读取，SVG 直接以 URL 打开。
fn open_file_(state: &AppState_, path: PathBuf, line: Option<u32>) {
    if state.workspace_.get_untracked().is_none() {
        return;
    }
    if let Some(tab) = state
        .tabs_
        .get_untracked()
        .into_iter()
        .find(|tab| tab.path_ == path)
    {
        state.active_tab_.set(Some(tab.id_));
        if let Some(line) = line {
            schedule_jump_(state, tab.id_, line);
        }
        return;
    }
    let state = state.clone();
    let workspace_generation = state.workspace_generation_.get_untracked();
    spawn_app_(state.owner_, async move {
        let result = load_document_blocking_(path.clone()).await;
        if state.workspace_generation_.get_untracked() != workspace_generation {
            return;
        }
        let document = match result {
            Ok(document) => document,
            Err(error) => {
                set_status_(&state, error);
                return;
            }
        };
        if let Some(tab) = state
            .tabs_
            .get_untracked()
            .into_iter()
            .find(|tab| tab.path_ == path)
        {
            state.active_tab_.set(Some(tab.id_));
            if let Some(line) = line {
                schedule_jump_(&state, tab.id_, line);
            }
            return;
        }
        let Some(tab) = make_tab_(&state, path.clone(), document) else {
            return;
        };
        let mut tabs = state.tabs_.get_untracked();
        tabs.push(tab.clone());
        state.tabs_.set(tabs);
        state.active_tab_.set(Some(tab.id_));
        if let Some(line) = line {
            schedule_jump_(&state, tab.id_, line);
        }
    });
}

/// 为一个已读取的文档创建标签页。
fn make_tab_(state: &AppState_, path: PathBuf, document: LoadedDocument_) -> Option<Tab_> {
    let (kind, content, language) = match document {
        LoadedDocument_::Code { text_, language_ } => (
            DocKind_::Code,
            SharedString::from(text_),
            language_.map(SharedString::from),
        ),
        LoadedDocument_::Svg { text_ } => (DocKind_::Svg, SharedString::from(text_), None),
        LoadedDocument_::Binary => (DocKind_::Binary, SharedString::default(), None),
    };
    let id = state.next_tab_.get_untracked() + 1u64;
    state.next_tab_.set(id);
    let title = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| path.display().to_string());
    Some(Tab_ {
        id_: id,
        path_: path,
        title_: SharedString::from(title),
        kind_: kind,
        content_: content,
        language_: language,
    })
}

/// 在界面刷新后把 Editor 滚动到指定行。
fn schedule_jump_(state: &AppState_, tab_id: u64, line: u32) {
    let state = state.clone();
    spawn_app_(state.owner_, async move {
        let line = line.saturating_sub(1);
        for _ in 0..20u32 {
            let _ = timer(Duration::from_millis(16u64)).await;
            if state.active_tab_.get_untracked() != Some(tab_id) {
                return;
            }
            let Some(tab) = active_tab_(&state) else {
                return;
            };
            if tab.kind_ != DocKind_::Code {
                return;
            }
            if let Some(api) = state.editor_ref_.api::<EditorApi>() {
                api.go_to_line(line);
                return;
            }
        }
    });
}

/// 当前是否显示可由菜单操作的只读代码文档。
fn editor_commands_available_(state: &AppState_) -> bool {
    active_kind_(state) == Some(DocKind_::Code)
}

/// 对当前只读 Editor 执行菜单命令。
fn run_editor_command_(state: &AppState_, command: EditorCommand) {
    if !editor_commands_available_(state) {
        return;
    }
    if let Some(api) = state.editor_ref_.api::<EditorApi>() {
        api.run(command);
    }
}

/// 切换 WebKit 兼容模式并提示重启。
fn toggle_webkit_compat_(state: &AppState_) {
    let mut settings = state.settings_.get_untracked();
    settings.webkit_disable_sandbox_ = !settings.webkit_disable_sandbox_;
    if let Err(error) = save_settings_(state.data_dir_.as_deref(), &settings) {
        set_status_(state, error);
        return;
    }
    state.settings_.set(settings);
    set_status_(state, "WebKit 兼容模式已保存，重启 cqb_navi 后生效");
}

/// 服务状态的显示文本。
fn server_status_text_(state: &AppState_) -> String {
    let Some(workspace) = state.workspace_.get() else {
        return String::new();
    };
    let index_running = matches!(state.index_.get(), IndexState_::Running { .. });
    match state.server_.get() {
        ServerState_::Connected(health) if health.indexed_ => {
            let version = health
                .version_id_
                .map(|id| format!("v{id}"))
                .unwrap_or_else(|| "当前版本".to_owned());
            let commit = health
                .commit_
                .as_deref()
                .map(|commit| format!(" · {}", short_commit_(commit)))
                .unwrap_or_default();
            let suffix = if index_running { " · 索引中" } else { "" };
            format!("已连接 · {version}{commit}{suffix}")
        }
        ServerState_::Connected(_) => {
            let suffix = if index_running { " · 索引中" } else { "" };
            format!("已连接 · 索引未就绪{suffix}")
        }
        ServerState_::Starting => "正在启动索引服务…".to_owned(),
        ServerState_::Failed(_) => "服务不可用".to_owned(),
        ServerState_::Disconnected => {
            if workspace.has_index_ {
                "服务未运行".to_owned()
            } else if workspace.has_cargo_ {
                "尚未建立索引".to_owned()
            } else {
                "无索引".to_owned()
            }
        }
    }
}

/// 提交号前 8 位。
fn short_commit_(commit: &str) -> String {
    commit.chars().take(8).collect()
}

/// 搜索框的占位提示。
fn search_placeholder_(state: &AppState_) -> String {
    let Some(workspace) = state.workspace_.get() else {
        return "打开工作区后搜索".to_owned();
    };
    match state.server_.get() {
        ServerState_::Connected(health) if health.indexed_ => {
            "输入 CQB 查询，按回车搜索".to_owned()
        }
        ServerState_::Connected(_) => "索引尚未就绪".to_owned(),
        ServerState_::Starting => "索引服务正在启动…".to_owned(),
        ServerState_::Failed(_) => "索引服务不可用".to_owned(),
        ServerState_::Disconnected => {
            if workspace.has_index_ {
                "服务未运行".to_owned()
            } else if workspace.has_cargo_ {
                "尚未建立索引".to_owned()
            } else {
                "此工作区不支持搜索".to_owned()
            }
        }
    }
}

/// 当前是否显示搜索结果区。
fn has_search_view_(state: &AppState_) -> bool {
    !state.search_query_.get().trim().is_empty()
        || state.search_running_.get()
        || state.search_error_.get().is_some()
}

/// 启动进程轮询任务。
fn spawn_process_poll_(state: &AppState_) {
    let state = state.clone();
    spawn_app_(state.owner_, async move {
        loop {
            let _ = timer(Duration::from_millis(200u64)).await;
            reap_now_(&state);
        }
    });
}

/// 打开初始工作区：优先命令行的目录，否则历史中最近的有效目录。
fn open_initial_workspace_(state: &AppState_) {
    let initial =
        super::initial_workspace_().or_else(|| state.history_store_.borrow().last_valid_());
    if let Some(path) = initial {
        open_workspace_(state, &path);
    }
}

/// 一个小型文字按钮。
fn action_button_(
    label: impl Fn() -> String + 'static,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    view()
        .flex_none()
        .px(px(8.0))
        .py(px(4.0))
        .rounded(px(6.0))
        .bg(move || theme().muted)
        .text_color(move || theme().muted_foreground)
        .role(AccessibilityRole::Button)
        .on_press(on_press)
        .child(text(label).text_size(px(11.0)))
}

/// 一个小型图标按钮。
fn icon_button_(
    label: &'static str,
    aria: &'static str,
    on_press: impl Fn() + 'static,
) -> impl IntoElement {
    view()
        .flex_none()
        .w(px(22.0))
        .h(px(22.0))
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .text_color(move || theme().muted_foreground)
        .role(AccessibilityRole::Button)
        .label(aria)
        .on_press(on_press)
        .child(text(label).text_size(px(14.0)))
}

/// 菜单按钮中的一条横线。
fn menu_glyph_line_() -> impl IntoElement {
    view()
        .w_full()
        .h(px(1.5))
        .rounded(px(1.0))
        .bg(move || theme().sidebar_foreground)
}

/// 三条横线组成的菜单按钮图标。
fn menu_glyph_() -> impl IntoElement {
    view()
        .flex_col()
        .gap(px(3.0))
        .w(px(14.0))
        .child(menu_glyph_line_())
        .child(menu_glyph_line_())
        .child(menu_glyph_line_())
}

/// 菜单中的一行操作，可按条件禁用。
fn menu_action_with_(
    label: &'static str,
    shortcut: Option<String>,
    disabled: impl Fn() -> bool + 'static,
    on_select: impl Fn() + 'static,
) -> impl IntoElement {
    let mut item = menu_item()
        .disabled(disabled)
        .on_select(on_select)
        .flex_row()
        .items_center()
        .justify_between()
        .gap_2()
        .px(px(8.0))
        .py(px(6.0))
        .rounded(px(4.0))
        .text_size(px(12.0))
        .text_color(move || theme().foreground)
        .app_class("hover:bg-accent focus:bg-accent disabled:opacity-50")
        .accessibility_label(label)
        .child(text(label));
    if let Some(shortcut) = shortcut {
        item = item.child(
            text(shortcut)
                .text_size(px(10.0))
                .text_color(move || theme().muted_foreground),
        );
    }
    item
}

/// 菜单中的一行操作。
fn menu_action_(
    label: &'static str,
    shortcut: Option<String>,
    on_select: impl Fn() + 'static,
) -> impl IntoElement {
    menu_action_with_(label, shortcut, || false, on_select)
}

/// 标准菜单角色的平台快捷键文案。
fn menu_role_shortcut_(role: MenuRole) -> Option<String> {
    role.shortcut(false).map(|shortcut| shortcut.label())
}

/// 使用桌面菜单角色的操作项；角色负责在菜单关闭后执行退出等动作。
fn menu_role_action_(label: &'static str, role: MenuRole) -> impl IntoElement {
    menu_action_(label, menu_role_shortcut_(role), move || {
        perform_menu_role(role)
    })
}

/// 菜单中的复选项。
fn menu_checkable_(
    label: &'static str,
    checked: impl Fn() -> bool + 'static,
    disabled: impl Fn() -> bool + 'static,
    close_on_select: bool,
    on_select: impl Fn() + 'static,
) -> impl IntoElement {
    let indicator = |s: StyleRefinement| {
        s.w(px(16.0))
            .opacity(0.0)
            .checked(|s| s.opacity(1.0))
    };
    menu_item()
        .role(AccessibilityRole::MenuItemCheckbox)
        .accessibility_label(label)
        .checked(move || Some(checked()))
        .disabled(disabled)
        .close_on_select(close_on_select)
        .indicator_style(indicator)
        .indicator(text("✓"))
        .on_select(on_select)
        .flex_row()
        .items_center()
        .gap_2()
        .px(px(8.0))
        .py(px(6.0))
        .rounded(px(4.0))
        .text_size(px(12.0))
        .text_color(move || theme().foreground)
        .app_class("hover:bg-accent focus:bg-accent disabled:opacity-50")
        .child(text(label))
}

/// 菜单中带箭头的子菜单入口。
fn menu_submenu_trigger_(label: &'static str) -> impl IntoElement {
    view()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_2()
        .px(px(8.0))
        .py(px(6.0))
        .rounded(px(4.0))
        .text_size(px(12.0))
        .text_color(move || theme().foreground)
        .app_class("hover:bg-accent focus:bg-accent")
        .label(label)
        .role(AccessibilityRole::Menuitem)
        .child(text(label))
        .child(
            text("›")
                .text_size(px(12.0))
                .text_color(move || theme().muted_foreground),
        )
}

/// 菜单中的分隔线。
fn menu_separator_() -> impl IntoElement {
    menu_separator()
        .h(px(1.0))
        .my_1()
        .bg(move || theme().border)
}

/// File 菜单：打开目录、查看最近工作区历史、退出。
fn menu_file_(state: AppState_) -> impl IntoElement {
    let open_state = state.clone();
    let recent_state = state.clone();
    let recent_checked = state.clone();
    submenu()
        .trigger(menu_submenu_trigger_("File"))
        .child(menu_action_("Open Folder…", None, move || {
            choose_workspace_(&open_state)
        }))
        .child(menu_checkable_(
            "Recent Workspaces",
            move || recent_checked.show_history_.get(),
            move || state.workspace_.get().is_none(),
            true,
            move || toggle_history_(&recent_state),
        ))
        .child(menu_separator_())
        .child(menu_role_action_("Quit", MenuRole::Quit))
}

/// Edit 菜单：只读代码查看器支持复制与全选，其余编辑动作显示为禁用。
/// 自定义菜单关闭后焦点回到触发按钮，标准编辑角色会落到该按钮上，因此这里直接调用
/// 当前 Editor 的命令。
fn menu_edit_(state: AppState_) -> impl IntoElement {
    let copy_state = state.clone();
    let copy_disabled = state.clone();
    let select_state = state.clone();
    let select_disabled = state;
    submenu()
        .trigger(menu_submenu_trigger_("Edit"))
        .child(menu_action_with_(
            "Undo",
            menu_role_shortcut_(MenuRole::Undo),
            || true,
            || {},
        ))
        .child(menu_action_with_(
            "Redo",
            menu_role_shortcut_(MenuRole::Redo),
            || true,
            || {},
        ))
        .child(menu_separator_())
        .child(menu_action_with_(
            "Cut",
            menu_role_shortcut_(MenuRole::Cut),
            || true,
            || {},
        ))
        .child(menu_action_with_(
            "Copy",
            menu_role_shortcut_(MenuRole::Copy),
            move || !editor_commands_available_(&copy_disabled),
            move || run_editor_command_(&copy_state, EditorCommand::Copy),
        ))
        .child(menu_action_with_(
            "Paste",
            menu_role_shortcut_(MenuRole::Paste),
            || true,
            || {},
        ))
        .child(menu_separator_())
        .child(menu_action_with_(
            "Select All",
            menu_role_shortcut_(MenuRole::SelectAll),
            move || !editor_commands_available_(&select_disabled),
            move || run_editor_command_(&select_state, EditorCommand::SelectAll),
        ))
}

/// View 菜单：WebKit 兼容模式开关。
fn menu_view_(state: AppState_) -> impl IntoElement {
    let webkit_state = state.clone();
    let webkit_toggle_state = state.clone();
    let tag_state = state.clone();
    let tag_checked = state.clone();
    let tag_disabled = state.clone();
    submenu()
        .trigger(menu_submenu_trigger_("View"))
        .child(menu_checkable_(
            "WebKit Compatibility Mode",
            move || webkit_state.settings_.get().webkit_disable_sandbox_,
            || false,
            false,
            move || toggle_webkit_compat_(&webkit_toggle_state),
        ))
        .child(menu_checkable_(
            "Tag Review",
            move || tag_checked.show_tags_.get(),
            move || tag_disabled.workspace_.get().is_none(),
            true,
            move || toggle_tags_panel_(&tag_state),
        ))
}

/// Help 菜单。
fn menu_help_(state: AppState_) -> impl IntoElement {
    let about_state = state;
    submenu()
        .trigger(menu_submenu_trigger_("Help"))
        .child(menu_action_("About CQB Navi", None, move || {
            show_about_(&about_state)
        }))
}

/// 顶部左上角的应用菜单按钮。
fn app_menu_(state: AppState_) -> impl IntoElement {
    menu()
        .offset(px(4.0))
        .trigger(
            view()
                .w(px(28.0))
                .h(px(28.0))
                .items_center()
                .justify_center()
                .rounded(px(5.0))
                .app_class("hover:bg-accent aria-expanded:bg-accent")
                .role(AccessibilityRole::Button)
                .test_id("main-menu")
                .label("Main menu")
                .child(menu_glyph_()),
        )
        .popup_class("min-w-48 rounded-lg border border-border bg-popover p-1 shadow-lg")
        .child(menu_file_(state.clone()))
        .child(menu_edit_(state.clone()))
        .child(menu_view_(state.clone()))
        .child(menu_help_(state))
}

/// 应用顶部栏：左上角菜单按钮与当前工作区名称。
fn top_bar_(state: AppState_) -> impl IntoElement {
    let title_state = state.clone();
    view()
        .flex_none()
        .w_full()
        .h(px(38.0))
        .flex_row()
        .items_center()
        .gap_2()
        .px(px(8.0))
        .bg(move || theme().sidebar)
        .text_color(move || theme().sidebar_foreground)
        .border_b(px(1.0))
        .border_color(move || theme().border)
        .child(app_menu_(state))
        .child(
            view()
                .flex_1()
                .min_w(px(0.0))
                .overflow_hidden()
                .child(
                    text(move || {
                        title_state
                            .workspace_
                            .get()
                            .map(|workspace| workspace.name_)
                            .unwrap_or_else(|| "CQB Navi".to_owned())
                    })
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .number_of_lines(1),
                ),
        )
}

/// 左侧栏头部：打开工作区时显示路径、服务状态与索引按钮。
fn header_(state: AppState_) -> impl IntoElement {
    let cond_state = state.clone();
    let body_state = state.clone();
    when(
        move || cond_state.workspace_.get().is_some(),
        move || {
            view()
                .flex_none()
                .flex_col()
                .p(px(12.0))
                .border_b(px(1.0))
                .border_color(move || theme().border)
                .child(workspace_header_(body_state.clone()))
        },
    )
}

/// 当前工作区的路径、服务状态和索引按钮。
fn workspace_header_(state: AppState_) -> impl IntoElement {
    let path_state = state.clone();
    let status_state = state.clone();
    let actions_state = state.clone();
    view()
        .flex_col()
        .gap_1()
        .child(
            text(move || {
                path_state
                    .workspace_
                    .get()
                    .map(|workspace| workspace.root_.display().to_string())
                    .unwrap_or_default()
            })
            .text_size(px(11.0))
            .text_color(move || theme().muted_foreground)
            .number_of_lines(1),
        )
        .child(
            text(move || server_status_text_(&status_state))
                .text_size(px(11.0))
                .text_color(move || theme().muted_foreground)
                .number_of_lines(2),
        )
        .child(dynamic(move || action_buttons_(actions_state.clone())))
}

/// 根据服务与索引状态生成按钮。
fn action_buttons_(state: AppState_) -> impl IntoElement {
    let mut row = view().flex_row().items_center().gap_2().flex_wrap();
    let Some(workspace) = state.workspace_.get() else {
        return row;
    };
    let index_running = matches!(state.index_.get(), IndexState_::Running { .. });
    match state.server_.get() {
        ServerState_::Connected(_) => {
            if index_running {
                row = row.child(
                    text("索引进行中…")
                        .text_size(px(11.0))
                        .text_color(move || theme().muted_foreground),
                );
            } else {
                let incremental_state = state.clone();
                let full_state = state.clone();
                row = row
                    .child(action_button_(
                        || "增量索引".to_owned(),
                        move || request_index_(&incremental_state, ScanKind_::Incremental),
                    ))
                    .child(action_button_(
                        || "全量索引".to_owned(),
                        move || request_index_(&full_state, ScanKind_::Full),
                    ));
            }
        }
        ServerState_::Starting => {
            row = row.child(
                text("服务启动中…")
                    .text_size(px(11.0))
                    .text_color(move || theme().muted_foreground),
            );
        }
        ServerState_::Failed(_) | ServerState_::Disconnected => {
            if workspace.has_index_ {
                let start_state = state.clone();
                row = row.child(action_button_(
                    || "启动服务".to_owned(),
                    move || request_start_service_(&start_state),
                ));
            } else if workspace.has_cargo_ {
                let index_state = state.clone();
                row = row.child(action_button_(
                    || "建立索引".to_owned(),
                    move || request_index_(&index_state, ScanKind_::Initial),
                ));
            }
        }
    }
    row
}

/// 左侧主体（搜索 + 文件树）。
fn normal_sidebar_(state: AppState_) -> impl IntoElement {
    let input_state = state.clone();
    let results_cond_state = state.clone();
    let results_state = state.clone();
    let tree_state = state.clone();
    view()
        .flex_1()
        .min_h(px(0.0))
        .flex_col()
        .gap_2()
        .p(px(12.0))
        .child(search_box_(input_state))
        .child(when(
            move || has_search_view_(&results_cond_state),
            move || search_results_(results_state.clone()),
        ))
        .child(
            view()
                .flex_1()
                .min_h(px(0.0))
                .flex_col()
                .gap_1()
                .child(
                    text("文件")
                        .text_size(px(11.0))
                        .text_color(move || theme().muted_foreground),
                )
                .child(file_tree_(tree_state)),
        )
}

/// 查询输入框。
fn search_box_(state: AppState_) -> impl IntoElement {
    let value_state = state.clone();
    let placeholder_state = state.clone();
    let readonly_state = state.clone();
    let background_state = state.clone();
    let change_state = state.clone();
    let submit_state = state.clone();
    input()
        .value(move || value_state.search_query_.get())
        .placeholder(move || search_placeholder_(&placeholder_state))
        .readonly(move || !can_search_(&readonly_state))
        .on_change(move |text: &str| update_search_query_(&change_state, text.to_owned()))
        .on_submit(move |_text: &str| run_search_(&submit_state))
        .w_full()
        .flex_none()
        .px(px(8.0))
        .py(px(6.0))
        .rounded(px(6.0))
        .bg(move || {
            if can_search_(&background_state) {
                theme().background
            } else {
                theme().muted
            }
        })
        .text_color(move || theme().foreground)
        .text_size(px(12.0))
        .border(px(1.0))
        .border_color(move || theme().border)
}

/// 搜索结果和状态提示。
fn search_results_(state: AppState_) -> impl IntoElement {
    let count_state = state.clone();
    let error_cond_state = state.clone();
    let error_text_state = state.clone();
    let items_state = state.clone();
    let row_state = state.clone();
    view()
        .flex_1()
        .min_h(px(0.0))
        .flex_col()
        .gap_1()
        .child(
            text(move || search_count_text_(&count_state))
                .text_size(px(11.0))
                .text_color(move || theme().muted_foreground),
        )
        .child(when(
            move || error_cond_state.search_error_.get().is_some(),
            move || {
                text(move || error_text_state.search_error_.get().unwrap_or_default())
                    .text_size(px(11.0))
                    .text_color(move || theme().destructive)
                    .number_of_lines(3)
            },
        ))
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.0))
                .child(view().flex_col().gap_1().w_full().child(each(
                    items_state.search_items_,
                    |item: &SearchItem_| item.id_,
                    move |item, _| {
                        let open_state = row_state.clone();
                        view()
                            .flex_col()
                            .gap_1()
                            .px(px(8.0))
                            .py(px(6.0))
                            .rounded(px(4.0))
                            .on_press(move || {
                                let value = item.get_untracked();
                                open_file_(&open_state, value.file_.clone(), Some(value.line_));
                            })
                            .child(
                                view()
                                    .flex_row()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        text(move || item.get().kind_.clone())
                                            .text_size(px(10.0))
                                            .text_color(move || theme().muted_foreground),
                                    )
                                    .child(
                                        text(move || item.get().title_.clone())
                                            .text_size(px(12.0))
                                            .number_of_lines(1)
                                            .flex_1()
                                            .min_w(px(0.0)),
                                    ),
                            )
                            .child(when(
                                move || item.get().detail_.is_some(),
                                move || {
                                    text(move || item.get().detail_.clone().unwrap_or_default())
                                        .text_size(px(10.0))
                                        .text_color(move || theme().muted_foreground)
                                        .number_of_lines(1)
                                },
                            ))
                    },
                ))),
        )
}

/// 文件树。
fn file_tree_(state: AppState_) -> impl IntoElement {
    let items_state = state.clone();
    let expand_state = state.clone();
    let press_state = state.clone();
    let action_state = state.clone();
    tree()
        .items(move || items_state.tree_items_.get())
        .accessibility_label(Some(SharedString::from("文件")))
        .text_color(move || theme().sidebar_foreground)
        .flex_1()
        .min_h(px(0.0))
        .w_full()
        .list_class("p-1")
        .item_class(
            "group rounded-md hover:bg-accent selected:bg-primary/10 focus-visible:outline-2 \
             focus-visible:-outline-offset-2 focus-visible:outline-ring disabled:opacity-50",
        )
        .render_item(|entry: &TreeEntry| {
            let folder = entry.folder;
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .w_full()
                .h(px(26.0))
                .pl(px(8.0 + 16.0 * entry.depth as f32))
                .child(
                    view()
                        .flex_none()
                        .w(px(14.0))
                        .items_center()
                        .justify_center()
                        .app_class(if folder {
                            "transition-transform group-aria-expanded:rotate-90"
                        } else {
                            ""
                        })
                        .child(
                            text(if folder { "›" } else { "" })
                                .text_size(px(14.0))
                                .text_color(move || theme().muted_foreground),
                        ),
                )
                .child(
                    view()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .child(
                            text(entry.label.clone())
                                .text_size(px(12.0))
                                .number_of_lines(1),
                        ),
                )
        })
        .on_expand(move |id: &SharedString| expand_tree_dir_(&expand_state, id.as_str()))
        .on_item_press(move |event: &TreeItemPress| {
            if event.clicks < 2u32 {
                open_tree_path_(&press_state, event.id.as_str());
            }
        })
        .on_action(move |id: &SharedString| open_tree_path_(&action_state, id.as_str()))
}

/// 最近工作区列表。
fn history_panel_(state: AppState_) -> impl IntoElement {
    let clear_state = state.clone();
    let empty_cond_state = state.clone();
    let empty_open_state = state.clone();
    let list_cond_state = state.clone();
    let list_row_state = state.clone();
    let history_signal = state.history_;
    view()
        .flex_1()
        .min_h(px(0.0))
        .flex_col()
        .gap_2()
        .p(px(12.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    text("最近工作区")
                        .text_size(px(12.0))
                        .font_weight(FontWeight::BOLD),
                )
                .child(action_button_(
                    || "清空".to_owned(),
                    move || clear_history_(&clear_state),
                )),
        )
        .child(when(
            move || empty_cond_state.history_.get().is_empty(),
            move || {
                let open_state = empty_open_state.clone();
                view()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(
                        text("还没有打开过工作区")
                            .text_size(px(12.0))
                            .text_color(move || theme().muted_foreground),
                    )
                    .child(action_button_(
                        || "打开工作区…".to_owned(),
                        move || choose_workspace_(&open_state),
                    ))
            },
        ))
        .child(when(
            move || !list_cond_state.history_.get().is_empty(),
            move || {
                let row_state = list_row_state.clone();
                scroll()
                    .flex_1()
                    .min_h(px(0.0))
                    .child(view().flex_col().gap_1().w_full().child(each(
                        history_signal,
                        |entry: &WorkspaceEntry_| entry.path_.clone(),
                        move |entry, _| {
                            let value = entry.get_untracked();
                            let path = value.path_;
                            let name = workspace_name_(&path);
                            let path_text = path.display().to_string();
                            let open_state = row_state.clone();
                            let open_path = path.clone();
                            let remove_state = row_state.clone();
                            let remove_path = path;
                            view()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .px(px(8.0))
                                .py(px(6.0))
                                .child(
                                    view()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .flex_col()
                                        .on_press(move || {
                                            open_history_entry_(&open_state, &open_path)
                                        })
                                        .child(text(name).text_size(px(12.0)).number_of_lines(1))
                                        .child(
                                            text(path_text)
                                                .text_size(px(10.0))
                                                .text_color(move || theme().muted_foreground)
                                                .number_of_lines(1),
                                        ),
                                )
                                .child(icon_button_("×", "移除最近工作区", move || {
                                    remove_history_(&remove_state, &remove_path)
                                }))
                        },
                    )))
            },
        ))
}

/// 标签词汇表面板的条目计数文本。
fn tag_count_text_(state: &AppState_) -> String {
    if state.tag_running_.get() {
        return "加载中…".to_owned();
    }
    if state.tag_error_.get().is_some() {
        return "请求失败".to_owned();
    }
    let (total, shown) = if state.tag_mode_.get() == TagPanelMode_::Gaps {
        (
            state.gap_total_.get(),
            state.gap_items_.get().len(),
        )
    } else {
        (
            state.tag_total_.get(),
            state.tag_items_.get().len(),
        )
    };
    if total == 0u64 {
        return "没有条目".to_owned();
    }
    if total as usize > shown {
        format!("共 {total} 条，显示前 {shown} 条")
    } else {
        format!("共 {total} 条")
    }
}

/// 出现位置列表的计数文本。
fn tag_occurrence_count_text_(state: &AppState_) -> String {
    if state.tag_occurrences_running_.get() {
        return "加载中…".to_owned();
    }
    if state.tag_error_.get().is_some() {
        return "请求失败".to_owned();
    }
    let total = state.tag_occurrences_total_.get();
    let shown = state.tag_occurrences_.get().len();
    if total == 0u64 {
        return "没有出现记录".to_owned();
    }
    if total as usize > shown {
        format!("共 {total} 次出现，显示前 {shown} 次")
    } else {
        format!("共 {total} 次出现")
    }
}

/// 用户标签词汇表列表与缺失标签视图。
fn tag_inventory_view_(state: AppState_) -> impl IntoElement {
    let pending_state = state.clone();
    let pending_click_state = state.clone();
    let all_state = state.clone();
    let all_click_state = state.clone();
    let gaps_state = state.clone();
    let gaps_click_state = state.clone();
    let count_state = state.clone();
    let list_cond_state = state.clone();
    let tag_items = state.tag_items_;
    let tag_row_state = state.clone();
    let gap_cond_state = state.clone();
    let gap_items = state.gap_items_;
    let gap_row_state = state.clone();
    view()
        .flex_1()
        .min_h(px(0.0))
        .flex_col()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(action_button_(
                    move || tag_mode_button_label_(&pending_state, TagPanelMode_::Pending),
                    move || set_tag_mode_(&pending_click_state, TagPanelMode_::Pending),
                ))
                .child(action_button_(
                    move || tag_mode_button_label_(&all_state, TagPanelMode_::All),
                    move || set_tag_mode_(&all_click_state, TagPanelMode_::All),
                ))
                .child(action_button_(
                    move || tag_mode_button_label_(&gaps_state, TagPanelMode_::Gaps),
                    move || set_tag_mode_(&gaps_click_state, TagPanelMode_::Gaps),
                )),
        )
        .child(
            text(move || tag_count_text_(&count_state))
                .text_size(px(11.0))
                .text_color(move || theme().muted_foreground),
        )
        .child(when(
            move || list_cond_state.tag_mode_.get() != TagPanelMode_::Gaps,
            move || {
                let tag_row_state = tag_row_state.clone();
                scroll()
                    .flex_1()
                    .min_h(px(0.0))
                    .child(view().flex_col().gap_1().w_full().child(each(
                        tag_items,
                        |item: &TagItem_| item.id_,
                        move |item, _| {
                            let value = item.get_untracked();
                            let position_state = tag_row_state.clone();
                            let position_item = value.clone();
                            let approve_state = tag_row_state.clone();
                            let approve_item = value.clone();
                            let delete_state = tag_row_state.clone();
                            let delete_item = value.clone();
                            let info_state = tag_row_state.clone();
                            let info_item = value.clone();
                            let mut buttons = view()
                                .flex_none()
                                .flex_row()
                                .gap_1()
                                .child(action_button_(
                                    || "位置".to_owned(),
                                    move || {
                                        view_tag_occurrences_(&position_state, &position_item)
                                    },
                                ));
                            if value.in_vocabulary_ && value.status_ != TagStatus::Approved {
                                buttons = buttons.child(action_button_(
                                    || "批准".to_owned(),
                                    move || {
                                        review_tag_(&approve_state, &approve_item, TagAction::Approve)
                                    },
                                ));
                            }
                            if value.in_vocabulary_ {
                                buttons = buttons.child(action_button_(
                                    || "删除".to_owned(),
                                    move || {
                                        review_tag_(&delete_state, &delete_item, TagAction::Delete)
                                    },
                                ));
                            }
                            view()
                                .flex_row()
                                .items_start()
                                .gap_2()
                                .px(px(8.0))
                                .py(px(6.0))
                                .rounded(px(4.0))
                                .child(
                                    view()
                                        .flex_col()
                                        .gap_1()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .on_press(move || {
                                            view_tag_occurrences_(&info_state, &info_item)
                                        })
                                        .child(
                                            text(move || item.get().tag_text_.clone())
                                                .text_size(px(12.0))
                                                .number_of_lines(1),
                                        )
                                        .child(
                                            text(move || {
                                                let item = item.get();
                                                let status = if item.in_vocabulary_ {
                                                    status_label_(item.status_)
                                                } else {
                                                    "未收录"
                                                };
                                                format!(
                                                    "出现 {} 次 · {}",
                                                    item.occurrences_, status,
                                                )
                                            })
                                            .text_size(px(10.0))
                                            .text_color(move || theme().muted_foreground)
                                            .number_of_lines(2),
                                        ),
                                )
                                .child(buttons)
                        },
                    )))
            },
        ))
        .child(when(
            move || gap_cond_state.tag_mode_.get() == TagPanelMode_::Gaps,
            move || {
                let gap_row_state = gap_row_state.clone();
                scroll()
                    .flex_1()
                    .min_h(px(0.0))
                    .child(view().flex_col().gap_1().w_full().child(each(
                        gap_items,
                        |item: &GapItem_| item.id_,
                        move |item, _| {
                            let value = item.get_untracked();
                            let open_state = gap_row_state.clone();
                            let open_file = value.file_;
                            let open_line = value.line_;
                            view()
                                .flex_col()
                                .gap_1()
                                .px(px(8.0))
                                .py(px(6.0))
                                .rounded(px(4.0))
                                .on_press(move || {
                                    open_file_(
                                        &open_state,
                                        open_file.clone(),
                                        Some(open_line),
                                    );
                                })
                                .child(
                                    text(move || item.get().title_.clone())
                                        .text_size(px(12.0))
                                        .number_of_lines(1),
                                )
                                .child(
                                    text(move || {
                                        format!(
                                            "{} · 缺少 {}",
                                            item.get().kind_.clone(),
                                            item.get().missing_.clone(),
                                        )
                                    })
                                    .text_size(px(10.0))
                                    .text_color(move || theme().muted_foreground)
                                    .number_of_lines(2),
                                )
                        },
                    )))
            },
        ))
}

/// 单个用户标签的出现位置视图。
fn tag_occurrences_view_(state: AppState_) -> impl IntoElement {
    let back_state = state.clone();
    let title_state = state.clone();
    let count_state = state.clone();
    let items_state = state.clone();
    let row_state = state.clone();
    view()
        .flex_1()
        .min_h(px(0.0))
        .flex_col()
        .gap_2()
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(action_button_(
                    || "← 返回词汇表".to_owned(),
                    move || back_to_tags_(&back_state),
                ))
                .child(
                    text(move || {
                        title_state
                            .tag_selected_
                            .get()
                            .map(|selection| {
                                tag_text_(selection.meta_, &selection.label_)
                            })
                            .unwrap_or_default()
                    })
                    .text_size(px(12.0))
                    .font_weight(FontWeight::BOLD)
                    .number_of_lines(1),
                ),
        )
        .child(
            text(move || tag_occurrence_count_text_(&count_state))
                .text_size(px(11.0))
                .text_color(move || theme().muted_foreground),
        )
        .child(
            scroll()
                .flex_1()
                .min_h(px(0.0))
                .child(view().flex_col().gap_1().w_full().child(each(
                    items_state.tag_occurrences_,
                    |item: &OccurrenceItem_| item.id_,
                    move |item, _| {
                        let value = item.get_untracked();
                        let open_state = row_state.clone();
                        let open_file = value.file_;
                        let open_line = value.line_;
                        view()
                            .flex_col()
                            .gap_1()
                            .px(px(8.0))
                            .py(px(6.0))
                            .rounded(px(4.0))
                            .on_press(move || {
                                open_file_(
                                    &open_state,
                                    open_file.clone(),
                                    Some(open_line),
                                );
                            })
                            .child(
                                text(move || item.get().title_.clone())
                                    .text_size(px(12.0))
                                    .number_of_lines(1),
                            )
                            .child(
                                text(move || {
                                    format!(
                                        "{} · {}",
                                        item.get().kind_.clone(),
                                        status_label_(item.get().status_),
                                    )
                                })
                                .text_size(px(10.0))
                                .text_color(move || theme().muted_foreground)
                                .number_of_lines(2),
                            )
                    },
                ))),
        )
}

/// 标签词汇表面板。
fn tags_panel_(state: AppState_) -> impl IntoElement {
    let refresh_state = state.clone();
    let lock_cond_state = state.clone();
    let lock_label_state = state.clone();
    let lock_toggle_state = state.clone();
    let error_cond_state = state.clone();
    let error_text_state = state.clone();
    let selected_cond_state = state.clone();
    let occurrence_state = state.clone();
    let inventory_state = state.clone();
    view()
        .flex_1()
        .min_h(px(0.0))
        .flex_col()
        .gap_2()
        .p(px(12.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    text("标签词汇表")
                        .text_size(px(12.0))
                        .font_weight(FontWeight::BOLD),
                )
                .child(action_button_(
                    || "刷新".to_owned(),
                    move || request_tag_refresh_(&refresh_state),
                )),
        )
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    text(move || {
                        if lock_cond_state.tag_locked_.get() {
                            "词汇表：已锁定".to_owned()
                        } else {
                            "词汇表：未锁定".to_owned()
                        }
                    })
                    .text_size(px(11.0))
                    .text_color(move || theme().muted_foreground),
                )
                .child(action_button_(
                    move || {
                        if lock_label_state.tag_locked_.get() {
                            "解锁".to_owned()
                        } else {
                            "锁定".to_owned()
                        }
                    },
                    move || {
                        let next = !lock_toggle_state.tag_locked_.get_untracked();
                        set_tag_locked_(&lock_toggle_state, next);
                    },
                )),
        )
        .child(when(
            move || error_cond_state.tag_error_.get().is_some(),
            move || {
                text(move || error_text_state.tag_error_.get().unwrap_or_default())
                    .text_size(px(11.0))
                    .text_color(move || theme().destructive)
                    .number_of_lines(3)
            },
        ))
        .child(
            when(
                move || selected_cond_state.tag_selected_.get().is_some(),
                move || tag_occurrences_view_(occurrence_state.clone()),
            )
            .otherwise(move || tag_inventory_view_(inventory_state.clone())),
        )
}

/// 左侧栏底部：提示与 WebKit 兼容模式开关。
fn footer_(state: AppState_) -> impl IntoElement {
    let status_cond_state = state.clone();
    let status_state = state.clone();
    let label_state = state.clone();
    let toggle_state = state.clone();
    view()
        .flex_none()
        .flex_col()
        .gap_2()
        .p(px(12.0))
        .border_t(px(1.0))
        .border_color(move || theme().border)
        .child(when(
            move || status_cond_state.status_.get().is_some(),
            move || {
                text(move || status_state.status_.get().unwrap_or_default())
                    .text_size(px(11.0))
                    .text_color(move || theme().muted_foreground)
                    .number_of_lines(3)
            },
        ))
        .child(
            view()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    text("WebKit 兼容模式")
                        .text_size(px(11.0))
                        .text_color(move || theme().muted_foreground),
                )
                .child(action_button_(
                    move || {
                        if label_state.settings_.get().webkit_disable_sandbox_ {
                            "已开启".to_owned()
                        } else {
                            "已关闭".to_owned()
                        }
                    },
                    move || toggle_webkit_compat_(&toggle_state),
                )),
        )
        .child(
            text("开启后需重启 cqb_navi 生效")
                .text_size(px(10.0))
                .text_color(move || theme().muted_foreground),
        )
}

/// 左侧栏。
fn sidebar_(state: AppState_) -> impl IntoElement {
    let tag_cond_state = state.clone();
    let tag_state = state.clone();
    let history_cond_state = state.clone();
    let history_state = state.clone();
    let normal_state = state.clone();
    view()
        .w(px(360.0))
        .h_full()
        .flex_col()
        .bg(move || theme().sidebar)
        .text_color(move || theme().sidebar_foreground)
        .border_r(px(1.0))
        .border_color(move || theme().border)
        .child(header_(state.clone()))
        .child(
            when(
                move || {
                    tag_cond_state.show_tags_.get()
                        && tag_cond_state.workspace_.get().is_some()
                        && !tag_cond_state.show_history_.get()
                },
                move || tags_panel_(tag_state.clone()),
            )
            .otherwise(move || {
                let history_state = history_state.clone();
                let normal_state = normal_state.clone();
                when(
                    move || {
                        history_cond_state.workspace_.get().is_none()
                            || history_cond_state.show_history_.get()
                    },
                    move || history_panel_(history_state.clone()),
                )
                .otherwise(move || normal_sidebar_(normal_state.clone()))
            }),
        )
        .child(footer_(state))
}

/// 右侧内容区。
fn main_panel_(state: AppState_) -> impl IntoElement {
    let bar_cond_state = state.clone();
    let bar_state = state.clone();
    let hint_cond_state = state.clone();
    let code_cond_state = state.clone();
    let code_state = state.clone();
    let svg_cond_state = state.clone();
    let svg_state = state.clone();
    let other_cond_state = state.clone();
    let other_state = state.clone();
    view()
        .flex_1()
        .min_h(px(0.0))
        .h_full()
        .flex_col()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(when(
            move || !bar_cond_state.tabs_.get().is_empty(),
            move || tab_bar_(bar_state.clone()),
        ))
        .child(when(
            move || active_kind_(&hint_cond_state) == Some(DocKind_::Svg),
            move || {
                view()
                    .flex_none()
                    .w_full()
                    .px(px(10.0))
                    .py(px(3.0))
                    .bg(move || theme().muted)
                    .child(
                        text("SVG 视图：Ctrl+滚轮缩放，中键拖动平移，Ctrl+0 复位")
                            .text_size(px(10.0))
                            .text_color(move || theme().muted_foreground),
                    )
            },
        ))
        .child(
            view()
                .flex_1()
                .min_h(px(0.0))
                .flex_col()
                .child(when(
                    move || active_kind_(&code_cond_state) == Some(DocKind_::Code),
                    move || {
                        let value_state = code_state.clone();
                        let language_state = code_state.clone();
                        let ref_state = code_state.clone();
                        editor()
                            .value(move || active_code_text_(&value_state))
                            .language(move || active_code_language_(&language_state))
                            .read_only(true)
                            .line_numbers(true)
                            .soft_wrap(false)
                            .component_ref(&ref_state.editor_ref_)
                            .flex_1()
                            .min_h(px(0.0))
                    },
                ))
                .child(when(
                    move || active_kind_(&svg_cond_state) == Some(DocKind_::Svg),
                    move || {
                        let html_state = svg_state.clone();
                        web_view_html(move || active_svg_html_(&html_state), None)
                            .url_scheme(svg::SCHEME_, svg::serve_)
                            .injected_java_script(svg::VIEWER_JS_)
                            .flex_1()
                            .min_h(px(0.0))
                    },
                ))
                .child(when(
                    move || {
                        !matches!(
                            active_kind_(&other_cond_state),
                            Some(DocKind_::Code) | Some(DocKind_::Svg)
                        )
                    },
                    move || {
                        let text_state = other_state.clone();
                        view()
                            .flex_1()
                            .min_h(px(0.0))
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .p(px(24.0))
                            .child(
                                text(move || placeholder_text_(&text_state))
                                    .text_size(px(15.0))
                                    .text_color(move || theme().muted_foreground)
                                    .number_of_lines(6),
                            )
                    },
                )),
        )
}

/// 标签栏。
fn tab_bar_(state: AppState_) -> impl IntoElement {
    let tabs_state = state.clone();
    let row_state = state.clone();
    scroll()
        .horizontal()
        .flex_none()
        .h(px(36.0))
        .w_full()
        .bg(move || theme().muted)
        .border_b(px(1.0))
        .border_color(move || theme().border)
        .child(view().flex_row().items_center().h_full().child(each(
            tabs_state.tabs_,
            |tab: &Tab_| tab.id_,
            move |tab, _| {
                let id = tab.get_untracked().id_;
                let active_state = row_state.clone();
                let activate_state = row_state.clone();
                let close_state = row_state.clone();
                view()
                    .flex_none()
                    .flex_row()
                    .items_center()
                    .h(px(36.0))
                    .bg(move || {
                        if active_state.active_tab_.get() == Some(id) {
                            theme().background
                        } else {
                            theme().muted
                        }
                    })
                    .text_color(move || theme().foreground)
                    .child(
                        view()
                            .h_full()
                            .items_center()
                            .px(px(10.0))
                            .max_w(px(220.0))
                            .overflow_hidden()
                            .on_press(move || activate_tab_(&activate_state, id))
                            .child(
                                text(move || tab.get().title_.clone())
                                    .text_size(px(12.0))
                                    .number_of_lines(1),
                            ),
                    )
                    .child(icon_button_("×", "关闭标签页", move || {
                        close_tab_(&close_state, id)
                    }))
            },
        )))
}

/// 搜索结果的计数/状态文本。
fn search_count_text_(state: &AppState_) -> String {
    if state.search_running_.get() {
        return "搜索中…".to_owned();
    }
    if state.search_error_.get().is_some() {
        return "查询失败".to_owned();
    }
    let total = state.search_total_.get();
    let shown = state.search_items_.get().len();
    if total == 0u64 {
        return "没有结果".to_owned();
    }
    if total as usize > shown {
        format!("共 {total} 条，显示前 {shown} 条")
    } else {
        format!("共 {total} 条")
    }
}

/// 右侧空状态文本。
fn placeholder_text_(state: &AppState_) -> String {
    let Some(workspace) = state.workspace_.get() else {
        return "打开一个工作区开始浏览".to_owned();
    };
    let Some(tab) = active_tab_(state) else {
        return format!(
            "工作区：{}\n从左侧选择文件，或在搜索框输入查询后按回车。",
            workspace.name_
        );
    };
    match tab.kind_ {
        DocKind_::Binary => format!("二进制文件不预览：{}", tab.path_.display()),
        DocKind_::Code | DocKind_::Svg => String::new(),
    }
}

/// 根视图。
fn root_view_(state: AppState_) -> impl IntoElement {
    view()
        .size_full()
        .flex_col()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(top_bar_(state.clone()))
        .child(
            view()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .flex_row()
                .child(sidebar_(state.clone()))
                .child(main_panel_(state)),
        )
}

/// 构建 GUI 根窗口。
pub(super) fn root_() -> impl IntoElement {
    let state = new_state_();
    spawn_process_poll_(&state);
    open_initial_workspace_(&state);
    app_window()
        .id("main")
        .content(move || root_view_(state.clone()))
}

#[cfg(test)]
mod tests_ {
    use super::*;

    /// 测试目标：增量索引使用可用提交号，缺失或空提交号时回退为全量。
    /// Test goal: incremental indexing uses an available commit and falls back to full when the
    /// commit is missing or empty.
    ///
    /// - 手段：分别用增量/初始/全量种类与有值、缺失、空提交号调用 `resolve_scan_`。
    /// - 判定：增量且有非空提交号时保留 base；增量缺失或空提交号时变为全量；其他种类忽略
    ///   提交号且不带 base。
    /// - Method: call `resolve_scan_` with incremental/initial/full kinds and present, missing
    ///   and empty commit values.
    /// - Verdict: incremental with a non-empty commit keeps the base; incremental with a
    ///   missing or empty commit becomes full; other kinds ignore the commit and have no base.
    #[test]
    fn resolve_scan_uses_commit_and_falls_back_to_full_() {
        assert_eq!(
            resolve_scan_(ScanKind_::Incremental, Some("abc123")),
            (ScanKind_::Incremental, Some("abc123".to_owned()))
        );
        assert_eq!(
            resolve_scan_(ScanKind_::Incremental, None),
            (ScanKind_::Full, None)
        );
        assert_eq!(
            resolve_scan_(ScanKind_::Incremental, Some("")),
            (ScanKind_::Full, None)
        );
        assert_eq!(
            resolve_scan_(ScanKind_::Initial, Some("abc123")),
            (ScanKind_::Initial, None)
        );
        assert_eq!(
            resolve_scan_(ScanKind_::Full, Some("abc123")),
            (ScanKind_::Full, None)
        );
    }
}
