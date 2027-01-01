// One cue table for picture and sound. Word onsets were measured on the English stella takes (seconds inside each WAV);
// every cue is snapped to a 1/30 s frame so both sides land on the same frame.
{
  const T = globalThis.TIMELINE, FPS = 30
  const snap = (t) => Math.round(t * FPS) / FPS
  const S = [0, ...T.scenes.map((s) => s.start)]
  const V = [0, ...T.scenes.map((s) => s.start + s.pre)]
  const at = (scene, sec) => snap(V[scene] + sec)
  const C = {
    1: [at(1, 0.04), at(1, 2.72)], //                                                  Don't / I turned
    2: [at(2, 0.04), at(2, 1.9), at(2, 3.58)], //                                      Hold / The mic / the lightbar
    3: [at(3, 0.04), at(3, 1.1), at(3, 3.34), at(3, 4.32), at(3, 5.44), at(3, 6.1)], // Hold / copy / Tap / switch / Push / R2
    4: [at(4, 0.02), at(4, 0.64), at(4, 2.03), at(4, 4.1), at(4, 5.59), at(4, 6.32)], // Inside / native Rust / 7.5 / two percent / Every / clicks
    5: [at(5, 0.02), at(5, 1.93), at(5, 3.6), at(5, 5.45)], //                          Free / DS Control RS / What / Comment
  }
  const c = (scene, n) => C[scene][n - 1]
  const r1 = [0.2, 0.55, 0.9].map((d) => snap(c(3, 3) + d))
  const boom = c(4, 1)
  const clasp = snap(S[5] + 0.55)
  globalThis.CUES = {
    FPS, frames: Math.round(T.total_duration * FPS), total: T.total_duration, S, V, c, snap,
    glints: [0.45, 0.95, 1.45].map(snap), // sweep light over square, triangle, circle
    pullBack: c(1, 2), silk: snap(c(1, 2) + 0.06), silkEnd: snap(S[2] - 0.06),
    l2Start: snap(c(2, 1) + 0.16), micOn: snap(c(2, 1) + 0.72), l2Up: snap(S[3] - 0.2), micOff: snap(S[3] + 0.2),
    l1: snap(c(3, 1) + 0.28), hud: snap(c(3, 1) + 0.34), copy: snap(c(3, 2) + 0.03), paste: snap(c(3, 2) + 0.5),
    r1, l1Up: snap(r1[2] + 0.25),
    wall: snap(c(3, 5) + 0.3), punch: c(3, 6),
    hush: snap(boom - 0.15), boom, boomEnd: snap(boom + 1),
    ram: snap(c(4, 4) + 0.62), tick: c(4, 6),
    close: S[5], clasp, dissolve: snap(clasp + 0.05), ui: snap(clasp + 0.35), chips: [0.78, 0.88, 0.98].map((d) => snap(clasp + d)),
    type: c(5, 2), poster: snap(c(5, 3) - 0.1), star: snap(c(5, 4) + 0.1),
  }
  globalThis.CUES.subs = [
    [c(1, 1), "Don't let your *PS5 controller*"], [at(1, 1.36), '*collect dust*', at(1, 2.45)],
    [c(1, 2), 'I turned it into a'], [at(1, 3.48), 'Mac *voice controller*', at(1, 4.84)],
    [c(2, 1), 'Hold *L2* to talk', at(2, 1.7)], [c(2, 2), 'The *mic* opens on its own', at(2, 3.4)], [at(2, 3.45), 'The *lightbar* glows with your voice', at(2, 5.5)],
    [c(3, 1), 'Hold *L1* for copy & paste', at(3, 3.0)], [c(3, 3), 'Tap *R1* to switch apps', at(3, 5.15)], [c(3, 5), 'Push through *R2* to send', at(3, 7.1)],
    [c(4, 1), 'Inside, a native *Rust* core', at(4, 1.9)], [c(4, 3), '*7.5 ms* Bluetooth · *2%* CPU', at(4, 5.5)], [c(4, 5), 'Every scroll *clicks*', at(4, 7.0)],
    [c(5, 1), '*Free & open source* on GitHub', at(5, 1.88)], [c(5, 2), 'Search *DS Control RS*', at(5, 3.5)], [c(5, 3), 'What would you *bind first*?', at(5, 5.38)], [c(5, 4), '*Comment below*', T.total_duration + 1],
  ].map(([from, text, to], i, a) => ({ from, to: to ?? a[i + 1][0], text }))
}
