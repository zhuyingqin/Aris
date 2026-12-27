// Adding a role to the research team: one click for the common research
// roles, or a small form for a custom one that says why a name cannot be used
// instead of silently disabling the button.
import { useState } from "react";

import { ROLE_NAME_PATTERN } from "../api/team";
import { tr } from "../language";
import type { Language } from "../store";
import type { ChatModelOption } from "../types";
import { ROLE_TEMPLATES, type RoleTemplate } from "./roleLabel";

/** Pick a model for a role: the first option whose id matches a hint and is
 * not already taken, else the first untaken option, else the fallback. */
export function presetModel(options: ChatModelOption[], hints: RegExp[], taken: Set<string>, fallback: string): string {
  for (const hint of hints) {
    const match = options.find((option) => hint.test(option.value) && !taken.has(option.value));
    if (match) return match.value;
  }
  return options.find((option) => !taken.has(option.value))?.value ?? fallback;
}

/** A typed name as a role id: lower case, spaces to dashes. */
export const normalizeRoleName = (raw: string): string => raw.trim().toLowerCase().replace(/\s+/g, "-");

/** Why a name cannot be a new role, or null when it can. */
export function roleNameProblem(name: string, existing: string[], language: Language): string | null {
  if (!name) return null;
  if (name === "main") {
    return tr(language, "main 是当前对话本身，换一个名字", "main is this conversation itself; pick another name", "main es esta conversación; elige otro nombre");
  }
  if (existing.includes(name)) {
    return tr(language, "已经有这个角色了", "This role already exists", "Este rol ya existe");
  }
  if (!ROLE_NAME_PATTERN.test(name)) {
    return tr(
      language,
      "用英文小写字母开头，只含字母、数字、- 或 _，最多 32 个字符（例如 stats、figure-2）",
      "Start with a lowercase letter; use only letters, digits, - or _, up to 32 characters (e.g. stats, figure-2)",
      "Empieza con una minúscula; solo letras, dígitos, - o _, hasta 32 caracteres (p. ej. stats, figure-2)",
    );
  }
  return null;
}

export default function AddRole({ language, existing, takenModels, models, currentModel, busy, onAdd }: {
  language: Language;
  /** Role ids already bound. */
  existing: string[];
  /** Models other roles already use, so a new role gets a different one when it can. */
  takenModels: string[];
  models: ChatModelOption[];
  currentModel: string;
  busy: boolean;
  onAdd: (role: string, model: string, scope: string | null) => Promise<void> | void;
}) {
  const [customOpen, setCustomOpen] = useState(false);
  const [name, setName] = useState("");
  const [model, setModel] = useState("");
  const [scope, setScope] = useState("");

  const fallback = currentModel || models[0]?.value || "";
  const available = ROLE_TEMPLATES.filter((template) => !existing.includes(template.role));
  const normalized = normalizeRoleName(name);
  const problem = roleNameProblem(normalized, existing, language);
  const chosenModel = model || fallback;
  const canAdd = Boolean(normalized) && !problem && Boolean(chosenModel) && !busy;

  const addTemplate = (template: RoleTemplate) => {
    const taken = new Set([currentModel, ...takenModels]);
    void onAdd(template.role, presetModel(models, template.modelHints, taken, fallback), template.scope);
  };

  const templateButton = (template: RoleTemplate) => (
    <button
      key={template.role}
      type="button"
      className="team-template"
      disabled={busy || !fallback}
      onClick={() => addTemplate(template)}
      title={template.scope}
    >
      <strong>+ {tr(language, ...template.label)}</strong>
      <span>{tr(language, ...template.hint)}</span>
    </button>
  );

  const submit = () => {
    if (!canAdd) return;
    void onAdd(normalized, chosenModel, scope.trim() || null);
    setName("");
    setScope("");
    setModel("");
    setCustomOpen(false);
  };

  return (
    <div className="team-add" aria-label={tr(language, "添加角色", "Add a role", "Añadir un rol")}>
      <div className="team-add-head">
        <span>{tr(language, "添加角色", "Add a role", "Añadir un rol")}</span>
        <small>{tr(language, "点一下即可添加，之后可以再改模型和写入范围", "One click adds it; you can change the model and writing area afterwards", "Un clic lo añade; luego puedes cambiar el modelo y el área")}</small>
      </div>
      {available.some((template) => template.core) && (
        <>
          <p className="team-add-group">{tr(language, "核心成员", "Core members", "Miembros principales")}</p>
          <div className="team-add-templates">{available.filter((template) => template.core).map(templateButton)}</div>
        </>
      )}
      <p className="team-add-group">
        {tr(language, "专员 · 工作确实需要时再加", "Specialists · add one only when the work needs it", "Especialistas · añádelos solo si el trabajo lo requiere")}
      </p>
      <div className="team-add-templates">
        {available.filter((template) => !template.core).map(templateButton)}
        {!customOpen && (
          <button type="button" className="team-template team-template-custom" disabled={busy || !fallback} onClick={() => setCustomOpen(true)}>
            <strong>+ {tr(language, "自定义角色", "Custom role", "Rol personalizado")}</strong>
            <span>{tr(language, "自己起名、选模型", "Your own name and model", "Tu propio nombre y modelo")}</span>
          </button>
        )}
      </div>
      <p className="team-add-flow">
        {tr(
          language,
          "评审不是团队角色：成员交回的结果由主 Agent 验收，并交给独立 Reviewer 评审。",
          "Review is not a team role: main accepts what members return and sends it to the independent Reviewer.",
          "La revisión no es un rol del equipo: la principal acepta lo entregado y lo envía al Reviewer independiente.",
        )}
      </p>
      {customOpen && (
        <form
          className="team-add-custom"
          onSubmit={(event) => {
            event.preventDefault();
            submit();
          }}
        >
          <label className="team-field">
            <span>{tr(language, "角色名（英文）", "Role name", "Nombre del rol")}</span>
            <input
              autoFocus
              value={name}
              onChange={(event) => setName(event.target.value)}
              placeholder={tr(language, "如 stats、figure-2", "e.g. stats, figure-2", "p. ej. stats, figure-2")}
              aria-label={tr(language, "新角色名", "New role name", "Nombre del nuevo rol")}
              aria-invalid={Boolean(problem)}
            />
          </label>
          <label className="team-field">
            <span>{tr(language, "模型", "Model", "Modelo")}</span>
            <select
              value={chosenModel}
              onChange={(event) => setModel(event.target.value)}
              aria-label={tr(language, "新角色的模型", "New role's model", "Modelo del nuevo rol")}
            >
              {models.map((option) => <option key={option.value} value={option.value}>{option.label}</option>)}
            </select>
          </label>
          <label className="team-field team-field-wide">
            <span>{tr(language, "写入范围（可选）", "Writing area (optional)", "Área de escritura (opcional)")}</span>
            <input
              value={scope}
              onChange={(event) => setScope(event.target.value)}
              placeholder={tr(language, "如 analysis/", "e.g. analysis/", "p. ej. analysis/")}
            />
          </label>
          <div className="team-role-actions">
            <button type="submit" className="team-primary" disabled={!canAdd}>
              {tr(language, "添加", "Add", "Añadir")}
            </button>
            <button type="button" onClick={() => { setCustomOpen(false); setName(""); setScope(""); setModel(""); }}>
              {tr(language, "取消", "Cancel", "Cancelar")}
            </button>
          </div>
          {(problem || (normalized && normalized !== name.trim())) && (
            <p className={problem ? "team-add-problem" : "team-add-note"} role={problem ? "alert" : undefined}>
              {problem ?? tr(language, `将保存为 ${normalized}`, `Will be saved as ${normalized}`, `Se guardará como ${normalized}`)}
            </p>
          )}
        </form>
      )}
    </div>
  );
}
