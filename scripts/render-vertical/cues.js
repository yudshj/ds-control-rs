// One cue sheet for both the picture (vertical.html) and the sound (mix.mjs), so they cannot drift apart.
// Reads globalThis.TIMELINE (timeline.json). Clause anchors are seconds inside each scene's WAV, measured from
// pauses in the waveform and cross-checked with word-level ASR; re-measure them if the voice-over changes.
{
  const FPS = 30
  const scenes = globalThis.TIMELINE.scenes
  const fr = (t) => Math.round(t * FPS) / FPS // every cue sits on an exact frame
  const at = (scene, wav) => fr(scenes[scene - 1].start + scenes[scene - 1].pre + wav)
  const start = scenes.map((s) => fr(s.start))
  const A = [null, [0.22, 2.46], [0.22, 1.16, 2.68, 4.24], [0.26, 1.38, 2.26, 3.83, 5.16], [0.26, 1.90, 3.61], [0.26, 2.66, 4.10, 5.87]]
  const c = (s, n) => at(s, A[s][n - 1])
  const voiceEnd = [null, at(1, 4.76), at(2, 5.45), at(3, 6.05), at(4, 4.74), at(5, 6.54)]
  const taps = [1.345, 1.68, 2.08].map((x) => at(3, x)) // in the gaps between syllables, so speech does not mask the clicks
  const tick = (x) => fr(c(3, 4) + 0.1 + (x - 0.1) * 1.3) // spread to the measured pace of this voice take
  globalThis.CUES = {
    FPS, frames: Math.round(globalThis.TIMELINE.total_duration * FPS), start, c, voiceEnd,
    sweep: c(1, 2),
    cross: fr(c(2, 2) - 0.08), l2Up: voiceEnd[2], micOff: fr(voiceEnd[2] + 0.4),
    l1Down: c(3, 1), taps, l1Up: fr(taps[2] + 0.4),
    ratchet: [0.10, 0.26, 0.40, 0.53, 0.66, 0.80, 0.96, 1.18].map(tick),
    chips: [fr(c(4, 1) + 0.35), fr(c(4, 2) + 0.2), c(4, 3)],
    name: c(5, 1), repo: fr(c(5, 1) + 0.3), keys: c(5, 3), bubble: c(5, 4),
    // [start, text]; *word* is the one highlighted keyword
    captions: [
      [0, '*PS5 手柄*还在吃灰？'], [c(1, 2), '我用 *Rust* 重写了一套'], [at(1, 3.77), 'Mac 控制软件'], [fr(voiceEnd[1] + 0.2), ''],
      [c(2, 1), '按住 *L2*，直接开口说话'], [c(2, 3), '*麦克风*同步打开'], [c(2, 4), '*灯条*跟着声音跳'], [fr(voiceEnd[2] + 0.2), ''],
      [c(3, 1), '按住 L1，点点 *R1*'], [c(3, 3), '应用*随手就切*'], [c(3, 4), '*右摇杆*滚动网页'], [c(3, 5), '每格都有*手感*'], [fr(voiceEnd[3] + 0.2), ''],
      [c(4, 1), '蓝牙链路 *7.5 毫秒*'], [c(4, 2), 'CPU 只占*两三个点*'], [c(4, 3), '内存大约*七十兆*'], [fr(voiceEnd[4] + 0.2), ''],
      [c(5, 1), 'GitHub 搜 *DS Control RS*'], [c(5, 2), '源码*全开源*'], [c(5, 3), '想绑什么*神仙键位*？'], [c(5, 4), '*评论区*见'],
    ],
  }
}
