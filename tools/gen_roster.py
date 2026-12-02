#!/usr/bin/env python3
"""名册生成器：docs/水浒108_名册对账.md → config/factions.ron 的 gods 段。

# 为什么要有这个脚本

108 尊 × 6 个字段不是"多打几行字"，是**六条互相牵制的约束**：

1. 每行 6 原型各至少 2 尊（一行之内能换原型，否则"看关卡配阵容"在同
   一行内没有意义）；
2. 全局 (原型, 战技) 的 30 种组合必须**全覆盖**（S2 验收①：可区分组合数 ≥30）；
3. 每行必须同时有 1 阶与 5 阶（否则该行在开局或终局缺牌）；
4. 一阶总占比 ≤28%（G2）；
5. 土系 5 阶 ≥2 尊（G1）；
6. 每行恰好一个 Core（`start_deck` 按角色位查人，两个 Core 就成了抽签）。

手改 RON 满足不了这六条——改一个阶位就会让另一条越界，而越界不会报错，
只会让某一档羁绊悄悄凑不出来。所以名册由脚本生成、由 `check_factions` 复核：
**脚本负责"能凑出"，加载器负责"确实凑出了"**。

# 数据源

- 行 / 阶位 / 绰号 / 战场定位：`docs/水浒108_名册对账.md`（S0 合成，明细为准）
- 定位 → 原型：本文件 `PROTO` 表，逐人写死（不是关键词分类）
- 战技：`ART_ORDER` 内**贪心取当前用得最少的一门**，保证 30 组合全覆盖且每组 3-4 张

# 为什么"定位 → 原型"是逐人写死而不是规则推导

90 个定位是诗化标签（"卖刀""拔柳""识途"），没有词法规律可循。
硬写一条"含刀→战士"的分类器只会得到一堆看着有道理、经不起追问的映射，
而它的错法很隐蔽：某行 Tank 不足 → 那一行凑不出防御位 → 但配置照样加载。
逐人写死至少**每次改动都是一次显式判断**，评审时能逐条问"为什么"。

# 用法

    python tools/gen_roster.py            # 覆盖 config/factions.ron
    python tools/gen_roster.py --check    # 只打印分布，不写文件
"""

from __future__ import annotations

import collections
import re
import sys

MD = "docs/水浒108_名册对账.md"
RON = "config/factions.ron"

# ── 重派：行 ────────────────────────────────────────────────────────
# 名册是 S0 按 xlsx 明细合成的，但有三处必须按设计案改，理由逐条写在这里
# （G1 = 土系 5 阶 ≥2 尊，G2 = 一阶占比 ≤28%）。
ROW = {
    # 连环马是阵地战，土行的「壁」正是阵地。名册按 xlsx 记在金（双鞭=兵戈），
    # 但金行已有 3 尊 5 阶，土行一尊都没有——G1 缺口的直接成因。
    "呼延灼": "土",
    # 连弩属兵戈器械（「械」），与土行的「壁」不同质；换回金行补平人数。
    "韩滔": "金",
    # S1 曾把孟康从土挪到木，只为给 30 张白盒的木行补一个坦克位。
    # 108 规模下木行原型已够，这处临时改派没有理由再留着——回名册原值。
    "孟康": "土",
}

# ── 重派：阶位 ──────────────────────────────────────────────────────
RANK = {
    # G1：土行原本 0 尊 5 阶。火牛阵是阵法/阵地，升 5 阶最经得起追问
    # （另两位 4 阶：宣赞刀法、单廷圭决堤，都更像"术"而不是"阵地"）。
    "魏定国": 5,
    # G2：一阶 34/108 = 31.5%，超 28% 上限 4 人。登州叔侄与蔡家兄弟
    # 在原著的戏份与战力都够 2 阶，比"把某人的 1 阶改成 2 阶"更有依据。
    "邹渊": 2,
    "邹润": 2,
    "蔡福": 2,
    "蔡庆": 2,
}

# ── 定位 → 原型（逐人） ─────────────────────────────────────────────
# W=Warrior 战士  M=Mage 法师  R=Ranger 游侠  T=Tank 坦克
# A=Assassin 刺客  S=Support 辅助
PROTO = {
    # 金 · 兵戈法度（爆发/处决/秩序）
    "关胜": "W", "卢俊义": "W", "林冲": "W", "董平": "W", "杨志": "W",
    "索超": "W", "史进": "W", "雷横": "T", "石秀": "W",
    "秦明": "M",
    "张清": "M", "花荣": "R", "解珍": "R", "解宝": "R", "韩滔": "R",
    "朱仝": "S",
    "鲁智深": "T", "徐宁": "T",
    "武松": "A", "刘唐": "A", "燕青": "S", "杨雄": "W",
    # 木 · 生发山林（生长/召唤/回复）
    "吴用": "S", "柴进": "S", "安道全": "S", "皇甫端": "S",
    "金大坚": "W", "侯健": "T", "宋清": "S", "乐和": "M",
    "公孙胜": "M", "萧让": "M", "朱武": "M", "凌振": "M", "蒋敬": "M",
    "杨林": "R", "郑天寿": "A", "杜兴": "A", "张青": "A", "朱富": "A",
    "裴宣": "W", "曹正": "W",
    "马麟": "R",
    "李应": "T", "汤隆": "T",
    # 水 · 谋略流动（控制/复制/诡变）
    "宋江": "S",
    "戴宗": "M", "张顺": "A", "童威": "A", "王英": "A",
    "欧鹏": "A",
    "李俊": "S",
    "时迁": "A", "白胜": "A", "段景住": "A",
    "穆弘": "W", "张横": "W", "阮小五": "W", "阮小七": "W",
    "穆春": "T",
    "童猛": "M",
    "项充": "R", "李衮": "R",
    "阮小二": "T",
    "扈三娘": "R", "吕方": "W", "郭盛": "W",
    "施恩": "S", "杜迁": "T",
    # 火 · 烈性反抗（燃烧/献祭/群体）
    "李逵": "W",
    "樊瑞": "M", "孔明": "M", "孔亮": "M",
    "邓飞": "T", "宋万": "T", "李立": "T",
    "燕顺": "S",
    "石勇": "A", "陈达": "A", "焦挺": "A", "孙二娘": "A", "杨春": "A",
    "龚旺": "R", "丁得孙": "R",
    "鲍旭": "W", "薛永": "W", "李忠": "W", "周通": "W",
    "顾大嫂": "W", "孙新": "T",
    # 土 · 厚德根基（守护/防御/阵地）
    "呼延灼": "T", "孟康": "T", "郝思文": "T", "陶宗旺": "T",
    "李云": "T",
    "单廷圭": "M",
    "郁保四": "S",
    "邹润": "W", "邹渊": "A",
    "黄信": "W", "孙立": "W", "宣赞": "W", "彭玘": "W",
    "魏定国": "T",
    "蔡福": "A", "蔡庆": "A",
    "王定六": "A",
    "朱贵": "S",
}

# 30 尊白盒（S1）的 Note 是逐条设计的，生成时不覆盖
# S1 白盒那 30 条的 note 是逐条设计的（"每三击横扫一整列"这类），
# 生成器不能覆盖——它们是设计资产，不是从 (原型, 战技) 推得出来的。
OLD_NOTE = {
    "关胜": "大刀·破阵：每三击横扫一整列",
    "凌振": "轰天雷·炮术：每 6 秒轰击最密集区域",
    "单廷圭": "圣水将军·决堤：引流成河，化为地形控制",
    "吴用": "智多星·运筹：每回合额外抽 1 张效果牌",
    "呼延灼": "双鞭·连环：开场召唤 3 匹连环马，各继承 30% 属性",
    "孟康": "玉幡竿·造船：生成舟形地形，其上免控",
    "宋江": "呼保义·聚义：全梁山羁绊需求 -1",
    "张横": "船火儿·摆渡：把一名友军瞬间送到敌方后排",
    "张清": "没羽箭·飞石：投石眩晕，附带 1 层械印",
    "曹正": "操刀鬼·屠肆：击杀后为友军掉落回血肉",
    "朱仝": "美髯公·义释：首次致命伤保留 1 血",
    "李逵": "黑旋风·屠戮：每损失 10% 血 +18% 伤害",
    "樊瑞": "混世魔王·妖法：黑雾中敌方命中 -40%",
    "武松": "行者·伏虎：单体爆发，对残血暴击率 +50%",
    "段景住": "金毛犬·盗马：偷走敌方坐骑单位",
    "燕顺": "锦毛虎·山寨：占领据点提供攻速光环",
    "白胜": "白日鼠·闲汉：25% 概率偷取敌方增益",
    "石勇": "石将军·赌命：50% 双倍伤害，50% 落空",
    "秦明": "霹雳火·狼牙：械印叠速翻倍，自身受伤 +15%",
    "童猛": "翻江蜃·水鬼：潜入敌阵扰乱其攻击目标",
    "邓飞": "火眼狻猊·铁链：锁住两名敌人，伤害均摊",
    "邹润": "独角龙·登州：头撞击退并破盾",
    "邹渊": "出林龙·登州：埋伏，首次受击免伤 80%",
    "郁保四": "险道神·帅旗：旗在则全军 +15%，旗倒 -10%",
    "阮小二": "立地太岁·水战：水域中受伤 -35%",
    "韩滔": "百胜将·连弩：布置连弩台自动射击",
    "项充": "八臂哪吒·团牌：八把飞刀随机分配伤害",
    "马麟": "铁笛仙·音律：友军攻速随节拍起伏，均 +20%",
    "鲁智深": "花和尚·拔柳：入场推开周围并造成范围伤害",
    "龚旺": "花项虎·飞枪：直线 150% 伤害",
}

# ── 战技钉住（S1 那 30 门） ──────────────────────────────────────────
# S1 的 30 尊是逐条设计的白盒："大刀·破阵：每三击横扫一整列" 与 Cleave
# 是一句话的两半。生成器若按 (阶位,原型) 组重新分配，会出现
# **note 写"破阵"、art 是铁壁** 的分裂——卡面描述与实机行为对不上，
# 而且两边都不报错。所以这 30 门钉死，只给新增的 78 尊分配。
ART_PIN = {
    "关胜": "Cleave", "秦明": "Charge", "张清": "LastStand", "朱仝": "LastStand",
    "鲁智深": "Bulwark", "武松": "Swift", "吴用": "Charge", "凌振": "Cleave",
    "孟康": "Charge", "马麟": "Bulwark", "曹正": "Swift", "白胜": "LastStand",
    "宋江": "Bulwark", "阮小二": "LastStand", "童猛": "Swift", "项充": "Charge",
    "张横": "Charge", "段景住": "Cleave", "李逵": "LastStand", "樊瑞": "Bulwark",
    "邓飞": "Cleave", "燕顺": "Swift", "石勇": "Charge", "龚旺": "Swift",
    "呼延灼": "Swift", "单廷圭": "LastStand", "韩滔": "Cleave", "郁保四": "Cleave",
    "邹润": "Bulwark", "邹渊": "Bulwark",
}

ART_ORDER = ["Swift", "Cleave", "Charge", "Bulwark", "LastStand"]
ART_CN = {
    "Swift": ("疾风", "先手提速，抢先出手"),
    "Cleave": ("破军", "三击一横扫，清整列"),
    "Charge": ("蓄势", "蓄力后爆发，代价是受伤更重"),
    "Bulwark": ("铁壁", "开战套盾，换掉一部分输出"),
    "LastStand": ("背水", "残血时伤害翻涨"),
}
CN2PROTO = {
    "W": "Warrior", "M": "Mage", "R": "Ranger",
    "T": "Tank", "A": "Assassin", "S": "Support",
}
ROW_ORDER = ["金", "木", "水", "火", "土"]
ROW_ID = {
    "金": "Metal", "木": "Wood", "水": "Water", "火": "Fire", "土": "Earth",
}

ID = {
    "宋江": "songjiang", "卢俊义": "lujunyi", "吴用": "wuyong",
    "公孙胜": "gongsunsheng", "关胜": "guansheng", "林冲": "linchong",
    "秦明": "qinming", "呼延灼": "huyanzhuo", "花荣": "huarong",
    "柴进": "chaijin", "李应": "liying", "朱仝": "zhutong",
    "鲁智深": "lushen", "武松": "wusong", "董平": "dongping",
    "张清": "zhangqing", "杨志": "yangzhi", "徐宁": "xuning",
    "索超": "suochao", "戴宗": "daizong", "刘唐": "liutang",
    "李逵": "likui", "史进": "shijin", "穆弘": "muhong",
    "雷横": "leiheng", "李俊": "lijun", "阮小二": "ruanxiaoer",
    "张横": "zhangheng", "阮小五": "ruanxiaowu", "张顺": "zhangshun",
    "阮小七": "ruanxiaoqi", "杨雄": "yangxiong", "石秀": "shixiu",
    "解珍": "jiezhen", "解宝": "jiebao", "燕青": "yanqing",
    "朱武": "zhuwu", "黄信": "huangxin", "孙立": "sunli",
    "宣赞": "xuanzan", "郝思文": "haosiwen", "韩滔": "hantao",
    "彭玘": "pengqi", "单廷圭": "shantinggui", "魏定国": "weidingguo",
    "萧让": "xiaorang", "裴宣": "peixuan", "欧鹏": "oupeng",
    "邓飞": "dengfei", "燕顺": "yanshun", "杨林": "yanglin",
    "凌振": "lingzhen", "蒋敬": "jiangjing", "吕方": "lvfang",
    "郭盛": "guosheng", "安道全": "andaoquan", "皇甫端": "huangfuduan",
    "王英": "wangying", "扈三娘": "husanniang", "鲍旭": "baoxu",
    "樊瑞": "fanrui", "孔明": "kongming", "孔亮": "kongliang",
    "项充": "xiangchong", "李衮": "ligun", "金大坚": "jindajian",
    "马麟": "malin", "童威": "tongwei", "童猛": "tongmeng",
    "孟康": "mengkang", "侯健": "houjian", "陈达": "chenda",
    "杨春": "yangchun", "郑天寿": "zhengtianshou", "陶宗旺": "taozongwang",
    "宋清": "songqing", "乐和": "yuehe", "龚旺": "gongwang",
    "丁得孙": "dingdesun", "穆春": "muchun", "曹正": "caozheng",
    "宋万": "songwan", "杜迁": "duqian", "薛永": "xueyong",
    "施恩": "shien", "李忠": "lizhong", "周通": "zhoutong",
    "汤隆": "tanglong", "杜兴": "duxing", "邹渊": "zouyuan",
    "邹润": "zourun", "朱贵": "zhugui", "朱富": "zhufu",
    "蔡福": "caifu", "蔡庆": "caiqing", "李立": "lili",
    "李云": "liyun", "焦挺": "jiaoting", "石勇": "shiyong",
    "孙新": "sunxin", "顾大嫂": "gudasao", "张青": "zhangqing2",
    "孙二娘": "sunerniang", "王定六": "wangdingliu", "郁保四": "yubaosi",
    "白胜": "baisheng", "时迁": "shiqian", "段景住": "duanjingzhu",
}

CORE = {"金": "关胜", "木": "吴用", "水": "宋江", "火": "李逵", "土": "呼延灼"}


def load():
    rows = []
    for line in open(MD, encoding="utf-8"):
        m = re.match(
            r"\|\s*(\d+)\s*\|\s*([^|]+?)\s*\|\s*\*\*([^*]+)\*\*\s*\|"
            r"\s*([^|]*?)\s*\|\s*(金|木|水|火|土)\s*\|\s*(\d)\s*\|",
            line,
        )
        if m:
            rows.append({
                "no": int(m.group(1)),
                "star": m.group(2),
                "name": m.group(3),
                "nick": m.group(4),
                "row": m.group(5),
                "rank": int(m.group(6)),
            })
    assert len(rows) == 108, f"名册应有 108 行，解析到 {len(rows)}"
    return rows


def build(rows):
    # 定位（战场定位）单独取一次：上面的正则不含它，因为「—」空值会打断列
    pos = {}
    for line in open(MD, encoding="utf-8"):
        m = re.match(r"\|\s*\d+\s*\|[^|]*\|\s*\*\*([^*]+)\*\*\s*\|[^|]*\|"
                     r"\s*(?:金|木|水|火|土)\s*\|[^|]*\|\s*([^|]*?)\s*\|", line)
        if m:
            pos[m.group(1)] = m.group(2)

    out = collections.defaultdict(list)
    for r in rows:
        name = r["name"]
        r["row"] = ROW.get(name, r["row"])
        r["rank"] = RANK.get(name, r["rank"])
        r["pos"] = pos[name]
        r["proto"] = CN2PROTO[PROTO[name]]
        r["id"] = ID[name]
        out[r["row"]].append(r)

    # 每行内按阶位降序（5 阶在前），同阶按名册序号
    for row in out.values():
        row.sort(key=lambda r: (-r["rank"], r["no"]))

    # 战技：按 (阶位, 原型) 组分配，**组内先求不同**，再求全局均衡。
    #
    # 为什么按组而不是按原型：`check_arts` 原本要求"同阶同原型不得共用战技"，
    # 因为那种两张牌进战斗后完全一样。108 规模下一阶刺客有 9 尊、战技只有 5 门，
    # 那条规则在算术上不可能满足——所以口径改成**同一 (阶位, 原型, 战技)
    # 最多 2 张**：组内先铺满不同的五门，铺满之后才允许出现第二个同门。
    # 5 门 × 2 = 10 ≥ 9，所以最挤的那一组也放得下。
    #
    # 起始战技按组序号轮转，是为了让 30 种组合（6 原型 × 5 战技）都被用到；
    # 不轮转的话，所有组都从「疾风」开始，就会堆出"每组都是疾风+破军"的样子。
    groups = collections.defaultdict(list)
    for row in ROW_ORDER:
        for r in out[row]:
            groups[(r["rank"], r["proto"])].append(r)

    for gi, key in enumerate(sorted(groups)):
        members = groups[key]
        cnt = collections.Counter()
        # 先记上钉住的：它们已经占了组内的名额，后面分配要避开。
        for r in members:
            if r["name"] in ART_PIN:
                r["art"] = ART_PIN[r["name"]]
                cnt[r["art"]] += 1
        free = [r for r in members if r["name"] not in ART_PIN]
        for i, r in enumerate(free):
            a = ART_ORDER[(gi + i) % len(ART_ORDER)]
            guard = 0
            while cnt[a] >= 2 and guard < 10:
                a = ART_ORDER[(ART_ORDER.index(a) + 1) % len(ART_ORDER)]
                guard += 1
            r["art"] = a
            cnt[a] += 1

    # 兜底：30 种组合必须全覆盖。组内轮转通常会自然满足，但组的顺序与
    # 人数是名册决定的，不能指望它对每种名册都成立——缺一个就挪一张牌。
    #
    # 挪牌的两个前提，缺一个都会把别的组合弄缺：
    #   ① 源组合全局还有 ≥2 张 → 挪走一张不会把源组合挪空；
    #   ② 目标 (阶位, 原型, 战技) 三元组只有 1 张 → 挪过去不会撞破"最多 2 张"。
    for proto in CN2PROTO.values():
        for art in ART_ORDER:
            allg = [r for row in out.values() for r in row]
            have = {(r["proto"], r["art"]) for r in allg}
            if (proto, art) in have:
                continue
            triple = collections.Counter((r["rank"], r["proto"], r["art"]) for r in allg)
            combo = collections.Counter((r["proto"], r["art"]) for r in allg)
            for r in allg:
                if r["name"] in ART_PIN:
                    continue
                if r["proto"] != proto or r["art"] == art:
                    continue
                if combo[(proto, r["art"])] < 2:
                    continue
                if triple[(r["rank"], proto, art)] >= 2:
                    continue
                r["art"] = art
                break

    # 均衡：单一组合上限 6。108/30 = 3.6，均匀时每组 3~4 张；
    # 堆到 7 就说明那一组是"同一尊换七个名字"。按原型把多出来的挪到
    # 该原型用得最少的那一门，同时不撞破 (阶位, 原型, 战技) ≤ 2。
    for _ in range(500):
        allg = [r for row in out.values() for r in row]
        combo = collections.Counter((r["proto"], r["art"]) for r in allg)
        triple = collections.Counter((r["rank"], r["proto"], r["art"]) for r in allg)
        worst = max(combo.items(), key=lambda kv: kv[1])
        if worst[1] <= 6:
            break
        proto, art = worst[0]
        target = min(ART_ORDER, key=lambda a: (combo[(proto, a)], ART_ORDER.index(a)))
        for r in allg:
            if r["name"] in ART_PIN:
                continue
            if r["proto"] != proto or r["art"] != art:
                continue
            if triple[(r["rank"], proto, target)] >= 2:
                continue
            if combo[(proto, art)] < 2:
                break
            r["art"] = target
            break

    return out


def emit(pantheons):
    src = open(RON, encoding="utf-8", newline="").read()
    crlf = "\r\n" in src
    text = src.replace("\r\n", "\n")

    for row in ROW_ORDER:
        pid = f'id: "{ROW_ID[row]}",'
        start = text.index(pid)
        gods_at = text.index("gods: [", start)
        end = text.index("],", gods_at)
        block = ["gods: ["]
        last_rank = None
        for g in pantheons[row]:
            if g["rank"] != last_rank:
                block.append(f"                // —— {g['rank']} 阶 ——")
                last_rank = g["rank"]
            role = "Core" if g["name"] == CORE[row] else (
                "Support" if g["proto"] == "Support" else "Tactic")
            block.append(
                f'                (id: "{g["id"]}", name: "{g["name"]}", role: "{role}", '
                f'proto: {g["proto"]}, rank: {g["rank"]}, art: {g["art"]},'
            )
            if g["name"] in OLD_NOTE:
                note = OLD_NOTE[g["name"]]
            else:
                # 定位里常常自带绰号（"豹子头·突进"），再拼一次就成了
                # "豹子头·豹子头·突进"。去重只看前缀，不改定位本身。
                pos = g["pos"]
                if pos.startswith(g["nick"] + "·"):
                    pos = pos[len(g["nick"]) + 1:]
                art, eff = ART_CN[g["art"]]
                note = f"{g['nick']}·{pos}｜{art}·{eff}"
            block.append(f'                 note: "{note}"),')
        block.append("            ")
        text = text[:gods_at] + "\n".join(block) + text[end:]

    if crlf:
        text = text.replace("\n", "\r\n")
    open(RON, "w", encoding="utf-8", newline="").write(text)


def report(pantheons):
    total = 0
    rank_all = collections.Counter()
    proto_all = collections.Counter()
    combos = collections.Counter()
    print(f"{'行':<4}{'人':>4}  " + " ".join(f"{p:>9}" for p in
          ["Warrior", "Mage", "Ranger", "Tank", "Assassin", "Support"]))
    for row in ROW_ORDER:
        gods = pantheons[row]
        total += len(gods)
        c = collections.Counter(g["proto"] for g in gods)
        proto_all.update(c)
        rank_all.update(g["rank"] for g in gods)
        combos.update((g["proto"], g["art"]) for g in gods)
        print(f"{row:<4}{len(gods):>4}  " + " ".join(f"{c[p]:>9}" for p in
              ["Warrior", "Mage", "Ranger", "Tank", "Assassin", "Support"]))
    print(f"\n合计 {total}；阶位 " + " ".join(
        f"{k}阶={rank_all[k]}" for k in sorted(rank_all)))
    r1 = rank_all[1]
    print(f"一阶占比 {r1}/{total} = {100*r1/total:.1f}%（G2 上限 28%）")
    print(f"原型合计 {dict(proto_all)}")
    print(f"组合数 {len(combos)}/30，每组张数 {sorted(set(combos.values()))}"
          f"，最少 {min(combos.values())} 最多 {max(combos.values())}")
    missing = [(p, a) for p in CN2PROTO.values() for a in ART_ORDER
               if (p, a) not in combos]
    print(f"缺组合 {missing if missing else '无'}")
    # 每行 5 阶 / 1 阶
    for row in ROW_ORDER:
        gods = pantheons[row]
        r5 = [g["name"] for g in gods if g["rank"] == 5]
        r1 = sum(1 for g in gods if g["rank"] == 1)
        print(f"  {row}: 5阶 {len(r5)} 尊 {r5}；1阶 {r1}；Core={CORE[row]}")


if __name__ == "__main__":
    rows = load()
    p = build(rows)
    report(p)
    if "--check" not in sys.argv:
        emit(p)
        print(f"\n已写入 {RON}")
