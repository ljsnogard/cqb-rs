pub trait IntoCommit {
    type Date: Clone + Eq + Ord;
    type Id: Clone + PartialEq;

    fn into_commit(self) -> CommitKey<Self::Date, Self::Id>;
}


pub trait TrVersioned {
    type Commit: IntoCommit;

    fn since(&self) -> Self::Commit;
}


/// 指向版本管理系统的一次提交
///
/// @role::[define]
pub struct CommitKey<TyDt, TyId>
where
    TyDt: Clone + Eq + Ord,
    TyId: Clone + PartialEq,
{
    pub date: TyDt,
    pub id: TyId,
}
