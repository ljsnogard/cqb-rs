# 用 `/targets` 分析、比较多个 profile 的使用指南

这份文档只讲“怎么用”：

1. 怎么拿到一份高价值目标报告；
2. 怎么用多个 profile 分别跑、再跑一份合并结果；
3. 怎么比较两次报告，并判断“目标列表变化大不大”；
4. 怎么读结果、得出下一步结论。

配套小脚本在 `docs/compare_targets.py`，只用 Python 标准库。

> 文中的示例报告保存在
> `dev-notes/targets-analysis/`：
> `2026-12-29-v20-baseline.json`（旧版基线）、
> `2026-12-29-v21-production-profile-targets.json`（当前精简目标清单）、
> `2026-12-29-comparison.md`（这次实际对比的完整记录）。

---

## 1. 先准备服务和索引

在仓库根目录执行：

```bash
cargo build --workspace
```

启动服务有两种方式：

```bash
# 方式 A：启动时让 rs_scan 重新扫描当前源码（适合刚改完代码）
./target/debug/cqb_svr

# 方式 B：数据库里已有当前版本的索引，只启动服务
./target/debug/cqb_svr --no-initial-scan
```

确认服务已经准备好：

```bash
curl --unix-socket .cqb/cqb_svr.http.uds -sS http://localhost/health
```

后面所有请求都走这个 socket：

```text
.cqb/cqb_svr.http.uds
```

请求体是 JSON。**没有用到的可选字段直接不写，不要写 `null`**。

---

## 2. 先保存一份基线报告

在开始改权重或改代码之前，先把当前结果保存下来。

```bash
mkdir -p reports

curl --unix-socket .cqb/cqb_svr.http.uds -sS \
  -X POST http://localhost/targets \
  -H 'Content-Type: application/json' \
  -d '{"scope":"production","profiles":["default"],"limit":1000,"offset":0}' \
  -o reports/baseline.json
```

几个字段的含义：

- `scope`：默认是 `production`，只看非测试代码。`test` 是测试代码自己的视图。
  如果基线报告是旧版本生成的（当时没有 `scope`、测试和生产混在一起），
  为了和旧报告对比，当前的对照请求可以使用 `"scope":"all"`；
  但要注意新旧口径仍有 `external_surface` 等差异。
- `profiles`：使用哪些权重档位。本次先只跑 `["default"]`，所以它就是默认档位。
- `limit`：每个分组最多返回多少条，默认 100，上限 1000。
- `offset`：每个分组跳过多少条。每次结果里的 `total` 是分页前的总数；
  如果 `total` 大于 `limit`，需要再请求后续页。

每份报告里都有：

```text
params.scope       本次作用域
params.profiles    本次使用的档位
stats               符号/候选/关系数量
groups              各分组目标列表
```

---

## 3. 用多个 profile 分别跑一份

profile 可以理解为“换一套关系权重来看同一份代码”：

| profile | 简单理解 |
| --- | --- |
| `default` | 默认权重 |
| `structural` | 更看重类型包含、签名依赖、类型依赖 |
| `call_usage` | 更看重调用、使用关系 |
| `syntax` | 更看重语法包含、impl、依赖 |
| `perturbed` | 对默认权重做轻微扰动，用来看结果稳不稳 |

分别跑每个 profile：

```bash
for p in default structural call_usage syntax perturbed; do
  curl --unix-socket .cqb/cqb_svr.http.uds -sS \
    -X POST http://localhost/targets \
    -H 'Content-Type: application/json' \
    -d "{\"scope\":\"production\",\"profiles\":[\"$p\"],\"limit\":1000,\"offset\":0}" \
    -o "reports/current-$p.json"
done
```

再跑一份“合并分析”的报告：

```bash
curl --unix-socket .cqb/cqb_svr.http.uds -sS \
  -X POST http://localhost/targets \
  -H 'Content-Type: application/json' \
  -d '{"scope":"production","profiles":["default","structural","call_usage","syntax","perturbed"],"limit":1000,"offset":0}' \
  -o reports/consensus.json
```

合并报告里，**第一个 profile 是主档位**，分组和显示的 `fan_in`/`fan_out` 都来自它；
其余 profile 只提供“换个权重后它还是不是这个分类、名次怎么变”的证据。

---

## 4. 一份报告怎么读

每个目标在 `groups[*].entries` 里，主要看这些字段：

- `hit.symbol.full_path`：符号的全路径，日常对比时最常用；
- `fan_in` / `fan_out`：扇入（被多少符号依赖）和扇出（依赖多少符号）；
- `external_surface` 分组：public API 或测试入口这类“外部调用方看不到全貌”的符号，
  **不要把它当成低价值/死代码列表**；
- `profile_measures`：合并报告里，每个 profile 给出的分类和名次；
- `category_support`：多个 profile 下仍保持同一分类的比例，1 表示全部一致；
- `rank_median`：同分类内名次的中位数；
- `consensus_rank`：组内按支持率、名次中位数重排后的名次；
- `instability`：0 附近更偏“基础/稳定”，1 附近更偏“依赖很多”的编排者，
  0.5 左右表示扇入扇出接近，只作为辅助参考。

看合并报告的前几名可以这样写：

```bash
python3 - <<'PY'
import json

data = json.load(open("reports/consensus.json", encoding="utf-8"))
for group in data["groups"]:
    print(group["category"], "total =", group["total"])
    for entry in group["entries"][:5]:
        symbol = entry["hit"]["symbol"]["full_path"]
        print(
            " ",
            symbol,
            "support =", entry["category_support"],
            "median_rank =", entry["rank_median"],
            "consensus_rank =", entry["consensus_rank"],
        )
PY
```

读结果时建议这样判断：

1. **高扇入 + 低扇出**：更像基础类型/基础工具，适合作为建模起点。
2. **低扇入 + 高扇出**：更像入口、编排器或工作流，适合作为业务入口候选。
3. **双高**：通常是枢纽；`category_support` 低说明它很依赖权重选择，
   不要只看某一个 profile 的名次就下结论。
4. **双低**：可能是死代码/孤立 helper，但也可能是测试、宏或调用关系没解析到的误报。
   `category_support` 高只能说明“换权重后分类稳定”，不代表“一定无用”，
   仍要打开源码或用搜索确认。
5. **external_surface**：单独看待，不要把 public API 直接划入清理名单。

---

## 5. 比较两次报告：Jaccard 怎么用

用配套脚本比较两份原始 `/targets` 报告：

```bash
python3 docs/compare_targets.py \
  reports/baseline.json \
  reports/current-default.json \
  --top-k 20
```

如果五个 profile 都要和基线比较：

```bash
for p in default structural call_usage syntax perturbed; do
  python3 docs/compare_targets.py \
    reports/baseline.json \
    "reports/current-$p.json" \
    --top-k 20 > "reports/compare-$p.txt"
done
```

不同 profile 之间也可以两两比较：

```bash
python3 docs/compare_targets.py \
  reports/current-default.json \
  reports/current-structural.json
```

脚本输出每一类别的：

| 输出列 | 含义 |
| --- | --- |
| `A` / `B` | 两份报告在该类别里的条目数 |
| `交集` | 两份报告都出现的符号数 |
| `Jaccard` | `交集 / 并集`，1 表示名单相同，0 表示完全没有交集 |
| `判定` | 按约定标为“小/中/大” |
| `TopK` | 两份报告该类别前 K 名的重合比例 |
| `Spearman` | 同名次相关的程度，越接近 1 名次顺序越一致 |

脚本采用的判定约定（只是经验约定）：

- Jaccard ≥ 0.8：小；0.5–0.8：中；< 0.5：大；
- Top-K 同理；
- Spearman ≥ 0.8：名次一致性较好。

### 一个实际的输出示例

用旧版 v20 基线对比当前 production 默认档位：

```text
整体集合：|A|=677 |B|=642 交集=511 Jaccard=0.632（中）

类别                       A     B    交集  Jaccard 判定     TopK  Spearman
------------------------------------------------------------------------------
high_in_low_out        149   128   109    0.649 中     0.850     0.965
low_in_high_out        207   180   167    0.759 中     0.900     0.997
high_in_high_out        75    67    55    0.632 中     0.950     0.986
low_in_low_out         246   150   126    0.467 大     0.750     0.927
external_surface         0   117     0    0.000 仅B        -         -
```

这段结果可以这样解释：

- **看整体**：Jaccard 0.632，属于中等变化。
- **看双低**：Jaccard 0.467，属于大变化；但双低本身也是误报和清理候选混杂的类别，
  不能只看这个数字就直接删代码。
- **看头部**：Top-20 平均 0.863，名次相关 0.927 以上，说明高价值目标的头部很稳定。
- **看类别变化**：共同符号里有 54 个（10.6%）换了类别；原因需要结合版本、scope、
  `external_surface` 来分析，不一定是权重导致的。

### 多 profile 的一句话结论

五个 profile 分别跑完后，观察两件事：

1. 同一个目标在 `profile_measures` 里是否反复出现在同一分类；
2. `category_support` 是否接近 1。

例如这次结果中：

- 双高目标只有 13% 在五个档位保持同一分类，说明它们对权重最敏感；
- 双低目标 96%+ 保持同一分类，说明它们对权重不敏感；
- 因此“高价值”应优先选择多档位一致的目标，权重敏感的候选再看具体依赖证据。

---

## 6. 不想跑脚本时的手工比对

先手动导出某一类的符号列表：

```bash
python3 - <<'PY'
import json

def paths(file, category):
    data = json.load(open(file, encoding="utf-8"))
    for group in data["groups"]:
        if group["category"] == category:
            return {entry["hit"]["symbol"]["full_path"] for entry in group["entries"]}
    return set()

a = paths("reports/baseline.json", "high_in_low_out")
b = paths("reports/current-default.json", "high_in_low_out")
print("A:", len(a), "B:", len(b))
print("交集:", len(a & b))
print("并集:", len(a | b))
print("Jaccard:", len(a & b) / len(a | b) if a | b else 1.0)
print("只在 A:", sorted(a - b)[:10])
print("只在 B:", sorted(b - a)[:10])
PY
```

也可以把两组 `full_path` 复制到表格里，用 `COUNTIF`/`VLOOKUP` 标出“两边都有”、
“只在旧版”、“只在新版”，再用“交集条数 / 并集条数”粗算重叠比例。
**不要用两个类别条目数的差值来判断变化**，因为条目总数本身也会变化。

---

## 7. 常见坑

1. **比较前先对齐条件**：索引版本、`scope`、`profiles`、阈值、候选种类是否一致。
   不一致时差异可能来自这些条件，而不是代码或权重。
2. **旧报告和当前默认报告不要直接等价比较**：旧报告可能没有 `scope`、
   `external_surface`，测试代码和生产代码混在一起；可先用当前 `scope=all` 做对照，
   再单独看 `external_surface` 的迁移。
3. **`limit` 上限是 1000**：如果某类 `total` 超过 1000，需要翻页后再合并，
   否则只比较了前 1000 条。
4. **Jaccard 只说明“名单重合”，不说明“目标更好”**：高 Jaccard 只是“换条件后结果稳定”，
   不是价值判断；最终仍需结合源码和依赖证据。
5. **低/低和 external_surface 都可能有误报**：宏里的调用、关联函数调用、
   trait impl、测试入口都可能影响扇入；脚本不能代替源码核验。

---

## 8. 这套流程要不要做成 cqb_svr 的功能？

我的建议是**有条件地做，不必把整份教程都塞进服务**：

- **已经具备的**：一次 `/targets` 请求可以带多个 `profiles`，响应里已经有
  `profile_measures`、`category_support`、`rank_median`、`consensus_rank`，
  所以“多个 profile 之间比较”已经可以在服务端一次完成。
- **还值得做的**：把 `compare_targets.py` 里的“集合重叠 / Top-K / 名次相关 / 类别迁移”
  计算抽成 `cqb_rs_analyze` 的纯函数，必要时再加一个小的 CLI 或
  `POST /targets/compare`：
  - 支持比较同一个当前算法、同一 `scope/profiles` 下的两个版本；
  - 响应直接给出每类 Jaccard、Top-K 重合、名次相关、新增/删除/类别迁移；
  - 服务端要校验两边的算法版本、scope、profile、阈值一致，否则拒绝或明确标记不可比。
- **不建议让服务端直接接收任意旧报告文件做比较**：旧报告可能来自不同算法版本、
  不同 scope 或旧索引协议；这种跨版本对比仍适合用本地脚本，并在报告里注明差异原因。

如果后续 Agent 或 CI 需要经常问“这次改动后，高价值目标有没有变？”，做版本间的
`POST /targets/compare` 很有价值；如果只是偶尔人工对比，保留当前脚本 + 文档就足够。
