// What the patent and software-copyright Skills (official plugin `ip`) have
// built in this workspace, read from the files they write. The Skills own the
// layout: `patent/` (patent-pipeline, patent-novelty, patent-draft),
// `outputs/…` (patent-disclosure-skill) and `copyright/` (soft-copyright).
// Pure functions; the panel injects the file listing and reading.

import type { Language } from "../store";
import type { ChatTurn } from "../types";
import { parseToolBlockObject, textFromTurn } from "./model";

/** The `ip` plugin's Skills, by the name the Skill tool and slash commands use. */
export const IP_SKILLS = new Set(["patent-pipeline", "patent-novelty", "patent-draft", "patent-disclosure-skill", "soft-copyright"]);

/** Workspace folders those Skills write to. */
const IP_PATH_PREFIXES = [
  "patent/", "copyright/", "outputs/patent-application/", "outputs/docket/", "outputs/patent-search/",
  "outputs/oa/", "outputs/patent_reader/", "outputs/exam-policy/",
];

const FILE_WRITE_TOOLS = new Set(["write_file", "edit_file", "multi_edit", "apply_patch", "begin_large_write"]);

const normalize = (path: string) => path.replace(/\\/g, "/").replace(/^\.\//, "");

/** True when a path (relative or absolute) lies in one of the IP folders. */
export function isIpPath(path: string): boolean {
  const value = normalize(path);
  return IP_PATH_PREFIXES.some((prefix) => value.startsWith(prefix) || value.includes(`/${prefix}`));
}

/**
 * Whether this conversation is building a patent or a software copyright: a
 * Skill call or slash command of the `ip` plugin, or a file written into its
 * folders. Used to bring the progress panel up beside the chat.
 */
export function ipActivityInTurns(turns: ChatTurn[]): boolean {
  for (const turn of turns) {
    if (turn.role === "user") {
      const command = /^\s*\/([a-z][\w-]*)/i.exec(textFromTurn(turn))?.[1]?.toLowerCase();
      if (command && IP_SKILLS.has(command)) return true;
      continue;
    }
    for (const block of turn.blocks) {
      if (block.kind !== "tool") continue;
      const input = parseToolBlockObject(block, "input");
      if (block.name === "Skill") {
        const skill = typeof input?.skill === "string" ? input.skill.replace(/^\//, "").toLowerCase() : "";
        if (IP_SKILLS.has(skill)) return true;
      } else if (FILE_WRITE_TOOLS.has(block.name)) {
        const path = input?.path ?? input?.file_path;
        if (typeof path === "string" && isIpPath(path)) return true;
      }
    }
  }
  return false;
}

/** A cheap fingerprint that changes when a tool call finishes, to re-scan on. */
export function ipRefreshSignature(turns: ChatTurn[]): string {
  let finished = 0;
  for (const turn of turns) {
    for (const block of turn.blocks) if (block.kind === "tool" && block.output !== undefined) finished += 1;
  }
  return `${turns.length}:${finished}`;
}

type Text3 = [cn: string, en: string, es: string];
export const pick = (language: Language, [cn, en, es]: Text3) => language === "cn" ? cn : language === "es" ? es : en;

export interface PatentStage {
  id: string;
  label: Text3;
  /** Done when any of these files (or any file below a folder ending in `/`) exists. */
  files: string[];
  optional?: boolean;
  /** What to run to do this stage; `send` runs it at once, otherwise it waits in the composer. */
  prompt: string;
  send: boolean;
}

/** The patent-pipeline stages, in order, with the files each one writes. */
export const PATENT_STAGES: PatentStage[] = [
  { id: "brief", label: ["发明简报", "Invention brief", "Resumen de la invención"], files: ["patent/INVENTION_BRIEF.md"],
    prompt: "/patent-pipeline ", send: false },
  { id: "search", label: ["现有技术检索与新颖性", "Prior art and novelty", "Estado de la técnica y novedad"],
    files: ["patent/PRIOR_ART_REPORT.md", "patent/NOVELTY_ASSESSMENT.md"],
    prompt: '/patent-novelty "patent/INVENTION_BRIEF.md"', send: true },
  { id: "structure", label: ["发明结构（交底）", "Invention structure", "Estructura de la invención"], files: ["patent/INVENTION_DISCLOSURE.md"],
    prompt: '/patent-draft "patent/INVENTION_BRIEF.md" — stage: structure', send: true },
  { id: "claims", label: ["权利要求书", "Claims", "Reivindicaciones"], files: ["patent/CLAIMS.md"],
    prompt: '/patent-draft "patent/INVENTION_DISCLOSURE.md" — stage: claims', send: true },
  { id: "figures", label: ["附图说明", "Figure descriptions", "Descripción de figuras"], optional: true,
    files: ["patent/figures/figure_descriptions.md", "patent/figures/numeral_index.md"],
    prompt: '/patent-draft "patent/CLAIMS.md" — stage: figures', send: true },
  { id: "spec", label: ["说明书与实施例", "Specification", "Descripción"], files: ["patent/specification/"],
    prompt: '/patent-draft "patent/CLAIMS.md" — stage: embodiments', send: true },
  { id: "review", label: ["审查员视角复核", "Examiner review", "Revisión de examinador"], files: ["patent/PATENT_REVIEW.md"],
    prompt: '/patent-draft "patent/" — stage: review', send: true },
  { id: "format", label: ["申请文件定稿", "Filing documents", "Documentos de solicitud"], files: ["patent/output/"],
    prompt: '/patent-draft "patent/" — stage: format', send: true },
];

export interface CopyrightItem {
  id: string;
  label: Text3;
  path: string;
}

/** The four soft-copyright deliverables. */
export const COPYRIGHT_ITEMS: CopyrightItem[] = [
  { id: "form", label: ["申请表填写内容", "Application form fields", "Campos del formulario"], path: "copyright/软著登记-申请表填写模板.md" },
  { id: "source", label: ["源程序（60 页）", "Source listing (60 pages)", "Código fuente (60 páginas)"], path: "copyright/out/源程序.pdf" },
  { id: "manual", label: ["软件说明书", "User manual", "Manual de usuario"], path: "copyright/out/软件说明书.pdf" },
  { id: "listing", label: ["源程序收录清单", "Source inclusion list", "Lista de archivos incluidos"], path: "copyright/out/源程序-收录清单.txt" },
];

/** patent-disclosure-skill's output folders under `outputs/`. */
export const DISCLOSURE_GROUPS: { dir: string; label: Text3 }[] = [
  { dir: "outputs/docket", label: ["案卷", "Dockets", "Expedientes"] },
  { dir: "outputs/patent-application", label: ["申请文件", "Application drafts", "Borradores de solicitud"] },
  { dir: "outputs/patent-search", label: ["专利检索", "Patent searches", "Búsquedas de patentes"] },
  { dir: "outputs/oa", label: ["审查意见答复", "Office-action replies", "Respuestas a requerimientos"] },
  { dir: "outputs/patent_reader", label: ["专利解读", "Patent readings", "Lecturas de patentes"] },
  { dir: "outputs/exam-policy", label: ["政策简报", "Policy briefs", "Notas de política"] },
];

export interface PatentState {
  phase?: string;
  jurisdiction?: string;
  patent_type?: string;
  language?: string;
  invention_title?: string;
  claims_count?: number;
  status?: string;
  timestamp?: string;
}

export interface ClaimSummary {
  total: number;
  independent: number;
  dependent: number;
  /** A claim that refers to itself, a later claim or one that does not exist. */
  broken: { claim: number; ref: number }[];
}

const CLAIM_LINE = /^\s*(?:[-*]\s*)?(?:#{1,6}\s*)?(?:\*\*)?(?:权利要求\s*|claim\s*)?(\d{1,3})\s*(?:\*\*)?\s*[.、．:：)）](?:\*\*)?\s*(.*)$/i;
const CLAIM_REF = /(?:权利要求|claims?)\s*(\d{1,3}(?:\s*(?:[-–~至到或和及、,，]|to|or|and)\s*\d{1,3})*)/gi;

/**
 * Count the claims in `CLAIMS.md` and check their references. A claim is a
 * line numbered one past the previous claim, so other numbered lists in the
 * file are not mistaken for claims; a claim that cites another is dependent.
 */
export function summarizeClaims(markdown: string): ClaimSummary | null {
  const claims: { number: number; text: string }[] = [];
  for (const line of markdown.split(/\r?\n/)) {
    const match = CLAIM_LINE.exec(line);
    if (match && Number(match[1]) === claims.length + 1) {
      claims.push({ number: Number(match[1]), text: match[2] ?? "" });
    } else if (claims.length > 0 && line.trim()) {
      claims[claims.length - 1].text += `\n${line}`;
    }
  }
  if (claims.length === 0) return null;
  const summary: ClaimSummary = { total: claims.length, independent: 0, dependent: 0, broken: [] };
  for (const claim of claims) {
    const refs = new Set<number>();
    for (const match of claim.text.matchAll(CLAIM_REF)) {
      for (const number of match[1].match(/\d{1,3}/g) ?? []) refs.add(Number(number));
    }
    if (refs.size === 0) summary.independent += 1;
    else summary.dependent += 1;
    for (const ref of refs) {
      if (ref < 1 || ref >= claim.number || ref > claims.length) summary.broken.push({ claim: claim.number, ref });
    }
  }
  return summary;
}

export interface IpWorkspace {
  patent: {
    state: PatentState | null;
    /** Every file below `patent/`, workspace-relative with forward slashes. */
    files: string[];
    claims: ClaimSummary | null;
  } | null;
  copyright: { files: string[] } | null;
  disclosure: { dir: string; label: Text3; files: string[] }[];
}

export interface IpFileAccess {
  /** Entries of a workspace-relative folder; rejects when it does not exist. */
  list: (path: string) => Promise<{ path: string; isDir: boolean }[]>;
  read: (path: string) => Promise<string>;
}

async function walk(access: IpFileAccess, dir: string, depth: number, limit: number): Promise<string[]> {
  const files: string[] = [];
  const visit = async (path: string, level: number) => {
    let entries: { path: string; isDir: boolean }[];
    try {
      entries = await access.list(path);
    } catch {
      return;
    }
    for (const entry of entries) {
      if (files.length >= limit) return;
      const child = normalize(entry.path);
      if (entry.isDir) {
        if (level < depth) await visit(child, level + 1);
      } else {
        files.push(child);
      }
    }
  };
  await visit(dir, 0);
  return files;
}

export async function scanIpWorkspace(access: IpFileAccess): Promise<IpWorkspace> {
  const [patentFiles, copyrightFiles, disclosure] = await Promise.all([
    walk(access, "patent", 3, 200),
    walk(access, "copyright", 2, 100),
    Promise.all(DISCLOSURE_GROUPS.map(async (group) => ({
      ...group,
      files: (await walk(access, group.dir, 2, 40)).sort((left, right) => right.localeCompare(left)),
    }))),
  ]);
  let patent: IpWorkspace["patent"] = null;
  if (patentFiles.length > 0) {
    const readText = async (path: string) => patentFiles.includes(path) ? access.read(path).catch(() => null) : null;
    const [stateText, claimsText] = await Promise.all([readText("patent/PATENT_STATE.json"), readText("patent/CLAIMS.md")]);
    let state: PatentState | null = null;
    try {
      const parsed = stateText ? JSON.parse(stateText) : null;
      state = parsed && typeof parsed === "object" && !Array.isArray(parsed) ? parsed as PatentState : null;
    } catch {
      state = null;
    }
    patent = { state, files: patentFiles, claims: claimsText ? summarizeClaims(claimsText) : null };
  }
  return {
    patent,
    copyright: copyrightFiles.length > 0 ? { files: copyrightFiles } : null,
    disclosure: disclosure.filter((group) => group.files.length > 0),
  };
}

/** The files of a stage that exist; a folder entry matches everything below it. */
export function stageFiles(stage: PatentStage, files: string[]): string[] {
  return files.filter((file) => stage.files.some((wanted) => wanted.endsWith("/") ? file.startsWith(wanted) : file === wanted));
}

export type StageStatus = "done" | "current" | "pending" | "optional";

/** Done stages have files; the first required stage without any is current. */
export function patentStageStatuses(files: string[], completed: boolean): StageStatus[] {
  let currentSeen = completed;
  return PATENT_STAGES.map((stage) => {
    if (stageFiles(stage, files).length > 0) return "done";
    if (stage.optional) return "optional";
    if (currentSeen) return "pending";
    currentSeen = true;
    return "current";
  });
}

export const fileName = (path: string) => path.slice(path.lastIndexOf("/") + 1);
