use alloc::alloc::Global;
use core::{fmt, str::FromStr};

use abs_denco::message::{
    MessageConfig, TrDecode, TrDecodeCtx, TrEncode, TrEncodeCtx, TrMessageDecoder, TrMessageEncoder,
};

use crate::{
    history::TrVersioned,
    wire_enum::{TrWireName, WireStringDecoder_, WireStringEncoder_},
};

/// 建模标签。要么自身就是元标签，要么是元标签声明的建模
///
/// @role::[define]
/// @ability model
/// @domain core_model_label
/// @layer core_layer
pub trait TrLabel {
    fn meta(&self) -> MetaLabel;

    fn cont(&self) -> &str;
}

/// 用户自定义的建模标签
///
/// @ability model
/// @domain core_model_label
/// @layer core_layer
pub trait TrUserLabel
where
    Self: TrLabel + TrVersioned,
{
    fn deprecated(&self) -> Option<<Self as TrVersioned>::Commit>;
}

/// 引擎内置的元标签
///
/// @role::[define, integrate]
/// @ability model
/// @domain core_model_label
/// @layer core_layer
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum MetaLabel {
    Role(RoleLabel),
    Arch(ArchLabel),
}

/// 代码片段（类型或者函数）的功效。IOSP 概念。
///
/// @role::define
/// @ability model
/// @domain core_model_label
/// @layer core_layer
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum RoleLabel {
    /// 声明领域或者定义抽象能力
    Define,
    /// 集成多项领域或者运用多项能力
    Integrate,
    /// 操作或者实现某些能力
    Operate,
}

/// 代码片段（类型或者函数）的在架构中的功能定位。
///
/// @role::define
/// @ability model
/// @domain core_model_label
/// @layer core_layer
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ArchLabel {
    /// 能力：软件功能横向扩展的单元
    Ability,
    /// 领域：层次与能力交汇的单元
    Domain,
    /// 层次：软件功能纵向扩展的单元
    Layer,
}

impl RoleLabel {
    /// 返回该标签在标签语法中的小写名字。
    pub const fn name(&self) -> &'static str {
        match self {
            RoleLabel::Define => "define",
            RoleLabel::Integrate => "integrate",
            RoleLabel::Operate => "operate",
        }
    }

    /// 从标签语法中的名字解析出 [`RoleLabel`]。
    pub fn parse_name(name: &str) -> Option<Self> {
        match name {
            "define" => Some(RoleLabel::Define),
            "integrate" => Some(RoleLabel::Integrate),
            "operate" => Some(RoleLabel::Operate),
            _ => None,
        }
    }
}

impl ArchLabel {
    /// 返回该标签在标签语法中的小写名字。
    pub const fn name(&self) -> &'static str {
        match self {
            ArchLabel::Ability => "ability",
            ArchLabel::Domain => "domain",
            ArchLabel::Layer => "layer",
        }
    }

    /// 从标签语法中的名字解析出 [`ArchLabel`]。
    pub fn parse_name(name: &str) -> Option<Self> {
        match name {
            "ability" => Some(ArchLabel::Ability),
            "domain" => Some(ArchLabel::Domain),
            "layer" => Some(ArchLabel::Layer),
            _ => None,
        }
    }
}

impl MetaLabel {
    /// 返回元标签的类别名（`role` 或 `arch`）。
    pub const fn category_name(&self) -> &'static str {
        match self {
            MetaLabel::Role(_) => "role",
            MetaLabel::Arch(_) => "arch",
        }
    }

    /// 返回元标签取值名（如 `define`、`ability`）。
    pub const fn value_name(&self) -> &'static str {
        match self {
            MetaLabel::Role(role) => role.name(),
            MetaLabel::Arch(arch) => arch.name(),
        }
    }

    /// 返回元标签的规范文本，例如 `role::define` 或 `arch::layer`。
    pub const fn meta_tag_name(&self) -> &'static str {
        match self {
            MetaLabel::Role(RoleLabel::Define) => "role::define",
            MetaLabel::Role(RoleLabel::Integrate) => "role::integrate",
            MetaLabel::Role(RoleLabel::Operate) => "role::operate",
            MetaLabel::Arch(ArchLabel::Ability) => "arch::ability",
            MetaLabel::Arch(ArchLabel::Domain) => "arch::domain",
            MetaLabel::Arch(ArchLabel::Layer) => "arch::layer",
        }
    }

    /// 从元标签类别名与取值名构造 [`MetaLabel`]。
    pub fn from_meta_tag(category: &str, value: &str) -> Option<Self> {
        match category {
            "role" => RoleLabel::parse_name(value).map(MetaLabel::Role),
            "arch" => ArchLabel::parse_name(value).map(MetaLabel::Arch),
            _ => None,
        }
    }

    /// 从元标签取值名构造 [`MetaLabel`]。
    ///
    /// 用户标签语法使用取值名作为元标签部分，例如 `@ability display` 中的
    /// `ability` 对应 `MetaLabel::Arch(ArchLabel::Ability)`。
    pub fn from_value_name(value: &str) -> Option<Self> {
        RoleLabel::parse_name(value)
            .map(MetaLabel::Role)
            .or_else(|| ArchLabel::parse_name(value).map(MetaLabel::Arch))
    }
}

impl fmt::Display for MetaLabel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.meta_tag_name())
    }
}

impl FromStr for MetaLabel {
    type Err = ();

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let Some((category, value)) = text.split_once("::") else {
            return Err(());
        };
        MetaLabel::from_meta_tag(category, value).ok_or(())
    }
}

impl MetaLabel {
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

impl TrWireName for MetaLabel {
    fn wire_name_(&self) -> &'static str {
        self.meta_tag_name()
    }

    fn from_wire_name_(name: &str) -> Option<Self> {
        Self::from_str(name).ok()
    }
}

impl TrEncode for MetaLabel {
    fn encoder_with_ctx<'v, C>(&'v self, _ctx: C) -> impl TrMessageEncoder<'v, Value = Self>
    where
        C: TrEncodeCtx,
        Self: 'v,
    {
        WireStringEncoder_::<Self>::new_(self.wire_name_())
    }
}

impl TrDecode for MetaLabel {
    type Alloc = Global;

    fn decoder_with_ctx<C>(_ctx: C) -> impl TrMessageDecoder<Output = Self>
    where
        C: TrDecodeCtx<Alloc = Self::Alloc>,
    {
        WireStringDecoder_::<Self>::new_()
    }
}

impl TrLabel for ArchLabel {
    fn meta(&self) -> MetaLabel {
        MetaLabel::Arch(*self)
    }

    fn cont(&self) -> &str {
        match self {
            ArchLabel::Ability => "@arch::ability",
            ArchLabel::Domain => "@arch::domain",
            ArchLabel::Layer => "@arch::layer",
        }
    }
}

impl TrLabel for RoleLabel {
    /// @role::[operate]
    fn meta(&self) -> MetaLabel {
        MetaLabel::Role(*self)
    }

    /// @role::operate
    fn cont(&self) -> &str {
        match self {
            RoleLabel::Define => "@role::define",
            RoleLabel::Integrate => "@role::integrate",
            RoleLabel::Operate => "@role::operate",
        }
    }
}
