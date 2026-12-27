import { describe, expect, it } from "vitest";
import { FIGURE_MAX_IMAGE_PIXELS, IMAGE_SIZE_PRESETS, formatImageSize, imageQualitiesFor, supportsExtendedImageQuality, imageSizeLabel, imageSizePresetsFor, parseImageSize, resolutionShortfall } from "./imageModels";

const en = (_cn: string, english: string) => english;

describe("image size presets", () => {
  it("only offer sizes that pass the documented GPT Image rules", () => {
    for (const { value } of IMAGE_SIZE_PRESETS) {
      if (value === "auto") continue;
      const { width, height } = parseImageSize(value)!;
      const pixels = width * height;
      expect(width % 16 === 0 && height % 16 === 0, value).toBe(true);
      expect(Math.max(width, height) <= 3840 && Math.max(width, height) <= 3 * Math.min(width, height), value).toBe(true);
      expect(pixels >= 655_360 && pixels <= 8_294_400, value).toBe(true);
    }
  });

  it("limit gpt-image-1 to its presets and label tiers readably", () => {
    expect(imageSizePresetsFor("gpt-image-1.5").map((preset) => preset.value)).toEqual(["auto", "1024x1024", "1536x1024", "1024x1536"]);
    expect(imageSizePresetsFor("gpt-image-2.6-sunburst")).toHaveLength(IMAGE_SIZE_PRESETS.length);
    expect(imageSizeLabel(IMAGE_SIZE_PRESETS.find((preset) => preset.value === "3840x2160")!, en)).toBe("4K · 16:9 · 3840×2160");
    expect(imageSizeLabel(IMAGE_SIZE_PRESETS[1], en)).toBe("Standard · 1:1 · 1024×1024");
    expect(formatImageSize("auto")).toBe("auto");
  });

  it("stop figure references at 2K so a paid result fits the figure source limit", () => {
    const figure = imageSizePresetsFor("gpt-image-2", FIGURE_MAX_IMAGE_PIXELS).map((preset) => preset.value);
    expect(figure).toContain("2048x2048");
    expect(figure.some((value) => value.includes("3840") || value === "2880x2880")).toBe(false);
  });

  it("offer xhigh/max only where api::supports_extended_image_quality allows them", () => {
    for (const model of ["gpt-image-2.5-flare", "gpt-image-2.6-sunburst", "gpt-image-3"]) expect(supportsExtendedImageQuality(model), model).toBe(true);
    for (const model of ["gpt-image-2", "gpt-image-1.5", "gpt-image-2-2026-04-21", null]) expect(supportsExtendedImageQuality(model), String(model)).toBe(false);
    expect(imageQualitiesFor("gpt-image-2")).toEqual(["auto", "low", "medium", "high"]);
    expect(imageQualitiesFor("gpt-image-2.6-flare")).toContain("max");
  });

  it("flag a capped result the same way the native tool does", () => {
    expect(resolutionShortfall("3840x2160", 1672, 941)).toBe(true);
    expect(resolutionShortfall("1024x1024", 1536, 1024)).toBe(true);
    expect(resolutionShortfall("1024x1024", 1254, 1254)).toBe(false);
    expect(resolutionShortfall("auto", 10, 10)).toBe(false);
    expect(resolutionShortfall("2048x1152", null, null)).toBe(false);
  });
});
