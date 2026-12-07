#!/usr/bin/env python3
"""程序化生成音效（`assets/sfx/*.wav`）。

# 为什么是生成的，而不是下载的素材

两个理由，都是工程性的：

1. **仓库里不放来路不明的二进制**。素材来源、许可、采样率、声道数
   每一项都要有记录，而"随手塞一个 ogg"会让这条记录永远缺一半。
2. **音效要能被改**。`docs/25` 里要求"按钮点击与命中反馈对得上五行"，
   而"火系命中听起来像不像火"是一个会反复调的东西。生成脚本让它变成
   改三个数再跑一次，而不是去音库里翻一个"差不多"的。

# 输出规格

22050 Hz / 16 bit / 单声道。选 22050 而不是 44100：这批音效最高频率
不到 4kHz，44.1k 只是让文件大一倍。单声道是因为游戏里没有空间定位需求
（`PlaybackSettings` 默认就不是空间音源）。

# 用法

    python tools/gen_sfx.py            # 生成到 assets/sfx/
    python tools/gen_sfx.py --check    # 只检查文件在不在、大小是否为零

`--check` 给 CI / 闸门用：`assets/` 入库，但"入库了却全是零字节"
是克隆之后最容易被忽略的一种坏法。
"""

from __future__ import annotations

import array
import math
import os
import random
import sys
import wave

RATE = 22050
# 输出到**crate 目录**而不是仓库根：Bevy 开发期的 asset root 是
# `CARGO_MANIFEST_DIR/assets`，放根目录的 `assets/` 在 `cargo run` 下
# 一条都加载不到——症状是 16 条 "Path not found" + 全程无声。
OUT_DIR = os.path.join(
    os.path.dirname(os.path.abspath(__file__)), "..", "crates", "tog-game", "assets", "sfx"
)


def _clamp(v: float) -> float:
    return -1.0 if v < -1.0 else (1.0 if v > 1.0 else v)


def tone(
    freq: float,
    dur: float,
    *,
    sweep: float | None = None,
    noise: float = 0.0,
    decay: float = 6.0,
    attack: float = 0.004,
    square: float = 0.0,
    seed: int = 0,
) -> list[float]:
    """一个带包络的单音。

    - `sweep`：终点频率，`None` 表示不滑音（滑音是"爆发/坠落"这类词的声音形状）。
    - `noise`：白噪声混入比例，金属与火焰的"颗粒感"全靠它。
    - `decay`：指数衰减系数，越大收得越快。
    - `square`：方波比例（0 = 纯正弦）。UI 点击需要方波才"脆"。
    """
    rng = random.Random(seed)
    n = max(1, int(RATE * dur))
    out = [0.0] * n
    phase = 0.0
    for i in range(n):
        t = i / n
        f = freq if sweep is None else freq + (sweep - freq) * t
        phase += 2.0 * math.pi * f / RATE
        # 正弦 + 方波叠加：方波给"咔"的边，正弦给音高。
        s = math.sin(phase)
        if square > 0.0:
            s = (1.0 - square) * s + square * (1.0 if math.sin(phase) >= 0.0 else -1.0)
        if noise > 0.0:
            s = (1.0 - noise) * s + noise * (rng.random() * 2.0 - 1.0)
        env = math.exp(-decay * t)
        if attack > 0.0:
            a = min(1.0, (i / RATE) / attack)
            env *= a
        out[i] = s * env
    return out


def mix(*tracks: list[float]) -> list[float]:
    """把若干轨按顺序拼接（不是叠加）——音效是"一串声音"，不是和弦。"""
    out: list[float] = []
    for tr in tracks:
        out.extend(tr)
    return out


def seq(*tracks: list[float], gap: float = 0.0) -> list[float]:
    """串接若干段，段间可插静音。"""
    out: list[float] = []
    for tr in tracks:
        out.extend(tr)
        if gap > 0.0:
            out.extend([0.0] * int(RATE * gap))
    return out


def normalize(samples: list[float], peak: float = 0.85) -> list[float]:
    hi = max((abs(v) for v in samples), default=0.0)
    if hi <= 0.0:
        return samples
    k = peak / hi
    return [v * k for v in samples]


def write(name: str, samples: list[float]) -> None:
    os.makedirs(OUT_DIR, exist_ok=True)
    data = array.array("h", (int(_clamp(v) * 32767) for v in normalize(samples)))
    path = os.path.join(OUT_DIR, name)
    with wave.open(path, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(RATE)
        w.writeframes(data.tobytes())
    print(f"  {name:<18} {len(data) * 2:>6} B  {len(data) / RATE:.2f}s")


# ── 音效表 ───────────────────────────────────────────────────────────
# 每条都写"这个声音要回答什么问题"，因为音效最容易变成"有个响"就算完。

SFX = {
    # 按钮点击：短、脆、一下就好。长了会拖在连续点击之间。
    "ui_click": lambda: seq(
        tone(880.0, 0.05, square=0.6, decay=28.0),
        tone(1320.0, 0.03, square=0.3, decay=36.0),
    ),
    # 悬停：更轻，不能和点击一样响，否则玩家分不清"摸到"和"按下"。
    "ui_hover": lambda: tone(1560.0, 0.035, decay=34.0),
    # 开战：一记鼓。低频下滑 + 噪声，是"要动手了"而不是"叮"。
    "battle_start": lambda: mix(
        tone(120.0, 0.18, sweep=48.0, decay=7.0, noise=0.25, seed=1),
        tone(240.0, 0.10, sweep=90.0, decay=14.0, noise=0.4, seed=2),
    ),
    # ── 五行命中 ──────────────────────────────────────────────
    # 金：高频、带噪声的"叮"。金是锐器，声音该有金属的泛音尾巴。
    "hit_metal": lambda: mix(
        tone(2480.0, 0.22, noise=0.18, decay=12.0, seed=11),
        tone(3720.0, 0.14, noise=0.10, decay=18.0, seed=12),
    ),
    # 木：中频、闷一点、带一点"木头的空腔"。不要噪声，木头不沙。
    "hit_wood": lambda: mix(
        tone(420.0, 0.14, decay=16.0),
        tone(630.0, 0.10, decay=20.0),
    ),
    # 水：低频起、上滑，像气泡破开。
    "hit_water": lambda: tone(280.0, 0.16, sweep=520.0, decay=9.0, noise=0.12, seed=21),
    # 火：噪声为主 + 低频轰鸣。火焰没有音高，只有"轰"。
    "hit_fire": lambda: mix(
        tone(180.0, 0.20, sweep=90.0, decay=8.0, noise=0.62, seed=31),
        tone(900.0, 0.06, decay=30.0, noise=0.7, seed=32),
    ),
    # 土：最低、最闷、收得快。土块砸下来不该有余音。
    "hit_earth": lambda: tone(82.0, 0.20, sweep=52.0, decay=13.0, noise=0.45, seed=41),
    # ── 反应 ──────────────────────────────────────────────────
    # 爆发：尖锐上扫，是"两股力量撞在一起"的声音。
    "react_burst": lambda: mix(
        tone(520.0, 0.26, sweep=1900.0, decay=6.0, noise=0.25, seed=51),
        tone(140.0, 0.18, sweep=70.0, decay=9.0, noise=0.3, seed=52),
    ),
    # 蒸发：嘶——白噪声拉长、衰减慢。蒸发是"腾起一片汽"。
    "react_vapour": lambda: tone(1200.0, 0.34, sweep=600.0, decay=4.0, noise=0.85, seed=61),
    # 滋生：柔和上行，唯一一个"好听"的音效——它表示回血。
    "react_nurture": lambda: seq(
        tone(392.0, 0.09, decay=9.0),
        tone(523.0, 0.09, decay=9.0),
        tone(659.0, 0.14, decay=7.0),
    ),
    # ── 其它 ──────────────────────────────────────────────────
    # 阵亡：下滑到几乎听不见。
    "death": lambda: tone(380.0, 0.34, sweep=70.0, decay=5.0, noise=0.15, seed=71),
    # 胜利：三音上行（大三和弦的 1-3-5）。上行是唯一无需解释的"好"。
    "win": lambda: seq(
        tone(523.0, 0.12, decay=6.0),
        tone(659.0, 0.12, decay=6.0),
        tone(784.0, 0.26, decay=4.0),
    ),
    # 失败：三音下行，收在下方小二度上——不解决，就是不解决才叫失败。
    "lose": lambda: seq(
        tone(392.0, 0.16, decay=6.0),
        tone(311.0, 0.16, decay=6.0),
        tone(262.0, 0.34, decay=3.5),
    ),
    # 穿装备：短促的金属摩擦（高频 + 噪声，收得极快）。
    "equip": lambda: mix(
        tone(1600.0, 0.07, decay=26.0, noise=0.35, seed=81),
        tone(2400.0, 0.05, decay=32.0, noise=0.3, seed=82),
    ),
    # 卸装备：同一族声音反向走——上行变下行，玩家听得出"装/卸"是一对。
    "unequip": lambda: mix(
        tone(2400.0, 0.05, decay=30.0, noise=0.3, seed=91),
        tone(1200.0, 0.09, decay=22.0, noise=0.35, seed=92),
    ),
}


def main() -> int:
    if "--check" in sys.argv:
        missing = []
        for name in SFX:
            path = os.path.join(OUT_DIR, name + ".wav")
            if not os.path.exists(path) or os.path.getsize(path) == 0:
                missing.append(path)
        if missing:
            print("✖ 音效缺失（跑 `python tools/gen_sfx.py` 重新生成）：")
            for m in missing:
                print("   ", m)
            return 1
        print(f"✔ 音效齐备：{len(SFX)} 个")
        return 0

    print(f"生成音效 → {os.path.normpath(OUT_DIR)}")
    for name, fn in SFX.items():
        write(name + ".wav", fn())
    total = sum(
        os.path.getsize(os.path.join(OUT_DIR, n + ".wav")) for n in SFX
    )
    print(f"合计 {total / 1024:.1f} KB / {len(SFX)} 个")
    return 0


if __name__ == "__main__":
    sys.exit(main())
