//! cqb_graph 的 SARIF 报告生成。

use crate::{
    contract::Violation_,
    report::{
        SarifArtifactLocation_, SarifDriver_, SarifLocation_, SarifMessage_,
        SarifPhysicalLocation_, SarifProperties_, SarifRegion_, SarifReport_, SarifResult_,
        SarifRule_, SarifRun_, SarifTool_,
    },
};

/// 把契约违规转换为 SARIF 2.1.0 报告。
pub(crate) fn sarif_report_(violations_: &[Violation_]) -> SarifReport_ {
    let rules = vec![
        SarifRule_ {
            id_: "layer-direction".to_string(),
            name_: "LayerDirection".to_string(),
            short_description_: SarifMessage_ {
                text_: "依赖边必须遵守契约声明的层依赖方向".to_string(),
            },
            help_uri_: "https://github.com/ljsnogard/cqb-rs/issues/1".to_string(),
        },
        SarifRule_ {
            id_: "domain-direction".to_string(),
            name_: "DomainDirection".to_string(),
            short_description_: SarifMessage_ {
                text_: "依赖边必须遵守契约声明的领域依赖方向".to_string(),
            },
            help_uri_: "https://github.com/ljsnogard/cqb-rs/issues/1".to_string(),
        },
        SarifRule_ {
            id_: "layer-cycle".to_string(),
            name_: "LayerCycle".to_string(),
            short_description_: SarifMessage_ {
                text_: "层依赖图不得存在环".to_string(),
            },
            help_uri_: "https://github.com/ljsnogard/cqb-rs/issues/1".to_string(),
        },
    ];
    let results: Vec<SarifResult_> = violations_
        .iter()
        .map(|violation| {
            let mut locations_ = Vec::new();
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
            SarifResult_ {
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
            }
        })
        .collect();
    SarifReport_ {
        schema_: "https://json.schemastore.org/sarif-2.1.0.json".to_string(),
        version_: "2.1.0".to_string(),
        runs_: vec![SarifRun_ {
            tool_: SarifTool_ {
                driver_: SarifDriver_ {
                    name_: "cqb_graph".to_string(),
                    information_uri_: "https://github.com/ljsnogard/cqb-rs".to_string(),
                    rules_: rules,
                },
            },
            results_: results,
        }],
    }
}
