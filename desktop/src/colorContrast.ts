export const luminance = (rgb: number[]) => rgb.map((v) => v / 255).map((v) => v <= .04045 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4)
    .reduce((sum, v, i) => sum + v * [.2126, .7152, .0722][i], 0);

export function contrastRatio(a: number, b: number) {
  return (Math.max(a, b) + .05) / (Math.min(a, b) + .05);
}
