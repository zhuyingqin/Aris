import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const appStyles = readFileSync(new URL("../../styles.css", import.meta.url), "utf8");

describe("tool status colours", () => {
  it("colour only the card's own header, never the cards nested inside it", () => {
    // A tool group or activity fold contains whole tool cards. A descendant rule
    // such as `.tool-error .tool-status-icon` let a group with one failed call
    // paint every successful call inside it red (and a running group spin their
    // check marks), so each status rule must stop at the card's own header.
    const selectors = [...appStyles.matchAll(/([^{}]+)\{/g)]
      .flatMap((match) => match[1].split(","))
      .map((selector) => selector.trim())
      .filter((selector) => /\.tool-(running|done|error|warning|change)\b/.test(selector)
        && /\.tool-status-(icon|label)\b/.test(selector));
    expect(selectors.length).toBeGreaterThan(0);
    for (const selector of selectors) {
      expect(selector).toMatch(/\.tool-(running|done|error|warning|change)[^\s]*\s*>\s*\.chat-tool-header\s+\.tool-status-(icon|label)/);
    }
  });
});
