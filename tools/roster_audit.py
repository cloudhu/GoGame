# -*- coding: utf-8 -*-
"""把三份名册（原著 108 / xlsx 明细 / 设计案 2.4 表）合成一份可落地的名册。

输出：.tmp/roster_108.md（对账结论用的 markdown 表）+ .tmp/roster_108.tsv（机读）
"""
import io
import re
import zipfile
from xml.etree import ElementTree as ET

NS = "{http://schemas.openxmlformats.org/spreadsheetml/2006/main}"
import os
# 仓库根目录 = 本文件的上一级（tools/ 的父目录）
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__))).replace("\\", "/") + "/"

# ── 原著 108（天罡 36 + 地煞 72），只写姓名与星号 ─────────────────
CANON = [
    ("宋江", "天魁星"), ("卢俊义", "天罡星"), ("吴用", "天机星"), ("公孙胜", "天闲星"),
    ("关胜", "天勇星"), ("林冲", "天雄星"), ("秦明", "天猛星"), ("呼延灼", "天威星"),
    ("花荣", "天英星"), ("柴进", "天贵星"), ("李应", "天富星"), ("朱仝", "天满星"),
    ("鲁智深", "天孤星"), ("武松", "天伤星"), ("董平", "天立星"), ("张清", "天捷星"),
    ("杨志", "天暗星"), ("徐宁", "天佑星"), ("索超", "天空星"), ("戴宗", "天速星"),
    ("刘唐", "天异星"), ("李逵", "天杀星"), ("史进", "天微星"), ("穆弘", "天究星"),
    ("雷横", "天退星"), ("李俊", "天寿星"), ("阮小二", "天剑星"), ("张横", "天平星"),
    ("阮小五", "天罪星"), ("张顺", "天损星"), ("阮小七", "天败星"), ("杨雄", "天牢星"),
    ("石秀", "天慧星"), ("解珍", "天暴星"), ("解宝", "天哭星"), ("燕青", "天巧星"),
    ("朱武", "地魁星"), ("黄信", "地煞星"), ("孙立", "地勇星"), ("宣赞", "地杰星"),
    ("郝思文", "地雄星"), ("韩滔", "地威星"), ("彭玘", "地英星"), ("单廷圭", "地奇星"),
    ("魏定国", "地猛星"), ("萧让", "地文星"), ("裴宣", "地正星"), ("欧鹏", "地阔星"),
    ("邓飞", "地阖星"), ("燕顺", "地强星"), ("杨林", "地暗星"), ("凌振", "地轴星"),
    ("蒋敬", "地会星"), ("吕方", "地佐星"), ("郭盛", "地佑星"), ("安道全", "地灵星"),
    ("皇甫端", "地兽星"), ("王英", "地微星"), ("扈三娘", "地慧星"), ("鲍旭", "地暴星"),
    ("樊瑞", "地然星"), ("孔明", "地猖星"), ("孔亮", "地狂星"), ("项充", "地飞星"),
    ("李衮", "地走星"), ("金大坚", "地巧星"), ("马麟", "地明星"), ("童威", "地进星"),
    ("童猛", "地退星"), ("孟康", "地满星"), ("侯健", "地遂星"), ("陈达", "地周星"),
    ("杨春", "地隐星"), ("郑天寿", "地异星"), ("陶宗旺", "地理星"), ("宋清", "地俊星"),
    ("乐和", "地乐星"), ("龚旺", "地捷星"), ("丁得孙", "地速星"), ("穆春", "地镇星"),
    ("曹正", "地稽星"), ("宋万", "地魔星"), ("杜迁", "地妖星"), ("薛永", "地幽星"),
    ("施恩", "地伏星"), ("李忠", "地僻星"), ("周通", "地空星"), ("汤隆", "地孤星"),
    ("杜兴", "地全星"), ("邹渊", "地角星"), ("邹润", "地短星"), ("朱贵", "地囚星"),
    ("朱富", "地藏星"), ("蔡福", "地平星"), ("蔡庆", "地损星"), ("李立", "地奴星"),
    ("李云", "地察星"), ("焦挺", "地恶星"), ("石勇", "地丑星"), ("孙新", "地数星"),
    ("顾大嫂", "地阴星"), ("张青", "地刑星"), ("孙二娘", "地壮星"), ("王定六", "地劣星"),
    ("郁保四", "地健星"), ("白胜", "地耗星"), ("时迁", "地贼星"), ("段景住", "地狗星"),
]


def load_sheet(path):
    z = zipfile.ZipFile(path)

    def col(ref):
        c = "".join(ch for ch in ref if ch.isalpha())
        n = 0
        for ch in c:
            n = n * 26 + ord(ch) - 64
        return n

    def load(p):
        root = ET.fromstring(z.read(p))
        d = {}
        for r in root.iter(NS + "row"):
            ri = int(r.get("r"))
            for c in r.findall(NS + "c"):
                isx = c.find(NS + "is")
                v = c.find(NS + "v")
                if isx is not None:
                    d[(ri, col(c.get("r")))] = "".join(x.text or "" for x in isx.iter(NS + "t"))
                elif v is not None:
                    d[(ri, col(c.get("r")))] = v.text
        return d

    return load("xl/worksheets/sheet1.xml")


def xlsx_rows():
    d = load_sheet(ROOT + "docs/水浒聚义_108将英雄牌表.xlsx")
    out = []
    for r in range(2, 400):
        if (r, 2) not in d:
            break
        out.append({k: d.get((r, i), "") for i, k in enumerate(
            ["no", "name", "elem", "rank", "star", "nick", "role", "note", "grp", "memo"], 1)})
    return out


def doc_rows():
    s = io.open(ROOT + "docs/水浒·聚义万象棋_游戏系统设计案.md", encoding="utf-8").read()
    sec = s.split("### 2.4 108 将名册")[1].split("### 2.5")[0]
    out = []
    elem = None
    for line in sec.splitlines():
        m = re.match(r"^#### ([金木水火土]) ·", line)
        if m:
            elem = m.group(1)
            continue
        m = re.match(r"^\|\s*(\d)\s*\|\s*([^|]+?)\s*\|\s*([^|]*?)\s*\|\s*([^|]*?)\s*\|\s*([^|]*?)\s*\|", line)
        if m and elem:
            out.append(dict(elem=elem, rank=m.group(1), name=m.group(2),
                            star=m.group(3), role=m.group(4), note=m.group(5)))
    return out


def base(name):
    return re.sub(r"（.*?）", "", name).strip()


xl = xlsx_rows()
doc = doc_rows()
xl_by = {r["name"]: r for r in xl}
# 设计案：同名取第一次出现的形态作为主形态
doc_by = {}
for r in doc:
    doc_by.setdefault(base(r["name"]), r)

# 补录：两边都没有的人，按原著定位给最低阶（工具人），来源标 "补录"
FILL = {
    "蔡福": ("金", "1", "刽子", "处决血量低于 15% 的目标；与蔡庆同场处决阈值 +5%"),
    "蔡庆": ("金", "1", "刽子", "与蔡福同场时，处决后回复 10% 生命"),
}

# ── 五行重派：只做 5 处，每处都能在设计案 2.4 自己的表里找到依据 ────────
# 一卡一五行（同名合成要求名字唯一），所以设计案里"同一人挂两行"的
# 10 处形态必须收敛成一处。取哪一行不看偏好，看设计案自己的第二形态表：
#   李衮（土）「投盾，眩晕并生成小块地形」  → 归土
#   郑天寿（火）「投火药包，击退并点燃」    → 归火
#   蔡福/蔡庆/杨雄：三人都是牢城营刽子手，星号带「牢」，归土（根基/法度）
# 这 5 步把 金24/木22/水24/火21/土17 收成 21/22/22/22/21。
MOVES = {
    "杨雄": ("土", "天牢星 + 两院押狱刽子手，归土"),
    "蔡福": ("土", "牢城营刽子手，归土"),
    "蔡庆": ("土", "牢城营刽子手，归土"),
    "李衮": ("土", "设计案土表自带「投盾生成地形」形态"),
    "郑天寿": ("火", "设计案火表自带「投火药包」形态"),
}

rows = []
for i, (name, star) in enumerate(CANON, 1):
    x = xl_by.get(name)
    d = doc_by.get(name)
    if x:
        elem, rank, src = x["elem"], x["rank"], "xlsx"
        nick, role, note = x["nick"], x["role"], x["note"]
        grp, memo = x["grp"], x["memo"]
        star_use = x["star"]
    elif d:
        elem, rank, src = d["elem"], d["rank"], "设计案"
        role = d["role"]
        nick = role.split("·")[0] if "·" in role else ""
        note = d["note"]
        grp, memo, star_use = "", "", d["star"]
    else:
        elem, rank, role, note = FILL[name]
        src, nick, grp, memo, star_use = "补录", "", "", "", star

    if name in MOVES:
        elem, why = MOVES[name]
        src = src + "+重派"
        note = note + "　〔五行重派：" + why + "〕"

    # 星号口径：以原著为准（xlsx 有"借"来的星号，会造成重复）
    row = dict(no=i, name=name, star=star, star_src=star_use, nick=nick, elem=elem,
               rank=int(rank), role=role, note=note, grp=grp, memo=memo, src=src)
    rows.append(row)

# ── 校验 ───────────────────────────────────────────────────
from collections import Counter
print("名册人数", len(rows))
print("五行", dict(Counter(r["elem"] for r in rows)))
print("品阶", dict(sorted(Counter(r["rank"] for r in rows).items())))
print("来源", dict(Counter(r["src"] for r in rows)))
print()
print("五行 × 品阶：")
for e in "金木水火土":
    c = Counter(r["rank"] for r in rows if r["elem"] == e)
    print(f"  {e}: " + "  ".join(f"{k}阶={c.get(k,0):>2}" for k in range(1, 6)) + f"  小计={sum(c.values())}")

# xlsx 里不属于 108 的
extra = [r for r in xl if r["name"] not in {c[0] for c in CANON}]
print()
print("xlsx 中不属于原著 108 的条目：", [(r["name"], r["memo"]) for r in extra])

# 星号冲突
conflict = [(r["name"], r["star"], r["star_src"]) for r in rows
            if r["star_src"] and "借" in r["star_src"]]
print()
print("xlsx 标了「借」的星号（原著星号与之不同）：", len(conflict))

# 品阶冲突（xlsx vs 设计案）
diff = []
for r in rows:
    x = xl_by.get(r["name"])
    d = doc_by.get(r["name"])
    if x and d and int(x["rank"]) != int(d["rank"]):
        diff.append((r["name"], x["rank"], d["rank"], x["elem"], d["elem"]))
print()
print("同名但品阶/五行打架的：", len(diff))
for t in diff:
    print("   ", t)

# ── 落盘 ───────────────────────────────────────────────────
os.makedirs(ROOT + ".tmp", exist_ok=True)
with io.open(ROOT + ".tmp/roster_108.tsv", "w", encoding="utf-8", newline="") as f:
    f.write("序号\t星号\t姓名\t绰号\t五行\t品阶\t定位\t来源\n")
    for r in rows:
        f.write(f'{r["no"]}\t{r["star"]}\t{r["name"]}\t{r["nick"]}\t{r["elem"]}\t{r["rank"]}\t{r["role"]}\t{r["src"]}\n')

with io.open(ROOT + "docs/水浒108_名册对账.md", "w", encoding="utf-8", newline="") as f:
    f.write("| 序 | 星号 | 姓名 | 绰号 | 五行 | 品阶 | 战场定位 | 来源 |\n")
    f.write("|---|---|---|---|---|---|---|---|\n")
    for r in rows:
        f.write(f'| {r["no"]} | {r["star"]} | **{r["name"]}** | {r["nick"] or "—"} | {r["elem"]} | {r["rank"]} | {r["role"] or "—"} | {r["src"]} |\n')
print()
print("写出 .tmp/roster_108.tsv / .tmp/roster_108.md")
