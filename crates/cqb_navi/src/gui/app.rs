//! GUI 状态、工作区/索引行为与界面构建。

use std::{
    cell::RefCell,
    collections::HashSet,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use nsh_base::{
    Editor, EditorApi, EditorCommand, MenuEvent, OpenChangeReason, TreeEntry, TreeItem,
    TreeItemPress, alert_dialog, editor, h_resizable, input, menu, menu_item, menu_separator,
    resizable_panel, theme, tree,
};
use nsh_core::{
    desktop::MenuRole,
    element::{
        StyleRefinement,
        desktop::{perform_menu_role, window as app_window},
    },
    geometry::Points,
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
    tabs::{DocKind_, DocumentTab_, NavEntry_, PaneId_, PaneNav_, SearchTab_, TabKind_, Tab_},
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

/// 顶部一级菜单标识。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuId_ {
    /// File 菜单。
    File,
    /// Edit 菜单。
    Edit,
    /// View 菜单。
    View,
    /// Help 菜单。
    Help,
}

/// 左侧栏当前显示的视图。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SidebarView_ {
    /// 文件树。
    Files,
    /// 最近工作区。
    History,
    /// 服务、索引与设置。
    Server,
}

/// 打开文件时如何放置文档标签。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OpenMode_ {
    /// 在目标栏新建或聚焦文档标签。
    NewTab,
    /// 用文档替换指定标签。
    ReplaceTab(u64),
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
    /// 所有标签页。
    tabs_: Signal<Vec<Tab_>>,
    /// 左栏活动标签页编号。
    active_left_: Signal<Option<u64>>,
    /// 右栏活动标签页编号。
    active_right_: Signal<Option<u64>>,
    /// 当前获得焦点的栏。
    active_pane_: Signal<PaneId_>,
    /// 下一个标签页编号。
    next_tab_: Signal<u64>,
    /// 左栏导航历史。
    nav_left_: Signal<PaneNav_>,
    /// 右栏导航历史。
    nav_right_: Signal<PaneNav_>,
    /// 左栏是否显示。
    sidebar_visible_: Signal<bool>,
    /// 左栏宽度。
    sidebar_width_: Signal<f32>,
    /// 左栏当前显示的视图。
    sidebar_view_: Signal<SidebarView_>,
    /// 工具栏中的 File/Edit/View/Help 菜单是否展开。
    menu_bar_visible_: Signal<bool>,
    /// 当前展开的一级菜单。
    menu_open_: Signal<Option<MenuId_>>,
    /// 标签面板当前模式。
    tag_mode_: Signal<TagPanelMode_>,
    /// 标签列表条目。
    tag_items_: Signal<Vec<TagItem_>>,
    /// 标签列表总数。
    tag_total_: Signal<u64>,
    /// 用户标签词汇表是否锁定。
    tag_locked_: Signal<bool>,
    /// 标签审核动作是否正在提交。
    tag_submitting_: Signal<bool>,
    /// 最近一次标签操作的反馈文本。
    tag_feedback_: Signal<Option<String>>,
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
    /// 左栏 Editor 的组件引用。
    editor_ref_left_: ComponentRef<Editor>,
    /// 右栏 Editor 的组件引用。
    editor_ref_right_: ComponentRef<Editor>,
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
    let editor_ref_left = component_ref::<Editor>();
    let editor_ref_right = component_ref::<Editor>();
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
        tabs_: signal(Vec::<Tab_>::new()),
        active_left_: signal(None),
        active_right_: signal(None),
        active_pane_: signal(PaneId_::Left),
        next_tab_: signal(0u64),
        nav_left_: signal(PaneNav_::default()),
        nav_right_: signal(PaneNav_::default()),
        sidebar_visible_: signal(true),
        sidebar_width_: signal(360.0_f32),
        sidebar_view_: signal(SidebarView_::History),
        menu_bar_visible_: signal(false),
        menu_open_: signal(None),
        tag_mode_: signal(TagPanelMode_::Pending),
        tag_items_: signal(Vec::<TagItem_>::new()),
        tag_total_: signal(0u64),
        tag_locked_: signal(false),
        tag_submitting_: signal(false),
        tag_feedback_: signal(None),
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
        editor_ref_left_: editor_ref_left,
        editor_ref_right_: editor_ref_right,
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

/// 返回指定栏的活动标签编号。
fn active_tab_id_(state: &AppState_, pane: PaneId_) -> Option<u64> {
    match pane {
        PaneId_::Left => state.active_left_.get(),
        PaneId_::Right => state.active_right_.get(),
    }
}

/// 设置指定栏的活动标签编号（不改变焦点栏）。
fn set_active_tab_id_(state: &AppState_, pane: PaneId_, id: Option<u64>) {
    match pane {
        PaneId_::Left => state.active_left_.set(id),
        PaneId_::Right => state.active_right_.set(id),
    }
}

/// 激活指定栏的一个标签页并把焦点移到该栏。
fn set_active_tab_(state: &AppState_, pane: PaneId_, id: Option<u64>) {
    set_active_tab_id_(state, pane, id);
    state.active_pane_.set(pane);
}

/// 按编号查找标签页快照。
fn find_tab_(state: &AppState_, id: u64) -> Option<Tab_> {
    state
        .tabs_
        .get()
        .into_iter()
        .find(|tab| tab.id_ == id)
}

/// 返回指定栏的全部标签页。
fn pane_tabs_(state: &AppState_, pane: PaneId_) -> Vec<Tab_> {
    state
        .tabs_
        .get()
        .into_iter()
        .filter(|tab| tab.pane_ == pane)
        .collect()
}

/// 返回指定栏的活动标签页。
fn active_tab_for_pane_(state: &AppState_, pane: PaneId_) -> Option<Tab_> {
    let id = active_tab_id_(state, pane)?;
    find_tab_(state, id).filter(|tab| tab.pane_ == pane)
}

/// 返回指定栏的活动文档。
fn active_document_(state: &AppState_, pane: PaneId_) -> Option<DocumentTab_> {
    active_tab_for_pane_(state, pane)?
        .document_()
        .cloned()
}

/// 返回指定栏活动文档的查看方式。
fn active_kind_(state: &AppState_, pane: PaneId_) -> Option<DocKind_> {
    active_document_(state, pane).map(|document| document.kind_)
}

/// 返回指定栏活动代码文档的文本。
fn active_code_text_(state: &AppState_, pane: PaneId_) -> Option<SharedString> {
    let document = active_document_(state, pane)?;
    (document.kind_ == DocKind_::Code).then(|| document.content_.clone())
}

/// 返回指定栏活动代码文档的语言。
fn active_code_language_(state: &AppState_, pane: PaneId_) -> Option<SharedString> {
    let document = active_document_(state, pane)?;
    (document.kind_ == DocKind_::Code)
        .then(|| document.language_.clone())
        .flatten()
}

/// 返回指定栏活动 SVG 文档的视口页面 HTML。
fn active_svg_html_(state: &AppState_, pane: PaneId_) -> String {
    let Some(workspace) = state.workspace_.get() else {
        return svg::viewer_html_("", None);
    };
    let Some(document) = active_document_(state, pane) else {
        return svg::viewer_html_("", None);
    };
    if document.kind_ != DocKind_::Svg {
        return svg::viewer_html_("", None);
    }
    let base = svg::svg_url_(&workspace.root_, &document.path_).ok();
    svg::viewer_html_(document.content_.as_str(), base.as_deref())
}

/// 修改一个标签页；标签不存在时不做任何事。
fn update_tab_(state: &AppState_, id: u64, update: impl FnOnce(&mut Tab_)) {
    let mut tabs = state.tabs_.get_untracked();
    let Some(tab) = tabs.iter_mut().find(|tab| tab.id_ == id) else {
        return;
    };
    update(tab);
    state.tabs_.set(tabs);
}

/// 返回指定栏的 Editor 组件引用。
fn editor_ref_(state: &AppState_, pane: PaneId_) -> ComponentRef<Editor> {
    match pane {
        PaneId_::Left => state.editor_ref_left_,
        PaneId_::Right => state.editor_ref_right_,
    }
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
        show_files_view_(state);
        return;
    }
    open_workspace_(state, root);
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
    let tag_generation = state.tag_generation_.get_untracked() + 1u64;
    state.workspace_generation_.set(generation);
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
    state.active_left_.set(None);
    state.active_right_.set(None);
    state.active_pane_.set(PaneId_::Right);
    state.next_tab_.set(0u64);
    state.nav_left_.set(PaneNav_::default());
    state.nav_right_.set(PaneNav_::default());
    state.sidebar_view_.set(SidebarView_::Files);
    state.sidebar_visible_.set(true);
    state.tag_mode_.set(TagPanelMode_::Pending);
    state.tag_items_.set(Vec::new());
    state.tag_total_.set(0u64);
    state.tag_locked_.set(false);
    state.tag_submitting_.set(false);
    state.tag_feedback_.set(None);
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
                    if vocabulary_tab_exists_(&state) {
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
                if vocabulary_tab_exists_(state) {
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

/// 更新一个搜索标签的输入；清空时同时清除旧结果。
fn update_search_query_(state: &AppState_, tab_id: u64, value: String) {
    let empty = value.trim().is_empty();
    update_tab_(state, tab_id, |tab| {
        let Some(search) = tab.search_mut_() else {
            return;
        };
        search.query_ = value;
        if empty {
            search.generation_ = search.generation_.saturating_add(1);
            search.running_ = false;
            search.items_.clear();
            search.total_ = 0;
            search.error_ = None;
            search.help_ = true;
        }
    });
}

/// 判断当前是否可搜索。
fn can_search_(state: &AppState_) -> bool {
    matches!(
        state.server_.get(),
        ServerState_::Connected(health) if health.indexed_
    )
}

/// 当前是否存在标签词汇表标签页。
fn vocabulary_tab_exists_(state: &AppState_) -> bool {
    state
        .tabs_
        .get_untracked()
        .iter()
        .any(|tab| matches!(tab.kind_, TabKind_::Vocabulary))
}

/// 执行一个搜索标签的查询。
fn run_search_(state: &AppState_, tab_id: u64) {
    let Some(tab) = find_tab_(state, tab_id) else {
        return;
    };
    let Some(search) = tab.search_() else {
        return;
    };
    let query = search.query_.trim().to_owned();
    let generation = search.generation_.saturating_add(1);
    if query.is_empty() {
        update_tab_(state, tab_id, |tab| {
            let Some(search) = tab.search_mut_() else {
                return;
            };
            search.generation_ = generation;
            search.running_ = false;
            search.items_.clear();
            search.total_ = 0;
            search.error_ = None;
            search.help_ = true;
        });
        return;
    }
    let Some(workspace) = state.workspace_.get_untracked() else {
        return;
    };
    let service_ready = can_search_(state);
    update_tab_(state, tab_id, |tab| {
        let Some(search) = tab.search_mut_() else {
            return;
        };
        search.generation_ = generation;
        search.running_ = service_ready;
        search.items_.clear();
        search.total_ = 0;
        search.help_ = false;
        search.error_ = if service_ready {
            None
        } else {
            Some("索引尚未就绪或服务未运行".to_owned())
        };
    });
    if !service_ready {
        return;
    }
    if let Err(error) = cqb_query::parse_query(query.as_str()) {
        update_tab_(state, tab_id, |tab| {
            let Some(search) = tab.search_mut_() else {
                return;
            };
            if search.generation_ != generation {
                return;
            }
            search.running_ = false;
            search.items_.clear();
            search.total_ = 0;
            search.error_ = Some(error.to_string());
            search.help_ = false;
        });
        return;
    }
    let state_clone = state.clone();
    let socket = cqb_http::path::uds_path(&workspace.root_);
    let workspace_root = workspace.root_.clone();
    let workspace_generation = state.workspace_generation_.get_untracked();
    spawn_app_(state_clone.owner_, async move {
        let result = search_blocking_(socket, workspace_root, query).await;
        if state_clone.workspace_generation_.get_untracked() != workspace_generation {
            return;
        }
        let mut tabs = state_clone.tabs_.get_untracked();
        let Some(tab) = tabs.iter_mut().find(|tab| tab.id_ == tab_id) else {
            return;
        };
        let Some(search) = tab.search_mut_() else {
            return;
        };
        if search.generation_ != generation {
            return;
        }
        search.running_ = false;
        match result {
            Ok(response) => {
                search.items_ = response.items_;
                search.total_ = response.total_;
                search.error_ = None;
            }
            Err(error) => {
                search.items_.clear();
                search.total_ = 0;
                search.error_ = Some(error);
            }
        }
        state_clone.tabs_.set(tabs);
    });
}

/// 切换标签面板模式并重新加载。
fn set_tag_mode_(state: &AppState_, mode: TagPanelMode_) {
    if state.tag_submitting_.get_untracked() {
        return;
    }
    state.tag_mode_.set(mode);
    state.tag_feedback_.set(None);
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
    if state.tag_submitting_.get_untracked() {
        return;
    }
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
                state.tag_feedback_.set(None);
                state.tag_error_.set(Some(error));
            }
        }
    });
}

/// 提交一次词汇表标签审核动作并在成功后刷新列表。
fn review_tag_(state: &AppState_, item: &TagItem_, action: TagAction) {
    if state.tag_submitting_.get_untracked() {
        return;
    }
    let Some(workspace) = state.workspace_.get_untracked() else {
        return;
    };
    if !can_search_(state) {
        set_status_(state, "索引尚未就绪或服务未运行");
        state
            .tag_error_
            .set(Some("索引尚未就绪或服务未运行".to_owned()));
        return;
    }
    let socket = cqb_http::path::uds_path(&workspace.root_);
    let meta = item.meta_;
    let label = item.label_.clone();
    let workspace_generation = state.workspace_generation_.get_untracked();
    state.tag_submitting_.set(true);
    state
        .tag_feedback_
        .set(Some("正在提交标签审核…".to_owned()));
    state.tag_error_.set(None);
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
        state.tag_submitting_.set(false);
        match result {
            Ok(result) => {
                let message = if result.status_.is_some() {
                    "标签已批准"
                } else {
                    "标签已从词汇表删除"
                };
                state.tag_locked_.set(result.locked_);
                state.tag_feedback_.set(Some(message.to_owned()));
                set_status_(&state, message);
                if vocabulary_tab_exists_(&state) {
                    request_tag_refresh_(&state);
                }
            }
            Err(error) => {
                state.tag_feedback_.set(None);
                state.tag_error_.set(Some(error.clone()));
                set_status_(&state, error);
            }
        }
    });
}

/// 锁定或解锁用户标签词汇表。
fn set_tag_locked_(state: &AppState_, locked: bool) {
    if state.tag_submitting_.get_untracked() {
        return;
    }
    let Some(workspace) = state.workspace_.get_untracked() else {
        return;
    };
    if !can_search_(state) {
        set_status_(state, "索引尚未就绪或服务未运行");
        state
            .tag_error_
            .set(Some("索引尚未就绪或服务未运行".to_owned()));
        return;
    }
    let socket = cqb_http::path::uds_path(&workspace.root_);
    let workspace_generation = state.workspace_generation_.get_untracked();
    state.tag_submitting_.set(true);
    state
        .tag_feedback_
        .set(Some("正在提交词汇表锁定状态…".to_owned()));
    state.tag_error_.set(None);
    let state = state.clone();
    spawn_app_(state.owner_, async move {
        let result = match blocking(move || tag_lock_(&socket, locked)).await {
            Ok(result) => result,
            Err(error) => Err(format!("词汇表锁定后台任务失败：{error}")),
        };
        if state.workspace_generation_.get_untracked() != workspace_generation {
            return;
        }
        state.tag_submitting_.set(false);
        match result {
            Ok(locked) => {
                state.tag_locked_.set(locked);
                let message = if locked {
                    "用户标签词汇表已锁定"
                } else {
                    "用户标签词汇表已解锁"
                };
                state.tag_feedback_.set(Some(message.to_owned()));
                set_status_(&state, message);
                if vocabulary_tab_exists_(&state) {
                    request_tag_refresh_(&state);
                }
            }
            Err(error) => {
                state.tag_feedback_.set(None);
                state.tag_error_.set(Some(error.clone()));
                set_status_(&state, error);
            }
        }
    });
}

/// 打开一个用户标签的出现位置列表。
fn view_tag_occurrences_(state: &AppState_, item: &TagItem_) {
    if state.tag_submitting_.get_untracked() {
        return;
    }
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

/// 生成新的标签编号。
fn new_tab_id_(state: &AppState_) -> u64 {
    let id = state.next_tab_.get_untracked() + 1u64;
    state.next_tab_.set(id);
    id
}

/// 追加一个标签页并激活它。
fn add_tab_(state: &AppState_, pane: PaneId_, kind: TabKind_) -> u64 {
    let id = new_tab_id_(state);
    let tab = Tab_ {
        id_: id,
        pane_: pane,
        kind_: kind,
    };
    let mut tabs = state.tabs_.get_untracked();
    tabs.push(tab);
    state.tabs_.set(tabs);
    if pane == PaneId_::Left {
        state.sidebar_visible_.set(true);
    }
    set_active_tab_(state, pane, Some(id));
    id
}

/// 返回当前标签栏的活动标签对应的导航目标。
fn current_nav_entry_(state: &AppState_, pane: PaneId_) -> Option<NavEntry_> {
    let tab = active_tab_for_pane_(state, pane)?;
    Some(NavEntry_::Tab {
        id_: tab.id_,
        line_: tab.document_().and_then(|document| document.line_),
    })
}

/// 读取一栏的导航历史。
fn nav_for_pane_(state: &AppState_, pane: PaneId_) -> PaneNav_ {
    match pane {
        PaneId_::Left => state.nav_left_.get(),
        PaneId_::Right => state.nav_right_.get(),
    }
}

/// 写入一栏的导航历史。
fn set_nav_for_pane_(state: &AppState_, pane: PaneId_, nav: PaneNav_) {
    match pane {
        PaneId_::Left => state.nav_left_.set(nav),
        PaneId_::Right => state.nav_right_.set(nav),
    }
}

/// 压入一条导航历史目标并清空前進栈。
fn push_nav_entry_(state: &AppState_, pane: PaneId_, entry: Option<NavEntry_>) {
    let mut nav = nav_for_pane_(state, pane);
    nav.forward_.clear();
    if let Some(entry) = entry {
        nav.back_.push(entry);
        if nav.back_.len() > 100usize {
            nav.back_.remove(0usize);
        }
    }
    set_nav_for_pane_(state, pane, nav);
}

/// 记录被替换标签的快照并清空前進栈。
fn push_nav_restore_(state: &AppState_, pane: PaneId_, tab: Tab_) {
    let mut nav = nav_for_pane_(state, pane);
    nav.forward_.clear();
    nav.back_.push(NavEntry_::Restore(tab));
    if nav.back_.len() > 100usize {
        nav.back_.remove(0usize);
    }
    set_nav_for_pane_(state, pane, nav);
}

/// 返回从当前活动标签返回时应记录的目标。
fn nav_return_entry_(state: &AppState_, pane: PaneId_, target: &NavEntry_) -> Option<NavEntry_> {
    let current = active_tab_for_pane_(state, pane)?;
    match target {
        NavEntry_::Restore(_) => Some(NavEntry_::Restore(current)),
        NavEntry_::Tab { .. } => Some(NavEntry_::Tab {
            id_: current.id_,
            line_: current.document_().and_then(|document| document.line_),
        }),
    }
}

/// 应用一条导航目标；目标失效时返回 false。
fn apply_nav_entry_(state: &AppState_, pane: PaneId_, entry: NavEntry_) -> bool {
    match entry {
        NavEntry_::Tab { id_, line_ } => {
            let Some(tab) = find_tab_(state, id_) else {
                return false;
            };
            if tab.pane_ != pane {
                return false;
            }
            if let Some(line) = line_ {
                update_tab_(state, id_, |tab| {
                    if let TabKind_::Document(document) = &mut tab.kind_ {
                        document.line_ = Some(line);
                    }
                });
                schedule_jump_(state, id_, line);
            }
            set_active_tab_(state, pane, Some(id_));
            true
        }
        NavEntry_::Restore(mut restored) => {
            let id = restored.id_;
            restored.pane_ = pane;
            let line = restored.document_().and_then(|document| document.line_);
            let mut tabs = state.tabs_.get_untracked();
            if let Some(existing) = tabs.iter_mut().find(|tab| tab.id_ == id) {
                *existing = restored;
            } else {
                tabs.push(restored);
            }
            state.tabs_.set(tabs);
            set_active_tab_(state, pane, Some(id));
            if let Some(line) = line {
                schedule_jump_(state, id, line);
            }
            true
        }
    }
}

/// 后退一栏的导航历史。
fn navigate_back_(state: &AppState_, pane: PaneId_) {
    loop {
        let mut nav = nav_for_pane_(state, pane);
        let Some(target) = nav.back_.pop() else {
            set_nav_for_pane_(state, pane, nav);
            return;
        };
        let forward = nav_return_entry_(state, pane, &target);
        if apply_nav_entry_(state, pane, target) {
            if let Some(entry) = forward {
                nav.forward_.push(entry);
            }
            set_nav_for_pane_(state, pane, nav);
            return;
        }
        set_nav_for_pane_(state, pane, nav);
    }
}

/// 前进一栏的导航历史。
fn navigate_forward_(state: &AppState_, pane: PaneId_) {
    loop {
        let mut nav = nav_for_pane_(state, pane);
        let Some(target) = nav.forward_.pop() else {
            set_nav_for_pane_(state, pane, nav);
            return;
        };
        let back = nav_return_entry_(state, pane, &target);
        if apply_nav_entry_(state, pane, target) {
            if let Some(entry) = back {
                nav.back_.push(entry);
            }
            set_nav_for_pane_(state, pane, nav);
            return;
        }
        set_nav_for_pane_(state, pane, nav);
    }
}

/// 返回导航条目引用的标签编号。
fn nav_entry_tab_id_(entry: &NavEntry_) -> u64 {
    match entry {
        NavEntry_::Tab { id_, .. } => *id_,
        NavEntry_::Restore(tab) => tab.id_,
    }
}

/// 从两栏导航历史中清理引用某个标签的条目。
fn prune_nav_tab_(state: &AppState_, id: u64) {
    for pane in [PaneId_::Left, PaneId_::Right] {
        let mut nav = nav_for_pane_(state, pane);
        nav.back_.retain(|entry| nav_entry_tab_id_(entry) != id);
        nav.forward_.retain(|entry| nav_entry_tab_id_(entry) != id);
        set_nav_for_pane_(state, pane, nav);
    }
}

/// 激活一个标签页。
fn activate_tab_(state: &AppState_, id: u64) {
    let Some(tab) = find_tab_(state, id) else {
        return;
    };
    set_active_tab_(state, tab.pane_, Some(id));
    if matches!(tab.kind_, TabKind_::Vocabulary) {
        request_tag_refresh_(state);
    }
}

/// 关闭一个标签页。
fn close_tab_(state: &AppState_, id: u64) {
    let Some(tab) = find_tab_(state, id) else {
        return;
    };
    let pane = tab.pane_;
    let mut tabs = state.tabs_.get_untracked();
    let pane_ids: Vec<u64> = tabs
        .iter()
        .filter(|tab| tab.pane_ == pane)
        .map(|tab| tab.id_)
        .collect();
    let was_active = active_tab_id_(state, pane) == Some(id);
    tabs.retain(|tab| tab.id_ != id);
    state.tabs_.set(tabs);
    if was_active {
        let position = pane_ids.iter().position(|value| *value == id).unwrap_or(0);
        let remaining: Vec<u64> = pane_ids
            .into_iter()
            .filter(|value| *value != id)
            .collect();
        let next = if remaining.is_empty() {
            None
        } else {
            Some(remaining[position.min(remaining.len() - 1usize)])
        };
        set_active_tab_id_(state, pane, next);
        if next.is_none() && state.active_pane_.get_untracked() == pane {
            let other = pane.other_();
            if active_tab_id_(state, other).is_some() {
                state.active_pane_.set(other);
            }
        }
    }
    prune_nav_tab_(state, id);
    if matches!(tab.kind_, TabKind_::Vocabulary) {
        let generation = state.tag_generation_.get_untracked() + 1u64;
        state.tag_generation_.set(generation);
        state.tag_running_.set(false);
        state.tag_occurrences_running_.set(false);
        state.tag_submitting_.set(false);
        state.tag_feedback_.set(None);
        state.tag_error_.set(None);
    }
}

/// 打开一个新的搜索标签页。
fn open_search_tab_(state: &AppState_, pane: PaneId_) {
    if state.workspace_.get_untracked().is_none() {
        set_status_(state, "请先打开工作区");
        return;
    }
    let entry = current_nav_entry_(state, pane);
    push_nav_entry_(state, pane, entry);
    add_tab_(state, pane, TabKind_::Search(SearchTab_::new_()));
}

/// 打开或聚焦标签词汇表标签页。
fn open_vocabulary_tab_(state: &AppState_) {
    if state.workspace_.get_untracked().is_none() {
        set_status_(state, "请先打开工作区");
        return;
    }
    if let Some(tab) = state
        .tabs_
        .get_untracked()
        .into_iter()
        .find(|tab| matches!(tab.kind_, TabKind_::Vocabulary))
    {
        if tab.pane_ == PaneId_::Left {
            state.sidebar_visible_.set(true);
        }
        if active_tab_id_(state, tab.pane_) != Some(tab.id_) {
            let entry = current_nav_entry_(state, tab.pane_);
            push_nav_entry_(state, tab.pane_, entry);
            set_active_tab_(state, tab.pane_, Some(tab.id_));
        } else {
            state.active_pane_.set(tab.pane_);
        }
        request_tag_refresh_(state);
        return;
    }
    let pane = PaneId_::Right;
    let entry = current_nav_entry_(state, pane);
    push_nav_entry_(state, pane, entry);
    add_tab_(state, pane, TabKind_::Vocabulary);
    request_tag_refresh_(state);
}

/// 切换到最近工作区侧栏视图。
fn show_history_view_(state: &AppState_) {
    state.sidebar_view_.set(SidebarView_::History);
    state.sidebar_visible_.set(true);
}

/// 切换到文件树侧栏视图。
fn show_files_view_(state: &AppState_) {
    if state.workspace_.get_untracked().is_none() {
        set_status_(state, "请先打开工作区");
        return;
    }
    state.sidebar_view_.set(SidebarView_::Files);
    state.sidebar_visible_.set(true);
}

/// 切换到服务侧栏视图。
fn show_server_view_(state: &AppState_) {
    state.sidebar_view_.set(SidebarView_::Server);
    state.sidebar_visible_.set(true);
}

/// 切换左栏显示。
fn toggle_sidebar_(state: &AppState_) {
    let visible = !state.sidebar_visible_.get_untracked();
    state.sidebar_visible_.set(visible);
}

/// 切换搜索结果的打开模式并持久化。
fn toggle_search_results_new_tab_(state: &AppState_) {
    let mut settings = state.settings_.get_untracked();
    settings.search_results_new_tab_ = !settings.search_results_new_tab_;
    if let Err(error) = save_settings_(state.data_dir_.as_deref(), &settings) {
        set_status_(state, error);
        return;
    }
    let message = if settings.search_results_new_tab_ {
        "搜索结果将新开标签页"
    } else {
        "搜索结果将替换当前搜索标签页"
    };
    state.settings_.set(settings);
    set_status_(state, message);
}

/// 点击文件树中的文件：默认在右栏打开。
fn open_tree_path_(state: &AppState_, id: &str) {
    let path = PathBuf::from(id);
    if path.is_dir() {
        return;
    }
    open_file_(state, PaneId_::Right, path, None, OpenMode_::NewTab);
}

/// 点击搜索标签中的一条结果，按设置新开标签或替换搜索标签。
fn open_search_result_(state: &AppState_, search_tab_id: u64, item: &SearchItem_) {
    let Some(tab) = find_tab_(state, search_tab_id) else {
        return;
    };
    let mode = if state.settings_.get_untracked().search_results_new_tab_ {
        OpenMode_::NewTab
    } else {
        OpenMode_::ReplaceTab(search_tab_id)
    };
    open_file_(
        state,
        tab.pane_,
        item.file_.clone(),
        Some(item.line_),
        mode,
    );
}

/// 打开文件；NewTab 新建/聚焦文档标签，ReplaceTab 用文档替换指定标签。
fn open_file_(
    state: &AppState_,
    pane: PaneId_,
    path: PathBuf,
    line: Option<u32>,
    mode: OpenMode_,
) {
    if state.workspace_.get_untracked().is_none() {
        return;
    }
    match mode {
        OpenMode_::NewTab => {
            if let Some(tab) = state.tabs_.get_untracked().into_iter().find(|tab| {
                tab.pane_ == pane
                    && matches!(&tab.kind_, TabKind_::Document(document) if document.path_ == path)
            }) {
                if active_tab_id_(state, pane) != Some(tab.id_) {
                    let entry = current_nav_entry_(state, pane);
                    push_nav_entry_(state, pane, entry);
                    set_active_tab_(state, pane, Some(tab.id_));
                } else {
                    state.active_pane_.set(pane);
                }
                if let Some(line) = line {
                    update_tab_(state, tab.id_, |tab| {
                        if let TabKind_::Document(document) = &mut tab.kind_ {
                            document.line_ = Some(line);
                        }
                    });
                    schedule_jump_(state, tab.id_, line);
                }
                return;
            }
            let state_clone = state.clone();
            let workspace_generation = state.workspace_generation_.get_untracked();
            spawn_app_(state.owner_, async move {
                let result = load_document_blocking_(path.clone()).await;
                if state_clone.workspace_generation_.get_untracked() != workspace_generation {
                    return;
                }
                let document = match result {
                    Ok(document) => document,
                    Err(error) => {
                        set_status_(&state_clone, error);
                        return;
                    }
                };
                if let Some(tab) = state_clone.tabs_.get_untracked().into_iter().find(|tab| {
                    tab.pane_ == pane
                        && matches!(&tab.kind_, TabKind_::Document(document) if document.path_ == path)
                }) {
                    if active_tab_id_(&state_clone, pane) != Some(tab.id_) {
                        let entry = current_nav_entry_(&state_clone, pane);
                        push_nav_entry_(&state_clone, pane, entry);
                        set_active_tab_(&state_clone, pane, Some(tab.id_));
                    } else {
                        state_clone.active_pane_.set(pane);
                    }
                    if let Some(line) = line {
                        update_tab_(&state_clone, tab.id_, |tab| {
                            if let TabKind_::Document(document) = &mut tab.kind_ {
                                document.line_ = Some(line);
                            }
                        });
                        schedule_jump_(&state_clone, tab.id_, line);
                    }
                    return;
                }
                let document_tab = make_document_tab_(&path, document, line);
                let id = new_tab_id_(&state_clone);
                let entry = current_nav_entry_(&state_clone, pane);
                let mut tabs = state_clone.tabs_.get_untracked();
                tabs.push(Tab_ {
                    id_: id,
                    pane_: pane,
                    kind_: TabKind_::Document(document_tab),
                });
                state_clone.tabs_.set(tabs);
                push_nav_entry_(&state_clone, pane, entry);
                set_active_tab_(&state_clone, pane, Some(id));
                if let Some(line) = line {
                    schedule_jump_(&state_clone, id, line);
                }
            });
        }
        OpenMode_::ReplaceTab(tab_id) => {
            let Some(old_tab) = find_tab_(state, tab_id) else {
                return;
            };
            let pane = old_tab.pane_;
            let state_clone = state.clone();
            let workspace_generation = state.workspace_generation_.get_untracked();
            spawn_app_(state.owner_, async move {
                let result = load_document_blocking_(path.clone()).await;
                if state_clone.workspace_generation_.get_untracked() != workspace_generation {
                    return;
                }
                let document = match result {
                    Ok(document) => document,
                    Err(error) => {
                        set_status_(&state_clone, error);
                        return;
                    }
                };
                if find_tab_(&state_clone, tab_id).is_none() {
                    return;
                }
                let document_tab = make_document_tab_(&path, document, line);
                update_tab_(&state_clone, tab_id, |tab| {
                    tab.kind_ = TabKind_::Document(document_tab);
                });
                push_nav_restore_(&state_clone, pane, old_tab);
                set_active_tab_(&state_clone, pane, Some(tab_id));
                if let Some(line) = line {
                    schedule_jump_(&state_clone, tab_id, line);
                }
            });
        }
    }
}

/// 为一个已读取的文档创建标签数据。
fn make_document_tab_(
    path: &Path,
    document: LoadedDocument_,
    line: Option<u32>,
) -> DocumentTab_ {
    let (kind, content, language) = match document {
        LoadedDocument_::Code { text_, language_ } => (
            DocKind_::Code,
            SharedString::from(text_),
            language_.map(SharedString::from),
        ),
        LoadedDocument_::Svg { text_ } => (DocKind_::Svg, SharedString::from(text_), None),
        LoadedDocument_::Binary => (DocKind_::Binary, SharedString::default(), None),
    };
    let title = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| path.display().to_string());
    DocumentTab_ {
        path_: path.to_path_buf(),
        title_: SharedString::from(title),
        kind_: kind,
        content_: content,
        language_: language,
        line_: line,
    }
}

/// 在界面刷新后把 Editor 滚动到指定行。
fn schedule_jump_(state: &AppState_, tab_id: u64, line: u32) {
    let state = state.clone();
    spawn_app_(state.owner_, async move {
        let line = line.saturating_sub(1);
        for _ in 0..20u32 {
            let _ = timer(Duration::from_millis(16u64)).await;
            let Some(tab) = find_tab_(&state, tab_id) else {
                return;
            };
            let Some(document) = tab.document_() else {
                return;
            };
            if document.kind_ != DocKind_::Code {
                return;
            }
            if active_tab_id_(&state, tab.pane_) != Some(tab_id) {
                return;
            }
            if let Some(api) = editor_ref_(&state, tab.pane_).api::<EditorApi>() {
                api.go_to_line(line);
                return;
            }
        }
    });
}

/// 当前是否显示可由菜单操作的只读代码文档。
fn editor_commands_available_(state: &AppState_) -> bool {
    let pane = state.active_pane_.get();
    active_kind_(state, pane) == Some(DocKind_::Code)
}

/// 对当前只读 Editor 执行菜单命令。
fn run_editor_command_(state: &AppState_, command: EditorCommand) {
    if !editor_commands_available_(state) {
        return;
    }
    let pane = state.active_pane_.get();
    if let Some(api) = editor_ref_(state, pane).api::<EditorApi>() {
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
            "输入 CQB 查询，例如 kind:function、referenced-by:\"foo::Bar\"，按回车搜索".to_owned()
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
    } else {
        show_history_view_(state);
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

/// 菜单中的分隔线。
fn menu_separator_() -> impl IntoElement {
    menu_separator()
        .h(px(1.0))
        .my_1()
        .bg(move || theme().border)
}

/// 收起菜单栏与当前一级菜单。
fn close_menu_bar_(state: &AppState_) {
    state.menu_bar_visible_.set(false);
    state.menu_open_.set(None);
}

/// 同步受控一级菜单的展开状态；选中菜单项后收起整个菜单栏。
fn handle_menu_open_change_(state: &AppState_, id: MenuId_, event: &MenuEvent) {
    let MenuEvent::OpenChange(open, reason) = event else {
        return;
    };
    if *open {
        state.menu_open_.set(Some(id));
        return;
    }
    if state.menu_open_.get_untracked() == Some(id) {
        state.menu_open_.set(None);
    }
    if *reason == OpenChangeReason::Select {
        close_menu_bar_(state);
    }
}

/// File 菜单：打开目录、查看最近工作区历史、退出。
fn menu_file_(state: AppState_) -> impl IntoElement {
    let open_state = state.clone();
    let change_state = state.clone();
    let trigger_state = state.clone();
    let open_action_state = state.clone();
    let recent_state = state;
    menu()
        .open(move || Some(open_state.menu_open_.get() == Some(MenuId_::File)))
        .on_open_change(move |event: &MenuEvent| {
            handle_menu_open_change_(&change_state, MenuId_::File, event)
        })
        .trigger(menu_bar_trigger_("File", MenuId_::File, trigger_state))
        .popup_class("min-w-48 rounded-lg border border-border bg-popover p-1 shadow-lg")
        .child(menu_action_("Open Folder…", None, move || {
            choose_workspace_(&open_action_state)
        }))
        .child(menu_action_("Recent Workspaces", None, move || {
            show_history_view_(&recent_state)
        }))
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
    let select_disabled = state.clone();
    let open_state = state.clone();
    let change_state = state.clone();
    let trigger_state = state;
    menu()
        .open(move || Some(open_state.menu_open_.get() == Some(MenuId_::Edit)))
        .on_open_change(move |event: &MenuEvent| {
            handle_menu_open_change_(&change_state, MenuId_::Edit, event)
        })
        .trigger(menu_bar_trigger_("Edit", MenuId_::Edit, trigger_state))
        .popup_class("min-w-48 rounded-lg border border-border bg-popover p-1 shadow-lg")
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

/// View 菜单：标签页、左栏与 WebKit 兼容模式开关。
fn menu_view_(state: AppState_) -> impl IntoElement {
    let webkit_state = state.clone();
    let webkit_toggle_state = state.clone();
    let search_state = state.clone();
    let search_disabled = state.clone();
    let vocabulary_state = state.clone();
    let vocabulary_disabled = state.clone();
    let tree_state = state.clone();
    let tree_disabled = state.clone();
    let sidebar_state = state.clone();
    let sidebar_checked = state.clone();
    let search_mode_state = state.clone();
    let search_mode_checked = state.clone();
    let open_state = state.clone();
    let change_state = state.clone();
    let trigger_state = state;
    menu()
        .open(move || Some(open_state.menu_open_.get() == Some(MenuId_::View)))
        .on_open_change(move |event: &MenuEvent| {
            handle_menu_open_change_(&change_state, MenuId_::View, event)
        })
        .trigger(menu_bar_trigger_("View", MenuId_::View, trigger_state))
        .popup_class("min-w-48 rounded-lg border border-border bg-popover p-1 shadow-lg")
        .child(menu_action_with_(
            "New Search Tab",
            None,
            move || search_disabled.workspace_.get().is_none(),
            move || open_search_tab_(&search_state, PaneId_::Right),
        ))
        .child(menu_action_with_(
            "Tag Vocabulary",
            None,
            move || vocabulary_disabled.workspace_.get().is_none(),
            move || open_vocabulary_tab_(&vocabulary_state),
        ))
        .child(menu_action_with_(
            "File Tree",
            None,
            move || tree_disabled.workspace_.get().is_none(),
            move || show_files_view_(&tree_state),
        ))
        .child(menu_separator_())
        .child(menu_checkable_(
            "Show Sidebar",
            move || sidebar_checked.sidebar_visible_.get(),
            || false,
            true,
            move || toggle_sidebar_(&sidebar_state),
        ))
        .child(menu_checkable_(
            "Search Results in New Tab",
            move || search_mode_checked.settings_.get().search_results_new_tab_,
            || false,
            true,
            move || toggle_search_results_new_tab_(&search_mode_state),
        ))
        .child(menu_separator_())
        .child(menu_checkable_(
            "WebKit Compatibility Mode",
            move || webkit_state.settings_.get().webkit_disable_sandbox_,
            || false,
            false,
            move || toggle_webkit_compat_(&webkit_toggle_state),
        ))
}

/// Help 菜单。
fn menu_help_(state: AppState_) -> impl IntoElement {
    let about_state = state.clone();
    let open_state = state.clone();
    let change_state = state.clone();
    let trigger_state = state;
    menu()
        .open(move || Some(open_state.menu_open_.get() == Some(MenuId_::Help)))
        .on_open_change(move |event: &MenuEvent| {
            handle_menu_open_change_(&change_state, MenuId_::Help, event)
        })
        .trigger(menu_bar_trigger_("Help", MenuId_::Help, trigger_state))
        .popup_class("min-w-48 rounded-lg border border-border bg-popover p-1 shadow-lg")
        .child(menu_action_("About CQB Navi", None, move || {
            show_about_(&about_state)
        }))
}

/// 顶部左上角的汉堡按钮：切换水平菜单栏的展开状态。
fn app_menu_(state: AppState_) -> impl IntoElement {
    let press_state = state;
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
        .on_press(move || {
            let visible = !press_state.menu_bar_visible_.get_untracked();
            press_state.menu_bar_visible_.set(visible);
            press_state.menu_open_.set(None);
        })
        .child(menu_glyph_())
}

/// 展开在工具栏中的水平 File/Edit/View/Help 菜单。
fn menu_bar_(state: AppState_) -> impl IntoElement {
    let cond_state = state.clone();
    let file_state = state.clone();
    let edit_state = state.clone();
    let view_state = state.clone();
    let help_state = state;
    when(
        move || cond_state.menu_bar_visible_.get(),
        move || {
            let file_state = file_state.clone();
            let edit_state = edit_state.clone();
            let view_state = view_state.clone();
            let help_state = help_state.clone();
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(menu_file_(file_state))
                .child(menu_edit_(edit_state))
                .child(menu_view_(view_state))
                .child(menu_help_(help_state))
        },
    )
}

/// 水平菜单栏中的顶级菜单触发器。
fn menu_bar_trigger_(
    label: &'static str,
    id: MenuId_,
    state: AppState_,
) -> impl IntoElement {
    let test_id = match id {
        MenuId_::File => "menu-file",
        MenuId_::Edit => "menu-edit",
        MenuId_::View => "menu-view",
        MenuId_::Help => "menu-help",
    };
    view()
        .px(px(8.0))
        .py(px(4.0))
        .rounded(px(4.0))
        .text_size(px(12.0))
        .text_color(move || theme().sidebar_foreground)
        .app_class("hover:bg-accent aria-expanded:bg-accent")
        .role(AccessibilityRole::Menuitem)
        .label(label)
        .test_id(test_id)
        .on_mouse_enter(move |_: &MouseEvent| {
            if state.menu_bar_visible_.get_untracked() {
                state.menu_open_.set(Some(id));
            }
        })
        .child(text(label))
}

/// 应用顶部栏：菜单按钮、工作区名称与常用入口。
fn top_bar_(state: AppState_) -> impl IntoElement {
    let title_state = state.clone();
    let app_menu_state = state.clone();
    let menu_bar_state = state.clone();
    let search_state = state.clone();
    let vocabulary_state = state.clone();
    let sidebar_state = state.clone();
    let name_close_state = state.clone();
    let search_close_state = state.clone();
    let vocabulary_close_state = state.clone();
    let sidebar_close_state = state.clone();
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
        .child(app_menu_(app_menu_state))
        .child(menu_bar_(menu_bar_state))
        .child(
            view()
                .test_id("workspace-name")
                .flex_1()
                .min_w(px(0.0))
                .overflow_hidden()
                .on_press(move || close_menu_bar_(&name_close_state))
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
        .child(action_button_(
            || "搜索".to_owned(),
            move || {
                close_menu_bar_(&search_close_state);
                open_search_tab_(&search_state, PaneId_::Right);
            },
        ))
        .child(action_button_(
            || "词汇表".to_owned(),
            move || {
                close_menu_bar_(&vocabulary_close_state);
                open_vocabulary_tab_(&vocabulary_state);
            },
        ))
        .child(action_button_(
            || "侧栏".to_owned(),
            move || {
                close_menu_bar_(&sidebar_close_state);
                toggle_sidebar_(&sidebar_state);
            },
        ))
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

/// 读取指定栏活动搜索标签的编号。
fn active_search_tab_id_(state: &AppState_, pane: PaneId_) -> Option<u64> {
    let tab = active_tab_for_pane_(state, pane)?;
    tab.search_().map(|_| tab.id_)
}

/// 读取指定栏活动搜索标签的状态。
fn active_search_tab_(state: &AppState_, pane: PaneId_) -> Option<SearchTab_> {
    active_tab_for_pane_(state, pane)?.search_().cloned()
}

/// 一个搜索标签页的完整内容。
fn search_tab_view_(state: AppState_, pane: PaneId_) -> impl IntoElement {
    let input_state = state.clone();
    let placeholder_state = state.clone();
    let readonly_state = state.clone();
    let background_state = state.clone();
    let change_state = state.clone();
    let submit_state = state.clone();
    let count_state = state.clone();
    let error_cond_state = state.clone();
    let error_text_state = state.clone();
    let help_cond_state = state.clone();
    let help_state = state.clone();
    let results_cond_state = state.clone();
    let toggle_cond_state = state.clone();
    let toggle_label_state = state.clone();
    let toggle_state = state.clone();
    let empty_cond_state = state.clone();
    let empty_text_state = state.clone();
    let row_state = state.clone();
    let items = computed({
        let state = state.clone();
        move || {
            active_search_tab_(&state, pane)
                .map(|search| search.items_)
                .unwrap_or_default()
        }
    });
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .gap_2()
        .p(px(12.0))
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    input()
                        .value(move || {
                            active_search_tab_(&input_state, pane)
                                .map(|search| search.query_)
                                .unwrap_or_default()
                        })
                        .placeholder(move || search_placeholder_(&placeholder_state))
                        .readonly(move || !can_search_(&readonly_state))
                        .on_change(move |text: &str| {
                            if let Some(tab_id) = active_search_tab_id_(&change_state, pane) {
                                update_search_query_(&change_state, tab_id, text.to_owned());
                            }
                        })
                        .on_submit(move |_text: &str| {
                            if let Some(tab_id) = active_search_tab_id_(&submit_state, pane) {
                                run_search_(&submit_state, tab_id);
                            }
                        })
                        .test_id("search-input")
                        .flex_1()
                        .min_w(px(0.0))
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
                        .border_color(move || theme().border),
                )
                .child(when(
                    move || {
                        active_search_tab_(&toggle_cond_state, pane)
                            .is_some_and(|search| !search.query_.trim().is_empty())
                    },
                    move || {
                        let toggle_label_state = toggle_label_state.clone();
                        let toggle_state = toggle_state.clone();
                        action_button_(
                            move || {
                                if active_search_tab_(&toggle_label_state, pane)
                                    .is_some_and(|search| search.help_)
                                {
                                    "返回结果".to_owned()
                                } else {
                                    "语法帮助".to_owned()
                                }
                            },
                            move || {
                                if let Some(tab_id) = active_search_tab_id_(&toggle_state, pane) {
                                    toggle_search_help_(&toggle_state, tab_id);
                                }
                            },
                        )
                    },
                )),
        )
        .child(
            text(move || search_count_text_(&count_state, pane))
                .text_size(px(11.0))
                .text_color(move || theme().muted_foreground),
        )
        .child(when(
            move || {
                active_search_tab_(&error_cond_state, pane)
                    .and_then(|search| search.error_)
                    .is_some()
            },
            move || {
                let error_text_state = error_text_state.clone();
                text(move || {
                    active_search_tab_(&error_text_state, pane)
                        .and_then(|search| search.error_)
                        .unwrap_or_default()
                })
                .text_size(px(11.0))
                .text_color(move || theme().destructive)
                .number_of_lines(3)
            },
        ))
        .child(when(
            move || search_help_visible_(&help_cond_state, pane),
            move || search_help_(help_state.clone(), pane),
        ))
        .child(when(
            move || !search_help_visible_(&results_cond_state, pane),
            move || {
                let row_state = row_state.clone();
                let empty_cond_state = empty_cond_state.clone();
                let empty_text_state = empty_text_state.clone();
                scroll()
                    .flex_1()
                    .min_h(px(0.0))
                    .child(
                        view()
                            .flex_col()
                            .gap_1()
                            .w_full()
                            .child(each(
                                items,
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
                                            if let Some(tab_id) =
                                                active_search_tab_id_(&open_state, pane)
                                            {
                                                open_search_result_(&open_state, tab_id, &value);
                                            }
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
                                                text(move || {
                                                    item.get().detail_.clone().unwrap_or_default()
                                                })
                                                .text_size(px(10.0))
                                                .text_color(move || theme().muted_foreground)
                                                .number_of_lines(1)
                                            },
                                        ))
                                },
                            ))
                            .child(when(
                                move || search_empty_text_(&empty_cond_state, pane).is_some(),
                                move || {
                                    let empty_text_state = empty_text_state.clone();
                                    view()
                                        .p(px(24.0))
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            text(move || {
                                                search_empty_text_(&empty_text_state, pane)
                                                    .unwrap_or_default()
                                            })
                                            .text_size(px(11.0))
                                            .text_color(move || theme().muted_foreground),
                                        )
                                },
                            )),
                    )
            },
        ))
}

/// 搜索帮助中的示例查询。
const SEARCH_EXAMPLES_: &[&str] = &[
    "kind:function",
    "name:parse_*",
    "tag:\"@domain label\"",
    "references:\"foo::Bar\"",
    "referenced-by:\"foo::Bar\"",
    "calls:run",
    "called-by:run",
    "depends:\"foo::Bar\" resolution:external",
    "kind:function rev:v1",
    "path:\"cqb_core::indexing::*\"",
];

/// 是否显示搜索语法帮助。
fn search_help_visible_(state: &AppState_, pane: PaneId_) -> bool {
    active_search_tab_(state, pane)
        .is_some_and(|search| search.query_.trim().is_empty() || search.help_)
}

/// 搜索结果的空状态/运行提示。
fn search_empty_text_(state: &AppState_, pane: PaneId_) -> Option<String> {
    let search = active_search_tab_(state, pane)?;
    if search.help_ || search.query_.trim().is_empty() || search.error_.is_some() {
        return None;
    }
    if search.running_ {
        return Some("搜索中…".to_owned());
    }
    search.items_.is_empty().then(|| "没有匹配结果".to_owned())
}

/// 切换搜索语法帮助的显示。
fn toggle_search_help_(state: &AppState_, tab_id: u64) {
    update_tab_(state, tab_id, |tab| {
        let Some(search) = tab.search_mut_() else {
            return;
        };
        search.help_ = !search.help_;
    });
}

/// 填入一条示例查询并立即执行。
fn apply_search_example_(state: &AppState_, tab_id: u64, example: &str) {
    update_search_query_(state, tab_id, example.to_owned());
    run_search_(state, tab_id);
}

/// 搜索语法帮助页：基础语法、示例与 `cqb_query` 支持的字段。
fn search_help_(state: AppState_, pane: PaneId_) -> impl IntoElement {
    let example_state = state;
    view()
        .flex_1()
        .min_h(px(0.0))
        .flex_col()
        .gap_2()
        .child(
            text("支持的查询语法")
                .text_size(px(12.0))
                .font_weight(FontWeight::BOLD),
        )
        .child(
            text(
                "空白或 AND 为与、OR 为或、- / NOT 为非、(...) 分组；字段写成 field:value；含空格或 :: 的值请加引号；尾 * 为前缀（引号内外均可）；裸词为全文。",
            )
            .text_size(px(11.0))
            .text_color(move || theme().muted_foreground),
        )
        .child(
            text(
                "输入会提交给 cqb_svr /query，语法与 cqb query / cqb_svr 相同；refs/uses/calls 分别对应 referenced-by/references/called-by。",
            )
            .text_size(px(11.0))
            .text_color(move || theme().muted_foreground),
        )
        .child(
            text("常用示例（点击填入并搜索）")
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .gap_2()
                .children(SEARCH_EXAMPLES_.iter().enumerate().map(|(index, example)| {
                    let example = *example;
                    let press_state = example_state.clone();
                    let test_id = format!("search-example-{index}");
                    view()
                        .flex_none()
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .bg(move || theme().muted)
                        .text_color(move || theme().muted_foreground)
                        .role(AccessibilityRole::Button)
                        .label(example)
                        .test_id(&test_id)
                        .on_press(move || {
                            if let Some(tab_id) = active_search_tab_id_(&press_state, pane) {
                                apply_search_example_(&press_state, tab_id, example);
                            }
                        })
                        .child(text(example).text_size(px(11.0)))
                })),
        )
        .child(
            text("支持字段")
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(
            scroll().flex_1().min_h(px(0.0)).child(
                view()
                    .flex_col()
                    .gap_2()
                    .w_full()
                    .children(cqb_query::fields().iter().map(search_field_row_)),
            ),
        )
}

/// 搜索帮助中的一行字段说明。
fn search_field_row_(field: &'static cqb_query::FieldSpec) -> impl IntoElement {
    let mut detail = field.description.to_owned();
    if !field.values.is_empty() {
        detail.push_str(" 取值：");
        detail.push_str(&field.values.join(" / "));
        detail.push('。');
    }
    if !field.examples.is_empty() {
        detail.push_str(" 示例：");
        detail.push_str(&field.examples.join("  "));
    }
    view()
        .flex_row()
        .items_start()
        .gap_2()
        .child(
            text(field.name)
                .w(px(120.0))
                .flex_none()
                .text_size(px(11.0))
                .font_weight(FontWeight::BOLD),
        )
        .child(
            text(detail)
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(10.5))
                .text_color(move || theme().muted_foreground),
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
                                        PaneId_::Right,
                                        open_file.clone(),
                                        Some(open_line),
                                        OpenMode_::NewTab,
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
                                    PaneId_::Right,
                                    open_file.clone(),
                                    Some(open_line),
                                    OpenMode_::NewTab,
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
    let submitting_cond_state = state.clone();
    let feedback_cond_state = state.clone();
    let feedback_text_state = state.clone();
    let error_cond_state = state.clone();
    let error_text_state = state.clone();
    let lock_cond_state = state.clone();
    let lock_label_state = state.clone();
    let lock_toggle_state = state.clone();
    let content_opacity_state = state.clone();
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
        .child(when(
            move || submitting_cond_state.tag_submitting_.get(),
            move || {
                view()
                    .flex_none()
                    .w_full()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(4.0))
                    .bg(move || theme().muted)
                    .child(
                        text("提交中…")
                            .text_size(px(11.0))
                            .text_color(move || theme().foreground),
                    )
            },
        ))
        .child(when(
            move || {
                !feedback_cond_state.tag_submitting_.get()
                    && feedback_cond_state.tag_feedback_.get().is_some()
            },
            move || {
                text(move || feedback_text_state.tag_feedback_.get().unwrap_or_default())
                    .text_size(px(11.0))
                    .text_color(move || theme().muted_foreground)
                    .number_of_lines(2)
            },
        ))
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
            view()
                .flex_1()
                .min_h(px(0.0))
                .flex_col()
                .gap_2()
                .opacity(move || {
                    if content_opacity_state.tag_submitting_.get() {
                        0.5_f32
                    } else {
                        1.0_f32
                    }
                })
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
                .child(
                    when(
                        move || selected_cond_state.tag_selected_.get().is_some(),
                        move || tag_occurrences_view_(occurrence_state.clone()),
                    )
                    .otherwise(move || tag_inventory_view_(inventory_state.clone())),
                ),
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

/// 左栏：视图内容与底部常备图标。
fn left_pane_(state: AppState_) -> impl IntoElement {
    view()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .flex_col()
        .bg(move || theme().sidebar)
        .text_color(move || theme().sidebar_foreground)
        .child(sidebar_content_(state.clone()))
        .child(sidebar_icon_bar_(state))
}

/// 左侧栏当前视图的内容。
fn sidebar_content_(state: AppState_) -> impl IntoElement {
    let files_cond = state.clone();
    let files_state = state.clone();
    let history_cond = state.clone();
    let history_state = state.clone();
    let server_cond = state.clone();
    let server_state = state;
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .child(when(
            move || files_cond.sidebar_view_.get() == SidebarView_::Files,
            move || {
                let files_state = files_state.clone();
                view()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex_col()
                    .p(px(8.0))
                    .child(file_tree_(files_state))
            },
        ))
        .child(when(
            move || history_cond.sidebar_view_.get() == SidebarView_::History,
            move || history_panel_(history_state.clone()),
        ))
        .child(when(
            move || server_cond.sidebar_view_.get() == SidebarView_::Server,
            move || server_panel_(server_state.clone()),
        ))
}

/// 服务、索引与设置侧栏视图。
fn server_panel_(state: AppState_) -> impl IntoElement {
    let header_state = state.clone();
    view()
        .flex_1()
        .min_h(px(0.0))
        .flex_col()
        .child(
            view()
                .flex_none()
                .flex_col()
                .gap_2()
                .p(px(12.0))
                .child(workspace_header_(header_state)),
        )
        .child(footer_(state))
}

/// 左侧栏底部常备的文件、历史与服务图标。
fn sidebar_icon_bar_(state: AppState_) -> impl IntoElement {
    let files_active = state.clone();
    let files_press = state.clone();
    let history_active = state.clone();
    let history_press = state.clone();
    let server_active = state.clone();
    let server_press = state.clone();
    let server_glyph_state = state.clone();
    let server_color_state = state;
    view()
        .flex_none()
        .w_full()
        .h(px(34.0))
        .flex_row()
        .items_center()
        .gap_1()
        .px(px(6.0))
        .border_t(px(1.0))
        .border_color(move || theme().border)
        .bg(move || theme().sidebar)
        .child(
            view()
                .flex_none()
                .h(px(26.0))
                .flex_row()
                .items_center()
                .gap_1()
                .px(px(8.0))
                .rounded(px(4.0))
                .bg(move || {
                    if files_active.sidebar_view_.get() == SidebarView_::Files {
                        theme().muted
                    } else {
                        theme().sidebar
                    }
                })
                .text_color(move || theme().sidebar_foreground)
                .role(AccessibilityRole::Button)
                .label("文件")
                .test_id("sidebar-files")
                .on_press(move || show_files_view_(&files_press))
                .child(text("▤ 文件").text_size(px(11.0))),
        )
        .child(
            view()
                .flex_none()
                .h(px(26.0))
                .flex_row()
                .items_center()
                .gap_1()
                .px(px(8.0))
                .rounded(px(4.0))
                .bg(move || {
                    if history_active.sidebar_view_.get() == SidebarView_::History {
                        theme().muted
                    } else {
                        theme().sidebar
                    }
                })
                .text_color(move || theme().sidebar_foreground)
                .role(AccessibilityRole::Button)
                .label("历史")
                .test_id("sidebar-history")
                .on_press(move || show_history_view_(&history_press))
                .child(text("◷ 历史").text_size(px(11.0))),
        )
        .child(
            view()
                .flex_none()
                .h(px(26.0))
                .flex_row()
                .items_center()
                .gap_1()
                .px(px(8.0))
                .rounded(px(4.0))
                .bg(move || {
                    if server_active.sidebar_view_.get() == SidebarView_::Server {
                        theme().muted
                    } else {
                        theme().sidebar
                    }
                })
                .role(AccessibilityRole::Button)
                .label("服务")
                .test_id("sidebar-server")
                .on_press(move || show_server_view_(&server_press))
                .child(
                    text(move || match server_glyph_state.server_.get() {
                        ServerState_::Connected(health) if health.indexed_ => "● 服务".to_owned(),
                        ServerState_::Connected(_) => "◐ 服务".to_owned(),
                        ServerState_::Starting => "◌ 服务".to_owned(),
                        ServerState_::Failed(_) => "✕ 服务".to_owned(),
                        ServerState_::Disconnected => "○ 服务".to_owned(),
                    })
                    .text_size(px(11.0))
                    .text_color(move || match server_color_state.server_.get() {
                        ServerState_::Connected(health) if health.indexed_ => theme().primary,
                        ServerState_::Failed(_) => theme().destructive,
                        _ => theme().muted_foreground,
                    }),
                ),
        )
}

/// 右栏：标签页与内容区。
fn right_pane_(state: AppState_) -> impl IntoElement {
    view()
        .w_full()
        .h_full()
        .min_w(px(0.0))
        .flex_col()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(pane_tab_bar_(state.clone(), PaneId_::Right))
        .child(pane_content_(state, PaneId_::Right))
}

/// 一栏标签栏左侧的前进或后退按钮。
fn pane_nav_button_(state: &AppState_, pane: PaneId_, back: bool) -> impl IntoElement {
    let enabled_state = state.clone();
    let press_state = state.clone();
    let label = if back { "←" } else { "→" };
    let aria = if back { "后退" } else { "前进" };
    let test_id = match (pane, back) {
        (PaneId_::Left, true) => "nav-back-left",
        (PaneId_::Left, false) => "nav-forward-left",
        (PaneId_::Right, true) => "nav-back-right",
        (PaneId_::Right, false) => "nav-forward-right",
    };
    view()
        .flex_none()
        .w(px(26.0))
        .h(px(26.0))
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .text_color(move || theme().muted_foreground)
        .opacity(move || {
            let nav = nav_for_pane_(&enabled_state, pane);
            let has = if back {
                !nav.back_.is_empty()
            } else {
                !nav.forward_.is_empty()
            };
            if has { 1.0_f32 } else { 0.35_f32 }
        })
        .role(AccessibilityRole::Button)
        .label(aria)
        .test_id(test_id)
        .on_press(move || {
            let nav = nav_for_pane_(&press_state, pane);
            let has = if back {
                !nav.back_.is_empty()
            } else {
                !nav.forward_.is_empty()
            };
            if !has {
                return;
            }
            if back {
                navigate_back_(&press_state, pane);
            } else {
                navigate_forward_(&press_state, pane);
            }
        })
        .child(text(label).text_size(px(14.0)))
}

/// 一栏的标签栏：前进/后退与标签列表。
fn pane_tab_bar_(state: AppState_, pane: PaneId_) -> impl IntoElement {
    let tabs_state = state.clone();
    let row_state = state.clone();
    let tabs = computed(move || pane_tabs_(&tabs_state, pane));
    view()
        .flex_none()
        .w_full()
        .h(px(36.0))
        .flex_row()
        .items_center()
        .gap_2()
        .px(px(6.0))
        .bg(move || theme().muted)
        .border_b(px(1.0))
        .border_color(move || theme().border)
        .child(pane_nav_button_(&state, pane, true))
        .child(pane_nav_button_(&state, pane, false))
        .child(
            scroll()
                .horizontal()
                .flex_1()
                .min_w(px(0.0))
                .h_full()
                .child(view().flex_row().items_center().h_full().child(each(
                    tabs,
                    |tab: &Tab_| tab.id_,
                    move |tab, _| {
                        let id = tab.get_untracked().id_;
                        let active_state = row_state.clone();
                        let activate_state = row_state.clone();
                        let close_state = row_state.clone();
                        let tab_test_id = format!("tab-{id}");
                        view()
                            .flex_none()
                            .flex_row()
                            .items_center()
                            .h(px(30.0))
                            .test_id(&tab_test_id)
                            .rounded(px(4.0))
                            .bg(move || {
                                if active_tab_id_(&active_state, pane) == Some(id) {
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
                                        text(move || tab.get().title_())
                                            .text_size(px(12.0))
                                            .number_of_lines(1),
                                    ),
                            )
                            .child(icon_button_("×", "关闭标签页", move || {
                                close_tab_(&close_state, id)
                            }))
                    },
                ))),
        )
}

/// 一栏当前活动标签的内容。
fn pane_content_(state: AppState_, pane: PaneId_) -> impl IntoElement {
    let search_cond_state = state.clone();
    let search_state = state.clone();
    let vocabulary_cond_state = state.clone();
    let vocabulary_state = state.clone();
    let code_cond_state = state.clone();
    let code_state = state.clone();
    let svg_cond_state = state.clone();
    let svg_state = state.clone();
    let other_cond_state = state.clone();
    let other_state = state.clone();
    view()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .flex_col()
        .child(when(
            move || {
                active_tab_for_pane_(&search_cond_state, pane)
                    .is_some_and(|tab| matches!(tab.kind_, TabKind_::Search(_)))
            },
            move || {
                let search_state = search_state.clone();
                search_tab_view_(search_state, pane)
            },
        ))
        .child(when(
            move || {
                active_tab_for_pane_(&vocabulary_cond_state, pane)
                    .is_some_and(|tab| matches!(tab.kind_, TabKind_::Vocabulary))
            },
            move || tags_panel_(vocabulary_state.clone()),
        ))
        .child(when(
            move || active_kind_(&code_cond_state, pane) == Some(DocKind_::Code),
            move || {
                let value_state = code_state.clone();
                let language_state = code_state.clone();
                let editor_ref = editor_ref_(&code_state, pane);
                editor()
                    .value(move || active_code_text_(&value_state, pane))
                    .language(move || active_code_language_(&language_state, pane))
                    .read_only(true)
                    .line_numbers(true)
                    .soft_wrap(false)
                    .component_ref(&editor_ref)
                    .flex_1()
                    .min_h(px(0.0))
            },
        ))
        .child(when(
            move || active_kind_(&svg_cond_state, pane) == Some(DocKind_::Svg),
            move || {
                let html_state = svg_state.clone();
                view()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex_col()
                    .child(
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
                            ),
                    )
                    .child(
                        web_view_html(move || active_svg_html_(&html_state, pane), None)
                            .url_scheme(svg::SCHEME_, svg::serve_)
                            .injected_java_script(svg::VIEWER_JS_)
                            .flex_1()
                            .min_h(px(0.0)),
                    )
            },
        ))
        .child(when(
            move || other_condition_(&other_cond_state, pane),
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
                        text(move || placeholder_text_(&text_state, pane))
                            .text_size(px(15.0))
                            .text_color(move || theme().muted_foreground)
                            .number_of_lines(6),
                    )
            },
        ))
}

/// 当前一栏是否应显示空/二进制占位。
fn other_condition_(state: &AppState_, pane: PaneId_) -> bool {
    match active_tab_for_pane_(state, pane).map(|tab| tab.kind_) {
        None => true,
        Some(TabKind_::Document(document)) => document.kind_ == DocKind_::Binary,
        Some(_) => false,
    }
}

/// 一个搜索标签的计数/状态文本。
fn search_count_text_(state: &AppState_, pane: PaneId_) -> String {
    let Some(search) = active_search_tab_(state, pane) else {
        return "没有结果".to_owned();
    };
    if search.running_ {
        return "搜索中…".to_owned();
    }
    if search.error_.is_some() {
        return "查询失败".to_owned();
    }
    if search.query_.trim().is_empty() {
        return "输入查询后按回车".to_owned();
    }
    let total = search.total_;
    let shown = search.items_.len();
    if total == 0u64 {
        return "没有结果".to_owned();
    }
    if total as usize > shown {
        format!("共 {total} 条，显示前 {shown} 条")
    } else {
        format!("共 {total} 条")
    }
}

/// 一栏的空状态/二进制占位文本。
fn placeholder_text_(state: &AppState_, pane: PaneId_) -> String {
    let Some(workspace) = state.workspace_.get() else {
        return "打开一个工作区开始浏览".to_owned();
    };
    let Some(tab) = active_tab_for_pane_(state, pane) else {
        return format!(
            "工作区：{}\n从文件树打开文件，或新建搜索/标签词汇表标签页。",
            workspace.name_
        );
    };
    match &tab.kind_ {
        TabKind_::Document(document) if document.kind_ == DocKind_::Binary => {
            format!("二进制文件不预览：{}", document.path_.display())
        }
        _ => String::new(),
    }
}

/// 根视图：顶部栏、可隐藏/可调宽度的左栏与右栏。
fn root_view_(state: AppState_) -> impl IntoElement {
    let left_state = state.clone();
    let right_state = state.clone();
    let width_state = state.clone();
    let resize_state = state.clone();
    let visible_state = state.clone();
    let backdrop_cond_state = state.clone();
    let backdrop_press_state = state.clone();
    view()
        .relative()
        .size_full()
        .flex_col()
        .bg(move || theme().background)
        .text_color(move || theme().foreground)
        .child(top_bar_(state))
        .child(
            view()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .child(
                    h_resizable()
                        .w_full()
                        .h_full()
                        .handle_class("w-px bg-border")
                        .child(
                            resizable_panel()
                                .test_id("left-pane")
                                .size(move || Some(px(width_state.sidebar_width_.get())))
                                .size_range(px(220.0)..px(640.0))
                                .visible(move || visible_state.sidebar_visible_.get())
                                .on_resize(move |size: &Points| {
                                    resize_state.sidebar_width_.set(size.0);
                                })
                                .child(left_pane_(left_state.clone())),
                        )
                        .child(resizable_panel().child(right_pane_(right_state.clone()))),
                ),
        )
        .child(when(
            move || backdrop_cond_state.menu_bar_visible_.get(),
            move || {
                let press_state = backdrop_press_state.clone();
                view()
                    .test_id("menu-backdrop")
                    .focusable(false)
                    .absolute()
                    .left(px(0.0))
                    .right(px(0.0))
                    .top(px(38.0))
                    .bottom(px(0.0))
                    .on_press(move || close_menu_bar_(&press_state))
            },
        ))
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
