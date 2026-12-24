//! 内存倒排索引：声明表、词项倒排表与文件到声明的映射。

use std::{
    alloc::Global,
    collections::{BTreeMap, BTreeSet},
};

use cqb_core::indexing::{
    DeclId, DeclKind, DeclSnapshot, IndexOp, QueryResponse, SearchHit, TagKind,
};

/// 声明在索引里的身份键（与协议 `DeclId` 对应）。
#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
struct ItemKey_ {
    /// 源文件路径。
    file_: String,
    /// 声明种类。
    kind_: DeclKind,
    /// 文件内语法路径。
    path_: Vec<String>,
}

/// 一条被索引的声明。
struct Item_ {
    /// 身份键。
    key_: ItemKey_,
    /// 原始协议声明快照。
    snapshot_: DeclSnapshot<Global>,
    /// 该声明贡献的全部查询词项。
    terms_: BTreeSet<String>,
}

/// 内存倒排索引。
pub(crate) struct Index {
    /// 声明表：内部 id → 声明。
    items_: BTreeMap<u64, Item_>,
    /// 下一个可用的声明 id。
    next_id_: u64,
    /// 身份键 → 声明 id。
    key_to_id_: BTreeMap<ItemKey_, u64>,
    /// 词项 → 声明 id 集合。
    postings_: BTreeMap<String, BTreeSet<u64>>,
    /// 文件 → 声明 id 集合。
    file_items_: BTreeMap<String, BTreeSet<u64>>,
}

impl Index {
    /// 创建空索引。
    pub(crate) fn new_() -> Self {
        Self {
            items_: BTreeMap::new(),
            next_id_: 0u64,
            key_to_id_: BTreeMap::new(),
            postings_: BTreeMap::new(),
            file_items_: BTreeMap::new(),
        }
    }

    /// 当前索引中的声明数量。
    pub(crate) fn item_count_(&self) -> u64 {
        u64::try_from(self.items_.len()).unwrap_or(u64::MAX)
    }

    /// 由协议声明身份构造内部身份键。
    fn key_from_id_(id: &DeclId<Global>) -> ItemKey_ {
        ItemKey_ {
            file_: id.file.as_str().to_owned(),
            kind_: id.kind,
            path_: id
                .path
                .iter()
                .map(|part| part.as_str().to_owned())
                .collect(),
        }
    }

    /// 由声明标签计算可查询词项。
    ///
    /// 元标签贡献类别名与取值名（如 `role`、`define`）；用户标签贡献元标签取值名
    /// 与用户标签名（如 `ability`、`display`）。
    fn terms_of_(snapshot: &DeclSnapshot<Global>) -> BTreeSet<String> {
        let mut terms = BTreeSet::new();
        for tag in &snapshot.tags {
            match tag.kind {
                TagKind::Meta => {
                    terms.insert(tag.meta.category_name().to_owned());
                    terms.insert(tag.meta.value_name().to_owned());
                }
                TagKind::User => {
                    terms.insert(tag.meta.value_name().to_owned());
                    if let Some(label) = &tag.label {
                        terms.insert(label.as_str().to_owned());
                    }
                }
            }
        }
        terms
    }

    /// 按内部 id 移除声明及其倒排项。
    fn remove_item_(&mut self, id: u64) {
        let Some(item) = self.items_.remove(&id) else {
            return;
        };
        for term in &item.terms_ {
            let empty = if let Some(ids) = self.postings_.get_mut(term) {
                ids.remove(&id);
                ids.is_empty()
            } else {
                false
            };
            if empty {
                self.postings_.remove(term);
            }
        }
        let empty_file = if let Some(ids) = self.file_items_.get_mut(&item.key_.file_) {
            ids.remove(&id);
            ids.is_empty()
        } else {
            false
        };
        if empty_file {
            self.file_items_.remove(&item.key_.file_);
        }
        self.key_to_id_.remove(&item.key_);
    }

    /// 插入或替换同身份声明。
    pub(crate) fn upsert_(&mut self, snapshot: DeclSnapshot<Global>) {
        let key = Self::key_from_id_(&snapshot.id);
        let terms = Self::terms_of_(&snapshot);
        let id = if let Some(id) = self.key_to_id_.get(&key).copied() {
            self.remove_item_(id);
            id
        } else {
            let id = self.next_id_;
            self.next_id_ = self.next_id_.saturating_add(1);
            id
        };
        for term in &terms {
            self.postings_.entry(term.clone()).or_default().insert(id);
        }
        self.file_items_
            .entry(key.file_.clone())
            .or_default()
            .insert(id);
        self.key_to_id_.insert(key.clone(), id);
        self.items_.insert(
            id,
            Item_ {
                key_: key,
                snapshot_: snapshot,
                terms_: terms,
            },
        );
    }

    /// 删除一条声明。
    pub(crate) fn remove_(&mut self, id: &DeclId<Global>) {
        let key = Self::key_from_id_(id);
        if let Some(item_id) = self.key_to_id_.get(&key).copied() {
            self.remove_item_(item_id);
        }
    }

    /// 删除某个文件下的全部声明。
    pub(crate) fn remove_file_(&mut self, file: &str) {
        let Some(ids) = self.file_items_.get(file).cloned() else {
            return;
        };
        for id in ids {
            self.remove_item_(id);
        }
    }

    /// 应用一批索引操作，返回应用的操作数。
    pub(crate) fn apply_ops_(&mut self, ops: &[IndexOp<Global>]) -> u64 {
        for op in ops {
            match op {
                IndexOp::Upsert(snapshot) => self.upsert_(snapshot.clone()),
                IndexOp::Remove(id) => self.remove_(id),
                IndexOp::RemoveFile(file) => self.remove_file_(file.as_str()),
            }
        }
        u64::try_from(ops.len()).unwrap_or(u64::MAX)
    }

    /// 查询一个词项的倒排集合。
    pub(crate) fn postings_(&self, term: &str) -> Option<&BTreeSet<u64>> {
        self.postings_.get(term)
    }

    /// 全部声明 id 的集合（用于 NOT 求差）。
    pub(crate) fn all_ids_(&self) -> BTreeSet<u64> {
        self.items_.keys().copied().collect()
    }

    /// 把命中 id 集合组装成按位置排序的查询响应。
    pub(crate) fn response_for_(&self, ids: &BTreeSet<u64>) -> QueryResponse<Global> {
        let mut ordered: Vec<&Item_> = ids.iter().filter_map(|id| self.items_.get(id)).collect();
        ordered.sort_by(|left, right| {
            (
                left.key_.file_.as_str(),
                left.snapshot_.span.start.line,
                left.snapshot_.span.start.column,
                left.snapshot_.span.end.line,
                left.snapshot_.span.end.column,
                &left.key_.kind_,
                left.key_.path_.as_slice(),
            )
                .cmp(&(
                    right.key_.file_.as_str(),
                    right.snapshot_.span.start.line,
                    right.snapshot_.span.start.column,
                    right.snapshot_.span.end.line,
                    right.snapshot_.span.end.column,
                    &right.key_.kind_,
                    right.key_.path_.as_slice(),
                ))
        });
        let mut hits: Vec<SearchHit<Global>> = Vec::with_capacity(ordered.len());
        for item in ordered {
            let snapshot = &item.snapshot_;
            hits.push(SearchHit {
                decl: snapshot.id.clone(),
                name: snapshot.name.clone(),
                span: snapshot.span.clone(),
                tags: snapshot.tags.clone(),
            });
        }
        QueryResponse { hits }
    }
}
