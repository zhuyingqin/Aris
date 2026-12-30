import { contrastRatio, luminance } from "../colorContrast";

// Computed styles resolve Mermaid classDef, inline styles and theme variables.
// Leave gradients, transparent paints and other unknown backgrounds alone.
function paintLightness(paint: string) {
  const rgb = /^rgb\(\s*(\d+),\s*(\d+),\s*(\d+)\s*\)$/i.exec(paint);
  if (rgb) return luminance(rgb.slice(1).map(Number));
  if (/^#[\da-f]{6}$/i.test(paint)) {
    return luminance([1, 3, 5].map(i => parseInt(paint.slice(i, i + 2), 16)));
  }
  return null;
}

export function improveMermaidContrast(canvas: HTMLElement) {
  const fixes: Array<{ label: HTMLElement | SVGElement; property: string; color: string }> = [];
  for (const node of canvas.querySelectorAll("svg g.node, svg g.cluster")) {
    const shape = node.querySelector("rect, polygon, circle, ellipse, path");
    if (!shape) continue;
    const style = getComputedStyle(shape);
    if (style.fillOpacity && Number(style.fillOpacity) < 1) continue;
    const background = paintLightness(style.fill);
    if (background == null) continue;
    const color = contrastRatio(0, background) > contrastRatio(1, background) ? "#000000" : "#ffffff";
    for (const label of node.querySelectorAll<HTMLElement | SVGElement>("text, tspan, foreignObject *")) {
      if (!Array.from(label.childNodes).some(child => child.nodeType === Node.TEXT_NODE && child.textContent?.trim())) continue;
      const property = label instanceof SVGElement ? "fill" : "color";
      const foreground = paintLightness(getComputedStyle(label)[property]);
      if (foreground != null && contrastRatio(foreground, background) < 4.5) {
        fixes.push({ label, property, color });
      }
    }
  }
  // Batch writes after all computed-style reads to avoid repeated layout work.
  for (const { label, property, color } of fixes) label.style.setProperty(property, color, "important");
}
