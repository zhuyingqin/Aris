import { tr } from "../language";
import type { Language } from "../store";

type Tri = [string, string, string];

/** A preset research role the team page can add in one click: its display
 * name, what it does, the writing area it starts with and which models suit
 * it (first match in the gateway's list wins).
 *
 * Follows SuperARIS: `core` roles (engineer + Research & Writing) are the
 * recommended starting team; the others are specialists to add only when the
 * work needs one. Review is never a role. The ids and order mirror
 * `runtime::team::TEAM_ROLE_PROFILES`, which holds each role's duty and skills
 * for the assignment brief. */
export interface RoleTemplate {
  role: string;
  core: boolean;
  label: Tri;
  hint: Tri;
  scope: string;
  modelHints: RegExp[];
}

export const ROLE_TEMPLATES: RoleTemplate[] = [
  {
    role: "engineer",
    core: true,
    label: ["实验工程", "Engineer", "Ingeniería"],
    hint: ["实现、运行实验，交回证据包", "Run experiments, return evidence", "Ejecuta experimentos, entrega evidencia"],
    scope: "code/, experiments/, outputs/",
    modelHints: [/codex/i, /gpt/i, /deepseek/i],
  },
  {
    role: "writer",
    core: true,
    label: ["研究与写作", "Research & Writing", "Investigación y redacción"],
    hint: ["定问题、方法与推导、提实验，再写论文", "Problem, methods, derivations, then the paper", "Problema, métodos, derivaciones y artículo"],
    scope: "notes/, paper/",
    modelHints: [/claude/i, /gemini/i, /minimax/i],
  },
  {
    role: "literature",
    core: false,
    label: ["文献调研", "Literature scout", "Revisión bibliográfica"],
    hint: ["检索、筛选、证据笔记", "Search, screen, evidence notes", "Búsqueda, cribado, notas"],
    scope: "notes/literature/",
    modelHints: [/deepseek/i, /glm/i, /gemini/i, /minimax/i],
  },
  {
    role: "ideation",
    core: false,
    label: ["选题构思", "Ideator", "Ideación"],
    hint: ["从大方向找点子、查新", "Ideas and novelty checks", "Ideas y novedad"],
    scope: "notes/ideas/",
    modelHints: [/opus|claude/i, /gpt-6/i, /gpt/i, /gemini/i],
  },
  {
    role: "theorist",
    core: false,
    label: ["理论推导", "Theorist", "Teórico"],
    hint: ["证明较重时：写证明、查证明", "For proof-heavy work", "Para trabajo con pruebas"],
    scope: "theory/",
    modelHints: [/gpt-6/i, /opus|claude/i, /gpt/i, /deepseek/i],
  },
  {
    role: "analyst",
    core: false,
    label: ["结果分析", "Analyst", "Analista"],
    hint: ["统计、对比表、补消融", "Statistics, tables, ablations", "Estadística, tablas, ablaciones"],
    scope: "analysis/",
    modelHints: [/gpt/i, /deepseek/i, /claude/i],
  },
  {
    role: "figure",
    core: false,
    label: ["科研绘图", "Figure maker", "Figuras"],
    hint: ["数据图、架构图", "Plots and diagrams", "Gráficas y diagramas"],
    scope: "figures/",
    modelHints: [/gemini/i, /claude/i, /gpt/i],
  },
  {
    role: "presenter",
    core: false,
    label: ["投稿与汇报", "Presenter", "Presentación"],
    hint: ["审稿回复、幻灯片、海报", "Rebuttal, slides, poster", "Réplica, diapositivas, póster"],
    scope: "submission/, slides/",
    modelHints: [/claude/i, /gemini/i, /gpt/i],
  },
];

/** The recommended starting team. */
export const PRESET_ROLES = ROLE_TEMPLATES.filter((template) => template.core).map((template) => template.role);

const TEMPLATE_BY_ROLE = new Map(ROLE_TEMPLATES.map((template) => [template.role, template]));

export const roleTemplate = (role: string): RoleTemplate | undefined => TEMPLATE_BY_ROLE.get(role);

/** A team role's display name: the preset ones translated, others as named. */
export const roleLabel = (role: string, language: Language): string => {
  const template = TEMPLATE_BY_ROLE.get(role);
  return template ? tr(language, ...template.label) : role;
};
