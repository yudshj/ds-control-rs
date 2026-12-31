<p align="center">
  <img src="docs/media/hero-banner.svg" alt="DS Control RS — Native Rust + Tauri 2 DualSense Desktop Controller for macOS" width="100%" />
</p>

<p align="center">
  <strong>English</strong> · <a href="README.zh-Hans.md">简体中文</a>
  &nbsp;&nbsp;|&nbsp;&nbsp;
  <a href="https://yudshj.github.io/ds-control-rs/"><strong>Website</strong></a> · <a href="#demo">Demo</a> · <a href="#key-features">Features</a> · <a href="#default-ergonomic-layout">Layout</a> · <a href="#architecture">Architecture</a> · <a href="#build--local-installation">Build</a>
</p>

<p align="center">
  A lean, native <strong>macOS (Apple Silicon)</strong> desktop controller suite for <strong>Sony DualSense</strong> and <strong>DualSense Edge</strong>, built with <strong>Rust + Tauri 2</strong>.<br />
  Bluetooth virtual mic &amp; speaker · 7.5 ms low-latency link · Adaptive triggers · Dual voice-coil haptics · Voice-reactive lightbar · Zero-blacklist key mapper.
</p>

---

## Demo

<p align="center">
  <a href="docs/media/promo.mp4">
    <img src="docs/media/demo.gif" alt="DS Control RS promo reel — hold L2 to talk, hold L1 to copy, add R1 to switch apps, push through R2 to send, then an exploded 3D view and the app itself" width="100%" />
  </a>
</p>

<p align="center">
  <sub>20 s feature reel · narrated · <a href="docs/media/promo.mp4">Watch full 1280×720 30 fps MP4 with sound (3.1 MB)</a> · ~2–3% steady CPU · ~70 MB RAM</sub><br />
  <sub>3D model: “<a href="https://sketchfab.com/3d-models/playstation-5-dualsense-878c1f882808477ab81c2fe86d5a3936">Playstation 5 Dualsense</a>” by <a href="https://sketchfab.com/AHarmlessPotato">AHarmlessPotato</a>, <a href="https://creativecommons.org/licenses/by/4.0/">CC BY 4.0</a>. Modified: debranded, segmented and animated.</sub>
</p>

---

## Live Interface

<p align="center">
  <img src="docs/media/preview-overview-en.png" alt="DS Control RS live overview running on macOS with Bluetooth 7.5 ms link active" width="92%" />
</p>

---

## Key Features

- **Native USB & Bluetooth DualSense / DualSense Edge HID (`IOKit`)**
  - Dedicated high-priority HID RunLoop thread; Bluetooth Opus microphone frames are decoded directly on the HID thread with zero main-thread queuing.
  - Automatic USB + Bluetooth dual-link deduplication via Feature Report `0x09` MAC matching, plus exclusive `seize` with periodic 50 ms `lend` to prevent macOS 15-minute idle disconnects.
- **Flexible Bluetooth Virtual Microphone & 7.5 ms Wireless Link**
  - CoreAudio HAL plug-in (`DSControlNextAudio.driver`) exposes virtual **DualSense Microphone** and **DualSense Speaker** devices, paired with a minimal Rust root helper (`ds-audiod`) for XPC shared memory and macOS `7.5 ms` Bluetooth console mode.
  - **Three transparent microphone policies** (`Binding & Smart`, `Follow HAL`, `Manual`): any key binding can independently toggle `open_mic` with configurable tail delay (default `400 ms`), optional temporary default-input pinning, and smart exclusion of background system processes (`System Settings`, `ControlCenter`, etc.).
- **Adaptive Triggers & Dual Voice-Coil Haptics**
  - Independent L2/R2 trigger resistance modes (`Off`, `Linear 0x21`, `Weapon 0x25` two-stage wall, `MultiZone` 10-band curve, `Vibration 0x26`) with real-time tactile preview.
  - **Bluetooth 3 kHz coil composer** (`coilDepth = 8 × n`, zero pre-buffer drop on short clicks) + standalone **USB 4-channel AUHAL helper** (`ds-coils`, separate bundle ID so macOS never hijacks AirPods).
  - **Right-stick scroll ratchet**: crisp 170 Hz / 9 ms single-pulse clicks every 120 px (capped at 20 Hz) for tactile scrolling.
- **Voice-Reactive Lightbar**
  - 300–3400 Hz RBJ bandpass filter + adaptive room-noise floor drives smooth lightbar modulation while speaking, synchronized with controller Mic LED & Player LEDs.
- **Zero-Blacklist Input Mapping & `⌘ + Tab` App Switcher**
  - All 25 DualSense & DualSense Edge inputs (including analog `L2`/`R2` thresholds with hysteresis) support `Tap`, `Hold`, `Double-Tap`, and `Chord`.
  - Per-app profiles with automatic **Game Passthrough** (releases `seize` and turns off custom triggers when switching to games).
  - **Transient `L1 + R1` App Switcher**: hold `L1` and tap `R1` to open macOS `⌘ + Tab` with zero delay; release `L1` immediately to quick-swap, or keep holding `L1` and tap `R1`/`→` (next), `←`/`□` (previous `⇧+Tab`), `○` (`Esc` cancel).
  - **Transient `L1` Edit & Navigation Layer**: hold `L1` to enter, release to leave. Copy / paste / cut / select all on the face buttons, back / forward / undo / redo on the D-pad. Chords are ordered, so `L1 + □` and `□ + L1` are separate bindings.
- **Clean Tauri 2 Interface**
  - 5 focused views (*Overview*, *Bindings*, *Feel & Light*, *Audio & Mic*, *Settings*), live DualSense SVG visualizer with ambient lightbar glow, standalone modifier buttons (`Fn`/`Cmd`/`Shift`/`Alt`/`Ctrl`), independent `preferences.json` / `profiles.json` storage, and instant English / 简体中文 switching.

---

## Default Ergonomic Layout

<p align="center">
  <img src="docs/media/layout-map.svg" alt="DS Control RS default ergonomic DualSense layout map" width="100%" />
</p>

<details>
<summary><strong>Full default binding reference table</strong></summary>

| Input | Gesture | Default Action | Notes |
| --- | --- | --- | --- |
| `Left Stick` | Move | Mouse cursor | Radial deadzone + power curve |
| `Right Stick` | Move | Smooth scroll | Natural scrolling enabled + ratchet haptics |
| `L2` | Hold (`≥ 0.35`) | Hold `Fn` + **Open BT Mic** | Light linear damping; ready for hold-to-talk dictation |
| `R2` | Tap (`≥ 0.90`) | `Return` | Two-stage `Weapon` wall prevents accidental sends |
| `✕ (Cross)` | Hold | Left Mouse (Click / Double-Click / Drag) | Zero-delay press & release |
| `○ (Circle)` | Tap | Right Mouse Click | — |
| `□ (Square)` | Tap | `Backspace` | — |
| `△ (Triangle)` | Tap | `Space` | — |
| `R1` | Tap | `Escape` | — |
| `L1 + R1` | Chord | **App Switcher (`⌘ + Tab`)** | Hold `L1`, tap `R1`/`→` next, `←`/`□` prev, `○` cancel |
| `L1 + ✕` | Chord | Copy (`⌘C`) | L1 layer |
| `L1 + ○` | Chord | Paste (`⌘V`) | L1 layer |
| `L1 + □` | Chord | Cut (`⌘X`) | L1 layer |
| `L1 + △` | Chord | Select All (`⌘A`) | L1 layer |
| `L1 + D-Pad ←` | Chord | Mouse Back (`M4`) | L1 layer |
| `L1 + D-Pad →` | Chord | Mouse Forward (`M5`) | L1 layer |
| `L1 + D-Pad ↓` | Chord | Undo (`⌘Z`) | L1 layer |
| `L1 + D-Pad ↑` | Chord | Redo (`⇧⌘Z`) | L1 layer |
| `D-Pad` | Tap | Arrow Keys | — |
| `Touchpad L / R` | Tap | Left / Right Mouse Click | Single-finger glide moves cursor |
| `Mute` | Tap | Toggle Mic | Syncs with controller Mic LED |
| `PS` | Hold | Toggle Desktop Control | Always reachable even while paused |

**L1 layer**: hold `L1` first, then press the second button; release `L1` to leave the layer. `L1` does nothing on its own. The D-pad is limited to a single axis in this layer, so a diagonal press cannot fire two actions at once.

Upgrading with an existing configuration? Add the whole layer with **Bindings → Templates → L1 Edit & Nav**.

</details>

---

## Architecture

<p align="center">
  <img src="docs/media/architecture.svg" alt="DS Control RS native Rust and Tauri 2 architecture diagram" width="100%" />
</p>

```text
ds-control-rs/
├── Cargo.toml                  # Rust workspace
├── crates/
│   ├── ds-core/                # Pure Rust protocol, triggers, haptics, loudness, light, mapper, mic policy, config
│   ├── ds-audiod/              # macOS root XPC helper (HAL plug-in sync, shared memory rings, 7.5 ms BT link)
│   └── ds-coils/               # macOS standalone USB 4ch AUHAL voice-coil helper
├── src-tauri/                  # Tauri 2 macOS backend (IOKit HID, CGEvent, CoreAudio, XPC/Opus bridge, tray)
├── Drivers/BluetoothAudio/     # CoreAudio HAL plug-in (DSControlNextAudio.driver) & lock-free SPSC rings
├── Vendor/opus/                # Vendored Opus 1.6.1 C codec
├── ui/                         # Tauri 2 frontend (React 19 + TypeScript + Vite + Tailwind CSS v4)
└── scripts/
    ├── build-audio-plugin.sh   # Compiles DSControlNextAudio.driver
    └── package-mac.sh          # Builds & self-signs the macOS .app bundle
```

---

## Build & Local Installation

### Prerequisites
- macOS 14+ (Apple Silicon recommended)
- Rust toolchain (`rustc` / `cargo`), Xcode Command Line Tools (`clang`, `codesign`)
- Node.js 20+ (`npm`)

### Build & Package

```bash
# 1. Build frontend assets
(cd ui && npm install && npm run typecheck && npm run build)

# 2. Run unit tests
cargo test -p ds-core -p ds-audiod -p ds-coils

# 3. Package & sign macOS .app bundle
./scripts/package-mac.sh dist/DS-Control.app

# 4. Install & launch
rm -rf "/Applications/DS Control.app"
cp -R "dist/DS-Control.app" "/Applications/DS Control.app"
open "/Applications/DS Control.app"
```

### Local Self-Signed Certificate (Recommended)
To preserve macOS Accessibility / Input Monitoring grants across rebuilds without triggering Apple OCSP network checks, `scripts/package-mac.sh` looks for a local self-signed code-signing certificate named `DS Control Local Self-Signed` in your keychain (falling back to ad-hoc `-` if absent).

After first launch:
1. Open **Settings** to grant **Accessibility** and **Input Monitoring**.
2. Open **Audio & Microphone** to install `DSControlNextAudio.driver` and the `7.5 ms` low-latency helper.

---

## Third-Party Notices & License

- Built with Rust, Tauri 2, CoreAudio HAL plug-in components, and vendored [Opus](https://opus-codec.org/) (see [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)).
- Licensed under the [MIT License](LICENSE).

[![powered by dsh](https://img.shields.io/badge/powered_by-dsh-4D6BFE?style=flat-square&logo=deepseek&logoColor=white)](https://github.com/deepseek-ai/deepseek-harness)
