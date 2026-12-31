import { Play } from 'lucide-react'
import { api } from '../lib/api'
import type { StickMouseConfig, TouchpadConfig } from '../lib/api'
import { useT } from '../lib/i18n'
import { app, attempt, live, updateLight, updatePrefs, updateProfile, useEditTarget } from '../lib/store'
import { ColorField } from '../components/ColorField'
import { lightOf } from '../components/Controller'
import { InheritNotice, ProfileBar } from '../components/ProfileBar'
import { TriggerCard } from '../components/TriggerCard'
import { Button, Card, Page, Row, SliderRow, Switch, cx } from '../components/ui'

export function FeelPage() {
  const t = useT()
  const { inherited, app: target } = useEditTarget()
  const editing = app.use((s) => s.editing)
  const locked = inherited || Boolean(target?.passthrough)
  return (
    <Page title={t('手感与灯光', 'Feel & light')}>
      <ProfileBar />
      <InheritNotice />
      <fieldset key={editing} disabled={locked} className={cx('m-0 flex min-w-0 flex-col gap-4 border-0 p-0 transition-opacity', locked && 'opacity-50')}>
        <div className="grid grid-cols-1 gap-4 @min-[560px]:grid-cols-2">
          <TriggerCard side="left" />
          <TriggerCard side="right" />
        </div>
        <StickCard />
        <TouchpadCard />
      </fieldset>
      <div className="mt-2 -mb-1 flex items-center gap-3">
        <h2 className="shrink-0 text-xs font-medium tracking-[0.02em] text-ink-3">{t('以下设置对所有配置生效', 'These apply to every profile')}</h2>
        <span className="h-px flex-1 bg-white/[0.06]" aria-hidden />
      </div>
      <CursorBoostCard />
      <HapticsCard />
      <LightCard />
    </Page>
  )
}

function StickCard() {
  const t = useT()
  const cfg = useEditTarget().profile.stick_mouse
  const set = (p: Partial<StickMouseConfig>) => updateProfile((x) => ({ stick_mouse: { ...x.stick_mouse, ...p } }))
  const off = !cfg.enabled
  return (
    <Card
      title={t('摇杆鼠标', 'Stick mouse')}
      hint={t('左摇杆移动指针，右摇杆滚动。', 'The left stick moves the pointer, the right stick scrolls.')}
      trailing={<Switch label={t('摇杆鼠标', 'Stick mouse')} checked={cfg.enabled} onChange={(enabled) => set({ enabled })} />}
    >
      <div className="grid grid-cols-[minmax(0,1fr)_176px] border-t border-white/[0.055]">
        <div className="py-1">
          <SliderRow disabled={off} label={t('指针速度', 'Pointer speed')} display={`${cfg.sensitivity} px/s`} value={cfg.sensitivity} min={200} max={3000} step={50} onChange={(sensitivity) => set({ sensitivity })} />
          <SliderRow disabled={off} label={t('死区', 'Dead zone')} display={`${Math.round(cfg.deadzone * 100)}%`} value={cfg.deadzone} min={0.02} max={0.4} step={0.01} onChange={(deadzone) => set({ deadzone })} />
          <SliderRow disabled={off} label={t('加速曲线', 'Acceleration')} display={cfg.acceleration.toFixed(1)} value={cfg.acceleration} min={1} max={3} step={0.1} onChange={(acceleration) => set({ acceleration })} />
        </div>
        <div className={cx('grid place-items-center border-l border-white/[0.055] p-4 transition-opacity', off && 'opacity-45')}>
          <ResponseCurve deadzone={cfg.deadzone} power={cfg.acceleration} />
        </div>
      </div>
      <div className="border-t border-white/[0.055] py-1">
        <SliderRow disabled={off} label={t('滚动速度', 'Scroll speed')} display={`${cfg.scroll_speed}`} value={cfg.scroll_speed} min={1} max={40} step={1} onChange={(scroll_speed) => set({ scroll_speed })} />
        <Row dim={off} label={t('自然滚动', 'Natural scrolling')} hint={t('内容跟随摇杆方向移动', 'Content follows the stick')}>
          <Switch label={t('自然滚动', 'Natural scrolling')} disabled={off} checked={cfg.natural_scroll} onChange={(natural_scroll) => set({ natural_scroll })} />
        </Row>
      </div>
    </Card>
  )
}

/** Stick deflection against pointer speed, with the live left stick on the curve. */
function ResponseCurve({ deadzone, power }: { deadzone: number; power: number }) {
  const t = useT()
  const push = live.use((s) => Math.min(1, Math.hypot(s.left_x, s.left_y)))
  const size = 136
  const f = (x: number) => (x <= deadzone ? 0 : ((x - deadzone) / (1 - deadzone)) ** power)
  const pts = Array.from({ length: 41 }, (_, i) => i / 40).map((x) => `${(x * size).toFixed(1)},${((1 - f(x)) * size).toFixed(1)}`)
  const line = pts.join(' ')
  const area = `0,${size} ${line} ${size},${size}`
  const dz = deadzone * size
  return (
    <figure className="m-0">
      <svg viewBox={`-4 -4 ${size + 8} ${size + 8}`} width={size + 8} height={size + 8} role="img" aria-label={t('响应曲线', 'Response curve')}>
        <defs>
          <linearGradient id="curve-area" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0" stopColor="#62b8ff" stopOpacity="0.24" />
            <stop offset="1" stopColor="#62b8ff" stopOpacity="0.01" />
          </linearGradient>
          <clipPath id="curve-clip"><rect width={size} height={size} rx="7" /></clipPath>
        </defs>
        <rect width={size} height={size} rx="7" fill="#0c0e13" stroke="rgb(255 255 255 / 0.08)" />
        <g clipPath="url(#curve-clip)">
          {[0.25, 0.5, 0.75].map((k) => (
            <g key={k} stroke="rgb(255 255 255 / 0.045)" strokeWidth="1">
              <line x1={k * size} y1="0" x2={k * size} y2={size} />
              <line x1="0" y1={k * size} x2={size} y2={k * size} />
            </g>
          ))}
          <rect width={dz} height={size} fill="rgb(255 255 255 / 0.045)" />
          <line x1={dz} y1="0" x2={dz} y2={size} stroke="rgb(255 255 255 / 0.1)" strokeDasharray="2 3" />
          <line x1="0" y1={size} x2={size} y2="0" stroke="rgb(255 255 255 / 0.1)" strokeDasharray="3 4" />
          <polygon points={area} fill="url(#curve-area)" />
          <polyline points={line} fill="none" stroke="#68beff" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" />
        </g>
        {push > 0.02 && (
          <>
            <circle cx={push * size} cy={(1 - f(push)) * size} r="7" fill="#62b8ff" opacity="0.22" />
            <circle cx={push * size} cy={(1 - f(push)) * size} r="3.8" fill="#f5f8fc" stroke="#2f8fe8" strokeWidth="1.2" />
          </>
        )}
      </svg>
      <figcaption className="mt-1.5 text-center text-xs text-ink-3">{t('推杆幅度 → 指针速度', 'Stick push → speed')}</figcaption>
    </figure>
  )
}

function TouchpadCard() {
  const t = useT()
  const cfg = useEditTarget().profile.touchpad
  const set = (p: Partial<TouchpadConfig>) => updateProfile((x) => ({ touchpad: { ...x.touchpad, ...p } }))
  const off = !cfg.enabled
  return (
    <Card
      title={t('触控板', 'Touchpad')}
      hint={t('手指滑动移动指针。', 'Slide a finger to move the pointer.')}
      trailing={<Switch label={t('触控板', 'Touchpad')} checked={cfg.enabled} onChange={(enabled) => set({ enabled })} />}
    >
      <div className="border-t border-white/[0.055] py-1">
        <SliderRow disabled={off} label={t('灵敏度', 'Sensitivity')} display={`${cfg.sensitivity.toFixed(1)}×`} value={cfg.sensitivity} min={0.2} max={3} step={0.1} onChange={(sensitivity) => set({ sensitivity })} />
        <Row dim={off} label={t('左右分区点击', 'Split click')} hint={t('按下左半边和右半边是两个独立的输入', 'The left and right halves press as separate inputs')}>
          <Switch label={t('左右分区点击', 'Split click')} disabled={off} checked={cfg.split_click} onChange={(split_click) => set({ split_click })} />
        </Row>
      </div>
    </Card>
  )
}

function CursorBoostCard() {
  const t = useT()
  const on = app.use((s) => s.prefs.cursor_boost_enabled)
  const scale = app.use((s) => s.prefs.cursor_boost_scale)
  return (
    <Card
      title={t('指针放大', 'Pointer magnification')}
      hint={t('手柄移动光标时自动放大，切回实体鼠标或触控板后恢复原大小。', 'Enlarges the cursor while the controller moves it, and restores the original size when you use a mouse or trackpad.')}
      trailing={<Switch label={t('指针放大', 'Pointer magnification')} checked={on} onChange={(cursor_boost_enabled) => updatePrefs({ cursor_boost_enabled })} />}
    >
      <div className="border-t border-white/[0.055] py-1">
        <SliderRow
          disabled={!on}
          label={t('放大倍率', 'Scale multiplier')}
          hint={t('按当前系统指针的宽和高乘以该倍率', 'Multiplies your current pointer width and height')}
          display={`${scale.toFixed(1)}×`}
          value={scale}
          min={1.2}
          max={4}
          step={0.1}
          onChange={(cursor_boost_scale) => updatePrefs({ cursor_boost_scale })}
        />
      </div>
    </Card>
  )
}

function HapticsCard() {
  const t = useT()
  const on = app.use((s) => s.prefs.haptic_enabled)
  const gain = app.use((s) => s.prefs.haptic_gain)
  const connected = live.use((s) => s.connected)
  return (
    <Card
      title={t('音圈触觉', 'Haptics')}
      trailing={
        <>
          <Button disabled={!on || !connected} onClick={() => void attempt(() => api.testHaptic('test_pulse'))}><Play />{t('试一下', 'Try it')}</Button>
          <Switch label={t('音圈触觉', 'Haptics')} checked={on} onChange={(haptic_enabled) => updatePrefs({ haptic_enabled })} />
        </>
      }
    >
      <div className="border-t border-white/[0.055] py-1">
        <SliderRow disabled={!on} label={t('强度', 'Strength')} display={`${Math.round(gain * 100)}%`} value={gain} min={0} max={1} step={0.01} onChange={(haptic_gain) => updatePrefs({ haptic_gain })} />
      </div>
    </Card>
  )
}

function LightCard() {
  const t = useT()
  const light = app.use((s) => s.prefs.light)
  const off = !light.enabled
  const toggles = [
    ['voice_reactive', t('人声律动', 'Follow my voice'), t('开麦时，灯光随说话声从常亮色变为人声色', 'While the mic is open, the light moves from the idle to the voice colour as you speak')],
    ['breathe', t('呼吸灯', 'Breathe'), t('空闲时缓慢明暗变化', 'Slowly fades in and out when idle')],
  ] as const
  return (
    <Card
      title={t('灯条', 'Lightbar')}
      trailing={
        <>
          <LiveLight />
          <Switch label={t('灯条', 'Lightbar')} checked={light.enabled} onChange={(enabled) => updateLight({ enabled })} />
        </>
      }
    >
      <div className="border-t border-white/[0.055] py-1">
        <Row dim={off} label={t('常亮', 'Idle')}><ColorField label={t('常亮', 'Idle')} disabled={off} value={light.idle_color} onChange={(idle_color) => updateLight({ idle_color })} /></Row>
        <Row dim={off || !light.voice_reactive} label={t('人声', 'Voice')}><ColorField label={t('人声', 'Voice')} disabled={off || !light.voice_reactive} value={light.voice_color} onChange={(voice_color) => updateLight({ voice_color })} /></Row>
        <Row dim={off} label={t('暂停', 'Paused')}><ColorField label={t('暂停', 'Paused')} disabled={off} value={light.paused_color} onChange={(paused_color) => updateLight({ paused_color })} /></Row>
        {toggles.map(([key, label, hint]) => (
          <Row key={key} dim={off} label={label} hint={hint}>
            <Switch label={label} disabled={off} checked={light[key]} onChange={(v) => updateLight({ [key]: v })} />
          </Row>
        ))}
        <Row dim={off} label={t('玩家指示灯', 'Player lights')}>
          <Switch disabled={off} label={t('玩家指示灯', 'Player lights')} checked={light.player_leds} onChange={(player_leds) => updateLight({ player_leds })} />
        </Row>
        <Row dim={off} label={t('静音灯跟随麦克风', 'Mute light follows the mic')} hint={t('开麦时亮起，关麦时熄灭', 'On while the mic is open, off when it closes')}>
          <Switch disabled={off} label={t('静音灯跟随麦克风', 'Mute light follows the mic')} checked={light.mic_led_sync} onChange={(mic_led_sync) => updateLight({ mic_led_sync })} />
        </Row>
        <SliderRow disabled={off || !light.player_leds} label={t('低电量提示', 'Low battery signal')} hint={t('电量降到此值后，玩家指示灯只亮最左边一颗', 'At this level and below, only the leftmost player light stays on')} display={`${light.low_battery_percent}%`} value={light.low_battery_percent} min={5} max={50} step={5} onChange={(low_battery_percent) => updateLight({ low_battery_percent })} />
      </div>
    </Card>
  )
}

function LiveLight() {
  const t = useT()
  const css = live.use((s) => lightOf(s).css)
  const strength = live.use((s) => lightOf(s).strength)
  return (
    <span
      className="relative h-2 w-24 rounded-full border border-white/[0.08] bg-well p-[1px]"
      role="img"
      aria-label={t('灯条当前颜色', 'Current light')}
      style={{ boxShadow: strength > 0.05 ? `0 0 12px ${css}` : undefined }}
    >
      <span className="block h-full w-full rounded-full transition-opacity duration-150" style={{ background: css, opacity: strength }} />
    </span>
  )
}
