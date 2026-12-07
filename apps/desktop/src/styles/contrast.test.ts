import { describe, expect, it } from 'vitest';
import tokensCss from '../../../../docs/design/tokens.css?raw';
import sharedCss from './shared.css?raw';

/**
 * Pins the WCAG contrast of the design tokens (#354): 4.5:1 for text, 3:1 for the parts
 * of the interface that are not text (the focus ring). The ratios are computed from
 * `docs/design/tokens.css` itself, the file the app imports, so a change of a token that
 * breaks one is caught here. Surfaces are taken opaque (the "reduce transparency" values
 * for the sheet and the frame), and a translucent tint is composited over what is under
 * it, as the browser does.
 */

type Rgb = [number, number, number];
interface Colour {
  rgb: Rgb;
  alpha: number;
}

const TEXT = 4.5;
const UI = 3;

// ---------- Tokens

function blocks(css: string): Map<string, Map<string, string>> {
  const map = new Map<string, Map<string, string>>();
  const plain = css.replace(/\/\*[\s\S]*?\*\//g, '');
  for (const rule of plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    const vars = new Map<string, string>();
    for (const declaration of (rule[2] ?? '').matchAll(/(--[\w-]+)\s*:\s*([^;]+);/g)) {
      vars.set(declaration[1] ?? '', (declaration[2] ?? '').trim());
    }
    map.set((rule[1] ?? '').trim().replace(/\s+/g, ' '), vars);
  }
  return map;
}

const TOKEN_BLOCKS = blocks(tokensCss);

function block(selector: string): Map<string, string> {
  const found = TOKEN_BLOCKS.get(selector);
  if (!found)
    throw new Error(`tokens.css has no ${selector}: ${[...TOKEN_BLOCKS.keys()].join(' // ')}`);
  return found;
}

/** The tokens in effect for a theme and an accent, with opaque surfaces. */
function tokens(theme: 'dark' | 'light', accent: string): Map<string, string> {
  return new Map([
    ...block('.t-app'),
    ...block(`.t-app.t-${theme}`),
    ...block(`.t-app.t-${theme}.t-opaque`),
    ...block(`.acc-${accent}`),
  ]);
}

function resolve(vars: Map<string, string>, name: string): string {
  const raw = vars.get(name);
  if (raw === undefined) throw new Error(`no token ${name}`);
  const substituted = raw.replace(/var\((--[\w-]+)\)/g, (_, inner: string) => resolve(vars, inner));
  return substituted.replace(/calc\(([^()]*)\)/g, (_, expression: string) => {
    if (!/^[\d.\s*+\-/]+$/.test(expression)) throw new Error(`cannot compute ${expression}`);
    return String(new Function(`return ${expression}`)());
  });
}

// ---------- Colour

function oklchToRgb(l: number, c: number, hue: number): Rgb {
  const h = (hue * Math.PI) / 180;
  const a = c * Math.cos(h);
  const b = c * Math.sin(h);
  const l_ = (l + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const m_ = (l - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s_ = (l - 0.0894841775 * a - 1.291485548 * b) ** 3;
  const linear = [
    4.0767416621 * l_ - 3.3077115913 * m_ + 0.2309699292 * s_,
    -1.2684380046 * l_ + 2.6097574011 * m_ - 0.3413193965 * s_,
    -0.0041960863 * l_ - 0.7034186147 * m_ + 1.707614701 * s_,
  ];
  return linear.map((v) => Math.min(1, Math.max(0, v))) as Rgb;
}

/** The colour of a token or an `oklch()` value; linear sRGB, clipped to the gamut. */
function parse(value: string): Colour {
  const match = /oklch\(\s*([\d.]+)\s+([\d.]+)\s+([\d.]+)(?:\s*\/\s*([\d.]+))?\s*\)/.exec(value);
  if (!match) throw new Error(`not an oklch colour: ${value}`);
  const [l, c, h, alpha] = match.slice(1).map(Number) as [number, number, number, number?];
  return { rgb: oklchToRgb(l, c, h), alpha: alpha ?? 1 };
}

function colour(vars: Map<string, string>, name: string): Colour {
  return parse(resolve(vars, name));
}

const encode = (v: number) => (v <= 0.0031308 ? 12.92 * v : 1.055 * v ** (1 / 2.4) - 0.055);
const decode = (v: number) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4);

/** `top` over `under`; browsers blend in the gamma-encoded sRGB values. */
function over(top: Colour, under: Colour, alpha = top.alpha): Colour {
  return {
    rgb: top.rgb.map((v, i) =>
      decode(encode(v) * alpha + encode(under.rgb[i] ?? 0) * (1 - alpha)),
    ) as Rgb,
    alpha: 1,
  };
}

function luminance({ rgb: [r, g, b] }: Colour): number {
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function ratio(a: Colour, b: Colour): number {
  const [light, dark] = [luminance(a), luminance(b)].sort((x, y) => y - x) as [number, number];
  return (light + 0.05) / (dark + 0.05);
}

// ---------- Pairs

const THEMES = ['light', 'dark'] as const;
const ACCENTS = ['lime', 'blue', 'purple', 'pink', 'red', 'orange', 'yellow', 'green', 'graphite'];

/** The red chip of *Recording*: the danger colour at the share `chip-live` gives it. */
function dangerChipShare(): number {
  const rule = /\.chip-live\s*\{[^}]*color-mix\(in oklch, var\(--danger\) (\d+)%/.exec(sharedCss);
  if (!rule?.[1]) throw new Error('chip-live has no tint of --danger');
  return Number(rule[1]) / 100;
}

describe.each(THEMES)('contrast, %s theme', (theme) => {
  const vars = tokens(theme, 'lime');
  const sheet = colour(vars, '--sheet');
  const frame = colour(vars, '--frame');
  const tile = over(colour(vars, '--panel'), sheet);
  const control = over(colour(vars, '--panel-2'), sheet);

  it('keeps the tertiary text readable on the sheet, tiles and controls', () => {
    const faint = colour(vars, '--faint');
    expect(ratio(faint, sheet)).toBeGreaterThanOrEqual(TEXT);
    expect(ratio(faint, tile)).toBeGreaterThanOrEqual(TEXT);
    expect(ratio(faint, control)).toBeGreaterThanOrEqual(TEXT);
  });

  it('keeps primary and secondary text readable', () => {
    for (const name of ['--ink', '--mute']) {
      expect(ratio(colour(vars, name), sheet)).toBeGreaterThanOrEqual(TEXT);
      expect(ratio(colour(vars, name), tile)).toBeGreaterThanOrEqual(TEXT);
    }
    for (const name of ['--fink', '--fmute']) {
      expect(ratio(colour(vars, name), frame)).toBeGreaterThanOrEqual(TEXT);
    }
  });

  it('keeps red text readable on the sheet and on the red chip', () => {
    const text = colour(vars, '--danger-t');
    const chip = over(colour(vars, '--danger'), sheet, dangerChipShare());
    expect(ratio(text, sheet)).toBeGreaterThanOrEqual(TEXT);
    expect(ratio(text, chip)).toBeGreaterThanOrEqual(TEXT);
  });

  it('keeps the text on the solid red of the recording controls readable', () => {
    expect(ratio(colour(vars, '--danger-ink'), colour(vars, '--danger'))).toBeGreaterThanOrEqual(
      TEXT,
    );
  });

  it('keeps the key hint on an accent fill readable', () => {
    for (const accent of ACCENTS) {
      const accentVars = tokens(theme, accent);
      const fill = colour(accentVars, '--acc');
      const hint = over(colour(accentVars, '--kbd-on-acc'), fill);
      expect(ratio(colour(accentVars, '--acc-ink'), hint), accent).toBeGreaterThanOrEqual(TEXT);
    }
  });

  it.each(ACCENTS)('has an accent text and a focus ring that read with the %s accent', (accent) => {
    const accentVars = tokens(theme, accent);
    const accentText = colour(accentVars, '--acc-t');
    // The ring is drawn in the accent text colour, outside the element, on the sheet or
    // on the sidebar frame.
    expect(resolve(accentVars, '--focus-ring')).toBe(resolve(accentVars, '--acc-t'));
    const ring = colour(accentVars, '--focus-ring');
    expect(ratio(ring, sheet), 'ring on the sheet').toBeGreaterThanOrEqual(UI);
    expect(ratio(ring, frame), 'ring on the frame').toBeGreaterThanOrEqual(UI);
    expect(ratio(accentText, sheet), 'text on the sheet').toBeGreaterThanOrEqual(TEXT);
    expect(ratio(accentText, tile), 'text on a tile').toBeGreaterThanOrEqual(TEXT);
    // Dark text on the accent fill, as on the buttons.
    expect(
      ratio(colour(accentVars, '--acc-ink'), colour(accentVars, '--acc')),
    ).toBeGreaterThanOrEqual(TEXT);
  });
});
