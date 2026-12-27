import type { ReactElement } from "react";

import type { OfficialPluginId } from "./officialPlugins";
import "./OfficialPluginArt.css";

/** Tiles that are not an `OfficialPluginId` but sit in the same grid. */
export type OfficialArtId = OfficialPluginId | "computerUse";

/** Each tile's hue; the illustration and its backdrop are drawn from it. */
export const OFFICIAL_ART_HUES: Record<OfficialArtId, string> = {
  literature: "#e3a542",
  latex: "#3fb4a8",
  figures: "#e0709a",
  mail: "#5b8def",
  team: "#9c7be3",
  cluster: "#3fba7c",
  ip: "#e5804e",
  computerUse: "#5fa8d8",
};

// Shapes only (no text), so the art reads the same in every language.
// Classes are styled in PluginPackages.css (.oa-*), from the tile's --art.
const ART: Record<OfficialArtId, ReactElement> = {
  literature: <>
    <rect className="oa-soft" x="54" y="20" width="52" height="64" rx="5" transform="rotate(-9 80 52)" />
    <rect className="oa-paper oa-dim" x="66" y="17" width="54" height="68" rx="5" transform="rotate(5 93 51)" />
    <rect className="oa-paper" x="74" y="14" width="54" height="70" rx="5" />
    <rect className="oa-main" x="82" y="23" width="26" height="5" rx="2.5" />
    <path className="oa-ink-line" d="M82 37h38M82 45h38M82 53h28M82 61h33M82 69h20" />
    <circle className="oa-glass" cx="131" cy="63" r="15" />
    <path className="oa-line oa-thick" d="M142 74l13 13" />
  </>,
  latex: <>
    <rect className="oa-paper" x="34" y="16" width="54" height="68" rx="5" />
    <path className="oa-ink-line" d="M42 28h10M42 38h6M52 38h26M42 48h6M52 48h20M42 58h6M52 58h24M42 70h10" />
    <rect className="oa-main" x="55" y="26" width="20" height="5" rx="2.5" />
    <path className="oa-line oa-thick" d="M96 50h18m-7-8l8 8-8 8" />
    <rect className="oa-paper" x="122" y="16" width="54" height="68" rx="5" />
    <path className="oa-main-line" d="M140 28h18l-11 11 11 11h-18" />
    <path className="oa-ink-line" d="M132 62h34M132 70h26" />
  </>,
  figures: <>
    <rect className="oa-paper" x="44" y="14" width="112" height="72" rx="7" />
    <path className="oa-ink-line" d="M56 74h88M56 26v48" />
    <rect className="oa-soft" x="64" y="52" width="12" height="22" rx="2" />
    <rect className="oa-main" x="82" y="40" width="12" height="34" rx="2" />
    <rect className="oa-soft" x="100" y="46" width="12" height="28" rx="2" />
    <rect className="oa-main" x="118" y="30" width="12" height="44" rx="2" />
    <path className="oa-ink-line oa-curve" d="M62 48C78 30 92 44 106 34s22-14 34-12" />
    <path className="oa-main" d="M152 12l3 7 7 3-7 3-3 7-3-7-7-3 7-3z" />
  </>,
  mail: <>
    <path className="oa-wave" d="M44 40a24 24 0 0 0 0 30M36 34a34 34 0 0 0 0 42" />
    <rect className="oa-paper" x="58" y="26" width="84" height="56" rx="7" />
    <path className="oa-ink-line" d="M60 30l40 28 40-28" />
    <path className="oa-ink-line oa-faint" d="M60 80l28-22M140 80l-28-22" />
    <circle className="oa-main" cx="142" cy="28" r="11" />
    <circle className="oa-paper" cx="142" cy="28" r="3.5" />
  </>,
  team: <>
    <path className="oa-line oa-faint" d="M100 50L58 30M100 50L58 72M100 50L142 30M100 50L142 72" />
    <circle className="oa-main" cx="100" cy="50" r="17" />
    <circle className="oa-paper" cx="100" cy="45" r="5.5" />
    <path className="oa-paper" d="M90 60a10 8 0 0 1 20 0z" />
    {[[58, 30], [58, 72], [142, 30], [142, 72]].map(([cx, cy]) => <g key={`${cx}-${cy}`}>
      <circle className="oa-paper" cx={cx} cy={cy} r="12" />
      <circle className="oa-main" cx={cx} cy={cy - 3} r="3.8" />
      <path className="oa-main" d={`M${cx - 7} ${cy + 7}a7 6 0 0 1 14 0z`} />
    </g>)}
  </>,
  cluster: <>
    {[48, 100, 152].map((cx, index) => <g key={cx}>
      <rect className="oa-paper" x={cx - 20} y="46" width="40" height="28" rx="4" />
      <rect className={index === 1 ? "oa-main" : "oa-soft"} x={cx - 14} y="52" width="28" height="16" rx="2" />
      <path className="oa-ink-line" d={`M${cx - 8} 80h16`} />
    </g>)}
    <path className="oa-line oa-faint" d="M100 30v14M100 30L48 44M100 30l52 14" />
    <rect className="oa-main" x="92" y="14" width="7" height="7" rx="1.5" />
    <rect className="oa-soft" x="101" y="14" width="7" height="7" rx="1.5" />
    <rect className="oa-soft" x="92" y="23" width="7" height="7" rx="1.5" />
    <rect className="oa-main" x="101" y="23" width="7" height="7" rx="1.5" />
  </>,
  ip: <>
    <rect className="oa-paper" x="56" y="12" width="70" height="78" rx="5" />
    <rect className="oa-main" x="66" y="22" width="32" height="5" rx="2.5" />
    <path className="oa-ink-line" d="M66 36h50M66 44h50M66 52h40M66 60h28" />
    <path className="oa-main" d="M126 70l-6 22 9-5 5 8 3-21zM138 70l6 22-9-5-5 8-3-21z" />
    <circle className="oa-main" cx="132" cy="64" r="15" />
    <circle className="oa-ring" cx="132" cy="64" r="9" />
    <path className="oa-paper" d="M132 58l2 4.2 4.6.6-3.4 3.2.9 4.6-4.1-2.3-4.1 2.3.9-4.6-3.4-3.2 4.6-.6z" />
  </>,
  computerUse: <>
    <rect className="oa-paper" x="48" y="14" width="104" height="64" rx="6" />
    <rect className="oa-soft" x="58" y="24" width="84" height="44" rx="3" />
    <rect className="oa-main" x="58" y="24" width="84" height="8" rx="3" />
    <path className="oa-paper oa-stand" d="M88 78h24l4 10H84z" />
    <ellipse className="oa-paper" cx="100" cy="50" rx="18" ry="10" />
    <circle className="oa-main" cx="100" cy="50" r="6" />
    <circle className="oa-paper" cx="102" cy="48" r="2" />
    <path className="oa-cursor" d="M128 52l0 22 6-6 5 10 4-2-5-10h8z" />
  </>,
};

/** A small, decorative picture of what an official plugin does. */
export default function OfficialPluginArt({ id }: { id: OfficialArtId }) {
  return <svg className="official-art-svg" viewBox="0 0 200 100" aria-hidden="true" focusable="false">
    {ART[id]}
  </svg>;
}
