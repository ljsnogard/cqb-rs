//! 查询语法：空白隐含 AND、`OR`、`-`/`NOT`、括号分组，关键字匹配标签/元标签。

use std::{alloc::Global, collections::BTreeSet};

use cqb_core::indexing::QueryResponse;

use crate::index::Index;

/// 查询表达式。
pub(crate) enum QueryExpr {
    /// 关键字词项。
    Term(String),
    /// 与。
    And(Box<QueryExpr>, Box<QueryExpr>),
    /// 或。
    Or(Box<QueryExpr>, Box<QueryExpr>),
    /// 非。
    Not(Box<QueryExpr>),
}

/// 查询词法单元。
#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    /// 关键字。
    Term(String),
    /// 与运算符。
    And,
    /// 或运算符。
    Or,
    /// 非运算符。
    Not,
    /// 左括号。
    LParen,
    /// 右括号。
    RParen,
}

/// 词法分析。
fn tokenize_(text: &str) -> Result<Vec<Token>, String> {
    let mut tokens = Vec::new();
    let mut chars = text.char_indices().peekable();
    while let Some(&(index, ch)) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
            continue;
        }
        match ch {
            '(' => {
                tokens.push(Token::LParen);
                chars.next();
            }
            ')' => {
                tokens.push(Token::RParen);
                chars.next();
            }
            '-' => {
                tokens.push(Token::Not);
                chars.next();
            }
            _ if ch.is_alphabetic() || ch == '_' => {
                let start = index;
                let mut end = index + ch.len_utf8();
                chars.next();
                while let Some(&(_, next)) = chars.peek() {
                    if next.is_alphanumeric() || next == '_' {
                        end += next.len_utf8();
                        chars.next();
                    } else {
                        break;
                    }
                }
                let word = &text[start..end];
                tokens.push(match word {
                    "AND" => Token::And,
                    "OR" => Token::Or,
                    "NOT" => Token::Not,
                    _ => Token::Term(word.to_owned()),
                });
            }
            other => {
                return Err(format!("查询在字节 {index} 处有非法字符：{other}"));
            }
        }
    }
    Ok(tokens)
}

/// 递归下降解析器。
struct Parser_ {
    /// 词法单元。
    tokens_: Vec<Token>,
    /// 当前下标。
    pos_: usize,
}

impl Parser_ {
    /// 创建解析器。
    fn new_(tokens: Vec<Token>) -> Self {
        Self {
            tokens_: tokens,
            pos_: 0usize,
        }
    }

    /// 查看当前词法单元。
    fn peek_(&self) -> Option<&Token> {
        self.tokens_.get(self.pos_)
    }

    /// 取走当前词法单元。
    fn next_(&mut self) -> Option<Token> {
        let token = self.tokens_.get(self.pos_).cloned();
        if token.is_some() {
            self.pos_ += 1usize;
        }
        token
    }

    /// 解析 OR 层级。
    fn parse_or_(&mut self) -> Result<QueryExpr, String> {
        let mut expr = self.parse_and_()?;
        while matches!(self.peek_(), Some(Token::Or)) {
            self.next_();
            let right = self.parse_and_()?;
            expr = QueryExpr::Or(Box::new(expr), Box::new(right));
        }
        Ok(expr)
    }

    /// 解析 AND 层级（空白也隐含 AND）。
    fn parse_and_(&mut self) -> Result<QueryExpr, String> {
        let mut expr = self.parse_not_()?;
        loop {
            match self.peek_() {
                Some(Token::And) => {
                    self.next_();
                    let right = self.parse_not_()?;
                    expr = QueryExpr::And(Box::new(expr), Box::new(right));
                }
                Some(Token::Term(_)) | Some(Token::Not) | Some(Token::LParen) => {
                    let right = self.parse_not_()?;
                    expr = QueryExpr::And(Box::new(expr), Box::new(right));
                }
                _ => break,
            }
        }
        Ok(expr)
    }

    /// 解析 NOT 层级。
    fn parse_not_(&mut self) -> Result<QueryExpr, String> {
        if matches!(self.peek_(), Some(Token::Not)) {
            self.next_();
            let inner = self.parse_not_()?;
            return Ok(QueryExpr::Not(Box::new(inner)));
        }
        self.parse_primary_()
    }

    /// 解析括号或关键字。
    fn parse_primary_(&mut self) -> Result<QueryExpr, String> {
        match self.next_() {
            Some(Token::Term(word)) => Ok(QueryExpr::Term(word)),
            Some(Token::LParen) => {
                let expr = self.parse_or_()?;
                match self.next_() {
                    Some(Token::RParen) => Ok(expr),
                    _ => Err("查询缺少右括号".to_string()),
                }
            }
            Some(Token::And | Token::Or) => Err("查询运算符位置非法".to_string()),
            Some(Token::Not) => Err("查询 NOT 位置非法".to_string()),
            Some(Token::RParen) => Err("查询有多余的右括号".to_string()),
            None => Err("查询意外结束".to_string()),
        }
    }
}

/// 解析查询表达式。
pub(crate) fn parse_query_(text: &str) -> Result<QueryExpr, String> {
    let tokens = tokenize_(text)?;
    if tokens.is_empty() {
        return Err("查询为空".to_string());
    }
    let mut parser = Parser_::new_(tokens);
    let expr = parser.parse_or_()?;
    if parser.peek_().is_some() {
        return Err("查询有多余内容".to_string());
    }
    Ok(expr)
}

/// 对查询表达式求值，返回命中的声明 id 集合。
fn evaluate_(expr: &QueryExpr, index: &Index) -> BTreeSet<u64> {
    match expr {
        QueryExpr::Term(term) => index.postings_(term).cloned().unwrap_or_else(BTreeSet::new),
        QueryExpr::And(left, right) => {
            let left = evaluate_(left, index);
            let right = evaluate_(right, index);
            left.intersection(&right).copied().collect()
        }
        QueryExpr::Or(left, right) => {
            let mut out = evaluate_(left, index);
            out.extend(evaluate_(right, index));
            out
        }
        QueryExpr::Not(inner) => {
            let excluded = evaluate_(inner, index);
            index
                .all_ids_()
                .into_iter()
                .filter(|id| !excluded.contains(id))
                .collect()
        }
    }
}

/// 执行查询文本并组装响应。
pub(crate) fn execute_query_(index: &Index, text: &str) -> Result<QueryResponse<Global>, String> {
    let expr = parse_query_(text)?;
    let ids = evaluate_(&expr, index);
    Ok(index.response_for_(&ids))
}
