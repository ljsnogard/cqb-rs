use crate::history::TrVersioned;

/// 建模标签。要么自身就是元标签，要么是元标签声明的建模
///
/// @role::[define]
pub trait TrLabel {
    fn meta(&self) -> MetaLabel;

    fn cont(&self) -> &str;
}


/// 用户自定义的建模标签
pub trait TrUserLabel
where
    Self: TrLabel + TrVersioned,
{
    fn deprecated(&self) -> Option<<Self as TrVersioned>::Commit>;
}

/// 引擎内置的元标签
///
/// @role::[define, integrate]
/// @layer modeling
/// @domain label
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum MetaLabel {
    Role(RoleLabel),
    Arch(ArchLabel),
}

/// 代码片段（类型或者函数）的功效。IOSP 概念。
///
/// @role::define
/// @layer modeling
/// @domain label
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
/// @layer modeling
/// @domain label
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ArchLabel {
    /// 能力：软件功能横向扩展的单元
    Ability,
    /// 领域：层次与能力交汇的单元
    Domain,
    /// 层次：软件功能纵向扩展的单元
    Layer,
}


impl TrLabel for RoleLabel {
    /// @role::[operate]
    /// @layer modeling
    /// @domain label
    fn meta(&self) -> MetaLabel {
        MetaLabel::Role(*self)
    }

    /// @role::operate
    /// @ability display
    /// @domain label
    fn cont(&self) -> &str {
        match self {
            RoleLabel::Define => "@role::define",
            RoleLabel::Integrate => "@role::integrate",
            RoleLabel::Operate => "@role::operate"
        }
    }
}
