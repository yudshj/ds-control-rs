// One cue table per language for picture and sound. Word onsets are measured on the real stella takes (seconds inside each WAV);
// every cue is snapped to a 1/30 s frame so both sides land on the same frame. Needs globalThis.TIMELINE and globalThis.PROMO_LANG.
{
  const T = globalThis.TIMELINE, L = globalThis.PROMO_LANG, FPS = 30, zh = L === 'zh'
  if (L !== 'en' && L !== 'zh') throw new Error(`PROMO_LANG must be en or zh, got ${L}`)
  const snap = (t) => Math.round(t * FPS) / FPS
  const S = [0, ...T.acts.map((a) => a.start)], V = [0, ...T.acts.map((a) => a.start + a[L].pre)], D = [0, ...T.acts.map((a) => a[L].dur)]
  const at = (act, sec) => snap(V[act] + sec), pick = (en, z) => (zh ? z : en)
  const r1 = snap(at(3, pick(1.8, 1.63)) + 0.3)
  const boom = snap(S[4] + 0.1), clasp = snap(16.9)
  globalThis.CUES = {
    FPS, L, S, V, D, snap, frames: Math.round(T.total_duration * FPS), total: T.total_duration,
    // 2: L2 crosses 35 %, the key goes down and the microphone opens on one frame
    l2Start: snap(S[2] + 0.2), micOn: snap(S[2] + 0.55), l2Up: snap(S[2] + 3.8), micOff: snap(S[2] + 4.2),
    // 3: HUD 140 ms after L1; copy lights on the spoken word; the wall gives one frame before "send"
    l1: snap(S[3] + 0.1), hud: snap(S[3] + 0.1 + 0.14), copy: at(3, pick(0.97, 0.84)), r1: [r1, snap(r1 + 0.35)], l1Up: snap(11.03),
    r2Start: snap(11.62), wall: snap(11.87), punch: snap(at(3, pick(4.82, 3.98)) - 1 / FPS), sentOut: snap(S[4] - 0.2),
    // 4
    hush: S[4], boom, boomEnd: snap(boom + 0.7), specs: [14.5, 14.65, 14.8, 14.95].map(snap), specsOut: snap(16.38),
    close: snap(clasp - 0.45), clasp, ui: snap(clasp + 0.03), shrink: snap(17.75), poster: snap(18.2),
    subs: pick([
      [at(1, 0), 'Turn your DualSense'], [at(1, 0.8), 'into a tactile macOS controller', at(1, 3.05)],
      [at(2, 0.04), 'Hold L2 to talk'], [at(2, 1.92), 'The light moves with your voice', at(2, 3.7)],
      [at(3, 0.07), 'Hold L1 to copy'], [at(3, 1.8), 'Add R1 to switch apps'], [at(3, 3.72), 'Push through R2 to send', at(3, 5.4)],
      [at(4, 0.19), 'Inside, it’s native Rust'], [at(4, 2.33), 'DS Control RS'], [at(4, 3.6), 'Free and open source', T.total_duration],
    ], [
      [at(1, 0), '把你的 PS5 手柄'], [at(1, 1.76), '变成顺手的 Mac 外设', at(1, 3.5)],
      [at(2, 0), '按住 L2 就能说话'], [at(2, 1.7), '灯条会跟着你的声音亮', at(2, 3.4)],
      [at(3, 0), '按住 L1 复制'], [at(3, 1.63), '加 R1 切应用'], [at(3, 3.12), 'R2 扣穿才发送', at(3, 4.9)],
      [at(4, 0), '拆开看，Rust 原生内核'], [at(4, 2.88), 'DS Control RS'], [at(4, 4.76), '全开源', T.total_duration],
    ]).map(([from, text, to], i, a) => ({ from, to: to ?? a[i + 1][0], text })),
  }
}
