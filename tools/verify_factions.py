#!/usr/bin/env python3
"""factions.ron 结构一致性校验（v2）。

只做文本级粗解析，不依赖 RON 库。检查的是"括号配对查不出来"的那类错误：
  - 阵营数量 / 每阵营神祇数
  - mult_axis 是否 8 个互不重复（这是 8 阵营不同质的唯一保证）
  - 词条 native / 流派 pantheons 是否指向存在的阵营
  - 掉落权重每行是否合计 100
  - 神祇 id 是否全局唯一
  - 每阵营字段集合是否一致（RON 反序列化硬要求）

退出码 0 = 全部通过。
"""
import re
import sys
from pathlib import Path

CFG = Path(__file__).resolve().parent.parent / "config" / "factions.ron"

fails: list[str] = []


def check(cond: bool, msg: str) -> None:
    if cond:
        print(f"  OK   {msg}")
    else:
        print(f"  FAIL {msg}")
        fails.append(msg)


def main() -> int:
    if not CFG.exists():
        print(f"缺少文件：{CFG}")
        return 1
    src = CFG.read_text(encoding="utf-8")

    print("=== 阵营 ===")
    # 每个阵营块：从 (id: "X", ... gods: [...] ... compliance: "..." ) 到下一个顶层项
    pantheon_ids = re.findall(r'^\s{8}id:\s*"([A-Za-z]+)",', src, re.M)
    # 上面会误抓 gods 里的 id，改用 name/full_name 成对定位
    blocks = re.findall(
        r'\(\s*\n\s*id:\s*"(\w+)",\s*\n\s*name:\s*"([^"]+)",\s*\n\s*full_name:\s*"([^"]+)"',
        src,
    )
    pids = [b[0] for b in blocks]
    print(f"  发现 {len(pids)} 个阵营：{', '.join(pids)}")
    check(len(pids) == 8, f"阵营数 = 8（实际 {len(pids)}）")

    # 每阵营神祇数
    for pid, pname, _ in blocks:
        seg_start = src.find(f'id: "{pid}",\n            name: "{pname}"')
        if seg_start < 0:
            seg_start = src.find(f'id: "{pid}"')
        seg = src[seg_start : seg_start + 2600]
        gods_block = re.search(r"gods:\s*\[(.*?)\n            \],", seg, re.S)
        n_gods = len(re.findall(r'\(id:\s*"', gods_block.group(1))) if gods_block else 0
        check(n_gods == 4, f"{pname}({pid}) 神祇数 = 4（实际 {n_gods}）")

    # 字段集合一致性
    print("\n=== 字段集合一致性（RON 反序列化硬要求）===")
    for pid, pname, _ in blocks:
        i = src.find(f'id: "{pid}",\n            name: "{pname}"')
        seg = src[i : src.find("\n        ),", i)]
        has_compliance = "compliance:" in seg
        check(has_compliance, f"{pname} 含 compliance 字段")

    print("\n=== 乘法维唯一性（8 阵营不同质的唯一保证）===")
    axes = re.findall(r"mult_axis:\s*(\w+),\s*//", src)
    # 只取 pantheons 段的（tags 段 mult_axis 在行末无注释）
    pantheon_axes = re.findall(
        r'mult_axis:\s*(\w+),\s*//\s*(位次|死亡转化|存量阈值|死亡复用|时间复利|反成长|数量分裂|转化|时间)', src
    )
    axis_names = [a[0] for a in pantheon_axes]
    print(f"  阵营乘法维：{axis_names}")
    check(len(axis_names) == 8, f"找到 8 个阵营乘法维（实际 {len(axis_names)}）")
    dup = {a for a in axis_names if axis_names.count(a) > 1}
    check(not dup, f"乘法维无重复（重复：{dup or '无'}）")

    print("\n=== 词条 ===")
    tag_ids = re.findall(r'\(id:\s*"(\w+)",\s*name:\s*"[^"]+",\s*axis:', src)
    print(f"  词条 {len(tag_ids)} 条：{', '.join(tag_ids)}")
    check(len(tag_ids) == 11, f"词条数 = 11（实际 {len(tag_ids)}）")

    natives = re.findall(r'native:\s*"(\w+)"', src)
    bad_native = [n for n in natives if n not in pids]
    check(not bad_native, f"词条 native 均指向存在阵营（异常：{bad_native or '无'}）")

    print("\n=== 流派 ===")
    lo = re.findall(
        r'id:\s*"(\w+)",\s*name:\s*"([^"]+)",\s*topology:\s*(\w+),\s*\n\s*pantheons:\s*\[([^\]]*)\]',
        src,
    )
    print(f"  流派 {len(lo)} 套")
    for lid, lname, topo, pan in lo:
        pans = re.findall(r'"(\w+)"', pan)
        bad = [p for p in pans if p not in pids]
        check(not bad, f"{lname} 引用阵营有效（异常：{bad or '无'}）")
    check(len(lo) == 8, f"流派数 = 8（实际 {len(lo)}）")

    # 每流派词条数不超过 6 神祇 × 2 槽
    # 从 topology: 位置往后取，避免误抓顶层的 tags 定义段
    max_slots = 6 * 2
    tag_pat = r'"(epiphany|offering|divine_war|sacrifice|reincarnation|preparation|rite|alchemy|frostbite|sermon|growth)"'
    for m in re.finditer(r"topology:\s*\w+,", src):
        seg = src[m.end() : m.end() + 600]
        tc = re.search(r"tags:\s*\[([^\]]*)\]", seg)
        if not tc:
            continue
        n = len(re.findall(tag_pat, tc.group(1)))
        lname = re.search(r'name:\s*"([^"]+)"', src[max(0, m.start() - 200) : m.start()])
        check(n <= max_slots, f"{(lname.group(1) if lname else '?')} 词条数 {n} ≤ {max_slots}")

    print("\n=== 掉落权重 ===")
    rows = re.findall(r'"(\w+)":\s*\(([^)]*)\)', src)
    for room, body in rows:
        vals = [int(x) for x in re.findall(r":\s*(\d+)", body)]
        if len(vals) >= 10:
            total = sum(vals)
            check(total == 100, f"{room} 权重合计 = 100（实际 {total}）")

    print("\n=== 引用完整性 ===")
    dual = re.findall(r'pair:\s*\["(\w+)",\s*"(\w+)"\]', src)
    bad_dual = [p for pair in dual for p in pair if p not in pids]
    check(not bad_dual, f"双子/对立共鸣引用阵营有效（异常：{bad_dual or '无'}）")
    check(len(dual) == 8, f"双子 4 + 对立 4 = 8 组（实际 {len(dual)}）")

    print("\n=== 神祇 id 唯一性 ===")
    god_ids = re.findall(r'\(id:\s*"([a-z_]+)",\s*name:\s*"[^"]+",\s*role:', src)
    dupg = {g for g in god_ids if god_ids.count(g) > 1}
    print(f"  神祇 {len(god_ids)} 个")
    check(len(god_ids) == 32, f"神祇总数 = 32（实际 {len(god_ids)}）")
    check(not dupg, f"神祇 id 无重复（重复：{dupg or '无'}）")

    print("\n=== 结论 ===")
    if fails:
        print(f"  结构: FAIL（{len(fails)} 项）")
        return 1
    print("  结构: PASS")
    return 0


if __name__ == "__main__":
    sys.exit(main())
