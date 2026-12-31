<p align="center">
  <img src="docs/media/hero-banner.svg" alt="DS Control RS — macOS 原生 Rust + Tauri 2 DualSense 手柄桌面控制工具" width="100%" />
</p>

<p align="center">
  <a href="README.md">English</a> · <strong>简体中文</strong>
  &nbsp;&nbsp;|&nbsp;&nbsp;
  <a href="https://yudshj.github.io/ds-control-rs/"><strong>项目官网</strong></a> · <a href="#效果演示">效果演示</a> · <a href="#核心特性">核心特性</a> · <a href="#出厂默认人体工学键位">默认键位</a> · <a href="#系统架构">系统架构</a> · <a href="#本地构建与安装">本地构建</a>
</p>

<p align="center">
  基于 <strong>Rust + Tauri 2</strong> 打造的轻量、原生 <strong>macOS（Apple Silicon）</strong> Sony DualSense / DualSense Edge 手柄桌面控制工具。<br />
  蓝牙虚拟麦与扬声器 · 7.5 ms 低延迟链路 · 自适应扳机 · 双音圈触觉 · 灯条随人声律动 · 零黑名单自由映射。
</p>

---

## 效果演示

<p align="center">
  <a href="docs/media/promo-zh.mp4">
    <img src="docs/media/demo-zh.gif" alt="DS Control RS 宣传演示 — 按住 L2 说话，按住 L1 复制，加 R1 切应用，R2 扣穿才发送，最后是 3D 拆解与真机界面" width="100%" />
  </a>
</p>

<p align="center">
  <sub>20 秒功能短片 · 女声配音 · <a href="docs/media/promo-zh.mp4">查看 1280×720 30 fps 有声高清 MP4（3.1 MB）</a> · 稳态约 2–3% CPU · ~70 MB 内存</sub><br />
  <sub>3D 模型：“<a href="https://sketchfab.com/3d-models/playstation-5-dualsense-878c1f882808477ab81c2fe86d5a3936">Playstation 5 Dualsense</a>”，作者 <a href="https://sketchfab.com/AHarmlessPotato">AHarmlessPotato</a>，<a href="https://creativecommons.org/licenses/by/4.0/">CC BY 4.0</a>。已修改：移除品牌标识、拆分部件并制作动画。</sub>
</p>

---

## 实机界面预览

<p align="center">
  <img src="docs/media/preview-overview.png" alt="DS Control RS 在 macOS 下通过 7.5 ms 蓝牙链路实机运行总览页" width="92%" />
</p>

---

## 核心特性

- **原生 USB & 蓝牙 DualSense / DualSense Edge HID（`IOKit`）**
  - 独立高优先级 HID RunLoop 线程；蓝牙 Opus 麦克风音频帧在 HID 线程直接解码入环，零主线程排队抖动。
  - USB + 蓝牙双模同时连接时通过特征报告 `0x09` 读取 MAC 自动去重；独占 `seize` 配合定时 50 ms `lend` 防止 macOS 15 分钟空闲断连。
- **灵活蓝牙虚拟音频与 7.5 ms 低延迟无线链路**
  - CoreAudio HAL 插件（`DSControlNextAudio.driver`）暴露虚拟 **DualSense Microphone** 与 **DualSense Speaker** 设备，搭配极简 Rust root 助手（`ds-audiod`）完成 XPC 共享内存环与 `7.5 ms` 蓝牙低延迟模式。
  - **三种透明开麦策略**（`绑定联动 + 智能放行` / `完全直通` / `纯手动`）：任意键位绑定都可独立勾选「同步开启蓝牙麦克风」，支持可调尾音延迟（默认 `400 ms`）、可选开麦时临时切换系统默认输入并在松开后恢复，以及排除 `System Settings` / `ControlCenter` 等后台进程。
- **自适应扳机与双音圈触觉反馈**
  - L2 / R2 左右独立配置五种硬件阻力模式：`关闭` / `线性阻尼 (0x21)` / `二段段落墙 (0x25)` / `10 区间曲线 (0x21)` / `脉冲震动 (0x26)`，支持实时试手感。
  - **蓝牙 3 kHz 音圈分时隙调度**（`coilDepth = 8 × n`，短促点击零预缓冲丢帧）+ 独立 **USB 4 声道 AUHAL 助手**（`ds-coils`，独立 Bundle ID 避免抢占 AirPods）。
  - **右摇杆棘轮滚动震动**：每滚动 120 px 触发一次 170 Hz / 9 ms 清脆单脉冲（上限 20 Hz 不糊音）。
- **灯条随人声律动**
  - 300–3400 Hz RBJ 带通滤波 + 自适应房间底噪追踪，说话时灯条平滑随人声跃动，同步联动静音键灯与玩家灯。
- **零黑名单自由映射与 `L1 + R1` 瞬态应用切换器（`⌘ + Tab`）**
  - 全部 25 个 DualSense / DualSense Edge 输入（含 `L2`/`R2` 独立模拟量阈值与回差迟滞）均支持 `Tap` / `Hold` / `Double-Tap` / `Chord`。
  - 支持按前台 App 自动切换 Profile 以及 **游戏直通模式**（切入游戏自动释放独占并关闭自定义扳机）。
  - **按住 `L1` + 点按 `R1`** 零延迟唤出 macOS `⌘ + Tab` 应用切换器：马上松手秒切回上一个 App；持续按住 `L1` 点 `R1`/`→` 向后循环、`←`/`□` 反向 `⇧+Tab` 回退、`○`（`Esc`）取消，松开 `L1` 释放 `⌘` 确认。
  - **`L1` 瞬态编辑与导航层**：按住 `L1` 进入、松开退出。动作键负责复制 / 粘贴 / 剪切 / 全选，十字键负责后退 / 前进 / 撤销 / 重做。组合键区分先后，`L1 + □` 与 `□ + L1` 是两个独立绑定。
- **清爽高效的 Tauri 2 原生界面**
  - 5 个精简视图（总览、键位与配置、手感与灯光、音频与麦克风、通用设置），对称真机比例 DualSense SVG 实时遥测与环境灯条光晕、`preferences.json` / `profiles.json` 独立存储、中/英即时切换。

---

## 出厂默认人体工学键位

<p align="center">
  <img src="docs/media/layout-map.svg" alt="DS Control RS 出厂默认人体工学键位图" width="100%" />
</p>

<details>
<summary><strong>展开完整默认键位对照表</strong></summary>

| 按键 | 手势 | 默认动作 | 说明 |
| --- | --- | --- | --- |
| `左摇杆` | 推杆 | 鼠标指针 | 径向死区 + 幂次加速曲线 |
| `右摇杆` | 推杆 | 平滑滚动 | 默认开启自然滚动 + 棘轮刻度震动 |
| `L2` | 按住（`≥ 0.35`） | 按住 `Fn` + **同步开麦** | 轻柔线性阻尼，开箱即用按住说话听写 |
| `R2` | 扣穿（`≥ 0.90`） | `Return` | 二段段落墙防误触 |
| `✕ (Cross)` | 按住 | 鼠标左键（单击 / 双击 / 拖拽） | 零延迟按下与释放 |
| `○ (Circle)` | 短按 | 鼠标右键 | — |
| `□ (Square)` | 短按 | `Backspace` | — |
| `△ (Triangle)` | 短按 | `Space` | — |
| `R1` | 短按 | `Escape` | — |
| `L1 + R1` | 组合键 | **切换应用（`⌘ + Tab`）** | 按住 `L1`，点 `R1`/`→` 下一个、`←`/`□` 上一个、`○` 取消 |
| `L1 + ✕` | 组合键 | 复制（`⌘C`） | L1 层 |
| `L1 + ○` | 组合键 | 粘贴（`⌘V`） | L1 层 |
| `L1 + □` | 组合键 | 剪切（`⌘X`） | L1 层 |
| `L1 + △` | 组合键 | 全选（`⌘A`） | L1 层 |
| `L1 + 十字键 ←` | 组合键 | 鼠标后退（`M4`） | L1 层 |
| `L1 + 十字键 →` | 组合键 | 鼠标前进（`M5`） | L1 层 |
| `L1 + 十字键 ↓` | 组合键 | 撤销（`⌘Z`） | L1 层 |
| `L1 + 十字键 ↑` | 组合键 | 重做（`⇧⌘Z`） | L1 层 |
| `十字键` | 短按 | 上下左右方向键 | — |
| `触控板 左 / 右` | 短按 | 鼠标左键 / 右键 | 单指滑动移动光标 |
| `静音键` | 短按 | 开关麦克风 | 同步手柄静音灯 |
| `PS` | 长按 | 暂停 / 恢复桌面控制 | 暂停状态下仍可随时恢复 |

**L1 层**：先按住 `L1`，再点按第二个键；松开 `L1` 即退出，单独按 `L1` 不触发任何操作。此层中十字键只认单轴，斜按不会同时触发两个操作。

已有配置的老用户可在「**键位与配置 → 快捷模板 → L1 编辑与导航层**」一键添加整套绑定。

</details>

---

## 系统架构

<p align="center">
  <img src="docs/media/architecture.svg" alt="DS Control RS 原生 Rust 与 Tauri 2 系统架构图" width="100%" />
</p>

```text
ds-control-rs/
├── Cargo.toml                  # Rust workspace
├── crates/
│   ├── ds-core/                # 纯 Rust 协议、扳机、音圈、响度、灯条、映射、开麦策略与配置库
│   ├── ds-audiod/              # macOS root XPC 助手（HAL 插件同步、共享内存环、7.5 ms 链路）
│   └── ds-coils/               # macOS 独立 USB 4 声道 AUHAL 音圈助手
├── src-tauri/                  # Tauri 2 macOS 后端（IOKit HID、CGEvent、CoreAudio、XPC/Opus 桥接、托盘）
├── Drivers/BluetoothAudio/     # CoreAudio HAL 插件（DSControlNextAudio.driver）与无锁共享环
├── Vendor/opus/                # 内置 Opus 1.6.1 C 编解码库
├── ui/                         # Tauri 2 前端（React 19 + TypeScript + Vite + Tailwind CSS v4）
└── scripts/
    ├── build-audio-plugin.sh   # 编译 DSControlNextAudio.driver
    └── package-mac.sh          # 编译并自签名打包 macOS .app
```

---

## 本地构建与安装

```bash
# 1. 构建前端资源
(cd ui && npm install && npm run typecheck && npm run build)

# 2. 运行单元测试
cargo test -p ds-core -p ds-audiod -p ds-coils

# 3. 编译并自签名打包 .app
./scripts/package-mac.sh dist/DS-Control.app

# 4. 安装并启动
rm -rf "/Applications/DS Control.app"
cp -R "dist/DS-Control.app" "/Applications/DS Control.app"
open "/Applications/DS Control.app"
```

首次启动后：
1. 在「**通用设置**」授予「辅助功能」与「输入监控」权限；
2. 在「**音频与麦克风**」一键安装 `DSControlNextAudio.driver` 与 `7.5 ms` 低延迟助手。

---

## 第三方声明与开源协议

- 使用 Rust、Tauri 2、CoreAudio HAL 插件组件以及内置 [Opus](https://opus-codec.org/) 编解码器（详见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)）。
- 基于 [MIT License](LICENSE) 开源。

[![powered by dsh](https://img.shields.io/badge/powered_by-dsh-4D6BFE?style=flat-square&logo=deepseek&logoColor=white)](https://github.com/deepseek-ai/deepseek-harness)
