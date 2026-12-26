//! cqb_graph 的 SARIF 报告生成。

use serde_json::{Value, json};

use crate::contract::Violation_;

/// 把契约违规转换为 SARIF 2.1.0 报告。
pub(crate) fn sarif_report_(violations_: &[Violation_]) -> Value {
    let rules = vec![
        json!({
            "id": "layer-direction",
            "name": "LayerDirection",
            "shortDescription": {"text": "依赖边必须遵守契约声明的层依赖方向"},
            "helpUri": "https://github.com/ljsnogard/cqb-rs/issues/1",
        }),
        json!({
            "id": "domain-direction",
            "name": "DomainDirection",
            "shortDescription": {"text": "依赖边必须遵守契约声明的领域依赖方向"},
            "helpUri": "https://github.com/ljsnogard/cqb-rs/issues/1",
        }),
        json!({
            "id": "layer-cycle",
            "name": "LayerCycle",
            "shortDescription": {"text": "层依赖图不得存在环"},
            "helpUri": "https://github.com/ljsnogard/cqb-rs/issues/1",
        }),
    ];
    let results: Vec<Value> = violations_
        .iter()
        .map(|violation| {
            let mut result = json!({
                "ruleId": violation.rule_id_,
                "level": violation.level_,
                "message": {"text": violation.message_},
                "properties": {
                    "source": violation.source_,
                    "target": violation.target_,
                    "kind": violation.kind_,
                },
            });
            if let Some(file) = &violation.file_ {
                let mut region = json!({
                    "startLine": violation.line_.unwrap_or(1u32),
                });
                if let Some(column) = violation.column_ {
                    region["startColumn"] = json!(column);
                }
                result["locations"] = json!([{
                    "physicalLocation": {
                        "artifactLocation": {"uri": file},
                        "region": region,
                    }
                }]);
            }
            result
        })
        .collect();
    json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "cqb_graph",
                    "informationUri": "https://github.com/ljsnogard/cqb-rs",
                    "rules": rules,
                }
            },
            "results": results,
        }],
    })
}
