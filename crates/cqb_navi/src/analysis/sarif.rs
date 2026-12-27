//! cqb_graph 的 SARIF 报告生成。

use core::alloc::AllocatorClone;

use abs_str::String as AbsString;

use crate::{
    contract::Violation_,
    report::{
        SarifArtifactLocation_, SarifDriver_, SarifLocation_, SarifMessage_,
        SarifPhysicalLocation_, SarifProperties_, SarifRegion_, SarifReport_, SarifResult_,
        SarifRule_, SarifRun_, SarifTool_,
    },
};

/// 把契约违规转换为 SARIF 2.1.0 报告。
pub(crate) fn sarif_report_<A: AllocatorClone>(
    violations_: &[Violation_<A>],
    alloc_: &A,
) -> SarifReport_<A> {
    let text_ = |value: &str| AbsString::from_str_in(value, A::clone(alloc_));
    let mut rules: Vec<SarifRule_<A>, A> = Vec::new_in(A::clone(alloc_));
    rules.push(SarifRule_ {
        id_: text_("layer-direction"),
        name_: text_("LayerDirection"),
        short_description_: SarifMessage_ {
            text_: text_("依赖边必须遵守契约声明的层依赖方向"),
        },
        help_uri_: text_("https://github.com/ljsnogard/cqb-rs/issues/1"),
    });
    rules.push(SarifRule_ {
        id_: text_("domain-direction"),
        name_: text_("DomainDirection"),
        short_description_: SarifMessage_ {
            text_: text_("依赖边必须遵守契约声明的领域依赖方向"),
        },
        help_uri_: text_("https://github.com/ljsnogard/cqb-rs/issues/1"),
    });
    rules.push(SarifRule_ {
        id_: text_("layer-cycle"),
        name_: text_("LayerCycle"),
        short_description_: SarifMessage_ {
            text_: text_("层依赖图不得存在环"),
        },
        help_uri_: text_("https://github.com/ljsnogard/cqb-rs/issues/1"),
    });
    let mut results: Vec<SarifResult_<A>, A> = Vec::new_in(A::clone(alloc_));
    for violation in violations_ {
        let mut locations_: Vec<SarifLocation_<A>, A> =
            Vec::new_in(A::clone(alloc_));
        if let Some(file) = &violation.file_ {
            locations_.push(SarifLocation_ {
                physical_location_: SarifPhysicalLocation_ {
                    artifact_location_: SarifArtifactLocation_ {
                        uri_: file.clone(),
                    },
                    region_: SarifRegion_ {
                        start_line_: violation.line_.unwrap_or(1u32),
                        start_column_: violation.column_.unwrap_or(1u32),
                    },
                },
            });
        }
        results.push(SarifResult_ {
            rule_id_: violation.rule_id_.clone(),
            level_: violation.level_.clone(),
            message_: SarifMessage_ {
                text_: violation.message_.clone(),
            },
            properties_: SarifProperties_ {
                source_: violation.source_.clone(),
                target_: violation.target_.clone(),
                kind_: violation.kind_.clone(),
            },
            locations_,
        });
    }
    let mut runs: Vec<SarifRun_<A>, A> = Vec::new_in(A::clone(alloc_));
    runs.push(SarifRun_ {
        tool_: SarifTool_ {
            driver_: SarifDriver_ {
                name_: text_("cqb_graph"),
                information_uri_: text_("https://github.com/ljsnogard/cqb-rs"),
                rules_: rules,
            },
        },
        results_: results,
    });
    SarifReport_ {
        schema_: text_("https://json.schemastore.org/sarif-2.1.0.json"),
        version_: text_("2.1.0"),
        runs_: runs,
    }
}
