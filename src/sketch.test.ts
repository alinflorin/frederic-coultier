import { describe, expect, it } from 'vitest'
import { addStroke, clear, emptyHistory, paperSize, redo, undo, type SketchStroke } from './sketch'

const s = (n: number): SketchStroke => ({ tool: 'pen', width: n, color: '#1d4ed8', points: [[n, n]] })

describe('sketch history', () => {
  it('undoes and redoes strokes in order', () => {
    let h = addStroke(addStroke(emptyHistory, s(1)), s(2))
    h = undo(h)
    expect(h.done.map((x) => x.width)).toEqual([1])
    h = redo(h)
    expect(h.done.map((x) => x.width)).toEqual([1, 2])
    expect(redo(h)).toBe(h)
    expect(undo(emptyHistory)).toBe(emptyHistory)
  })

  it('drops the redo stack on a new stroke', () => {
    const h = addStroke(undo(addStroke(emptyHistory, s(1))), s(2))
    expect(h.undone).toEqual([])
  })

  it('clears, and redo brings the strokes back one at a time', () => {
    let h = addStroke(addStroke(emptyHistory, s(1)), s(2))
    h = clear(h)
    expect(h.done).toEqual([])
    h = redo(redo(h))
    expect(h.done.map((x) => x.width)).toEqual([1, 2])
  })

  it('picks portrait paper on tall screens', () => {
    expect(paperSize(400, 800)).toEqual({ w: 1200, h: 1600 })
    expect(paperSize(1200, 800)).toEqual({ w: 1600, h: 1200 })
  })
})
