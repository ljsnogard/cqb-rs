//! GUI 的标签页与左右栏数据模型。

use std::path::PathBuf;

use nsh_core::prelude::*;

use super::search::SearchItem_;

/// 左右两栏。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PaneId_ {
    /// 左栏。
    Left,
    /// 右栏。
    Right,
}

impl PaneId_ {
    /// 返回另一栏。
    pub(super) const fn other_(self) -> Self {
        match self {
            PaneId_::Left => PaneId_::Right,
            PaneId_::Right => PaneId_::Left,
        }
    }
}

/// 文档的查看方式。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DocKind_ {
    /// 代码/文本，使用 Editor。
    Code,
    /// SVG，使用 WebView。
    Svg,
    /// 不支持的二进制。
    Binary,
}

/// 文档标签的状态。
#[derive(Clone, PartialEq)]
pub(super) struct DocumentTab_ {
    /// 文档绝对路径。
    pub(super) path_: PathBuf,
    /// 标签显示名。
    pub(super) title_: SharedString,
    /// 查看方式。
    pub(super) kind_: DocKind_,
    /// 文本内容。
    pub(super) content_: SharedString,
    /// Editor 语法语言。
    pub(super) language_: Option<SharedString>,
    /// 最近一次导航跳转的行号（从 1 开始）。
    pub(super) line_: Option<u32>,
}

/// 搜索标签的状态。
#[derive(Clone, PartialEq)]
pub(super) struct SearchTab_ {
    /// 搜索输入。
    pub(super) query_: String,
    /// 结果条目。
    pub(super) items_: Vec<SearchItem_>,
    /// 结果总数。
    pub(super) total_: u64,
    /// 是否正在查询。
    pub(super) running_: bool,
    /// 查询错误。
    pub(super) error_: Option<String>,
    /// 本标签的请求代数，用于丢弃过期结果。
    pub(super) generation_: u64,
}

impl SearchTab_ {
    /// 创建空搜索标签。
    pub(super) fn new_() -> Self {
        Self {
            query_: String::new(),
            items_: Vec::new(),
            total_: 0u64,
            running_: false,
            error_: None,
            generation_: 0u64,
        }
    }
}

/// 标签页显示的内容。
#[derive(Clone, PartialEq)]
pub(super) enum TabKind_ {
    /// 文件树。
    FileTree,
    /// 最近工作区。
    History,
    /// 文档查看。
    Document(DocumentTab_),
    /// 搜索。
    Search(SearchTab_),
    /// 用户标签词汇表。
    Vocabulary,
}

/// 一个标签页。
#[derive(Clone, PartialEq)]
pub(super) struct Tab_ {
    /// 标签页编号。
    pub(super) id_: u64,
    /// 所在栏。
    pub(super) pane_: PaneId_,
    /// 内容。
    pub(super) kind_: TabKind_,
}

impl Tab_ {
    /// 返回标签栏显示的标题。
    pub(super) fn title_(&self) -> String {
        match &self.kind_ {
            TabKind_::FileTree => "文件".to_owned(),
            TabKind_::History => "最近工作区".to_owned(),
            TabKind_::Document(document) => document.title_.as_str().to_owned(),
            TabKind_::Search(search) => {
                let query = search.query_.trim();
                if query.is_empty() {
                    "搜索".to_owned()
                } else {
                    format!("搜索: {query}")
                }
            }
            TabKind_::Vocabulary => "标签词汇表".to_owned(),
        }
    }

    /// 返回文档状态（仅文档标签）。
    pub(super) fn document_(&self) -> Option<&DocumentTab_> {
        match &self.kind_ {
            TabKind_::Document(document) => Some(document),
            _ => None,
        }
    }

    /// 返回搜索状态（仅搜索标签）。
    pub(super) fn search_(&self) -> Option<&SearchTab_> {
        match &self.kind_ {
            TabKind_::Search(search) => Some(search),
            _ => None,
        }
    }

    /// 返回可变搜索状态（仅搜索标签）。
    pub(super) fn search_mut_(&mut self) -> Option<&mut SearchTab_> {
        match &mut self.kind_ {
            TabKind_::Search(search) => Some(search),
            _ => None,
        }
    }
}

/// 一条导航历史目标。
#[derive(Clone, PartialEq)]
pub(super) enum NavEntry_ {
    /// 激活一个已存在的标签页。
    Tab {
        /// 标签页编号。
        id_: u64,
        /// 要跳转的行号（从 1 开始）。
        line_: Option<u32>,
    },
    /// 恢复一个被替换/移动的标签页快照。
    Restore(Tab_),
}

/// 一栏的导航历史。
#[derive(Clone, Default, PartialEq)]
pub(super) struct PaneNav_ {
    /// 后退栈，栈顶为最后一个元素。
    pub(super) back_: Vec<NavEntry_>,
    /// 前进栈，栈顶为最后一个元素。
    pub(super) forward_: Vec<NavEntry_>,
}
