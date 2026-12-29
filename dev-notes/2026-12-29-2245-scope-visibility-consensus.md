# 目标分析配置子集、可见性边界与多档位共识（Issue #16）

## Issue 索引

- **#16**：目标分析增强：production/test 配置作用域、可见性边界与多档位共识排名
  - 状态：实现完成（2026-12-29；API/语义与验证证据见 issue 正文及评论）
  - 链接：https://github.com/ljsnogard/cqb-rs/issues/16
  - 关联文档：`2026-12-29-2200-high-value-targets.md`（#15）

## 实现摘要

- **cfg 条件与作用域**
  - `SymbolSnapshot` 增加可选 `cfg: Option<CfgCondition<A>>`；`CfgCondition` 保存继承后的 `#[cfg(...)]` 条件文本列表与 `test_entry`（`#[test]`、`#[compio::test]` 等），协议保留通用 cfg 条件维度。
  - `rs_scan` 在 `walk_item_`/trait 项/impl 项上继承 `#[cfg]` 与测试属性；条件进入内容指纹；`#[cfg(test)]` 子模块下的符号继承 `test` 条件；`#[test]` 标为测试入口。
  - `cidb` 新增 `symbol_cfg` 表（`CREATE TABLE IF NOT EXISTS`，旧库无记录视为无条件），快照写入/删除/增量克隆/回读均携带 cfg；不修改既有 `symbols` 列。
- **作用域**
  - `TargetScope`: `production`（默认，排除 test-only 符号与测试发起的边）、`test`（候选为 test-only 符号，生产符号作为依赖目标）、`all`（旧全量口径）。
  - test 作用域中测试入口（`test_entry`）按“内部扇入来自测试框架、不可观测”处理，归入 `external_surface`。
- **可见性边界**
  - `AnalysisSymbol`/报告条目补回精确 `Visibility` 与 `test_entry`；production/all 下 `Visibility::Public` 且内部扇入不足以判高的符号进入 `external_surface`，不进入低扇入类别；内部扇入 ≥ `fan_in_high` 的 public 符号仍可进入正常 High 类别。
  - 当前未建模 crate 类型（lib/bin）与父模块有效可见性，`pub` 采取保守外部边界策略。
- **多档位共识与比值**
  - 内置档位：`default`（请求 weights 覆盖后的基础权重）、`structural`、`call_usage`、`syntax`、`perturbed`（对基础权重作确定性因子扰动）；主档位为 `profiles[0]`。
  - 每档位输出 `category`/`rank`/`fan_in`/`fan_out`；条目输出 `category_support`（与主档位分类一致比例）、`rank_median`（同分类档位排名中位数）与 `consensus_rank`（支持率降序、中位名次升序重排）。
  - 平滑扇出比值 `instability = (fan_out + 0.5) / (fan_in + fan_out + 1.0)` 作为解释字段与 tie-breaker。
  - `algorithm_version` 升级为 `cqb-rs-analyze/targets/2`。
- **协议与接口**
  - `cqb_core`: `TargetScope`/`TargetProfile`/`TargetProfileMeasure`；`TargetsRequest.scope/profiles`；`TargetsResponse.params.scope/profiles`；`TargetCategory::ExternalSurface`；条目增加 `instability`/`consensus_rank`/`category_support`/`rank_median`/`profile_measures`。
  - `cqb_svr`: 默认 `scope=production`、`profiles=["default"]`；解析/校验 scope、profiles（空列表与未知值 400）；第五组 `external_surface`；按主档位分页并回显实际参数。

## 验证记录（2026-12-29）

- `cargo test --workspace`：全部通过（`cqb_rs_analyze` 10 个单元测试；`rs_scan` 新增 cfg 继承测试；`cidb` cfg 持久化测试；`cqb_svr` 7 个 curl/UDS 集成测试，含 `targets_scopes_and_profiles_over_uds_`）。
- `cargo clippy --workspace --all-targets`：通过（仅既有 workspace manifest license 警告）。
- `python3 ../format_use_imports.py --check .`：通过（153 个文件）。
- 现有项目重新索引到版本 21（2100 符号、33419 关系）后实测：
  - production：活动符号 1878、候选 1395、resolved_edges 9241、external_edges 2443；分组 total 128/180/67/150，external_surface 117。
  - test：候选 174；分组 total 12/0/9/1，external_surface 140（测试入口与边界）。
  - production + `["default","structural","call_usage"]`：`profile_measures` 每项 3 个档位、`category_support`/`rank_median`/`consensus_rank`/`instability` 均正常返回。

## 备注

- cfg 求值只对 `test` 原子作已知取值，feature/target 等未知原子按“保留/乐观”处理；协议已保存通用条件文本，后续可扩展配置选择器而不改图模型。
- 测试入口与 public 边界共享 `external_surface` 分组；若后续要区分边界原因，可增加 `boundary_reason` 字段。
- 公共 `pub` 的有效可见性（父模块/二进制 crate）仍待进一步精确。
