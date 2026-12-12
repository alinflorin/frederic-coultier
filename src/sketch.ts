/** The sketch pad's model: pencil strokes on paper, kept as vectors so they can be undone/redone and redrawn. */

export type SketchTool = 'pen' | 'eraser' | 'line' | 'rect' | 'ellipse'
export type Point = [number, number]
export type SketchStroke = { tool: SketchTool; width: number; color: string; points: Point[] }

export const PENCIL_BLUE = '#1d4ed8'
/** Quick colours next to the custom picker: pencil blue first, then graphite, red, green, orange, purple. */
export const SWATCHES = [PENCIL_BLUE, '#111827', '#dc2626', '#16a34a', '#ea580c', '#9333ea']
export const PAPER = '#ffffff'
export const GRID_STEP = 40

export type SketchHistory = { done: SketchStroke[]; undone: SketchStroke[] }
export const emptyHistory: SketchHistory = { done: [], undone: [] }

/** A new stroke clears the redo stack. */
export const addStroke = (h: SketchHistory, s: SketchStroke): SketchHistory => ({ done: [...h.done, s], undone: [] })
export const undo = (h: SketchHistory): SketchHistory =>
  h.done.length ? { done: h.done.slice(0, -1), undone: [...h.undone, h.done[h.done.length - 1]!] } : h
export const redo = (h: SketchHistory): SketchHistory =>
  h.undone.length ? { done: [...h.done, h.undone[h.undone.length - 1]!], undone: h.undone.slice(0, -1) } : h
/** Clearing can itself be undone: the old strokes move to the redo stack (in order, so redo brings them back one by one). */
export const clear = (h: SketchHistory): SketchHistory =>
  h.done.length ? { done: [], undone: [...h.undone, ...[...h.done].reverse()] } : h

/** Paper size: portrait on tall screens, landscape otherwise. */
export const paperSize = (viewportW: number, viewportH: number): { w: number; h: number } =>
  viewportH > viewportW ? { w: 1200, h: 1600 } : { w: 1600, h: 1200 }

/** The shape's two corner points (first and last of the drag). */
const ends = (s: SketchStroke): [Point, Point] => [s.points[0]!, s.points[s.points.length - 1]!]

/**
 * Paint paper (and optional grid), then the ink. The ink goes on a transparent layer first so the eraser really
 * removes ink (and leaves the grid and paper alone).
 */
export function paint(g: CanvasRenderingContext2D, w: number, h: number, strokes: SketchStroke[], grid: boolean) {
  g.globalCompositeOperation = 'source-over'
  g.fillStyle = PAPER
  g.fillRect(0, 0, w, h)
  if (grid) {
    g.strokeStyle = '#dbeafe'
    g.lineWidth = 1
    g.beginPath()
    for (let x = GRID_STEP; x < w; x += GRID_STEP) {
      g.moveTo(x + 0.5, 0)
      g.lineTo(x + 0.5, h)
    }
    for (let y = GRID_STEP; y < h; y += GRID_STEP) {
      g.moveTo(0, y + 0.5)
      g.lineTo(w, y + 0.5)
    }
    g.stroke()
  }
  const ink = document.createElement('canvas')
  ink.width = w
  ink.height = h
  const ig = ink.getContext('2d')
  if (!ig) return
  ig.lineCap = 'round'
  ig.lineJoin = 'round'
  for (const s of strokes) paintStroke(ig, s)
  g.drawImage(ink, 0, 0)
}

export function paintStroke(g: CanvasRenderingContext2D, s: SketchStroke) {
  if (!s.points.length) return
  g.globalCompositeOperation = s.tool === 'eraser' ? 'destination-out' : 'source-over'
  g.strokeStyle = s.tool === 'eraser' ? '#000' : s.color
  g.lineWidth = s.tool === 'eraser' ? s.width * 4 : s.width
  g.beginPath()
  if (s.tool === 'line' || s.tool === 'rect' || s.tool === 'ellipse') {
    const [a, b] = ends(s)
    if (s.tool === 'line') {
      g.moveTo(a[0], a[1])
      g.lineTo(b[0], b[1])
    } else if (s.tool === 'rect') {
      g.rect(Math.min(a[0], b[0]), Math.min(a[1], b[1]), Math.abs(b[0] - a[0]), Math.abs(b[1] - a[1]))
    } else {
      g.ellipse(
        (a[0] + b[0]) / 2,
        (a[1] + b[1]) / 2,
        Math.abs(b[0] - a[0]) / 2,
        Math.abs(b[1] - a[1]) / 2,
        0,
        0,
        Math.PI * 2,
      )
    }
  } else if (s.points.length === 1) {
    g.moveTo(s.points[0]![0], s.points[0]![1])
    g.lineTo(s.points[0]![0] + 0.01, s.points[0]![1])
  } else {
    // smooth the freehand line through the midpoints of the samples
    const p = s.points
    g.moveTo(p[0]![0], p[0]![1])
    for (let i = 1; i < p.length - 1; i++) {
      g.quadraticCurveTo(p[i]![0], p[i]![1], (p[i]![0] + p[i + 1]![0]) / 2, (p[i]![1] + p[i + 1]![1]) / 2)
    }
    g.lineTo(p[p.length - 1]![0], p[p.length - 1]![1])
  }
  g.stroke()
}
