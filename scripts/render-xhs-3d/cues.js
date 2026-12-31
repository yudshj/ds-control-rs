// One cue table for picture and sound. Clause onsets are measured on the real stella takes (seconds inside each WAV);
// every cue is snapped to a 1/30 s frame so both sides land on the same frame.
{
  const T = globalThis.TIMELINE, FPS = 30
  const snap = (t) => Math.round(t * FPS) / FPS
  const S = [0, ...T.scenes.map((s) => s.start)]
  const V = [0, ...T.scenes.map((s) => s.start + s.pre)]
  const at = (scene, sec) => snap(V[scene] + sec)
  const C = {
    1: [at(1, 0.27), at(1, 2.79)], //                                    别让 / 我把它
    2: [at(2, 0.24), at(2, 2.01), at(2, 3.36)], //                       按住 / 麦克风 / 灯条
    3: [at(3, 0.27), at(3, 1.44), at(3, 3.61), at(3, 4.2), at(3, 5.11), at(3, 5.62)], // 按住 / 复制 / 点点 / 切应用 / R2 / 扣穿
    4: [at(4, 0.24), at(4, 1.14), at(4, 2.59), at(4, 4.1), at(4, 6.05), at(4, 6.94)], // 拆开看 / Rust / 蓝牙 / CPU / 滚一格 / 咔哒
    5: [at(5, 0.04), at(5, 1.18), at(5, 4.13), at(5, 6.69), at(5, 7.82)], // 全开源 / GitHub / 你想 / 评论区 / 记得
  }
  const c = (scene, n) => C[scene][n - 1]
  const r1 = [0.04, 0.37, 0.7].map((d) => snap(c(3, 3) + d))
  const boom = c(4, 1)
  const clasp = snap(S[5] + 0.55)
  globalThis.CUES = {
    FPS, frames: Math.round(T.total_duration * FPS), total: T.total_duration, S, V, c, snap,
    glints: [0.45, 0.95, 1.45].map(snap), // sweep light over square, triangle, circle
    pullBack: c(1, 2),
    l2Start: snap(c(2, 1) + 0.3), micOn: snap(c(2, 1) + 0.9), l2Up: snap(S[3] - 0.2), micOff: snap(S[3] + 0.2),
    l1: snap(c(3, 1) + 0.15), hud: snap(c(3, 1) + 0.29), copy: snap(c(3, 2) + 0.03), paste: snap(c(3, 2) + 0.27),
    r1, l1Up: snap(r1[2] + 0.25),
    wall: snap(c(3, 5) + 0.27), punch: snap(c(3, 6) + 0.1),
    hush: snap(boom - 0.15), boom, boomEnd: snap(boom + 1),
    tick: snap(c(4, 5) + 0.7), // in the breath between 滚一格 and 咔哒
    close: S[5], clasp, dissolve: snap(clasp + 0.05), ui: snap(clasp + 0.35), chips: [0.78, 0.88, 0.98].map((d) => snap(clasp + d)),
    type: c(5, 2), poster: snap(c(5, 3) - 0.1), star: c(5, 5),
  }
  const at2 = (n) => snap(n)
  globalThis.CUES.subs = [
    [c(1, 1), '别让 PS5 手柄'], [at(1, 1.35), '在抽屉*吃灰*啦', at(1, 2.6)],
    [c(1, 2), '我把它改成了'], [at(1, 3.58), 'Mac *语音外设*', at(1, 4.92)],
    [c(2, 1), '按住 *L2* 就能说话', at(2, 1.95)], [c(2, 2), '*麦克风*自己打开', at(2, 3.3)], [c(2, 3), '*灯条*跟着我的声音亮', at(2, 4.72)],
    [c(3, 1), '按住 *L1*', at(3, 1.4)], [c(3, 2), '*复制粘贴*都在拇指边', at(3, 3.4)], [c(3, 3), '点点 *R1* 切应用', at(3, 5.05)], [c(3, 5), '*R2* 扣穿才发送', at(3, 7)],
    [c(4, 1), '拆开看', at(4, 1.05)], [c(4, 2), '*Rust* 原生内核', at(4, 2.55)], [c(4, 3), '蓝牙 *7.5 毫秒*', at(4, 4.05)], [c(4, 4), 'CPU 只占*两三个点*', at(4, 5.85)], [c(4, 5), '滚一格，*咔哒*一下', at(4, 7.75)],
    [c(5, 1), '*全开源*', at(5, 1.1)], [c(5, 2), 'GitHub 搜 *DS Control RS*', at(5, 3.85)], [c(5, 3), '你想把哪个键*绑成语音*？', at(5, 6.2)], [c(5, 4), '*评论区*聊，记得收藏', at2(T.total_duration - 0.35)],
  ].map(([from, text, to], i, a) => ({ from, to: to ?? a[i + 1][0], text }))
}
