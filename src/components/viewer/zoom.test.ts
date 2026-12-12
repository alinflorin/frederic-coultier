import { describe, expect, it } from 'vitest'
import { wheelFactor, zoomToward } from './zoom'

describe('zoomToward', () => {
  it('keeps the point fixed and scales the distance', () => {
    const r = zoomToward([0, -10, 0], [0, 0, 0], [3, 0, 0], 0.5, 10, 1, 100)
    expect(r.factor).toBe(0.5)
    expect(r.pos).toEqual([1.5, -5, 0])
    expect(r.target).toEqual([1.5, 0, 0])
  })
  it('respects the distance limits', () => {
    const r = zoomToward([0, -10, 0], [0, 0, 0], [0, 0, 0], 0.01, 10, 4, 100)
    expect(r.factor).toBeCloseTo(0.4)
    const far = zoomToward([0, -10, 0], [0, 0, 0], [0, 0, 0], 100, 10, 1, 50)
    expect(far.factor).toBeCloseTo(5)
  })
  it('zooms out away from the point', () => {
    const r = zoomToward([0, -10, 0], [0, 0, 0], [2, 0, 0], 2, 10, 1, 100)
    expect(r.target).toEqual([-2, 0, 0])
  })
})

describe('wheelFactor', () => {
  it('goes in for a negative delta and out for a positive one', () => {
    expect(wheelFactor(-100, 0, false)).toBeLessThan(1)
    expect(wheelFactor(100, 0, false)).toBeGreaterThan(1)
    expect(wheelFactor(1, 1, false)).toBeCloseTo(wheelFactor(16, 0, false))
  })
})
