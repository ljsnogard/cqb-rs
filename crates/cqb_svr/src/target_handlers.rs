//! cqb_svr 的高价值目标分析处理器。

use std::{
    alloc::Global,
    collections::{BTreeMap, HashMap},
};

use abs_denco::message::TrEncode;
use abs_str::String as AbsString;
use axum::{body::Bytes, extract::State, http::StatusCode, response::Response};
use compio::runtime::spawn_blocking;
use cqb_core::indexing::{
    RelationKind, SymbolHit, SymbolId, SymbolSnapshot, TARGETS_DEFAULT_LIMIT, TARGETS_MAX_LIMIT,
    TargetCategory as WireCategory, TargetEntry as WireEntry, TargetFormula,
    TargetGroup as WireGroup, TargetParamsEcho, TargetProfile as WireProfile,
    TargetProfileMeasure as WireProfileMeasure, TargetScope as WireScope, TargetStats as WireStats,
    TargetThresholds as WireThresholds, TargetsRequest, TargetsResponse,
};
use cqb_http::server::{error_response, json_response};
use cqb_rs_analyze::{
    AnalysisGraph, RelationWeights, TargetCategory, TargetParams, TargetProfile,
    TargetProfileMeasure, TargetReport, TargetScope,
    TargetThresholdOverrides as AnalyzeThresholdOverrides, WeightedDegree,
    analyze_targets_consensus, default_candidate_kinds_in,
};

use crate::{AppState_, http::db_error_response_};

/// `POST /targets`：计算当前或指定版本的四象限高价值目标。
pub(super) async fn handle_targets_<A>(State(state): State<AppState_<A>>, body: Bytes) -> Response
where
    A: core::alloc::AllocatorClone + Send + Sync + 'static,
{
    let request: TargetsRequest<Global> = match cqb_http::wire::decode_json(&body[..], Global) {
        Ok(request) => request,
        Err(error) => return error_response(StatusCode::BAD_REQUEST, &error.to_string()),
    };
    let TargetsRequest {
        revision,
        scope,
        formula,
        profiles,
        weights,
        kinds,
        thresholds,
        limit,
        offset,
    } = request;
    let formula = formula.unwrap_or(TargetFormula::Weighted);
    let formula_echo = formula;
    let scope = match scope.unwrap_or(WireScope::Production) {
        WireScope::Production => TargetScope::Production,
        WireScope::Test => TargetScope::Test,
        WireScope::All => TargetScope::All,
    };
    let wire_profiles = match profiles {
        Some(profiles) if profiles.is_empty() => {
            return error_response(StatusCode::BAD_REQUEST, "profiles 不能为空");
        }
        Some(profiles) => profiles,
        None => {
            let mut default = Vec::with_capacity_in(1usize, Global);
            default.push(WireProfile::Default);
            default
        }
    };
    let profiles_echo = wire_profiles.clone();
    let mut analyze_profiles = Vec::with_capacity_in(wire_profiles.len(), Global);
    for profile in wire_profiles {
        analyze_profiles.push(match profile {
            WireProfile::Default => TargetProfile::Default,
            WireProfile::Structural => TargetProfile::Structural,
            WireProfile::CallUsage => TargetProfile::CallUsage,
            WireProfile::Syntax => TargetProfile::Syntax,
            WireProfile::Perturbed => TargetProfile::Perturbed,
        });
    }

    let mut effective_weights = RelationWeights::defaults_in(Global);
    if let Some(overrides) = weights {
        for (name, weight) in overrides {
            let Some(kind) = RelationKind::parse_name(name.as_str()) else {
                return error_response(
                    StatusCode::BAD_REQUEST,
                    &format!("weights 包含未知关系种类：{}", name.as_str()),
                );
            };
            if let Err(error) = effective_weights.set(kind, weight) {
                return error_response(StatusCode::BAD_REQUEST, &error.to_string());
            }
        }
    }
    let mut weights_echo = BTreeMap::new_in(Global);
    for (kind, weight) in effective_weights.iter() {
        weights_echo.insert(AbsString::from_str_in(kind.name(), Global), weight);
    }

    let candidate_kinds = match kinds {
        Some(kinds) => kinds,
        None => default_candidate_kinds_in(Global),
    };
    let kinds_echo = candidate_kinds.clone();
    let threshold_overrides = match thresholds {
        Some(overrides) => AnalyzeThresholdOverrides {
            fan_in_low: overrides.fan_in_low,
            fan_in_high: overrides.fan_in_high,
            fan_out_low: overrides.fan_out_low,
            fan_out_high: overrides.fan_out_high,
        },
        None => AnalyzeThresholdOverrides::default(),
    };
    let limit = limit
        .unwrap_or(TARGETS_DEFAULT_LIMIT)
        .min(TARGETS_MAX_LIMIT);
    let offset = offset.unwrap_or(0u64);

    let params = TargetParams {
        formula: WeightedDegree::new(effective_weights),
        candidate_kinds,
        thresholds: threshold_overrides,
        scope,
    };
    let revision_echo = revision.clone();
    let revision_for_db = revision.map(|value| value.as_str().to_string());
    let db = state.db_.clone();
    let result = spawn_blocking(move || {
        let snapshot = db.snapshot(revision_for_db.as_deref())?;
        let graph = AnalysisGraph::from_snapshot(&snapshot.symbols, &snapshot.relations, Global);
        let report = analyze_targets_consensus(&graph, &params, &analyze_profiles, Global);
        Ok::<_, cidb::DbError>((snapshot, report))
    })
    .await;
    let (snapshot, report) = match result {
        Ok(Ok((snapshot, report))) => (snapshot, report),
        Ok(Err(error)) => return db_error_response_(error),
        Err(error) => {
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("目标分析任务失败：{error}"),
            );
        }
    };
    let report = match report {
        Ok(report) => report,
        Err(error) => return error_response(StatusCode::BAD_REQUEST, &error.to_string()),
    };

    let mut symbols_by_id: HashMap<SymbolId<Global>, &SymbolSnapshot<Global>> = HashMap::new();
    for symbol in &snapshot.symbols {
        symbols_by_id.insert(symbol.id.clone(), symbol);
    }

    let TargetReport {
        algorithm_version,
        formula_name: _,
        scope: _,
        thresholds,
        groups: report_groups,
        stats,
    } = report;
    let mut groups = Vec::with_capacity_in(4usize, Global);
    for group in report_groups {
        let total = group.entries.len() as u64;
        let category = match group.category {
            TargetCategory::HighInLowOut => WireCategory::HighInLowOut,
            TargetCategory::LowInHighOut => WireCategory::LowInHighOut,
            TargetCategory::HighInHighOut => WireCategory::HighInHighOut,
            TargetCategory::LowInLowOut => WireCategory::LowInLowOut,
            TargetCategory::ExternalSurface => WireCategory::ExternalSurface,
        };
        let start = usize::try_from(offset)
            .unwrap_or(usize::MAX)
            .min(group.entries.len());
        let take = usize::try_from(limit).unwrap_or(usize::MAX);
        let mut entries = Vec::new_in(Global);
        for entry in group.entries.into_iter().skip(start).take(take) {
            let Some(symbol) = symbols_by_id.get(&entry.symbol) else {
                continue;
            };
            let hit = SymbolHit {
                symbol: (*symbol).clone(),
                revision: revision_echo.clone(),
            };
            let mut profile_measures = Vec::with_capacity_in(entry.profile_measures.len(), Global);
            for measure in entry.profile_measures {
                profile_measures.push(profile_measure_to_wire_(measure));
            }
            entries.push(WireEntry {
                hit,
                fan_in: entry.fan_in,
                fan_out: entry.fan_out,
                fan_in_by_kind: kind_map_to_wire_(entry.fan_in_by_kind),
                fan_out_by_kind: kind_map_to_wire_(entry.fan_out_by_kind),
                instability: entry.instability,
                consensus_rank: entry.consensus_rank,
                category_support: entry.category_support,
                rank_median: entry.rank_median,
                profile_measures,
            });
        }
        groups.push(WireGroup {
            category,
            total,
            entries,
        });
    }
    let response = TargetsResponse {
        revision: revision_echo,
        algorithm_version,
        params: TargetParamsEcho {
            scope: match scope {
                TargetScope::Production => WireScope::Production,
                TargetScope::Test => WireScope::Test,
                TargetScope::All => WireScope::All,
            },
            formula: formula_echo,
            profiles: profiles_echo,
            weights: weights_echo,
            kinds: kinds_echo,
            thresholds: WireThresholds {
                fan_in_low: thresholds.fan_in_low,
                fan_in_high: thresholds.fan_in_high,
                fan_out_low: thresholds.fan_out_low,
                fan_out_high: thresholds.fan_out_high,
            },
            limit,
            offset,
        },
        groups,
        stats: WireStats {
            symbols: stats.symbols,
            candidates: stats.candidates,
            resolved_edges: stats.resolved_edges,
            external_edges: stats.external_edges,
        },
    };
    encode_response_(response)
}

/// 把分析 crate 的档位度量映射为线上类型。
fn profile_measure_to_wire_(measure: TargetProfileMeasure) -> WireProfileMeasure {
    WireProfileMeasure {
        profile: match measure.profile {
            TargetProfile::Default => WireProfile::Default,
            TargetProfile::Structural => WireProfile::Structural,
            TargetProfile::CallUsage => WireProfile::CallUsage,
            TargetProfile::Syntax => WireProfile::Syntax,
            TargetProfile::Perturbed => WireProfile::Perturbed,
        },
        category: measure.category.map(|category| match category {
            TargetCategory::HighInLowOut => WireCategory::HighInLowOut,
            TargetCategory::LowInHighOut => WireCategory::LowInHighOut,
            TargetCategory::HighInHighOut => WireCategory::HighInHighOut,
            TargetCategory::LowInLowOut => WireCategory::LowInLowOut,
            TargetCategory::ExternalSurface => WireCategory::ExternalSurface,
        }),
        rank: measure.rank,
        fan_in: measure.fan_in,
        fan_out: measure.fan_out,
    }
}

/// 把分析 crate 的关系种类键映射为线上字符串键。
fn kind_map_to_wire_(
    map: BTreeMap<RelationKind, f64, Global>,
) -> BTreeMap<AbsString<Global>, f64, Global> {
    let mut out = BTreeMap::new_in(Global);
    for (kind, value) in map {
        out.insert(AbsString::from_str_in(kind.name(), Global), value);
    }
    out
}

/// 把协议响应编码为 JSON HTTP 响应。
fn encode_response_<T: TrEncode>(response: T) -> Response {
    match cqb_http::wire::encode_json(&response) {
        Ok(body) => json_response(StatusCode::OK, body),
        Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    }
}
