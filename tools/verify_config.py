"""RON 语法粗检 + 数值一致性校验。

不做完整 RON 解析，只检查：
1. 括号 / 方括号 / 花括号配平（跳过字符串与注释）
2. 字符串引号闭合
3. 数值锚点是否与公式一致
"""
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CFG = ROOT / "config"


def strip_comments_and_strings(text: str):
    """返回 (结构层文本, 错误列表)。结构层保留括号，字符串内容替换为空格。"""
    out = []
    errors = []
    i = 0
    n = len(text)
    in_str = False
    line = 1
    while i < n:
        c = text[i]
        if c == "\n":
            line += 1
        if in_str:
            if c == "\\":
                out.append(" ")
                i += 2
                continue
            if c == '"':
                in_str = False
                out.append(" ")
                i += 1
                continue
            out.append(" ")
            i += 1
            continue
        # 非字符串
        if c == '"':
            in_str = True
            out.append(" ")
            i += 1
            continue
        if c == "/" and i + 1 < n and text[i + 1] == "/":
            while i < n and text[i] != "\n":
                out.append(" ")
                i += 1
            continue
        out.append(c)
        i += 1
    if in_str:
        errors.append(f"字符串未闭合（起于文件末尾之前，最后一行约 {line}）")
    return "".join(out), errors


def check_balance(path: Path):
    text = path.read_text(encoding="utf-8")
    struct, errors = strip_comments_and_strings(text)
    pairs = {")": "(", "]": "[", "}": "{"}
    stack = []
    for idx, ch in enumerate(struct):
        if ch in "([{":
            stack.append((ch, idx))
        elif ch in ")]}":
            if not stack:
                errors.append(f"多余的 {ch!r}（偏移 {idx}）")
            else:
                op, _ = stack.pop()
                if op != pairs[ch]:
                    errors.append(f"括号不匹配：{op!r} 与 {ch!r}（偏移 {idx}）")
    if stack:
        errors.append(f"{len(stack)} 个未闭合的括号：{''.join(o for o, _ in stack)}")
    return errors


def level_mult(lv: int) -> float:
    m = 1.0
    m += 0.006 * (min(lv, 99) - 1 if lv > 1 else 0)
    m += 0.014 * max(0, min(lv - 99, 200))
    m += 0.025 * max(0, min(lv - 299, 200))
    m += 0.036 * max(0, min(lv - 499, 499))
    return m


def xp_cum(lv: int) -> float:
    return 15 * (lv - 1) + 0.6 * lv * (lv - 1)


def verify_numbers():
    print("\n=== 数值锚点校验 ===")
    expected = {1: 1.00, 50: 1.29, 100: 1.61, 200: 2.99, 300: 4.42,
                500: 9.43, 700: 16.59, 999: 27.39}
    ok = True
    for lv, exp in expected.items():
        got = level_mult(lv)
        flag = "OK " if abs(got - exp) < 0.06 else "!!!"
        if flag == "!!!":
            ok = False
        print(f"  {flag} Lv{lv:<4} 文档={exp:<6} 计算={got:.2f}")

    xp_expected = {100: 7425, 200: 26865, 300: 58305,
                   400: 101745, 500: 157185, 700: 304065, 999: 613171}
    for lv, exp in xp_expected.items():
        got = xp_cum(lv)
        flag = "OK " if abs(got - exp) < 60 else "!!!"
        if flag == "!!!":
            ok = False
        print(f"  {flag} XP@{lv:<4} 文档={exp:<7} 计算={got:.0f}")

    # 经济锚点
    print("\n=== 经济锚点 ===")
    faith_waves = sum(500 + 100 * k for k in range(27))
    faith_rooms = 6 * 500 + 3 * 800 + 3 * 1500
    faith_total = faith_waves + faith_rooms
    print(f"  27 波香火={faith_waves}  房间奖励={faith_rooms}  合计={faith_total}")
    print(f"  300 级累计需求={xp_cum(300):.0f}  差额={faith_total - xp_cum(300):.0f}")

    stones = 3 * 350 + 3 * 150 + 2 * 150
    print(f"  淬炼石投放={stones}  T5 累计=1500  余量={stones - 1500}")

    print("\n=== 敌人曲线 ===")
    bases = [100, 240, 560]
    coeff = {"battle": 1.0, "elite": 1.4, "boss": 1.5}
    slots = ["battle", "battle", "elite", "none", "boss"]
    # 规则：幕内严格递增；幕间允许 ≤25% 的喘息（Boss 后的补给窗口）
    BREATH_LIMIT = 0.25
    prev_in_act = 0.0
    prev_act_max = 0.0
    ok = True
    for act, b in enumerate(bases, 1):
        act_max = 0.0
        prev_in_act = 0.0
        for s in range(1, 6):
            e = b * (1.19 ** (s - 1))
            t = slots[s - 1]
            pv = e * coeff.get(t, 0)
            if pv <= 0:
                continue
            need = pv * 1.15
            mark = ""
            if s == 1 and prev_act_max > 0:
                drop = 1 - need / prev_act_max
                if drop > BREATH_LIMIT:
                    mark = f"  <-- 幕间喘息 {drop:.0%} 超过 {BREATH_LIMIT:.0%}"
                    ok = False
                elif drop > 0:
                    mark = f"  (幕间喘息 {drop:.0%})"
            elif need < prev_in_act:
                mark = "  <-- 幕内倒挂"
                ok = False
            prev_in_act = max(prev_in_act, need)
            act_max = max(act_max, need)
            print(f"  幕{act}位{s} {t:<7} E={e:7.1f} PV={pv:7.1f} need={need:7.1f}{mark}")
        prev_act_max = act_max
    return ok


def main():
    print("=== RON 语法粗检 ===")
    all_ok = True
    for f in sorted(CFG.glob("*.ron")):
        errs = check_balance(f)
        if errs:
            all_ok = False
            print(f"  FAIL {f.name}")
            for e in errs:
                print(f"       - {e}")
        else:
            print(f"  OK   {f.name}  ({len(f.read_text(encoding='utf-8').splitlines())} 行)")

    num_ok = verify_numbers()
    print("\n=== 结论 ===")
    print(f"  语法: {'PASS' if all_ok else 'FAIL'}")
    print(f"  数值: {'PASS' if num_ok else 'FAIL'}")
    return 0 if (all_ok and num_ok) else 1


if __name__ == "__main__":
    sys.exit(main())
