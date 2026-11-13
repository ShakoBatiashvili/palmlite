// Text helpers. Live typing turns each change in a text field into "delete N,
// insert S" against the end of the text, which is where the Mac's caret is.

const segmenter = typeof Intl !== 'undefined' && 'Segmenter' in Intl ? new Intl.Segmenter(undefined, { granularity: 'grapheme' }) : null

/** User-perceived characters; one Delete key press removes one of these. */
export function graphemes(text: string): string[] {
  if (segmenter) return Array.from(segmenter.segment(text), (s) => s.segment)
  return Array.from(text)
}

/** The most UTF-8 bytes the Mac types from one `text` or `edit` message. */
export const MAX_TEXT_BYTES = 4096

const encoder = new TextEncoder()

/** Whether the Mac would refuse `text` as too long to type at once. */
export function tooLong(text: string): boolean {
  // Each UTF-16 unit is at most 3 bytes of UTF-8, so short text needs no encoding.
  return text.length * 3 > MAX_TEXT_BYTES && encoder.encode(text).length > MAX_TEXT_BYTES
}

/** A field the on-screen keyboard types into. */
export function isTextField(el: Element | null): boolean {
  if (el instanceof HTMLTextAreaElement) return true
  if (el instanceof HTMLInputElement) return !['checkbox', 'radio', 'button', 'range', 'submit', 'reset', 'color', 'file'].includes(el.type)
  return el instanceof HTMLElement && el.isContentEditable
}

export function diff(previous: string, next: string): { delete: number; insert: string } {
  const a = graphemes(previous)
  const b = graphemes(next)
  let common = 0
  while (common < a.length && common < b.length && a[common] === b[common]) common++
  return { delete: a.length - common, insert: b.slice(common).join('') }
}
