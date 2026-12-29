#!/usr/bin/env python3
"""比较两份 cqb_svr `/targets` 原始响应 JSON 的目标列表差异。

用法：
    python3 docs/compare_targets.py A.json B.json [--top-k 20]

A/B 应为 `POST /targets` 的原始响应（包含 groups）；只依赖 Python 标准库。
"""

import argparse
import json
import math

CATEGORY_ORDER = [
    "high_in_low_out",
    "low_in_high_out",
    "high_in_high_out",
    "low_in_low_out",
    "external_surface",
]


def load_report(path):
    with open(path, encoding="utf-8") as handle:
        data = json.load(handle)
    if "error" in data:
        raise SystemExit(f"{path}: 报告是错误响应：{data['error']}")
    if "groups" not in data:
        raise SystemExit(
            f"{path}: 需要 /targets 原始响应（包含 groups），不能是精简目标文件"
        )
    return data


def symbol_key(entry):
    symbol = entry["hit"]["symbol"]
    return (
        symbol["id"]["file"],
        symbol["id"]["kind"],
        tuple(symbol["id"]["path"]),
    )


def category_lists(report):
    lists = {}
    for group in report["groups"]:
        lists[group["category"]] = [symbol_key(entry) for entry in group["entries"]]
    return lists


def category_rank(report, category):
    for group in report["groups"]:
        if group["category"] == category:
            return {
                symbol_key(entry): index
                for index, entry in enumerate(group["entries"], 1)
            }
    return {}


def jaccard(left, right):
    union = left | right
    if not union:
        return 1.0
    return len(left & right) / len(union)


def size_label(value):
    if value >= 0.8:
        return "小"
    if value >= 0.5:
        return "中"
    return "大"


def average_ranks(values):
    order = sorted(range(len(values)), key=lambda index: values[index])
    ranks = [0.0] * len(values)
    index = 0
    while index < len(order):
        end = index
        while end + 1 < len(order) and values[order[end + 1]] == values[order[index]]:
            end += 1
        rank = (index + end) / 2.0 + 1.0
        for position in range(index, end + 1):
            ranks[order[position]] = rank
        index = end + 1
    return ranks


def spearman(left, right):
    if len(left) < 3:
        return None
    left_rank = average_ranks(left)
    right_rank = average_ranks(right)
    left_mean = sum(left_rank) / len(left_rank)
    right_mean = sum(right_rank) / len(right_rank)
    numerator = sum(
        (a - left_mean) * (b - right_mean)
        for a, b in zip(left_rank, right_rank)
    )
    denominator = math.sqrt(
        sum((a - left_mean) ** 2 for a in left_rank)
        * sum((b - right_mean) ** 2 for b in right_rank)
    )
    if denominator == 0:
        return 1.0
    return numerator / denominator


def compare(path_a, path_b, top_k):
    report_a = load_report(path_a)
    report_b = load_report(path_b)
    lists_a = category_lists(report_a)
    lists_b = category_lists(report_b)
    categories = [
        category
        for category in CATEGORY_ORDER
        if category in lists_a or category in lists_b
    ]
    for category in lists_a:
        if category not in categories:
            categories.append(category)
    for category in lists_b:
        if category not in categories:
            categories.append(category)

    print(f"A: {path_a}")
    print(f"B: {path_b}")
    print(
        "判定约定：Jaccard ≥0.8 小，0.5–0.8 中，<0.5 大；Top-K 同理；"
        "Spearman ≥0.8 表示名次一致性好。"
    )

    all_a = {key for values in lists_a.values() for key in values}
    all_b = {key for values in lists_b.values() for key in values}
    overall = jaccard(all_a, all_b)
    print(
        f"\n整体集合：|A|={len(all_a)} |B|={len(all_b)} "
        f"交集={len(all_a & all_b)} Jaccard={overall:.3f}（{size_label(overall)}）"
    )

    print(
        f"\n{'类别':<20} {'A':>5} {'B':>5} {'交集':>5} "
        f"{'Jaccard':>8} {'判定':<4} {'TopK':>6} {'Spearman':>9}"
    )
    print("-" * 78)
    top_values = []
    for category in categories:
        values_a = lists_a.get(category, [])
        values_b = lists_b.get(category, [])
        set_a = set(values_a)
        set_b = set(values_b)
        if not set_a and not set_b:
            overlap = 1.0
            label = "空"
        elif not set_a or not set_b:
            overlap = 0.0
            label = "仅B" if not set_a else "仅A"
        else:
            overlap = jaccard(set_a, set_b)
            label = size_label(overlap)
        top_a = set(values_a[:top_k])
        top_b = set(values_b[:top_k])
        if top_a and top_b:
            top_overlap = len(top_a & top_b) / max(len(top_a), len(top_b))
            top_values.append(top_overlap)
            top_text = f"{top_overlap:>6.3f}"
        else:
            top_text = "     -"
        ranks_a = category_rank(report_a, category)
        ranks_b = category_rank(report_b, category)
        common = [key for key in ranks_a if key in ranks_b]
        correlation = None
        if len(common) >= 3:
            correlation = spearman(
                [ranks_a[key] for key in common],
                [ranks_b[key] for key in common],
            )
        correlation_text = "-" if correlation is None else f"{correlation:.3f}"
        print(
            f"{category:<20} {len(values_a):>5} {len(values_b):>5} "
            f"{len(set_a & set_b):>5} {overlap:>8.3f} "
            f"{label:<4} {top_text} {correlation_text:>9}"
        )
    if top_values:
        print(
            f"\n各类别 Top-{top_k} 平均重合："
            f"{sum(top_values) / len(top_values):.3f}"
        )

    ranks_a = {}
    ranks_b = {}
    for category in categories:
        for key, rank in category_rank(report_a, category).items():
            ranks_a[key] = (category, rank)
        for key, rank in category_rank(report_b, category).items():
            ranks_b[key] = (category, rank)
    common = set(ranks_a) & set(ranks_b)
    if common:
        migrated = sum(
            1 for key in common if ranks_a[key][0] != ranks_b[key][0]
        )
        print(
            f"共同符号 {len(common)} 个，其中类别变化 {migrated} 个 "
            f"({migrated / len(common):.1%})"
        )


def main():
    parser = argparse.ArgumentParser(
        description="比较两份 /targets 原始报告的目标列表差异"
    )
    parser.add_argument("a", help="旧报告 JSON 路径")
    parser.add_argument("b", help="新报告 JSON 路径")
    parser.add_argument(
        "--top-k",
        type=int,
        default=20,
        help="计算 Top-K 重合率（默认 20）",
    )
    args = parser.parse_args()
    compare(args.a, args.b, args.top_k)


if __name__ == "__main__":
    main()
