import { parse } from 'smol-toml'
import { printerDefSchema, type PrinterDef } from './printer'
import type { Resin } from './resin'

/** What a settings file holds. Formats: Encrust machine/resin TOML, and Owl's own JSON (one object or a list). */
export type Found = { printers: PrinterDef[]; resins: Resin[] }

const slug = (s: string) =>
  s
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-|-$/g, '')

type Obj = Record<string, unknown>
const num = (v: unknown) => (typeof v === 'number' && Number.isFinite(v) ? v : undefined)

/** An Encrust machine profile (`encrust profiles show <id>`). */
export function printerFromToml(text: string, source?: string): PrinterDef {
  const t = parse(text) as Obj
  const bv = t.build_volume as Obj | undefined
  const d = (t.display as Obj | undefined) ?? {}
  const [x, y, z] = [num(bv?.x), num(bv?.y), num(bv?.z)]
  if (x === undefined || y === undefined || z === undefined)
    throw new Error('no [build_volume] x/y/z in the printer file')
  const name = String(t.machine_name ?? [t.manufacturer, t.name].filter(Boolean).join(' '))
  if (!name) throw new Error('the printer file has no name')
  return printerDefSchema.parse({
    id: slug(name),
    name,
    bed: [x, y, z],
    plate: [num(d.width_mm) ?? x, num(d.height_mm) ?? y],
    toml: text,
    output: typeof t.output === 'string' ? t.output : undefined,
    source,
  })
}

const RESIN_KEYS: [keyof Resin, string[]][] = [
  ['layerHeight', ['layerHeight', 'layer_height_mm', 'layer_height']],
  ['exposure', ['exposure', 'exposure_s', 'exposure_time', 'normal_exposure_time']],
  ['bottomExposure', ['bottomExposure', 'bottom_exposure_s', 'bottom_exposure_time']],
  ['bottomLayers', ['bottomLayers', 'bottom_layers', 'bottom_layer_count']],
  ['liftDistance', ['liftDistance', 'lift_distance_mm', 'lift_distance']],
  ['liftSpeed', ['liftSpeed', 'lift_speed_mm_min', 'lift_speed']],
  ['retractSpeed', ['retractSpeed', 'retract_speed_mm_min', 'retract_speed']],
]

/** One resin from an object with our keys or Encrust's (missing numbers fall back to `base`, so a partial file works). */
export function resinFrom(o: Obj, base: Resin, fallbackName?: string): Resin {
  const name = typeof o.name === 'string' && o.name ? o.name : fallbackName
  if (!name) throw new Error('the resin has no name')
  const out: Resin = { ...base, name }
  let any = false
  for (const [k, keys] of RESIN_KEYS) {
    const v = keys.map((key) => num(o[key])).find((x) => x !== undefined)
    if (v !== undefined) {
      ;(out[k] as number) = v
      any = true
    }
  }
  if (!any) throw new Error(`no exposure/layer numbers found for resin ${name}`)
  return out
}

/**
 * PrusaSlicer's vendor bundles (`PrusaResearch.ini`, ...): the `[sla_material:NAME]` sections are resins (layer height
 * and the two exposures; bottom layer count, lift and speeds are not in them, so those stay for the user to set).
 * `inherits` is followed, `*common*` sections are only parents.
 */
export function resinsFromIni(text: string, base: Resin): Resin[] {
  const sections = new Map<string, Obj>()
  let cur: Obj | null = null
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim()
    if (!line || line.startsWith('#') || line.startsWith(';')) continue
    const head = /^\[(.+)\]$/.exec(line)
    if (head) {
      cur = {}
      sections.set(head[1]!, cur)
    } else if (cur) {
      const eq = line.indexOf('=')
      if (eq > 0) cur[line.slice(0, eq).trim()] = line.slice(eq + 1).trim()
    }
  }
  const resolve = (o: Obj, depth = 0): Obj => {
    const parents = typeof o.inherits === 'string' && depth < 6 ? o.inherits.split(';').map((x) => x.trim()) : []
    const merged: Obj = {}
    for (const par of parents) {
      const q = sections.get(`sla_material:${par}`) ?? sections.get(`printer:${par}`)
      if (q) Object.assign(merged, resolve(q, depth + 1))
    }
    return Object.assign(merged, o)
  }
  const out: Resin[] = []
  for (const [head, o] of sections) {
    if (!head.startsWith('sla_material:')) continue
    const name = head.slice('sla_material:'.length)
    if (name.startsWith('*')) continue
    const m = resolve(o)
    const n = (k: string) => {
      const v = Number.parseFloat(String(m[k] ?? ''))
      return Number.isFinite(v) ? v : undefined
    }
    const r: Resin = { ...base, name }
    const [h, e, b] = [n('initial_layer_height') ?? n('layer_height'), n('exposure_time'), n('initial_exposure_time')]
    if (e === undefined) continue
    if (h !== undefined) r.layerHeight = h
    r.exposure = e
    if (b !== undefined) r.bottomExposure = b
    out.push(r)
  }
  return out
}

const isObj = (v: unknown): v is Obj => typeof v === 'object' && v !== null && !Array.isArray(v)

/** Reads a settings file of any supported kind; throws a message that says what was expected. */
export function readSettingsFile(text: string, base: Resin, source?: string): Found {
  const found: Found = { printers: [], resins: [] }
  if (/^\s*\[sla_material:/m.test(text) || /^\s*\[sla_print:/m.test(text)) {
    found.resins.push(...resinsFromIni(text, base))
    if (!found.resins.length) throw new Error('the .ini file holds no [sla_material:...] with exposure_time')
    return found
  }
  let json: unknown
  try {
    json = JSON.parse(text)
  } catch {
    json = undefined
  }
  if (json !== undefined) {
    const bundle = isObj(json) && (Array.isArray(json.printers) || Array.isArray(json.resins))
    const items: unknown[] = bundle
      ? [
          ...(((json as Obj).printers as unknown[] | undefined) ?? []),
          ...(((json as Obj).resins as unknown[] | undefined) ?? []),
        ]
      : Array.isArray(json)
        ? json
        : [json]
    for (const o of items) {
      if (!isObj(o)) throw new Error('expected objects (printers have `bed`, resins have exposure numbers)')
      if (o.bed) found.printers.push(printerDefSchema.parse({ ...o, source }))
      else found.resins.push(resinFrom(o, base))
    }
  } else {
    let t: Obj
    try {
      t = parse(text) as Obj
    } catch (e) {
      throw new Error(`not JSON or TOML: ${(e as Error).message.split('\n')[0]}`)
    }
    if (t.build_volume) found.printers.push(printerFromToml(text, source))
    else found.resins.push(resinFrom(t, base))
  }
  if (!found.printers.length && !found.resins.length)
    throw new Error('found no printer (needs [build_volume]) and no resin (needs exposure) in the file')
  return found
}
