import { useEffect, useLayoutEffect, useRef, useState } from "react";
import {
  isTauri,
  literaturePreferences,
  literatureRenameAttachments,
  literatureSetPreferences,
} from "../api/tauri";
import { formatUserFacingError } from "../errorMessage";
import type { Language } from "../store";
import {
  readCitationStyle,
  readCitationStyles,
  writeCitationStyle,
  type CitationStyleId,
} from "./citationEngine";
import { LITERATURE_COPY } from "./i18n";
import { SvgIcon } from "../SvgIcon";
import "./LiteratureSettings.css";

/** Mirrors `runtime::LibraryPreferences`. */
export interface LibraryPreferences {
  attachmentNameTemplate: string;
  renameAttachmentsOnImport: boolean;
}

interface AttachmentRenameEntry {
  recordId: string;
  attachmentId: string;
  from: string;
  to: string;
}

interface AttachmentRenameSkip {
  recordId: string;
  attachmentId: string;
  path: string;
  reason: string;
}

interface AttachmentRenameReport {
  dryRun: boolean;
  renamed: AttachmentRenameEntry[];
  skipped: AttachmentRenameSkip[];
}

const DEFAULT_TEMPLATE = "{creator} - {year} - {title}";

const PLACEHOLDERS = ["creator", "year", "title", "citationKey", "venue", "itemType"] as const;

const COPY = {
  cn: {
    subtitle: "附件命名仅用于当前项目，引文样式保存在本机。",
    save: "保存设置", reset: "恢复默认", savePreview: "保存并预览重命名",
    renameTitle: "预览附件重命名", previewLabel: "预览文件名",
    fields: ["作者", "年份", "标题", "引用键", "来源", "类型"],
    placeholderHint: "点击插入字段，缺失的字段会连同前面的分隔符一起省略。",
    needsDesktop: "桌面端可批量重命名已有附件。", loading: "加载中…", saving: "保存中…",
    namingTitle: "附件命名",
    templateLabel: "命名模板",
    renameOnImport: "导入和下载时自动重命名",
    renameExisting: "重命名已有附件…",
    previewing: "正在生成预览…",
    applying: "正在重命名…",
    planTitle: (count: number) => `将重命名 ${count} 个附件`,
    planEmpty: "没有需要重命名的附件。",
    skippedTitle: (count: number) => `跳过 ${count} 个`,
    apply: "确认重命名",
    cancel: "取消",
    renamed: (count: number) => `已重命名 ${count} 个附件。`,
    citationTitle: "引文复制",
    styleLabel: "引文样式",
  },
  en: {
    subtitle: "File naming applies to this project. Citation style is saved on this device.",
    save: "Save settings", reset: "Reset", savePreview: "Save and preview renaming",
    renameTitle: "Preview file renaming", previewLabel: "Filename preview",
    fields: ["Author", "Year", "Title", "Citation key", "Source", "Type"],
    placeholderHint: "Click to insert a field. Empty fields and their preceding separators are omitted.",
    needsDesktop: "Batch renaming is available in the desktop app.", loading: "Loading…", saving: "Saving…",
    namingTitle: "Attachment naming",
    templateLabel: "Naming template",
    renameOnImport: "Rename on import and download",
    renameExisting: "Rename existing attachments…",
    previewing: "Building preview…",
    applying: "Renaming…",
    planTitle: (count: number) => `${count} ${count === 1 ? "attachment" : "attachments"} will be renamed`,
    planEmpty: "Nothing to rename.",
    skippedTitle: (count: number) => `${count} skipped`,
    apply: "Rename",
    cancel: "Cancel",
    renamed: (count: number) => `Renamed ${count} ${count === 1 ? "attachment" : "attachments"}.`,
    citationTitle: "Quick Copy",
    styleLabel: "Citation style",
  },
  es: {
    subtitle: "Los nombres se configuran por proyecto. El estilo de cita se guarda en este dispositivo.",
    save: "Guardar ajustes", reset: "Restablecer", savePreview: "Guardar y previsualizar",
    renameTitle: "Vista previa del cambio de nombres", previewLabel: "Vista previa",
    fields: ["Autor", "Año", "Título", "Clave de cita", "Fuente", "Tipo"],
    placeholderHint: "Pulsa para insertar un campo. Se omiten los campos vacíos y el separador anterior.",
    needsDesktop: "El cambio de nombres por lotes requiere la aplicación de escritorio.", loading: "Cargando…", saving: "Guardando…",
    namingTitle: "Nombres de adjuntos",
    templateLabel: "Plantilla de nombre",
    renameOnImport: "Renombrar al importar y descargar",
    renameExisting: "Renombrar adjuntos existentes…",
    previewing: "Generando vista previa…",
    applying: "Renombrando…",
    planTitle: (count: number) => `Se renombrará${count === 1 ? "" : "n"} ${count} ${count === 1 ? "adjunto" : "adjuntos"}`,
    planEmpty: "No hay nada que renombrar.",
    skippedTitle: (count: number) => `${count} ${count === 1 ? "omitido" : "omitidos"}`,
    apply: "Renombrar",
    cancel: "Cancelar",
    renamed: (count: number) => `Se ${count === 1 ? "renombró" : "renombraron"} ${count} ${count === 1 ? "adjunto" : "adjuntos"}.`,
    citationTitle: "Copia rápida",
    styleLabel: "Estilo de cita",
  },
} as const;

/** Characters Windows forbids in a path component. */
const ILLEGAL_PATH_CHARS = ["\\", "/", ":", "*", "?", "\"", "<", ">", "|"];
const RUN_OF_SPACES = /\s+/g;
const EDGE_DOTS = /^[.\s]+|[.\s]+$/g;
/** Rendered client-side so the template field shows its effect immediately,
 * without a round trip for every keystroke. Kept deliberately close to
 * `runtime::render_attachment_stem`: an empty value drops its own separator. */
export function previewAttachmentName(
  template: string,
  values: Record<string, string>,
): string {
  let rendered = "";
  let pending = "";
  let rest = template;
  while (true) {
    const start = rest.indexOf("{");
    if (start < 0) break;
    const end = rest.indexOf("}", start);
    if (end < 0) break;
    pending += rest.slice(0, start);
    const value = (values[rest.slice(start + 1, end)] ?? "").trim();
    if (value) {
      if (rendered) rendered += pending;
      rendered += value;
    }
    pending = "";
    rest = rest.slice(end + 1);
  }
  if (rendered) rendered += pending + rest;
  // Mirrors `sanitize_path_component`: only the characters Windows rejects
  // in a path component are dropped. A hyphen is ordinary text and has to
  // survive, or this preview would disagree with the file that gets written.
  const illegal = new Set(ILLEGAL_PATH_CHARS);
  const cleaned = [...rendered]
    .map((character) => (illegal.has(character) ? " " : character))
    .join("")
    .replace(RUN_OF_SPACES, " ")
    .trim()
    .replace(EDGE_DOTS, "");
  return cleaned;
}

const DEFAULT_PREFERENCES: LibraryPreferences = {
  attachmentNameTemplate: DEFAULT_TEMPLATE,
  renameAttachmentsOnImport: false,
};
// Browser previews have no desktop preference service. Retain edits while the preview is open.
const previewPreferences = new Map<string | null, LibraryPreferences>();
const fileName = (path: string) => path.split(/[\\/]/).at(-1);

export default function LiteratureSettings({ language, projectId, onClose, onRenamed }: {
  language: Language;
  projectId: string | null;
  onClose: () => void;
  onRenamed: () => Promise<void>;
}) {
  const copy = COPY[language];
  const library = LITERATURE_COPY[language];
  const native = isTauri();
  const dialog = useRef<HTMLDialogElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const [saved, setSaved] = useState<LibraryPreferences | null>(() =>
    native ? null : previewPreferences.get(projectId) ?? DEFAULT_PREFERENCES);
  const [draft, setDraft] = useState(saved ?? DEFAULT_PREFERENCES);
  const [styles] = useState(readCitationStyles);
  const [savedStyle, setSavedStyle] = useState(readCitationStyle);
  const [style, setStyle] = useState<CitationStyleId>(savedStyle);
  const [plan, setPlan] = useState<AttachmentRenameReport | null>(null);
  const [visibleCount, setVisibleCount] = useState(50);
  const [busy, setBusy] = useState<"" | "save" | "preview" | "apply">("");
  const [status, setStatus] = useState("");
  const [error, setError] = useState("");
  const [retry, setRetry] = useState(0);

  useLayoutEffect(() => {
    const panel = dialog.current!;
    const opener = document.activeElement;
    panel.showModal();
    return () => {
      panel.close();
      if (opener instanceof HTMLElement) opener.focus();
    };
  }, []);

  useEffect(() => {
    if (!native) return;
    let active = true;
    setError("");
    void literaturePreferences<LibraryPreferences>(projectId).then((loaded) => {
      if (!active) return;
      setSaved(loaded);
      setDraft(loaded);
    }).catch((failure) => {
      if (active) setError(formatUserFacingError(failure, language));
    });
    return () => { active = false; };
  }, [native, projectId, retry, language]);

  const template = draft.attachmentNameTemplate.trim() || DEFAULT_TEMPLATE;
  const namingChanged = saved && (template !== saved.attachmentNameTemplate
    || draft.renameAttachmentsOnImport !== saved.renameAttachmentsOnImport);
  const dirty = namingChanged || style !== savedStyle;
  const preview = previewAttachmentName(template, {
    creator: "Sutton", year: "1998", title: "Reinforcement Learning An Introduction",
    citationKey: "sutton1998reinforcement", venue: "MIT Press", itemType: "book",
  });
  const update = (patch: Partial<LibraryPreferences>) => {
    setDraft((current) => ({ ...current, ...patch }));
    setStatus("");
    setError("");
  };
  const insertField = (name: string) => {
    const field = input.current!;
    field.setRangeText(`{${name}}`, field.selectionStart ?? field.value.length, field.selectionEnd ?? field.value.length, "end");
    update({ attachmentNameTemplate: field.value });
    field.focus();
  };

  // The rename command reads the saved project template, never the React draft.
  const save = async (previewRename: boolean) => {
    if (!saved || busy) return;
    setBusy(previewRename ? "preview" : "save");
    setError("");
    setStatus("");
    try {
      if (namingChanged) {
        const next = { ...draft, attachmentNameTemplate: template };
        const stored = native ? await literatureSetPreferences<LibraryPreferences>(next, projectId) : next;
        if (!dialog.current) return;
        if (!native) previewPreferences.set(projectId, stored);
        setSaved(stored);
        setDraft(stored);
      }
      if (style !== savedStyle) {
        writeCitationStyle(style);
        setSavedStyle(style);
      }
      if (previewRename) {
        setVisibleCount(50);
        setPlan(await literatureRenameAttachments<AttachmentRenameReport>([], true, projectId));
      } else {
        onClose();
      }
    } catch (failure) {
      setError(formatUserFacingError(failure, language));
    } finally {
      setBusy("");
    }
  };

  const applyRename = async () => {
    if (!plan?.renamed.length || busy) return;
    setBusy("apply");
    setError("");
    try {
      // Do not include new records added by a background import after the preview.
      const recordIds = [...new Set(plan.renamed.map((entry) => entry.recordId))];
      const report = await literatureRenameAttachments<AttachmentRenameReport>(recordIds, false, projectId);
      if (!dialog.current) return;
      setPlan(null);
      setStatus(copy.renamed(report.renamed.length));
      await onRenamed();
    } catch (failure) {
      setError(formatUserFacingError(failure, language));
    } finally {
      setBusy("");
    }
  };
  const dismiss = () => {
    if (busy) return;
    if (plan) { setPlan(null); setError(""); }
    else onClose();
  };
  const modifier = /Mac|iPhone|iPad/.test(navigator.platform) ? "⌘" : "Ctrl";

  return <dialog ref={dialog} className="lit-settings-dialog" aria-modal="true" aria-labelledby="lit-settings-title"
    onCancel={(event) => { event.preventDefault(); dismiss(); }}
    onKeyDown={(event) => event.stopPropagation()}
    onClick={(event) => { if (event.target === event.currentTarget && !dirty) dismiss(); }}>
    <header>
      <div><h2 id="lit-settings-title">{plan ? copy.renameTitle : library.libraryUi.settings}</h2>
        {!plan && <p>{copy.subtitle}</p>}
      </div>
      <button type="button" className="lit-settings-close" disabled={!!busy} aria-label={library.zotero.close} onClick={onClose}>
        <SvgIcon name="close" size={18} />
      </button>
    </header>
    <div className="lit-settings-body" key={plan ? "plan" : "edit"}>
      {!saved ? (error ? <button type="button" onClick={() => setRetry((n) => n + 1)}>{library.retryLoad}</button>
        : <p role="status">{copy.loading}</p>) : plan ? (
        <section className="lit-settings-plan">
          <h3>{plan.renamed.length ? copy.planTitle(plan.renamed.length) : copy.planEmpty}</h3>
          {plan.renamed.length > 0 && <ul>{plan.renamed.slice(0, visibleCount).map((entry) => (
            <li key={entry.attachmentId}><span>{fileName(entry.from)}</span><strong>→ {fileName(entry.to)}</strong></li>
          ))}</ul>}
          {plan.skipped.length > 0 && <details>
            <summary>{copy.skippedTitle(plan.skipped.length)}</summary>
            <ul>{plan.skipped.slice(0, visibleCount).map((entry) => <li key={entry.attachmentId}>{fileName(entry.path) || entry.attachmentId} · {entry.reason}</li>)}</ul>
          </details>}
          {Math.max(plan.renamed.length, plan.skipped.length) > visibleCount && (
            <button type="button" disabled={!!busy} onClick={() => setVisibleCount((n) => n + 50)}>{library.table.loadMoreSearch}</button>
          )}
        </section>
      ) : <fieldset disabled={!!busy}>
        <section>
          <h3><SvgIcon name="attachment" size={16} />{copy.namingTitle}</h3>
          <label className="lit-settings-row">{copy.renameOnImport}
            <input type="checkbox" role="switch" checked={draft.renameAttachmentsOnImport}
              onChange={(event) => update({ renameAttachmentsOnImport: event.target.checked })} />
          </label>
          <div className="lit-settings-row">
            <label htmlFor="lit-settings-template">{copy.templateLabel}</label>
            <button className="lit-settings-link" type="button" disabled={draft.attachmentNameTemplate === DEFAULT_TEMPLATE}
              onClick={() => update({ attachmentNameTemplate: DEFAULT_TEMPLATE })}><SvgIcon name="reset" size={13} />{copy.reset}</button>
          </div>
          <input id="lit-settings-template" ref={input} value={draft.attachmentNameTemplate} spellCheck={false}
            placeholder={DEFAULT_TEMPLATE} onChange={(event) => update({ attachmentNameTemplate: event.target.value })} />
          <div className="lit-settings-tokens">
            {PLACEHOLDERS.map((name, index) => <button key={name} type="button" title={`{${name}}`}
              onMouseDown={(event) => event.preventDefault()} onClick={() => insertField(name)}>
              <SvgIcon name="plus" size={12} />{copy.fields[index]}
            </button>)}
          </div>
          <p>{copy.placeholderHint}</p>
          <div className="lit-settings-preview"><SvgIcon name="document" size={17} />
            <div><p>{copy.previewLabel}</p><output>{preview ? `${preview}.pdf` : "—"}</output></div>
          </div>
          {native ? <button className="lit-settings-link" type="button" onClick={() => void save(true)}>
            {busy === "preview" ? copy.previewing : dirty ? copy.savePreview : copy.renameExisting}<SvgIcon name="chevronRight" size={14} />
          </button> : <p>{copy.needsDesktop}</p>}
        </section>
        <section>
          <h3><SvgIcon name="quote" size={16} />{copy.citationTitle}</h3>
          <label className="lit-settings-row">{copy.styleLabel}
            <select value={style} onChange={(event) => { setStyle(event.target.value); setStatus(""); }}>
              {styles.map((entry) => <option key={entry.id} value={entry.id}>{entry.name}</option>)}
            </select>
          </label>
          <div className="lit-settings-shortcuts">
            <span><kbd>{modifier} + Shift + C</kbd>{library.citation.bibliography}</span>
            <span><kbd>{modifier} + Shift + A</kbd>{library.citation.inText}</span>
          </div>
        </section>
      </fieldset>}
    </div>
    <footer>
      {error ? <p role="alert">{error}</p> : status && <p role="status">{status}</p>}
      <button type="button" disabled={!!busy} onClick={dismiss}>{copy.cancel}</button>
      {plan ? <button type="button" className="lit-settings-primary" disabled={!!busy || !plan.renamed.length} onClick={() => void applyRename()}>
        {busy === "apply" ? copy.applying : copy.apply}
      </button> : <button type="button" className="lit-settings-primary" disabled={!dirty || !!busy} onClick={() => void save(false)}>
        {busy === "save" ? copy.saving : copy.save}
      </button>}
    </footer>
  </dialog>;
}
