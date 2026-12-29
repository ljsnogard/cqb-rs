//! 分析作用域、权重档位与 cfg 条件求值。

use core::alloc::AllocatorClone;

use crate::model::AnalysisSymbol;

/// 分析作用域（配置视图）。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TargetScope {
    /// 生产配置：排除 test-only 符号及其发起的边。
    Production,
    /// 测试配置：候选为 test-only 符号，生产符号可作为依赖目标。
    Test,
    /// 全量视图：保留旧口径。
    All,
}

/// 参与共识排名的权重档位。
///
/// @ability analyze
/// @domain analysis
/// @layer analysis_layer
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum TargetProfile {
    /// 基础权重（可由请求 weights 覆盖）。
    Default,
    /// 强调类型包含/签名/类型依赖。
    Structural,
    /// 强调调用与使用关系。
    CallUsage,
    /// 强调语法包含/impl/依赖关系。
    Syntax,
    /// 对基础权重作确定性扰动。
    Perturbed,
}

impl TargetProfile {
    /// 返回档位的稳定名称。
    ///
    /// @ability analyze
    /// @domain analysis
    /// @layer analysis_layer
    pub const fn name(&self) -> &'static str {
        match self {
            TargetProfile::Default => "default",
            TargetProfile::Structural => "structural",
            TargetProfile::CallUsage => "call_usage",
            TargetProfile::Syntax => "syntax",
            TargetProfile::Perturbed => "perturbed",
        }
    }
}

/// cfg 表达式求值器（仅支持三值逻辑：已知 test 取值的 `test` 与 `not/all/any`）。
struct CfgParser_<'a> {
    /// 当前条件表达式文本。
    text_: &'a str,
    /// 当前字节游标。
    pos_: usize,
}

impl<'a> CfgParser_<'a> {
    /// 跳过空白。
    fn skip_ws_(&mut self) {
        while let Some(byte) = self.text_.as_bytes().get(self.pos_) {
            if byte.is_ascii_whitespace() {
                self.pos_ += 1usize;
            } else {
                break;
            }
        }
    }

    /// 跳过空白后返回当前字节。
    fn peek_(&self) -> Option<u8> {
        let mut pos = self.pos_;
        while let Some(byte) = self.text_.as_bytes().get(pos) {
            if byte.is_ascii_whitespace() {
                pos += 1usize;
            } else {
                return Some(*byte);
            }
        }
        None
    }

    /// 解析一个标识符。
    fn parse_ident_(&mut self) -> Option<&'a str> {
        self.skip_ws_();
        let start = self.pos_;
        let bytes = self.text_.as_bytes();
        while let Some(byte) = bytes.get(self.pos_) {
            if byte.is_ascii_alphanumeric() || *byte == b'_' {
                self.pos_ += 1usize;
            } else {
                break;
            }
        }
        if self.pos_ == start {
            return None;
        }
        self.text_.get(start..self.pos_)
    }

    /// 解析一个配置值（字符串字面量或标识符），只消费。
    fn parse_value_(&mut self) -> bool {
        self.skip_ws_();
        match self.peek_() {
            Some(b'"') => {
                self.pos_ += 1usize;
                let bytes = self.text_.as_bytes();
                while let Some(byte) = bytes.get(self.pos_) {
                    self.pos_ += 1usize;
                    if *byte == b'\\' {
                        if self.pos_ < bytes.len() {
                            self.pos_ += 1usize;
                        }
                    } else if *byte == b'"' {
                        return true;
                    }
                }
                false
            }
            _ => self.parse_ident_().is_some(),
        }
    }

    /// 跳过未知函数调用的括号内容（假设 `(` 已消费）。
    fn skip_parens_(&mut self) {
        let bytes = self.text_.as_bytes();
        let mut depth = 1usize;
        while let Some(byte) = bytes.get(self.pos_) {
            self.pos_ += 1usize;
            match byte {
                b'(' => depth += 1usize,
                b')' => {
                    depth -= 1usize;
                    if depth == 0usize {
                        return;
                    }
                }
                b'"' => {
                    while let Some(inner) = bytes.get(self.pos_) {
                        self.pos_ += 1usize;
                        if *inner == b'\\' {
                            if self.pos_ < bytes.len() {
                                self.pos_ += 1usize;
                            }
                        } else if *inner == b'"' {
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// 解析一个表达式；未知原子返回 `None`。
    fn parse_expr_(&mut self, test_value: bool) -> Option<bool> {
        self.skip_ws_();
        let ident = self.parse_ident_()?;
        self.skip_ws_();
        if self.peek_() == Some(b'(') {
            self.skip_ws_();
            self.pos_ += 1usize;
            match ident {
                "not" => {
                    let value = self.parse_expr_(test_value);
                    self.skip_ws_();
                    if self.peek_() == Some(b')') {
                        self.pos_ += 1usize;
                    } else {
                        return None;
                    }
                    value.map(|value| !value)
                }
                "all" | "any" => {
                    let is_all = ident == "all";
                    let mut result = Some(is_all);
                    let mut seen = false;
                    loop {
                        self.skip_ws_();
                        match self.peek_() {
                            Some(b')') => {
                                self.pos_ += 1usize;
                                break;
                            }
                            Some(b',') => {
                                self.pos_ += 1usize;
                                if !seen {
                                    return None;
                                }
                            }
                            None => return None,
                            _ => {}
                        }
                        let value = self.parse_expr_(test_value);
                        seen = true;
                        result = combine_three_(result, value, is_all);
                    }
                    if seen { result } else { None }
                }
                _ => {
                    self.skip_parens_();
                    None
                }
            }
        } else if self.peek_() == Some(b'=') {
            self.skip_ws_();
            self.pos_ += 1usize;
            if !self.parse_value_() {
                return None;
            }
            None
        } else if ident == "test" {
            Some(test_value)
        } else {
            None
        }
    }
}

/// 三值逻辑组合。
fn combine_three_(left: Option<bool>, right: Option<bool>, is_all: bool) -> Option<bool> {
    if is_all {
        match (left, right) {
            (Some(false), _) | (_, Some(false)) => Some(false),
            (Some(true), Some(true)) => Some(true),
            _ => None,
        }
    } else {
        match (left, right) {
            (Some(true), _) | (_, Some(true)) => Some(true),
            (Some(false), Some(false)) => Some(false),
            _ => None,
        }
    }
}

/// 对单条 cfg 条件在给定 test 取值下求值；未知原子返回 `None`。
fn eval_cfg_condition_(condition: &str, test_value: bool) -> Option<bool> {
    let mut parser = CfgParser_ {
        text_: condition,
        pos_: 0usize,
    };
    parser.parse_expr_(test_value)
}

/// 判断符号在给定 test 配置下是否存在。
pub(crate) fn cfg_active_<A: AllocatorClone>(symbol: &AnalysisSymbol<A>, test_value: bool) -> bool {
    let Some(cfg) = &symbol.cfg else {
        return true;
    };
    if cfg.test_entry && !test_value {
        return false;
    }
    for condition in &cfg.conditions {
        if eval_cfg_condition_(condition.as_str(), test_value) == Some(false) {
            return false;
        }
    }
    true
}

/// 判断符号是否只在 test 配置下存在。
pub(crate) fn test_only_<A: AllocatorClone>(symbol: &AnalysisSymbol<A>) -> bool {
    cfg_active_(symbol, true) && !cfg_active_(symbol, false)
}

/// 判断符号是否为测试入口。
pub(crate) fn test_entry_<A: AllocatorClone>(symbol: &AnalysisSymbol<A>) -> bool {
    symbol.cfg.as_ref().is_some_and(|cfg| cfg.test_entry)
}

/// 返回作用域下符号是否活动。
pub(crate) fn scope_active_<A: AllocatorClone>(
    symbol: &AnalysisSymbol<A>,
    scope: TargetScope,
) -> bool {
    match scope {
        TargetScope::Production => cfg_active_(symbol, false),
        TargetScope::Test => cfg_active_(symbol, true),
        TargetScope::All => true,
    }
}

#[cfg(test)]
mod tests_ {
    use super::*;

    /// 测试目标：cfg 条件求值对 `test`、`not`、`all`、`any` 与未知原子返回正确三值。
    /// Test goal: cfg evaluation returns correct three-valued results for `test`, `not`,
    /// `all`, `any` and unknown atoms.
    ///
    /// - 手段：以不同 test 取值调用 `eval_cfg_condition_`，覆盖基本表达式。
    /// - 判定：`test` 随取值变化，`not(test)` 相反，`all`/`any` 符合三值逻辑，未知原子
    ///   返回 `None`。
    /// - Method: call `eval_cfg_condition_` under both test values for basic expressions.
    /// - Verdict: `test` follows the value, `not(test)` is the inverse, `all`/`any` follow
    ///   three-valued logic and unknown atoms return `None`.
    #[test]
    fn cfg_condition_evaluation() {
        assert_eq!(eval_cfg_condition_("test", true), Some(true));
        assert_eq!(eval_cfg_condition_("test", false), Some(false));
        assert_eq!(eval_cfg_condition_("not (test)", true), Some(false));
        assert_eq!(eval_cfg_condition_("not (test)", false), Some(true));
        assert_eq!(
            eval_cfg_condition_("all (test, feature = \"x\")", true),
            None
        );
        assert_eq!(
            eval_cfg_condition_("any (test, feature = \"x\")", true),
            Some(true)
        );
        assert_eq!(
            eval_cfg_condition_("any (test, feature = \"x\")", false),
            None
        );
        assert_eq!(
            eval_cfg_condition_("all (test, feature = \"x\")", false),
            Some(false)
        );
        assert_eq!(eval_cfg_condition_("feature = \"x\"", false), None);
    }
}
