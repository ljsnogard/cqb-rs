//! cqb_graph 的架构分析。

mod analyze;
mod clusters;
mod condensation;
mod conflicts;
mod context;
mod contract_check;
mod flows;
mod drift;
mod dsm;
mod layers;
mod prepare;
mod sarif;
mod similarity;

pub(super) use analyze::analyze_graph_;
pub(super) use sarif::sarif_report_;
