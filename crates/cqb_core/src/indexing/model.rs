//! rs_scan 与 cqb_svr 共用的索引协议数据模型。

use alloc::{alloc::Global, vec::Vec};
use core::alloc::Allocator;

use abs_denco::message::{
    MessageConfig, TrDecode, TrDecodeCtx, TrEncode, TrEncodeCtx, TrMessageDecoder, TrMessageEncoder,
};
use denco_macro::{Decode, Encode};

use crate::{
    labels::MetaLabel,
    wire_enum::{TrWireName, WireStringDecoder_, WireStringEncoder_},
};

/// Rust 声明的种类。
///
/// @ability model
/// @domain core_model_symbol
/// @layer core_layer
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum DeclKind {
    /// 函数、方法或 trait 中的函数签名。
    Function,
    /// 结构体。
    Struct,
    /// 枚举。
    Enum,
    /// union。
    Union,
    /// trait。
    Trait,
    /// 类型别名。
    TypeAlias,
    /// 常量。
    Const,
    /// 静态变量。
    Static,
    /// 模块。
    Module,
    /// impl 块。
    Impl,
    /// `macro_rules!` 宏定义。
    Macro,
}

/// 标签的语法类别。
///
/// @ability model
/// @domain core_model_tag
/// @layer core_layer
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TagKind {
    /// `@meta::value` 形式的元标签。
    Meta,
    /// `@meta label, label` 形式的用户标签。
    User,
}

impl DeclKind {
    /// 返回声明种类在线上协议中的稳定字符串名。
    pub const fn name(&self) -> &'static str {
        match self {
            DeclKind::Function => "function",
            DeclKind::Struct => "struct",
            DeclKind::Enum => "enum",
            DeclKind::Union => "union",
            DeclKind::Trait => "trait",
            DeclKind::TypeAlias => "type_alias",
            DeclKind::Const => "const",
            DeclKind::Static => "static",
            DeclKind::Module => "module",
            DeclKind::Impl => "impl",
            DeclKind::Macro => "macro",
        }
    }

    /// 由稳定字符串名或常用别名解析声明种类。
    pub fn parse_name(name: &str) -> Option<Self> {
        match name {
            "function" | "fn" => Some(DeclKind::Function),
            "struct" => Some(DeclKind::Struct),
            "enum" => Some(DeclKind::Enum),
            "union" => Some(DeclKind::Union),
            "trait" => Some(DeclKind::Trait),
            "type_alias" | "type" | "type-alias" => Some(DeclKind::TypeAlias),
            "const" => Some(DeclKind::Const),
            "static" => Some(DeclKind::Static),
            "module" | "mod" => Some(DeclKind::Module),
            "impl" => Some(DeclKind::Impl),
            "macro" => Some(DeclKind::Macro),
            _ => None,
        }
    }

    /// 构造 denco 编码入口，供协议派生类型与调用方使用。
    pub fn denco_encoder<'v>(
        &'v self,
        _config: &MessageConfig,
    ) -> impl TrMessageEncoder<'v, Value = Self> + use<'v> {
        WireStringEncoder_::<Self>::new_(self.wire_name_())
    }

    /// 构造 denco 解码入口，供协议派生类型与调用方使用。
    pub fn denco_decoder(_config: &MessageConfig) -> impl TrMessageDecoder<Output = Self> + use<> {
        WireStringDecoder_::<Self>::new_()
    }
}

impl TrWireName for DeclKind {
    fn wire_name_(&self) -> &'static str {
        match self {
            DeclKind::Function => "function",
            DeclKind::Struct => "struct",
            DeclKind::Enum => "enum",
            DeclKind::Union => "union",
            DeclKind::Trait => "trait",
            DeclKind::TypeAlias => "type_alias",
            DeclKind::Const => "const",
            DeclKind::Static => "static",
            DeclKind::Module => "module",
            DeclKind::Impl => "impl",
            DeclKind::Macro => "macro",
        }
    }

    fn from_wire_name_(name: &str) -> Option<Self> {
        match name {
            "function" => Some(DeclKind::Function),
            "struct" => Some(DeclKind::Struct),
            "enum" => Some(DeclKind::Enum),
            "union" => Some(DeclKind::Union),
            "trait" => Some(DeclKind::Trait),
            "type_alias" => Some(DeclKind::TypeAlias),
            "const" => Some(DeclKind::Const),
            "static" => Some(DeclKind::Static),
            "module" => Some(DeclKind::Module),
            "impl" => Some(DeclKind::Impl),
            "macro" => Some(DeclKind::Macro),
            _ => None,
        }
    }
}

impl TrEncode for DeclKind {
    fn encoder_with_ctx<'v, C>(&'v self, _ctx: C) -> impl TrMessageEncoder<'v, Value = Self>
    where
        C: TrEncodeCtx,
        Self: 'v,
    {
        WireStringEncoder_::<Self>::new_(self.wire_name_())
    }
}

impl TrDecode for DeclKind {
    type Alloc = Global;

    fn decoder_with_ctx<C>(_ctx: C) -> impl TrMessageDecoder<Output = Self>
    where
        C: TrDecodeCtx<Alloc = Self::Alloc>,
    {
        WireStringDecoder_::<Self>::new_()
    }
}

impl TagKind {
    /// 构造 denco 编码入口，供协议派生类型与调用方使用。
    pub fn denco_encoder<'v>(
        &'v self,
        _config: &MessageConfig,
    ) -> impl TrMessageEncoder<'v, Value = Self> + use<'v> {
        WireStringEncoder_::<Self>::new_(self.wire_name_())
    }

    /// 构造 denco 解码入口，供协议派生类型与调用方使用。
    pub fn denco_decoder(_config: &MessageConfig) -> impl TrMessageDecoder<Output = Self> + use<> {
        WireStringDecoder_::<Self>::new_()
    }
}

impl TrWireName for TagKind {
    fn wire_name_(&self) -> &'static str {
        match self {
            TagKind::Meta => "meta",
            TagKind::User => "user",
        }
    }

    fn from_wire_name_(name: &str) -> Option<Self> {
        match name {
            "meta" => Some(TagKind::Meta),
            "user" => Some(TagKind::User),
            _ => None,
        }
    }
}

impl TrEncode for TagKind {
    fn encoder_with_ctx<'v, C>(&'v self, _ctx: C) -> impl TrMessageEncoder<'v, Value = Self>
    where
        C: TrEncodeCtx,
        Self: 'v,
    {
        WireStringEncoder_::<Self>::new_(self.wire_name_())
    }
}

impl TrDecode for TagKind {
    type Alloc = Global;

    fn decoder_with_ctx<C>(_ctx: C) -> impl TrMessageDecoder<Output = Self>
    where
        C: TrDecodeCtx<Alloc = Self::Alloc>,
    {
        WireStringDecoder_::<Self>::new_()
    }
}

/// 文件内的字节范围，左闭右开。
///
/// @ability model
/// @domain core_model_position
/// @layer core_layer
#[derive(Clone, Copy, Debug, Decode, Encode, Eq, Ord, PartialEq, PartialOrd)]
pub struct TextRange {
    /// 起始字节偏移。
    pub start: u64,
    /// 结束字节偏移。
    pub end: u64,
}

/// 1-based 行列位置。
///
/// @ability model
/// @domain core_model_position
/// @layer core_layer
#[derive(Clone, Copy, Debug, Decode, Encode, Eq, Ord, PartialEq, PartialOrd)]
pub struct SourcePos {
    /// 行号，从 1 开始。
    pub line: u32,
    /// 列号，从 1 开始，按 Unicode 标量计数。
    pub column: u32,
}

/// 源码中的一段位置。
///
/// @ability model
/// @domain core_model_position
/// @layer core_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct SourceSpan<A: Allocator = Global> {
    /// 相对扫描根或调用方传入的文件路径。
    pub file: abs_str::String<A>,
    /// 字节范围。
    pub range: TextRange,
    /// 起始行列。
    pub start: SourcePos,
    /// 结束行列。
    pub end: SourcePos,
}

/// 一条展开后的标签出现。
///
/// 元标签 `@role::[define, operate]` 展开成两条 `TagKind::Meta`，用户标签
/// `@domain document, comment` 展开成两条 `TagKind::User`。
///
/// @ability model
/// @domain core_model_tag
/// @layer core_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct TagOccurrence<A: Allocator = Global> {
    /// 标签类别。
    pub kind: TagKind,
    /// 元标签；用户标签也带元标签部分。
    pub meta: MetaLabel,
    /// 用户标签的具体标签名；元标签为 `None`。
    pub label: Option<abs_str::String<A>>,
    /// 标签在源码中的位置。
    pub span: SourceSpan<A>,
}

/// 一条声明的稳定身份。
///
/// @ability model
/// @domain core_model_symbol
/// @layer core_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct DeclId<A: Allocator = Global> {
    /// 源文件路径。
    pub file: abs_str::String<A>,
    /// 声明种类。
    pub kind: DeclKind,
    /// 文件内语法路径。
    pub path: Vec<abs_str::String<A>, A>,
}

/// 一个被索引的代码声明。
///
/// @ability model
/// @domain core_model_symbol
/// @layer core_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct DeclSnapshot<A: Allocator = Global> {
    /// 稳定身份。
    pub id: DeclId<A>,
    /// 声明名；impl 块取被实现的类型名。
    pub name: Option<abs_str::String<A>>,
    /// 整个声明的位置。
    pub span: SourceSpan<A>,
    /// 关联的标签。
    pub tags: Vec<TagOccurrence<A>, A>,
    /// 声明内容指纹；不含位置与名字，用于识别改名/移动。
    pub fingerprint: u64,
}

/// 单条声明的变化。
///
/// @ability model
/// @domain core_model_symbol
/// @layer core_layer
#[derive(Clone, Debug, Decode, Encode)]
pub enum DeclChange<A: Allocator = Global> {
    /// 新增声明。
    Added(DeclSnapshot<A>),
    /// 删除声明。
    Removed(DeclSnapshot<A>),
    /// 同一身份的声明内容变化。
    Updated {
        /// 旧声明。
        old: DeclSnapshot<A>,
        /// 新声明。
        new: DeclSnapshot<A>,
    },
    /// 同一身份的声明位置变化。
    Moved {
        /// 旧声明。
        old: DeclSnapshot<A>,
        /// 新声明。
        new: DeclSnapshot<A>,
    },
    /// 声明改名或移动文件/路径。
    Renamed {
        /// 旧声明。
        old: DeclSnapshot<A>,
        /// 新声明。
        new: DeclSnapshot<A>,
    },
}

/// 提交给 cqb_svr 的幂等索引操作。
///
/// @ability report, index
/// @domain core_report_index, core_index_index
/// @layer core_layer
#[derive(Clone, Debug, Decode, Encode)]
pub enum IndexOp<A: Allocator = Global> {
    /// 新增或替换同身份声明。
    Upsert(DeclSnapshot<A>),
    /// 删除一条声明。
    Remove(DeclId<A>),
    /// 删除某个文件下的全部声明。
    RemoveFile(abs_str::String<A>),
}

/// 一批索引更新。
///
/// @ability report, index
/// @domain core_report_index, core_index_index
/// @layer core_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct IndexUpdate<A: Allocator = Global> {
    /// 要应用的索引操作。
    pub ops: Vec<IndexOp<A>, A>,
}

/// 索引更新请求的响应。
///
/// @ability report, index
/// @domain core_report_index, core_index_index
/// @layer core_layer
#[derive(Clone, Copy, Debug, Decode, Encode, Eq, PartialEq)]
pub struct IndexUpdateResponse {
    /// 本次应用的操作数。
    pub applied: u64,
}

/// 错误响应。
///
/// @ability model
/// @domain core_model_diagnostic
/// @layer core_layer
#[derive(Clone, Debug, Decode, Encode)]
pub struct ErrorResponse<A: Allocator = Global> {
    /// 面向调用方的错误说明。
    pub error: abs_str::String<A>,
}

/// 文件内的扫描范围。
///
/// @ability scan
/// @domain core_scan_scope
/// @layer core_layer
#[derive(Clone, Copy, Debug, Decode, Encode, Eq, PartialEq)]
pub enum ScanRange {
    /// 整个文件。
    Whole,
    /// 行范围；行号从 1 开始，两端都包含。
    Lines {
        /// 起始行。
        start: u32,
        /// 结束行。
        end: u32,
    },
    /// 字节范围；左闭右开。
    Bytes {
        /// 起始字节偏移。
        start: u64,
        /// 结束字节偏移。
        end: u64,
    },
}

/// rs_scan 接受的一次扫描范围。
///
/// @ability scan
/// @domain core_scan_scope
/// @layer core_layer
#[derive(Clone, Debug, Decode, Encode)]
pub enum ScanScope<A: Allocator = Global> {
    /// 根据 Cargo.toml 决定要扫描的目录。
    Cargo(abs_str::String<A>),
    /// 扫描整个目录下的所有 `.rs` 文件。
    Directory(abs_str::String<A>),
    /// 扫描某个文件或其范围。
    File {
        /// 文件路径。
        path: abs_str::String<A>,
        /// 文件内的范围。
        range: ScanRange,
    },
}
