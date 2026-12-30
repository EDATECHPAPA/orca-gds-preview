export type LayerStyle = {
  name?: string
  fillColor: string
  outlineColor: string
  fillOpacity: number
  outlineOpacity: number
  visible?: boolean
}

export type ParsedStyleSheet = {
  exact: Map<string, LayerStyle>
  wildcard: Map<string, LayerStyle>
  count: number
  format: 'lyp' | 'json'
}

export const DEFAULT_FILL_OPACITY = 0.35
export const DEFAULT_OUTLINE_OPACITY = 1.0

function clamp01(n: number): number {
  return Math.max(0, Math.min(1, n))
}

export function normalizeHexColor(raw?: string | null): { hex: string; alpha?: number } | null {
  if (!raw) return null
  const s = raw.trim().replace(/^#/, '')
  if (/^[0-9a-fA-F]{3}$/.test(s)) {
    const hex = '#' + s[0] + s[0] + s[1] + s[1] + s[2] + s[2]
    return { hex: hex.toLowerCase() }
  }
  if (/^[0-9a-fA-F]{6}$/.test(s)) {
    return { hex: '#' + s.toLowerCase() }
  }
  if (/^[0-9a-fA-F]{8}$/.test(s)) {
    // KLayout #aarrggbb format
    const alpha = parseInt(s.slice(0, 2), 16) / 255
    const hex = '#' + s.slice(2).toLowerCase()
    return { hex, alpha }
  }
  return null
}

function decodeXmlEntities(text: string): string {
  return text
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&quot;/g, '"')
    .replace(/&apos;/g, "'")
    .replace(/&#x([0-9a-fA-F]+);/g, (_, hex) => String.fromCodePoint(parseInt(hex, 16)))
    .replace(/&#(\d+);/g, (_, dec) => String.fromCodePoint(parseInt(dec, 10)))
    .replace(/&amp;/g, '&')
}

function parseSourceTargets(source: string): { exact: string[]; wildcard: string[] } {
  const exact: string[] = []
  const wildcard: string[] = []
  for (const part of source.split(',')) {
    const cleaned = part.trim().replace(/@.*$/, '').trim()
    if (!cleaned) continue

    // Matches "1/0", "1:0", "1/*", "1/0-3", or "Metal1 1/0"
    const pairMatch = cleaned.match(/(-?\d+)\s*[/:\.]\s*(\*|-?\d+(?:\s*-\s*-?\d+)?)\s*$/)
    if (pairMatch) {
      const layer = Number(pairMatch[1])
      const dtPart = pairMatch[2].trim()
      if (!Number.isFinite(layer)) continue
      if (dtPart === '*') {
        wildcard.push(`${layer}:*`)
      } else if (/^-?\d+\s*-\s*-?\d+$/.test(dtPart)) {
        const [a, b] = dtPart.split('-').map(s => Number(s.trim()))
        const lo = Math.min(a, b), hi = Math.max(a, b)
        if (hi - lo <= 256) {
          for (let d = lo; d <= hi; d++) exact.push(`${layer}:${d}`)
        }
      } else {
        const dt = Number(dtPart)
        if (Number.isFinite(dt)) exact.push(`${layer}:${dt}`)
      }
      continue
    }

    // Matches standalone layer number like "10" or "M1 10"
    const singleMatch = cleaned.match(/(?:^|\s)(-?\d+)\s*$/)
    if (singleMatch) {
      const layer = Number(singleMatch[1])
      if (Number.isFinite(layer)) exact.push(`${layer}:0`)
    }
  }
  return { exact, wildcard }
}

/** Extract all `<properties>...</properties>` blocks (including nested ones inside `<group-members>`). */
function extractPropertiesBlocks(xml: string): string[] {
  const stripped = xml
    .replace(/<!--[\s\S]*?-->/g, '')
    .replace(/<!\[CDATA\[([\s\S]*?)\]\]>/g, '$1')
  const blocks: string[] = []
  const tagRe = /<\/?properties(?:\s[^>]*)?>/gi
  const stack: number[] = []
  let match: RegExpExecArray | null
  while ((match = tagRe.exec(stripped)) !== null) {
    const tag = match[0]
    if (tag.startsWith('</')) {
      const start = stack.pop()
      if (start !== undefined) {
        blocks.push(stripped.slice(start, match.index))
      }
    } else if (!tag.endsWith('/>')) {
      stack.push(match.index + tag.length)
    }
  }
  return blocks
}

function readDirectXmlTag(block: string, tagName: string): string | undefined {
  // Remove nested <group-members> or nested <properties> so parent tags don't read child values.
  const withoutNested = block
    .replace(/<group-members(?:\s[^>]*)?>[\s\S]*?<\/group-members>/gi, '')
    .replace(/<properties(?:\s[^>]*)?>[\s\S]*?<\/properties>/gi, '')
  const re = new RegExp(`<${tagName}(?:\\s[^>]*)?>([\\s\\S]*?)<\\/${tagName}>`, 'i')
  const m = withoutNested.match(re)
  return m ? decodeXmlEntities(m[1]).trim() : undefined
}

export function parseLypStyles(xml: string): ParsedStyleSheet {
  if (!/<(?:layer-properties|properties)\b/i.test(xml)) {
    throw new Error('Invalid KLayout .lyp XML: missing <layer-properties> or <properties>.')
  }
  const exact = new Map<string, LayerStyle>()
  const wildcard = new Map<string, LayerStyle>()
  const blocks = extractPropertiesBlocks(xml)

  for (const block of blocks) {
    const source = readDirectXmlTag(block, 'source')
    if (!source) continue
    const targets = parseSourceTargets(source)
    if (!targets.exact.length && !targets.wildcard.length) continue

    const fillRaw = readDirectXmlTag(block, 'fill-color')
    const frameRaw = readDirectXmlTag(block, 'frame-color')
    const fillParsed = normalizeHexColor(fillRaw)
    const frameParsed = normalizeHexColor(frameRaw)
    const dither = (readDirectXmlTag(block, 'dither-pattern') ?? '').toUpperCase()
    const transparent = (readDirectXmlTag(block, 'transparent') ?? '').toLowerCase() === 'true'
    const widthRaw = readDirectXmlTag(block, 'width')
    const opacityRaw = readDirectXmlTag(block, 'opacity')
    const visibleRaw = readDirectXmlTag(block, 'visible')?.toLowerCase()
    const nameRaw = readDirectXmlTag(block, 'name')

    const fillColor = fillParsed?.hex ?? frameParsed?.hex ?? '#ffffff'
    const outlineColor = frameParsed?.hex ?? fillParsed?.hex ?? fillColor

    let fillOpacity = fillParsed?.alpha ?? DEFAULT_FILL_OPACITY
    if (dither === 'I1' || (fillRaw !== undefined && fillRaw === '' && frameParsed)) {
      fillOpacity = 0
    } else if (dither === 'I0') {
      fillOpacity = fillParsed?.alpha ?? 0.65
    }
    if (transparent && fillOpacity > 0) {
      fillOpacity = Math.min(fillOpacity, 0.25)
    }
    if (opacityRaw !== undefined && opacityRaw !== '') {
      const parsed = Number(opacityRaw)
      if (Number.isFinite(parsed)) fillOpacity = clamp01(parsed)
    }

    let outlineOpacity = frameParsed?.alpha ?? DEFAULT_OUTLINE_OPACITY
    if (widthRaw !== undefined && widthRaw !== '' && Number(widthRaw) === 0) {
      outlineOpacity = 0
    } else if (frameRaw !== undefined && frameRaw === '' && fillParsed) {
      outlineOpacity = 0
    }

    const visible = visibleRaw === 'false' ? false : visibleRaw === 'true' ? true : undefined
    const name = nameRaw ? nameRaw : undefined

    const style: LayerStyle = {
      ...(name ? { name } : {}),
      fillColor,
      outlineColor,
      fillOpacity: clamp01(fillOpacity),
      outlineOpacity: clamp01(outlineOpacity),
      ...(visible !== undefined ? { visible } : {}),
    }

    for (const k of targets.exact) exact.set(k, style)
    for (const k of targets.wildcard) wildcard.set(k, style)
  }

  return {
    exact,
    wildcard,
    count: exact.size + wildcard.size,
    format: 'lyp',
  }
}

function parseJsonStyleEntry(raw: unknown): LayerStyle | null {
  if (typeof raw === 'string') {
    const parsed = normalizeHexColor(raw)
    if (!parsed) return null
    return {
      fillColor: parsed.hex,
      outlineColor: parsed.hex,
      fillOpacity: parsed.alpha ?? DEFAULT_FILL_OPACITY,
      outlineOpacity: DEFAULT_OUTLINE_OPACITY,
    }
  }
  if (!raw || typeof raw !== 'object') return null
  const obj = raw as Record<string, unknown>
  const fillSource =
    typeof obj.fillColor === 'string' ? obj.fillColor :
    typeof obj.fill === 'string' ? obj.fill :
    typeof obj.color === 'string' ? obj.color :
    undefined
  const outlineSource =
    typeof obj.outlineColor === 'string' ? obj.outlineColor :
    typeof obj.frameColor === 'string' ? obj.frameColor :
    typeof obj.strokeColor === 'string' ? obj.strokeColor :
    typeof obj.outline === 'string' ? obj.outline :
    undefined

  const fillParsed = normalizeHexColor(fillSource)
  const outlineParsed = normalizeHexColor(outlineSource)
  if (!fillParsed && !outlineParsed && typeof obj.opacity !== 'number' && typeof obj.fillOpacity !== 'number' && typeof obj.outline !== 'boolean') {
    return null
  }

  const fillColor = fillParsed?.hex ?? outlineParsed?.hex ?? '#ffffff'
  const outlineColor = outlineParsed?.hex ?? fillParsed?.hex ?? fillColor

  let fillOpacity = fillParsed?.alpha ?? DEFAULT_FILL_OPACITY
  if (typeof obj.fillOpacity === 'number' && Number.isFinite(obj.fillOpacity)) {
    fillOpacity = clamp01(obj.fillOpacity)
  } else if (typeof obj.opacity === 'number' && Number.isFinite(obj.opacity)) {
    fillOpacity = clamp01(obj.opacity)
  } else if (typeof obj.alpha === 'number' && Number.isFinite(obj.alpha)) {
    fillOpacity = clamp01(obj.alpha)
  } else if (obj.fill === false) {
    fillOpacity = 0
  }

  let outlineOpacity = outlineParsed?.alpha ?? DEFAULT_OUTLINE_OPACITY
  if (obj.outline === false) {
    outlineOpacity = 0
  } else if (typeof obj.outlineOpacity === 'number' && Number.isFinite(obj.outlineOpacity)) {
    outlineOpacity = clamp01(obj.outlineOpacity)
  } else if (typeof obj.strokeOpacity === 'number' && Number.isFinite(obj.strokeOpacity)) {
    outlineOpacity = clamp01(obj.strokeOpacity)
  } else if (typeof obj.outline === 'number' && Number.isFinite(obj.outline)) {
    outlineOpacity = clamp01(obj.outline)
  }

  const name = typeof obj.name === 'string' && obj.name.trim() ? obj.name.trim() : undefined
  const visible = typeof obj.visible === 'boolean' ? obj.visible : undefined

  return {
    ...(name ? { name } : {}),
    fillColor,
    outlineColor,
    fillOpacity,
    outlineOpacity,
    ...(visible !== undefined ? { visible } : {}),
  }
}

export function parseJsonStyles(text: string): ParsedStyleSheet {
  let data: unknown
  try {
    data = JSON.parse(text)
  } catch (e) {
    throw new Error(`Invalid JSON layer style: ${e instanceof Error ? e.message : String(e)}`)
  }

  const exact = new Map<string, LayerStyle>()
  const wildcard = new Map<string, LayerStyle>()

  const addForSource = (source: string, style: LayerStyle | null) => {
    if (!style) return
    const targets = parseSourceTargets(source)
    for (const k of targets.exact) exact.set(k, style)
    for (const k of targets.wildcard) wildcard.set(k, style)
  }

  const ingestArray = (arr: unknown[]) => {
    for (const item of arr) {
      if (!item || typeof item !== 'object') continue
      const obj = item as Record<string, unknown>
      const style = parseJsonStyleEntry(obj)
      if (!style) continue
      if (typeof obj.source === 'string') {
        addForSource(obj.source, style)
      } else if (typeof obj.key === 'string') {
        addForSource(obj.key, style)
      } else if (typeof obj.layer === 'number' || typeof obj.layer === 'string') {
        const dt = obj.datatype === undefined || obj.datatype === null ? 0 : obj.datatype
        addForSource(`${obj.layer}:${dt}`, style)
      }
    }
  }

  if (Array.isArray(data)) {
    ingestArray(data)
  } else if (data && typeof data === 'object') {
    const root = data as Record<string, unknown>
    if (Array.isArray(root.layers)) {
      ingestArray(root.layers)
    } else if (root.layers && typeof root.layers === 'object') {
      for (const [key, value] of Object.entries(root.layers as Record<string, unknown>)) {
        addForSource(key, parseJsonStyleEntry(value))
      }
    } else {
      for (const [key, value] of Object.entries(root)) {
        addForSource(key, parseJsonStyleEntry(value))
      }
    }
  } else {
    throw new Error('Invalid JSON layer style: expected an object or array.')
  }

  return {
    exact,
    wildcard,
    count: exact.size + wildcard.size,
    format: 'json',
  }
}

export function parseLayerStyleFile(content: string, filename = ''): ParsedStyleSheet {
  const lower = filename.toLowerCase()
  const trimmed = content.trimStart()
  if (lower.endsWith('.lyp') || lower.endsWith('.xml') || trimmed.startsWith('<')) {
    return parseLypStyles(content)
  }
  return parseJsonStyles(content)
}

export function resolveLayerStyle(
  key: string,
  defaultColor: string,
  sheet?: ParsedStyleSheet | null,
): LayerStyle {
  if (sheet) {
    const direct = sheet.exact.get(key)
    if (direct) return direct
    const sep = key.indexOf(':')
    if (sep >= 0) {
      const wild = sheet.wildcard.get(`${key.slice(0, sep)}:*`)
      if (wild) return wild
    }
  }
  return {
    fillColor: defaultColor,
    outlineColor: defaultColor,
    fillOpacity: DEFAULT_FILL_OPACITY,
    outlineOpacity: DEFAULT_OUTLINE_OPACITY,
  }
}
