export type Point = [x: number, y: number];

/**
 * A smooth SVG path through points that never swings past them: monotone in x, the same curve as d3's curveMonotoneX
 * and Arc's charts. `move: false` starts with a line-to, so a reversed lower edge can close a stacked area.
 * Coordinates keep two decimals, enough for paths drawn in data units and scaled by a transform.
 */
export function monotone(points: Point[], move = true) {
  const n = points.length;
  if (n === 0) return "";
  const f = (value: number) => value.toFixed(2);
  const start = `${move ? "M" : "L"}${f(points[0]![0])},${f(points[0]![1])}`;
  if (n === 1) return start;
  const h = points.slice(1).map(([x], index) => x - points[index]![0]);
  const s = points.slice(1).map(([, y], index) => (y - points[index]![1]) / (h[index] || 1));
  const t = points.map((_, index) => {
    if (index === 0 || index === n - 1) return 0;
    const s0 = s[index - 1]!,
      s1 = s[index]!,
      h0 = h[index - 1]!,
      h1 = h[index]!;
    const p = (s0 * h1 + s1 * h0) / (h0 + h1);
    return (Math.sign(s0) + Math.sign(s1)) * Math.min(Math.abs(s0), Math.abs(s1), 0.5 * Math.abs(p)) || 0;
  });
  t[0] = n > 2 ? (3 * s[0]! - t[1]!) / 2 : s[0]!;
  t[n - 1] = n > 2 ? (3 * s[n - 2]! - t[n - 2]!) / 2 : s[0]!;
  let d = start;
  for (let index = 0; index < n - 1; index++) {
    const [x0, y0] = points[index]!,
      [x1, y1] = points[index + 1]!,
      third = h[index]! / 3;
    d += `C${f(x0 + third)},${f(y0 + third * t[index]!)},${f(x1 - third)},${f(y1 - third * t[index + 1]!)},${f(x1)},${f(y1)}`;
  }
  return d;
}

/** The smallest clean gridline step (1, 2, 2.5 or 5 times a power of ten) that is at least `raw`. */
export function niceStep(raw: number) {
  if (!(raw > 0)) return 1;
  const magnitude = 10 ** Math.floor(Math.log10(raw));
  return [1, 2, 2.5, 5, 10].map((factor) => factor * magnitude).find((step) => step >= raw - 1e-12) ?? raw;
}
