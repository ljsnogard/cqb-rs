//! 类型化查询表达式与查询规格。

use alloc::{alloc::Global, vec::Vec};
use core::alloc::Allocator;

use denco_macro::{Decode, Encode};

use super::fields::QueryField;

/// 类型化查询表达式节点。
///
/// 表达式以 arena 形式存放在 [`QuerySpec::nodes`] 中：布尔节点的 `children` /
/// `child` 是节点下标，且必须指向编号更小的节点（后序排列），因此不会形成环。
/// [`QuerySpec::validate`] 会校验这一不变量。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub enum QueryExpr<A: Allocator = Global> {
    /// 裸词全文搜索。
    Text {
        /// 搜索词。
        value: abs_str::String<A>,
        /// 是否来自引号包围的短语。
        phrase: bool,
        /// 是否为前缀匹配。
        prefix: bool,
    },
    /// 字段过滤。
    Field {
        /// 字段。
        field: QueryField,
        /// 字段值。
        value: abs_str::String<A>,
        /// 是否为前缀匹配。
        prefix: bool,
    },
    /// 逻辑与。
    And {
        /// 子表达式。
        children: Vec<u32, A>,
    },
    /// 逻辑或。
    Or {
        /// 子表达式。
        children: Vec<u32, A>,
    },
    /// 逻辑非。
    Not {
        /// 子表达式下标。
        child: u32,
    },
}

/// 一次类型化查询的完整规格。
///
/// @ability search
/// @domain query
/// @layer model_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct QuerySpec<A: Allocator = Global> {
    /// 表达式节点表，按后序排列。
    pub nodes: Vec<QueryExpr<A>, A>,
    /// 根节点下标。
    pub root: u32,
    /// 目标版本（提交号，或 cidb 的 `v<编号>`）。
    pub revision: Option<abs_str::String<A>>,
    /// 最多返回的结果数。
    pub limit: Option<u64>,
    /// 跳过的结果数。
    pub offset: Option<u64>,
}

impl<A: Allocator> QuerySpec<A> {
    /// 返回指定下标的表达式节点。
    pub fn node(&self, index: u32) -> Option<&QueryExpr<A>> {
        self.nodes.get(usize::try_from(index).ok()?)
    }

    /// 返回根节点。
    pub fn root_expr(&self) -> Option<&QueryExpr<A>> {
        self.node(self.root)
    }

    /// 校验表达式结构：根节点存在、子节点下标更小、布尔节点非空、文本值非空。
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.nodes.is_empty() {
            return Err("查询表达式为空");
        }
        let root = usize::try_from(self.root).map_err(|_| "查询根节点下标非法")?;
        if root >= self.nodes.len() {
            return Err("查询根节点越界");
        }
        for (index, node) in self.nodes.iter().enumerate() {
            let child_valid = |child: u32| -> bool {
                usize::try_from(child)
                    .map(|child| child < index)
                    .unwrap_or(false)
            };
            match node {
                QueryExpr::Text {
                    value, ..
                } => {
                    if value.as_str().is_empty() {
                        return Err("全文搜索词不能为空");
                    }
                }
                QueryExpr::Field {
                    value, ..
                } => {
                    if value.as_str().is_empty() {
                        return Err("查询字段值不能为空");
                    }
                }
                QueryExpr::And {
                    children,
                }
                | QueryExpr::Or {
                    children,
                } => {
                    if children.is_empty() {
                        return Err("布尔查询节点不能没有子表达式");
                    }
                    if !children.iter().all(|child| child_valid(*child)) {
                        return Err("查询子节点下标非法或存在环");
                    }
                }
                QueryExpr::Not {
                    child,
                } => {
                    if !child_valid(*child) {
                        return Err("查询 NOT 子节点下标非法或存在环");
                    }
                }
            }
        }
        Ok(())
    }

    /// 判断从根节点可达的表达式是否包含关系字段。
    pub fn has_relation(&self) -> bool {
        if self.root_expr().is_none() {
            return false;
        }
        let mut pending = alloc::vec::Vec::new();
        pending.push(self.root);
        while let Some(index) = pending.pop() {
            let Some(node) = self.node(index) else {
                continue;
            };
            match node {
                QueryExpr::Text { .. } => {}
                QueryExpr::Field {
                    field, ..
                } => {
                    if field.is_relation() {
                        return true;
                    }
                }
                QueryExpr::And {
                    children,
                }
                | QueryExpr::Or {
                    children,
                } => {
                    pending.extend(children.iter().copied());
                }
                QueryExpr::Not {
                    child,
                } => pending.push(*child),
            }
        }
        false
    }
}

