import { describe, expect, it } from 'vitest'
import { diff, MAX_TEXT_BYTES, tooLong } from '../src/lib/text'

describe('text the Mac accepts', () => {
  it('counts UTF-8 bytes, as the Mac does', () => {
    expect(tooLong('a'.repeat(MAX_TEXT_BYTES))).toBe(false)
    expect(tooLong('a'.repeat(MAX_TEXT_BYTES + 1))).toBe(true)
    // é is two bytes, 😀 four: fewer characters than bytes.
    expect(tooLong('é'.repeat(MAX_TEXT_BYTES / 2))).toBe(false)
    expect(tooLong('é'.repeat(MAX_TEXT_BYTES / 2 + 1))).toBe(true)
    expect(tooLong('😀'.repeat(MAX_TEXT_BYTES / 4 + 1))).toBe(true)
  })
})

describe('live typing changes', () => {
  it('deletes and inserts against the end of the text', () => {
    expect(diff('hello', 'help')).toEqual({ delete: 2, insert: 'p' })
    expect(diff('', 'hi')).toEqual({ delete: 0, insert: 'hi' })
    expect(diff('a👍🏽', 'a')).toEqual({ delete: 1, insert: '' })
  })
})
