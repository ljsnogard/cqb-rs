//! 文件内外部路径目标的本地解析。

use alloc::vec::Vec;
use core::alloc::Allocator;

use abs_str::String as AbsString;
use cqb_core::indexing::{RelationResolution, RelationTarget, SymbolId};

use crate::semantics::kind_allows_relation_;

use super::builder::Builder_;

impl<A: Allocator + Clone> Builder_<'_, A> {
    /// 在当前文件范围内把外部路径目标解析到符号。
    pub(super) fn resolve_local_(&mut self) {
        let import_map = self.imports_.clone();
        let mut by_full_path: Vec<(AbsString<A>, SymbolId<A>), A> =
            Vec::new_in(A::clone(self.alloc_));
        let mut by_name: Vec<(AbsString<A>, SymbolId<A>), A> =
            Vec::new_in(A::clone(self.alloc_));
        for symbol in &self.symbols_ {
            by_full_path.push((symbol.full_path.clone(), symbol.id.clone()));
            by_name.push((symbol.name.clone(), symbol.id.clone()));
        }
        for relation in &mut self.relations_ {
            let RelationTarget::External(path) = &relation.target else {
                continue;
            };
            let original_text = AbsString::from_str_in(path.as_str(), A::clone(self.alloc_));
            let mut path_text = original_text.clone();
            if !path_text.as_str().contains("::") {
                let mut matched: Option<&str> = None;
                let mut ambiguous = false;
                for (alias, full_path) in &import_map {
                    if alias.as_str() != path_text.as_str() {
                        continue;
                    }
                    match matched {
                        None => matched = Some(full_path.as_str()),
                        Some(previous) if previous == full_path.as_str() => {}
                        Some(_) => {
                            ambiguous = true;
                            break;
                        }
                    }
                }
                if !ambiguous && let Some(full_path) = matched {
                    path_text = AbsString::from_str_in(full_path, A::clone(self.alloc_));
                }
            }
            if path_text.as_str() != original_text.as_str() {
                relation.target = RelationTarget::External(path_text.clone());
            }
            let mut prefix_candidates = Vec::new_in(A::clone(self.alloc_));
            if let Some(crate_name) = &self.crate_name_ {
                let mut prefixed = AbsString::new_in(A::clone(self.alloc_));
                prefixed.push_str(crate_name.as_str());
                prefixed.push_str("::");
                prefixed.push_str(path_text.as_str());
                prefix_candidates.push(prefixed);
                if !self.module_path_.is_empty() {
                    let mut module_prefixed = AbsString::new_in(A::clone(self.alloc_));
                    module_prefixed.push_str(crate_name.as_str());
                    for part in &self.module_path_ {
                        module_prefixed.push_str("::");
                        module_prefixed.push_str(part.as_str());
                    }
                    module_prefixed.push_str("::");
                    module_prefixed.push_str(path_text.as_str());
                    prefix_candidates.push(module_prefixed);
                }
            }
            let mut candidate: Option<SymbolId<A>> = None;
            let mut count = 0usize;
            for (full_path, id) in &by_full_path {
                if kind_allows_relation_(relation.kind, id.kind)
                    && full_path.as_str() == path_text.as_str()
                {
                    candidate = Some(id.clone());
                    count += 1usize;
                }
            }
            if count == 0usize {
                for prefixed in &prefix_candidates {
                    for (full_path, id) in &by_full_path {
                        if kind_allows_relation_(relation.kind, id.kind)
                            && full_path.as_str() == prefixed.as_str()
                        {
                            candidate = Some(id.clone());
                            count += 1usize;
                        }
                    }
                    if count > 0usize {
                        break;
                    }
                }
            }
            if count == 0usize {
                let last = path_text
                    .as_str()
                    .rsplit("::")
                    .next()
                    .unwrap_or(path_text.as_str());
                for (name, id) in &by_name {
                    if kind_allows_relation_(relation.kind, id.kind)
                        && name.as_str() == last
                    {
                        candidate = Some(id.clone());
                        count += 1usize;
                    }
                }
            }
            if count == 1usize
                && let Some(id) = candidate
            {
                relation.target = RelationTarget::Symbol(id);
                relation.resolution = RelationResolution::Resolved;
            }
        }
    }
}
