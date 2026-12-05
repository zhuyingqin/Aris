// The research team page (official plugin `team`): which model each role runs
// on, the role's resident conversation, and the waits main registered. Only
// the user binds roles to models; the agent's tools read these bindings.
// Design: docs/development-logic/research-team.md.
import { useCallback, useEffect, useMemo, useState } from "react";

import { chatModelOptions, onWorkTaskChanged } from "../api/tauri";
import {
  ROLE_NAME_PATTERN, TEAM_CHANGED_EVENT, teamRoleSet, teamSnapshot,
  type TeamRoleView, type TeamSnapshot, type TeamWait,
} from "../api/team";
import { hasNativeBackend, listen } from "../api/transport";
import { tr } from "../language";
import type { Language } from "../store";
import { SvgIcon } from "../SvgIcon";
import type { ChatModelOption } from "../types";
import { roleLabel } from "./roleLabel";
import "./TeamPage.css";

const STATE_LABELS: Record<TeamWait["state"], [string, string, string]> = {
  waiting: ["等待中", "Waiting", "En espera"],
  "new-evidence": ["有新证据", "New evidence", "Evidencia nueva"],
  blocked: ["受阻", "Blocked", "Bloqueada"],
  closed: ["已关闭", "Closed", "Cerrada"],
};

/** Pick a model for a preset role: the first option whose id matches a hint
 * and is not already taken, else the conversation's current model. */
export function presetModel(options: ChatModelOption[], hints: RegExp[], taken: Set<string>, fallback: string): string {
  for (const hint of hints) {
    const match = options.find((option) => hint.test(option.value) && !taken.has(option.value));
    if (match) return match.value;
  }
  return options.find((option) => !taken.has(option.value))?.value ?? fallback;
}

export default function TeamPage({ language, onOpenSession }: {
  language: Language;
  onOpenSession: (role: TeamRoleView) => void;
}) {
  const [snapshot, setSnapshot] = useState<TeamSnapshot | null>(null);
  const [models, setModels] = useState<ChatModelOption[]>([]);
  const [currentModel, setCurrentModel] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [newRole, setNewRole] = useState("");
  const [scopes, setScopes] = useState<Record<string, string>>({});

  const refresh = useCallback(async () => {
    if (!hasNativeBackend()) return;
    try {
      const next = await teamSnapshot();
      setSnapshot(next);
      setScopes(Object.fromEntries(next.roles.map((role) => [role.role, role.scope ?? ""])));
      setError(null);
    } catch (cause) {
      setError(String(cause));
    }
  }, []);

  useEffect(() => {
    void refresh();
    if (!hasNativeBackend()) return;
    void chatModelOptions().then((options) => {
      setModels(options.options);
      setCurrentModel(options.current);
    }).catch(() => undefined);
    const stops: Array<Promise<() => void>> = [
      listen(TEAM_CHANGED_EVENT, () => { void refresh(); }),
      onWorkTaskChanged(() => { void refresh(); }),
    ];
    const focus = () => { void refresh(); };
    window.addEventListener("focus", focus);
    return () => {
      window.removeEventListener("focus", focus);
      for (const stop of stops) void stop.then((unlisten) => unlisten());
    };
  }, [refresh]);

  const save = useCallback(async (role: string, model: string | null, scope?: string | null) => {
    setBusy(true);
    try {
      const next = await teamRoleSet(role, model === null ? null : { model, scope: scope ?? null });
      setSnapshot(next);
      setScopes(Object.fromEntries(next.roles.map((item) => [item.role, item.scope ?? ""])));
      setError(null);
    } catch (cause) {
      setError(String(cause));
    } finally {
      setBusy(false);
    }
  }, []);

  const modelChoices = useCallback((selected: string) => {
    const known = models.some((option) => option.value === selected);
    return known || !selected ? models : [{ value: selected, label: selected, description: null }, ...models];
  }, [models]);

  const applyPreset = useCallback(async () => {
    const taken = new Set<string>([currentModel]);
    const engineer = presetModel(models, [/codex/i, /gpt/i, /deepseek/i], taken, currentModel);
    taken.add(engineer);
    const writer = presetModel(models, [/gemini/i, /claude/i, /opus|sonnet/i], taken, currentModel);
    await save("engineer", engineer, scopes.engineer || "code/, experiments/, outputs/");
    await save("writer", writer, scopes.writer || "notes/, paper/");
  }, [currentModel, models, save, scopes]);

  const roles = snapshot?.roles ?? [];
  const waits = useMemo(() => [...(snapshot?.ledger.waits ?? [])].reverse(), [snapshot]);
  const newRoleValid = ROLE_NAME_PATTERN.test(newRole) && newRole !== "main" && !roles.some((role) => role.role === newRole);

  if (!hasNativeBackend()) {
    return <div className="team-page"><p className="team-empty">{tr(language, "研究团队需要桌面应用。", "The research team needs the desktop app.", "El equipo de investigación necesita la aplicación de escritorio.")}</p></div>;
  }

  return (
    <div className="team-page">
      <header className="team-header">
        <span className="team-heading-icon"><SvgIcon name="users" size={16} /></span>
        <div>
          <h1>{tr(language, "研究团队", "Research team", "Equipo de investigación")}</h1>
          <p>{tr(
            language,
            "你正在对话的会话是主 Agent。给每个角色选一个模型；主 Agent 用 team_assign 把工作派到角色自己的常驻会话（后台任务、独立 worktree），完成后自动回报到对话的插件更新栏。",
            "The conversation you talk to is main. Pick a model for each role; main delegates with team_assign to the role's own resident conversation (background task, isolated worktree), and the outcome comes back in the conversation's plugin updates bar.",
            "La conversación con la que hablas es la principal. Elige un modelo para cada rol; la principal delega con team_assign en la conversación residente del rol (tarea en segundo plano, worktree aislado) y el resultado vuelve a la barra de actualizaciones.",
          )}</p>
        </div>
      </header>

      {snapshot && !snapshot.enabled && (
        <p className="team-notice">{tr(language, "研究团队插件在本项目已关闭，可在“插件 → 官方插件”打开。", "The research team plugin is off for this project; turn it on in Plugins → Official plugins.", "El plugin está desactivado en este proyecto; actívalo en Plugins → Plugins oficiales.")}</p>
      )}
      {error && <p className="team-error" role="alert">{error}</p>}

      <section className="team-section" aria-label={tr(language, "角色", "Roles", "Roles")}>
        <div className="team-section-head">
          <h2>{tr(language, "角色", "Roles", "Roles")}</h2>
          {roles.length === 0 && models.length > 0 && (
            <button type="button" className="team-primary" disabled={busy} onClick={() => void applyPreset()}>
              {tr(language, "套用推荐预设（工程 + 研究与写作）", "Use the recommended preset (engineer + writer)", "Usar el preajuste recomendado (ingeniería + redacción)")}
            </button>
          )}
        </div>
        <div className="team-role team-role-main">
          <strong>main</strong>
          <span>{tr(language, "当前对话，使用对话自己的模型", "This conversation, on its own model", "Esta conversación, con su propio modelo")}</span>
        </div>
        {roles.map((role) => (
          <div className="team-role" key={role.role}>
            <div className="team-role-name">
              <strong>{roleLabel(role.role, language)}</strong>
              <code>{role.role}</code>
              {role.busyTask && (
                <span className="team-badge team-badge-busy" title={role.busyTask}>
                  {tr(language, `执行中 · ${role.busyWait ?? ""}`, `Working · ${role.busyWait ?? ""}`, `Trabajando · ${role.busyWait ?? ""}`)}
                </span>
              )}
            </div>
            <label className="team-field">
              <span>{tr(language, "模型", "Model", "Modelo")}</span>
              <select
                value={role.model}
                disabled={busy}
                onChange={(event) => void save(role.role, event.target.value, scopes[role.role])}
              >
                {modelChoices(role.model).map((option) => (
                  <option key={option.value} value={option.value}>{option.label}</option>
                ))}
              </select>
            </label>
            <label className="team-field team-field-wide">
              <span>{tr(language, "写入范围", "Writing area", "Área de escritura")}</span>
              <input
                value={scopes[role.role] ?? ""}
                placeholder={tr(language, "例如 code/, experiments/", "e.g. code/, experiments/", "p. ej. code/, experiments/")}
                onChange={(event) => setScopes((current) => ({ ...current, [role.role]: event.target.value }))}
                onBlur={() => {
                  if ((scopes[role.role] ?? "") !== (role.scope ?? "")) void save(role.role, role.model, scopes[role.role]);
                }}
              />
            </label>
            <div className="team-role-actions">
              <button
                type="button"
                disabled={!role.session}
                title={role.session ? role.session : tr(language, "第一次派工后才有常驻会话", "The resident conversation starts with the first assignment", "La conversación residente empieza con la primera tarea")}
                onClick={() => onOpenSession(role)}
              >
                {tr(language, "打开会话", "Open conversation", "Abrir conversación")}
              </button>
              <button
                type="button"
                className="team-danger"
                disabled={busy || Boolean(role.busyTask)}
                onClick={() => void save(role.role, null)}
              >
                {tr(language, "移除", "Remove", "Quitar")}
              </button>
            </div>
          </div>
        ))}
        <form
          className="team-add"
          onSubmit={(event) => {
            event.preventDefault();
            if (!newRoleValid) return;
            const role = newRole;
            setNewRole("");
            void save(role, currentModel || models[0]?.value || "", null);
          }}
        >
          <input
            value={newRole}
            onChange={(event) => setNewRole(event.target.value.trim().toLowerCase())}
            placeholder={tr(language, "新角色名，如 engineer、writer、figure", "New role, e.g. engineer, writer, figure", "Nuevo rol, p. ej. engineer, writer, figure")}
            aria-label={tr(language, "新角色名", "New role name", "Nombre del nuevo rol")}
          />
          <button type="submit" disabled={busy || !newRoleValid || !(currentModel || models.length)}>
            {tr(language, "添加角色", "Add role", "Añadir rol")}
          </button>
        </form>
        {roles.some((role) => role.busyTask) && (
          <p className="team-hint">{tr(language, "角色执行任务期间，不要在它的会话里发消息；任务结束后可以直接在会话里和它讨论。", "While a role is working, do not send messages in its conversation; once the task ends you can talk to it there directly.", "Mientras un rol trabaja, no envíes mensajes en su conversación; cuando termine puedes hablar con él allí.")}</p>
        )}
      </section>

      <section className="team-section" aria-label={tr(language, "等待项", "Waits", "Esperas")}>
        <div className="team-section-head">
          <h2>{tr(language, "等待项", "Waits", "Esperas")}</h2>
          {snapshot && (
            <span className="team-counts">
              {tr(
                language,
                `等待 ${snapshot.ledger.counts.waiting} · 新证据 ${snapshot.ledger.counts.new_evidence} · 受阻 ${snapshot.ledger.counts.blocked} · 已关闭 ${snapshot.ledger.counts.closed}`,
                `Waiting ${snapshot.ledger.counts.waiting} · New evidence ${snapshot.ledger.counts.new_evidence} · Blocked ${snapshot.ledger.counts.blocked} · Closed ${snapshot.ledger.counts.closed}`,
                `En espera ${snapshot.ledger.counts.waiting} · Evidencia nueva ${snapshot.ledger.counts.new_evidence} · Bloqueadas ${snapshot.ledger.counts.blocked} · Cerradas ${snapshot.ledger.counts.closed}`,
              )}
            </span>
          )}
        </div>
        {waits.length === 0 ? (
          <p className="team-empty">{tr(language, "还没有派工。在对话里让主 Agent 把工作派给某个角色即可。", "Nothing assigned yet. Ask main in the conversation to delegate work to a role.", "Aún no hay tareas. Pide a la conversación principal que delegue trabajo a un rol.")}</p>
        ) : (
          <ul className="team-waits">
            {waits.map((wait) => (
              <li key={wait.id} className={`team-wait team-wait-${wait.state}`}>
                <div className="team-wait-head">
                  <span className={`team-badge team-badge-${wait.state}`}>{tr(language, ...STATE_LABELS[wait.state])}</span>
                  <strong>{wait.title || wait.id}</strong>
                  <code>{wait.id}</code>
                  {wait.worker_role && <span className="team-wait-role">→ {roleLabel(wait.worker_role, language)}</span>}
                </div>
                {wait.wait_for && <p>{wait.wait_for}</p>}
                {wait.last_report && (
                  <p className="team-wait-report">
                    <em>{wait.last_report.outcome}</em> {wait.last_report.message}
                  </p>
                )}
                {wait.deliverables.length > 0 && (
                  <p className="team-wait-files">{wait.deliverables.map((path) => <code key={path}>{path}</code>)}</p>
                )}
              </li>
            ))}
          </ul>
        )}
      </section>
    </div>
  );
}
