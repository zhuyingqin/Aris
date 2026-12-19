import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { fileListDir, fileReadText } from "../api/tauri";
import OfficialPluginArt from "../extensions/OfficialPluginArt";
import { officialPluginName } from "../extensions/officialPlugins";
import { tr } from "../language";
import type { Language } from "../store";
import { SvgIcon } from "../SvgIcon";
import type { ChatTurn } from "../types";
import {
  COPYRIGHT_ITEMS, PATENT_STAGES, fileName, ipRefreshSignature, patentStageStatuses, pick, scanIpWorkspace, stageFiles,
  type IpWorkspace,
} from "./ipWorkspaceModel";
import "./IpWorkspacePanel.css";

interface Props {
  turns: ChatTurn[];
  language: Language;
  /** Open a workspace-relative file in the side panel. */
  onOpenFile: (path: string) => void;
  /** Put a request in the composer; `send` runs it when the composer was empty. */
  onPrompt: (text: string, send: boolean) => void;
}

const access = {
  list: (path: string) => fileListDir(path),
  read: async (path: string) => (await fileReadText(path)).content,
};

const MAX_FILES = 4;

function FileChips({ files, onOpen, language }: { files: string[]; onOpen: (path: string) => void; language: Language }) {
  const [all, setAll] = useState(false);
  const shown = all ? files : files.slice(0, MAX_FILES);
  return <div className="ip-files">
    {shown.map((path) => <button key={path} type="button" className="ip-file" title={path} onClick={() => onOpen(path)}>
      <SvgIcon name="document" size={12} /><span>{fileName(path)}</span>
    </button>)}
    {!all && files.length > MAX_FILES && <button type="button" className="ip-file is-more" onClick={() => setAll(true)}>
      {tr(language, `另外 ${files.length - MAX_FILES} 个`, `${files.length - MAX_FILES} more`, `${files.length - MAX_FILES} más`)}
    </button>}
  </div>;
}

/**
 * The patent and software-copyright work of this workspace, beside the chat
 * that builds it: which stages have output, what is next, and a click to open
 * any file or continue the next stage. Read-only; it re-reads the folders when
 * a tool call in the conversation finishes.
 */
export default function IpWorkspacePanel({ turns, language, onOpenFile, onPrompt }: Props) {
  const [workspace, setWorkspace] = useState<IpWorkspace | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const generation = useRef(0);
  const signature = useMemo(() => ipRefreshSignature(turns), [turns]);

  const refresh = useCallback(async () => {
    const mine = ++generation.current;
    setLoading(true);
    try {
      const next = await scanIpWorkspace(access);
      if (mine === generation.current) { setWorkspace(next); setError(null); }
    } catch (cause) {
      if (mine === generation.current) setError(String(cause));
    } finally {
      if (mine === generation.current) setLoading(false);
    }
  }, []);

  useEffect(() => {
    const timer = window.setTimeout(() => void refresh(), 600);
    return () => window.clearTimeout(timer);
  }, [refresh, signature]);

  const empty = workspace && !workspace.patent && !workspace.copyright && workspace.disclosure.length === 0;

  return <div className="ip-panel">
    <header className="ip-panel-head">
      <div className="ip-panel-art" aria-hidden="true"><OfficialPluginArt id="ip" /></div>
      <div className="ip-panel-title">
        <strong>{officialPluginName("ip", language)}</strong>
        <span>{tr(language, "对话写出的材料会自动出现在这里", "What the chat writes shows up here", "Lo que escribe el chat aparece aquí")}</span>
      </div>
      <button type="button" className="ip-icon-btn" onClick={() => void refresh()} disabled={loading}
        aria-label={tr(language, "刷新", "Refresh", "Actualizar")} title={tr(language, "刷新", "Refresh", "Actualizar")}>
        <SvgIcon name={loading ? "spinner" : "refresh"} size={14} />
      </button>
    </header>

    {error && <p className="ip-error" role="alert">{error}</p>}
    {!workspace && !error && <p className="ip-muted" role="status">{tr(language, "正在读取…", "Reading…", "Leyendo…")}</p>}

    {empty && <section className="ip-card ip-start">
      <p className="ip-muted">{tr(language,
        "这个项目还没有专利或软著材料。选一项开始，在对话里补充你的发明或软件信息：",
        "No patent or copyright material in this project yet. Pick one to start, then describe your invention or software in the chat:",
        "Aún no hay material de patentes ni de registro en este proyecto. Elige uno y describe tu invención o software en el chat:")}</p>
      {[
        { prompt: "/patent-disclosure-skill ", title: ["写交底书 / 申请四件套", "Chinese disclosure and filing set", "Memoria y solicitud (China)"],
          hint: ["中国实务：挖掘专利点、交底书、申请文件", "CN practice: disclosure, then the four filing documents", "Práctica china: memoria y documentos de solicitud"] },
        { prompt: "/patent-pipeline ", title: ["全流程写专利", "Full patent pipeline", "Patente completa"],
          hint: ["检索 → 权利要求 → 说明书 → 审查复核 → CN/US/EP", "Prior art → claims → spec → review → CN/US/EP", "Estado de la técnica → reivindicaciones → descripción → CN/US/EP"] },
        { prompt: "/soft-copyright ", title: ["软件著作权登记", "Software copyright package", "Registro de software"],
          hint: ["申请表、60 页源程序、说明书", "Form fields, 60-page source listing, manual", "Formulario, 60 páginas de código, manual"] },
      ].map((item) => <button key={item.prompt} type="button" className="ip-start-option" onClick={() => onPrompt(item.prompt, false)}>
        <strong>{pick(language, item.title as [string, string, string])}</strong>
        <span>{pick(language, item.hint as [string, string, string])}</span>
      </button>)}
    </section>}

    {workspace?.patent && (() => {
      const { state, files, claims } = workspace.patent;
      const statuses = patentStageStatuses(files, state?.status === "completed");
      const required = PATENT_STAGES.filter((stage) => !stage.optional).length;
      const done = PATENT_STAGES.filter((stage, index) => !stage.optional && statuses[index] === "done").length;
      const type = state?.patent_type === "utility_model" ? tr(language, "实用新型", "Utility model", "Modelo de utilidad")
        : state?.patent_type ? tr(language, "发明", "Invention", "Invención") : null;
      return <section className="ip-card" aria-label={tr(language, "专利申请", "Patent application", "Solicitud de patente")}>
        <div className="ip-card-head">
          <strong>{state?.invention_title || tr(language, "专利申请", "Patent application", "Solicitud de patente")}</strong>
          <div className="ip-chips">
            {state?.jurisdiction && <span className="ip-chip">{state.jurisdiction}</span>}
            {type && <span className="ip-chip">{type}</span>}
            <span className={`ip-chip ${done === required ? "is-ok" : ""}`}>{done}/{required}</span>
          </div>
        </div>
        <div className="ip-progress" aria-hidden="true"><span style={{ width: `${(done / required) * 100}%` }} /></div>
        <ol className="ip-steps">
          {PATENT_STAGES.map((stage, index) => {
            const status = statuses[index];
            const own = stageFiles(stage, files);
            return <li key={stage.id} className={`ip-step is-${status}`}>
              <span className="ip-step-mark" aria-hidden="true">{status === "done" ? <SvgIcon name="check" size={11} /> : index + 1}</span>
              <div className="ip-step-body">
                <div className="ip-step-title">
                  <span>{pick(language, stage.label)}</span>
                  {status === "optional" && <em>{tr(language, "可选", "Optional", "Opcional")}</em>}
                  {status === "current" && <button type="button" className="ip-continue" onClick={() => onPrompt(stage.prompt, stage.send)}>
                    <SvgIcon name="play" size={11} />{stage.send ? tr(language, "继续这一步", "Do this step", "Hacer este paso") : tr(language, "开始", "Start", "Empezar")}
                  </button>}
                </div>
                {stage.id === "claims" && claims && <p className="ip-step-note">
                  {tr(language, `共 ${claims.total} 项：独立 ${claims.independent}，从属 ${claims.dependent}`,
                    `${claims.total} claims: ${claims.independent} independent, ${claims.dependent} dependent`,
                    `${claims.total} reivindicaciones: ${claims.independent} independientes, ${claims.dependent} dependientes`)}
                </p>}
                {stage.id === "claims" && claims && claims.broken.length > 0 && <p className="ip-step-note is-warning">
                  <SvgIcon name="warning" size={12} />
                  {claims.broken.slice(0, 3).map(({ claim, ref }) => tr(language, `权利要求 ${claim} 引用了 ${ref}`, `claim ${claim} cites ${ref}`, `la reivindicación ${claim} cita ${ref}`)).join("；")}
                  {tr(language, "（应只引用在它之前的权利要求）", " (a claim may only cite earlier claims)", " (solo puede citar reivindicaciones anteriores)")}
                </p>}
                {own.length > 0 && <FileChips files={own} onOpen={onOpenFile} language={language} />}
              </div>
            </li>;
          })}
        </ol>
      </section>;
    })()}

    {workspace?.copyright && (() => {
      const { files } = workspace.copyright;
      const present = COPYRIGHT_ITEMS.filter((item) => files.includes(item.path));
      return <section className="ip-card" aria-label={tr(language, "软件著作权登记", "Software copyright", "Registro de software")}>
        <div className="ip-card-head">
          <strong>{tr(language, "软件著作权登记", "Software copyright", "Registro de software")}</strong>
          <div className="ip-chips"><span className={`ip-chip ${present.length === COPYRIGHT_ITEMS.length ? "is-ok" : ""}`}>{present.length}/{COPYRIGHT_ITEMS.length}</span></div>
        </div>
        <div className="ip-progress" aria-hidden="true"><span style={{ width: `${(present.length / COPYRIGHT_ITEMS.length) * 100}%` }} /></div>
        <ul className="ip-checklist">
          {COPYRIGHT_ITEMS.map((item) => {
            const has = files.includes(item.path);
            return <li key={item.id} className={has ? "is-done" : "is-pending"}>
              <span className="ip-step-mark" aria-hidden="true">{has ? <SvgIcon name="check" size={11} /> : null}</span>
              {has
                ? <button type="button" className="ip-link" title={item.path} onClick={() => onOpenFile(item.path)}>{pick(language, item.label)}</button>
                : <span>{pick(language, item.label)}</span>}
            </li>;
          })}
        </ul>
        {present.length < COPYRIGHT_ITEMS.length && <button type="button" className="ip-continue is-block" onClick={() => onPrompt("/soft-copyright", true)}>
          <SvgIcon name="play" size={11} />{tr(language, "补齐缺少的材料", "Finish the missing items", "Completar lo que falta")}
        </button>}
      </section>;
    })()}

    {workspace && workspace.disclosure.length > 0 && <section className="ip-card" aria-label={tr(language, "交底书与申请文件", "Disclosures and filings", "Memorias y solicitudes")}>
      <div className="ip-card-head"><strong>{tr(language, "交底书与申请文件", "Disclosures and filings", "Memorias y solicitudes")}</strong></div>
      {workspace.disclosure.map((group) => <div key={group.dir} className="ip-group">
        <span className="ip-group-label">{pick(language, group.label)}</span>
        <FileChips files={group.files} onOpen={onOpenFile} language={language} />
      </div>)}
    </section>}

    {workspace && !empty && <p className="ip-footnote">
      <SvgIcon name="info" size={12} />
      {tr(language, "以上都是草稿，递交前请由你或专利代理人逐项核对。",
        "These are drafts; you or a patent attorney should check each one before filing.",
        "Son borradores; tú o un agente de patentes debéis revisarlos antes de presentarlos.")}
    </p>}
  </div>;
}
