import { describe, expect, it } from 'vitest'
import { cutText, isCodeTool, summarizeCode, toolTitle } from './toolSummary'
import { rawLogFileName, rawLogJson } from './rawLog'
import { highlightJs } from './highlight'
import type { ChatLog } from '../types'

describe('toolTitle', () => {
  it('lists the commands and file edits in order', () => {
    const code = "await fc.edit('ring.scad', 'a', 'b')\nprint(await fc('check --deep'))\nawait fc(\"src cat\")"
    expect(toolTitle(code)).toBe('edit ring.scad · check · src cat')
  })
  it('folds repeats and skips dynamic commands', () => {
    const code = "for (const v of ['top','side']) await fc('shot --view ' + v)\nawait fc(`${x}`)\nawait fc('shot')"
    expect(toolTitle(code)).toBe('shot ×2')
    expect(summarizeCode(code)).toEqual([{ label: 'shot', count: 2 }])
  })
  it('falls back to the first line', () => {
    expect(toolTitle('const x = 1\nprint(x)')).toBe('const x = 1')
  })
  it('knows the code tool', () => {
    expect(isCodeTool('mcp__fc__code')).toBe(true)
    expect(isCodeTool('exec_fc')).toBe(false)
  })
})

describe('cutText', () => {
  it('keeps short text and cuts long text at a line', () => {
    expect(cutText('abc', 10)).toEqual({ text: 'abc', cut: false })
    const long = 'aaaa\nbbbb\ncccc\ndddd'
    expect(cutText(long, 12)).toEqual({ text: 'aaaa\nbbbb', cut: true })
  })
})

describe('highlightJs', () => {
  it('keeps every character and colours keywords', () => {
    const code = "const a = fc('x') // hi"
    const spans = highlightJs(code)
    expect(spans.map((s) => s.text).join('')).toBe(code)
    expect(spans.find((s) => s.text === 'const')?.cls).toBe('tk-kw')
  })
})

describe('rawLogJson', () => {
  const chat: ChatLog = {
    id: 'c1',
    title: 'Un inel / simplu!',
    updated: 1,
    summary: 'kept',
    context: { engine: 'claude', used: 5, window: 10 },
    messages: [
      { id: 'u', role: 'user', text: 'hi', files: [{ name: 'a.png', mime: 'image/png', data: 'AAAA' }] },
      { id: 'a', role: 'assistant', text: 'ok', tools: [{ id: 't', name: 'code', input: "fc('check')", output: [{ type: 'text', text: 'fine' }, { type: 'image', mime: 'image/png', data: 'AAAAAAAA' }], error: false, done: true }] },
    ],
  }
  it('keeps the tool code, results, usage and names pictures without bytes', () => {
    const back = JSON.parse(rawLogJson(chat, { name: 'fc', exportedAt: 'x' }))
    expect(back.messages[1].tools[0].input).toBe("fc('check')")
    expect(back.messages[1].tools[0].result[0]).toEqual({ type: 'text', text: 'fine' })
    expect(back.messages[1].tools[0].result[1].bytes).toBe(6)
    expect(back.messages[0].files[0]).toEqual({ name: 'a.png', mime: 'image/png', bytes: 3 })
    expect(back.conversation.usage.used).toBe(5)
    expect(back.conversation.compactionSummary).toBe('kept')
  })
  it('makes a safe file name', () => {
    expect(rawLogFileName(chat)).toBe('fc-chat-Un-inel-simplu.json')
    expect(rawLogFileName({ ...chat, title: '' })).toBe('fc-chat-c1.json')
  })
})
