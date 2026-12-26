//! 把 rs_scan 的扫描结果转换为 `cqb_core::indexing` 共享协议。

mod convert;
mod range;
mod resolve;

pub use convert::{
    relations_of_outline, snapshot_of_outlines, snapshot_of_outlines_ref, snapshots_of_outline,
    symbols_of_outline,
};
pub use range::{
    index_ops_between, index_ops_between_in_range, snapshots_in_range,
};
