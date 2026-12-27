type Translate = (cn: string, en: string, es: string) => string;

/** Somni currently publishes the GPT Image family through its image endpoints. */
export function isImageGenerationModel(model: string): boolean {
  return model.trim().toLowerCase().startsWith("gpt-image-");
}

/** Mirrors `api::DEFAULT_IMAGE_SIZE`: the cost users had before sizes were selectable. */
export const DEFAULT_IMAGE_SIZE = "1024x1024";

export type ImageSizeTier = "auto" | "1k" | "2k" | "4k";
export interface ImageSizePreset { value: string; tier: ImageSizeTier; ratio: string }

/** Documented GPT Image sizes. The Rust side validates any `WxH` against the
 * same rules; the UI offers presets so users never type a rejected size. */
export const IMAGE_SIZE_PRESETS: ImageSizePreset[] = [
  { value: "auto", tier: "auto", ratio: "" },
  { value: "1024x1024", tier: "1k", ratio: "1:1" },
  { value: "1536x1024", tier: "1k", ratio: "3:2" },
  { value: "1024x1536", tier: "1k", ratio: "2:3" },
  { value: "2048x2048", tier: "2k", ratio: "1:1" },
  { value: "2048x1152", tier: "2k", ratio: "16:9" },
  { value: "1152x2048", tier: "2k", ratio: "9:16" },
  { value: "2880x2880", tier: "4k", ratio: "1:1" },
  { value: "3840x2160", tier: "4k", ratio: "16:9" },
  { value: "2160x3840", tier: "4k", ratio: "9:16" },
];

/** Figures only use the image as an SVG reconstruction reference: vision
 * models downscale it anyway, and a real 4K PNG can exceed the 10 MiB figure
 * source limit after the request was paid. Mirrors `FIGURE_MAX_IMAGE_PIXELS`. */
export const FIGURE_MAX_IMAGE_PIXELS = 2048 * 2048;

/** `gpt-image-1*` only takes the 1K presets and auto (`api::supports_custom_image_size`). */
export function imageSizePresetsFor(model: string | null | undefined, maxPixels = Infinity): ImageSizePreset[] {
  const legacy = !!model && model.trim().toLowerCase().startsWith("gpt-image-1");
  return IMAGE_SIZE_PRESETS.filter((preset) => {
    if (legacy && preset.tier !== "auto" && preset.tier !== "1k") return false;
    const size = parseImageSize(preset.value);
    return !size || size.width * size.height <= maxPixels;
  });
}

/** Mirrors `api::IMAGE_QUALITIES` + `EXTENDED_IMAGE_QUALITIES`. `auto` sends no
 * `quality`, so the service picks a tier (and its cost) on its own. */
export const IMAGE_QUALITIES = ["auto", "low", "medium", "high", "xhigh", "max"] as const;
export type ImageQuality = typeof IMAGE_QUALITIES[number];
export const DEFAULT_IMAGE_QUALITY: ImageQuality = "auto";

/** `gpt-image-2.5`, `2.6` and newer document `xhigh`/`max`; older models reject them. */
export function supportsExtendedImageQuality(model: string | null | undefined): boolean {
  const match = /^gpt-image-(\d+)(?:\.(\d+))?/.exec(model?.trim().toLowerCase() ?? "");
  if (!match) return false;
  const major = Number(match[1]), minor = Number(match[2] ?? 0);
  return major > 2 || (major === 2 && minor >= 5);
}

export function imageQualitiesFor(model: string | null | undefined): ImageQuality[] {
  return supportsExtendedImageQuality(model) ? [...IMAGE_QUALITIES] : IMAGE_QUALITIES.filter((quality) => quality !== "xhigh" && quality !== "max");
}

export function imageQualityLabel(quality: string, t: Translate): string {
  switch (quality) {
    case "low": return t("低（最省额度）", "Low (least quota)", "Baja (menos cuota)");
    case "medium": return t("中", "Medium", "Media");
    case "high": return t("高", "High", "Alta");
    case "xhigh": return t("极高", "Extra high", "Muy alta");
    case "max": return t("最高（最耗额度）", "Max (most quota)", "Máxima (más cuota)");
    default: return t("自动（由服务决定，花费不固定）", "Auto (service decides; cost varies)", "Automática (decide el servicio; coste variable)");
  }
}

export function parseImageSize(size: string | null | undefined): { width: number; height: number } | null {
  const match = /^(\d{3,5})x(\d{3,5})$/.exec(size?.trim() ?? "");
  return match ? { width: Number(match[1]), height: Number(match[2]) } : null;
}

/** `3840x2160` → `3840×2160`; `auto` stays as-is for the caller to translate. */
export function formatImageSize(size: string): string {
  const parsed = parseImageSize(size);
  return parsed ? `${parsed.width}×${parsed.height}` : size;
}


/** One option label, e.g. "4K · 16:9 · 3840×2160". */
export function imageSizeLabel(preset: ImageSizePreset, t: Translate): string {
  if (preset.tier === "auto") return t("自动（由模型决定）", "Auto (model decides)", "Automático (lo decide el modelo)");
  const tier = preset.tier === "1k" ? t("标准", "Standard", "Estándar") : preset.tier.toUpperCase();
  return `${tier} · ${preset.ratio} · ${formatImageSize(preset.value)}`;
}

/** Same thresholds as `api::resolution_shortfall`: under 90% of the requested
 * pixels, or a ratio more than 3% off. Larger results at the same ratio pass. */
export function resolutionShortfall(requested: string | null | undefined, width: number | null | undefined, height: number | null | undefined): boolean {
  const wanted = parseImageSize(requested);
  if (!wanted || !width || !height) return false;
  const left = wanted.width * height;
  const right = width * wanted.height;
  return width * height * 10 < wanted.width * wanted.height * 9 || Math.abs(left - right) * 100 > Math.max(left, right) * 3;
}
