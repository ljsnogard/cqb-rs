/// 所有可以表达出一个提交版本的内容
///
/// @role::define
/// @ability model, index
/// @domain core_model_commit, core_index_commit
/// @layer core_layer
pub trait IntoCommit {
    type Date: Clone + Eq + Ord;
    type Id: Clone + PartialEq;

    fn into_commit(self) -> CommitKey<Self::Date, Self::Id>;
}

/// 带有版本跟踪记录的内容
///
/// @role::define
/// @ability model, index
/// @domain core_model_commit, core_index_commit
/// @layer core_layer
pub trait TrVersioned {
    type Commit: IntoCommit;

    fn since(&self) -> Self::Commit;
}


/// 指向版本管理系统的一次提交
///
/// @role::define
/// @ability model, index
/// @domain core_model_commit, core_index_commit
/// @layer core_layer
pub struct CommitKey<TyDt, TyId>
where
    TyDt: Clone + Eq + Ord,
    TyId: Clone + PartialEq,
{
    pub date: TyDt,
    pub id: TyId,
}
