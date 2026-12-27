//! 泛型 allocator 容器构造工具。
//!
//! 自定义 allocator 的 `Vec`/`BTreeMap`/`BTreeSet`/`VecDeque`/`HashSet` 没有可用的
//! `Default`/`FromIterator` 便捷实现，这里集中提供 `new_in`/收集辅助，避免各模块
//! 重复书写并保证分配器类型正确传递。

use core::alloc::AllocatorClone;
use std::{
    collections::{BTreeMap, BTreeSet, HashSet, VecDeque},
    hash::RandomState,
};

/// 在给定 allocator 下创建空 `Vec`。
pub(crate) fn vec_in_<T, A: AllocatorClone>(alloc_: &A) -> Vec<T, A> {
    Vec::new_in(A::clone(alloc_))
}

/// 在给定 allocator 下创建指定容量的空 `Vec`。
pub(crate) fn vec_with_capacity_in_<T, A: AllocatorClone>(
    alloc_: &A,
    capacity_: usize,
) -> Vec<T, A> {
    Vec::with_capacity_in(capacity_, A::clone(alloc_))
}

/// 在给定 allocator 下创建填充 `len_` 个 `value_.clone()` 的 `Vec`。
pub(crate) fn vec_resized_in_<T: Clone, A: AllocatorClone>(
    alloc_: &A,
    len_: usize,
    value_: T,
) -> Vec<T, A> {
    let mut out = Vec::new_in(A::clone(alloc_));
    out.resize(len_, value_);
    out
}

/// 把迭代器收集进给定 allocator 的 `Vec`。
pub(crate) fn collect_in_<T, I, A>(alloc_: &A, items_: I) -> Vec<T, A>
where
    I: IntoIterator<Item = T>,
    A: AllocatorClone,
{
    let mut out = Vec::new_in(A::clone(alloc_));
    out.extend(items_);
    out
}

/// 在给定 allocator 下创建空 `BTreeMap`。
pub(crate) fn map_in_<K: Ord, V, A: AllocatorClone>(alloc_: &A) -> BTreeMap<K, V, A> {
    BTreeMap::new_in(A::clone(alloc_))
}

/// 在给定 allocator 下创建空 `BTreeSet`。
pub(crate) fn set_in_<T: Ord, A: AllocatorClone>(alloc_: &A) -> BTreeSet<T, A> {
    BTreeSet::new_in(A::clone(alloc_))
}

/// 在给定 allocator 下创建空 `VecDeque`。
pub(crate) fn deque_in_<T, A: AllocatorClone>(alloc_: &A) -> VecDeque<T, A> {
    VecDeque::new_in(A::clone(alloc_))
}

/// 在给定 allocator 下创建空 `HashSet`（使用默认 `RandomState` hasher）。
pub(crate) fn hash_set_in_<T, A>(alloc_: &A) -> HashSet<T, RandomState, A>
where
    T: Eq + core::hash::Hash,
    A: AllocatorClone,
{
    HashSet::with_hasher_in(RandomState::default(), A::clone(alloc_))
}
