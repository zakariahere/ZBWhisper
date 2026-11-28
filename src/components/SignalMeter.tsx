import { useEffect, useRef } from 'react'
import { on } from '../api'

export interface SignalMeterProps {
  /** `live` follows the microphone level; `busy` runs the pulse with no level; `still` is the resting mark. */
  mode: 'live' | 'busy' | 'still'
  width: number
  height: number
}

const PATHS = 5

/**
 * The Systems in Motion signature as a level meter: five parallel paths bending through a
 * Z. The voice travels along them as a wave, and one ice pulse runs the middle route.
 */
export function SignalMeter({ mode, width, height }: SignalMeterProps) {
  const canvasRef = useRef<HTMLCanvasElement>(null)
  const target = useRef(0)
  const modeRef = useRef(mode)
  modeRef.current = mode

  useEffect(() => on<number>('level', (level) => (target.current = level)), [])

  useEffect(() => {
    const canvas = canvasRef.current
    const ctx = canvas?.getContext('2d')
    if (!canvas || !ctx) return
    const dpr = window.devicePixelRatio || 1
    canvas.width = Math.round(width * dpr)
    canvas.height = Math.round(height * dpr)
    ctx.scale(dpr, dpr)

    const reduced = window.matchMedia('(prefers-reduced-motion: reduce)').matches
    const padY = height * 0.16
    const gap = Math.max(2, Math.min(4, height / 11))
    const top = padY
    const bottom = height - padY
    const kinkRight = width * 0.6
    const kinkLeft = width * 0.4

    // Each route is a polyline: along the top, back down the diagonal, along the bottom.
    // Same construction as the kit's SignalPaths: every route sits one step inside the last,
    // so the top bars step down, the bottom bars step up, and the diagonals stay parallel.
    const routes = Array.from({ length: PATHS }, (_, i) => {
      const o = i * gap
      return [
        [0, top + o],
        [kinkRight - o, top + o],
        [kinkLeft + o, bottom - o],
        [width, bottom - o],
      ] as [number, number][]
    })

    const lengthOf = (pts: [number, number][]) =>
      pts.slice(1).reduce((sum, p, i) => sum + Math.hypot(p[0] - pts[i][0], p[1] - pts[i][1]), 0)

    /** Point at fraction `t` of a polyline's length. */
    const pointAt = (pts: [number, number][], total: number, t: number): [number, number] => {
      let remaining = t * total
      for (let i = 1; i < pts.length; i++) {
        const seg = Math.hypot(pts[i][0] - pts[i - 1][0], pts[i][1] - pts[i - 1][1])
        if (remaining <= seg || i === pts.length - 1) {
          const f = seg === 0 ? 0 : Math.min(1, remaining / seg)
          return [pts[i - 1][0] + (pts[i][0] - pts[i - 1][0]) * f, pts[i - 1][1] + (pts[i][1] - pts[i - 1][1]) * f]
        }
        remaining -= seg
      }
      return pts[pts.length - 1]
    }

    let level = 0
    let frame = 0
    const started = performance.now()

    const draw = (now: number) => {
      const t = (now - started) / 1000
      const live = modeRef.current === 'live'
      const busy = modeRef.current === 'busy'
      // Speech RMS sits around 0.02–0.2; lift it onto a 0..1 scale and ease towards it.
      const goal = live ? Math.min(1, Math.sqrt(target.current) * 2.6) : 0
      level += (goal - level) * (goal > level ? 0.35 : 0.12)

      ctx.clearRect(0, 0, width, height)
      ctx.lineJoin = 'round'
      ctx.lineCap = 'round'

      routes.forEach((pts, i) => {
        const total = lengthOf(pts)
        const amp = reduced ? 0 : level * (height * 0.2) * (1 - Math.abs(i - 2) * 0.16)
        ctx.beginPath()
        const steps = 56
        for (let s = 0; s <= steps; s++) {
          const f = s / steps
          const [x, y] = pointAt(pts, total, f)
          // A wave travelling left to right, pinned to zero at both ends.
          const wave = Math.sin(f * 15 - t * 9 + i * 0.7) * amp * Math.sin(Math.PI * f)
          if (s === 0) ctx.moveTo(x, y + wave)
          else ctx.lineTo(x, y + wave)
        }
        ctx.strokeStyle = '#315cfd'
        ctx.globalAlpha = 0.55 + level * 0.35
        ctx.lineWidth = 1.25
        ctx.stroke()
      })

      if ((live || busy) && !reduced) {
        const pts = routes[2]
        const total = lengthOf(pts)
        const head = (t * (busy ? 0.9 : 0.55)) % 1.25 // overshoot so the pulse leaves before it returns
        ctx.beginPath()
        let begun = false
        for (let s = 0; s <= 14; s++) {
          const f = head - 0.12 + (s / 14) * 0.12
          if (f < 0 || f > 1) continue
          const [x, y] = pointAt(pts, total, f)
          const wave = Math.sin(f * 15 - t * 9 + 1.4) * level * (height * 0.2) * Math.sin(Math.PI * f)
          if (!begun) {
            ctx.moveTo(x, y + wave)
            begun = true
          } else ctx.lineTo(x, y + wave)
        }
        ctx.strokeStyle = '#a8c7ff'
        ctx.globalAlpha = 1
        ctx.lineWidth = 2.25
        ctx.stroke()
      }
      ctx.globalAlpha = 1
      if (!(reduced && !live)) frame = requestAnimationFrame(draw)
    }
    frame = requestAnimationFrame(draw)
    return () => cancelAnimationFrame(frame)
  }, [width, height, mode])

  return <canvas ref={canvasRef} className="signal-meter" style={{ width, height }} aria-hidden="true" />
}
