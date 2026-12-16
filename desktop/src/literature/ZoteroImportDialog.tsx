import { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  listenLiteratureZoteroProgress,
  literatureZoteroCancel,
  literatureZoteroProbe,
  type ZoteroImportProgressEvent,
  type ZoteroImportReport,
  type ZoteroProbe,
} from "../api/tauri";
import { SvgIcon } from "../SvgIcon";
import { useStore } from "../store";
import { LITERATURE_COPY } from "./i18n";
import { useLiteratureStore } from "./literatureStore";

type Step =
  | { kind: "probing" }
  | { kind: "ready"; probe: ZoteroProbe }
  | { kind: "running"; progress: ZoteroImportProgressEvent | null; stopping: boolean }
  | { kind: "done"; report: ZoteroImportReport }
  | { kind: "failed"; message: string };

const newRequestId = () => `zotero-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;

/** Import the personal Zotero library: look for Zotero, show what an import
 * brings in, run it with progress and a stop button, then report. */
export default function ZoteroImportDialog({
  onClose,
  onImported,
}: {
  onClose: () => void;
  onImported: (report: ZoteroImportReport) => void;
}) {
  const copy = LITERATURE_COPY[useStore((s) => s.language)];
  const text = copy.zotero;
  const importZotero = useLiteratureStore((s) => s.importZotero);
  const [step, setStep] = useState<Step>({ kind: "probing" });
  const [attachments, setAttachments] = useState<"copy" | "link">("copy");
  const requestId = useRef<string | null>(null);
  const mounted = useRef(true);
  const returnFocus = useRef(document.activeElement as HTMLElement | null);
  const running = step.kind === "running";

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      if (returnFocus.current?.isConnected) returnFocus.current.focus();
    };
  }, []);

  const probe = useCallback(async () => {
    setStep({ kind: "probing" });
    try {
      const result = await literatureZoteroProbe(true);
      if (mounted.current) setStep({ kind: "ready", probe: result });
    } catch (error) {
      if (mounted.current) setStep({ kind: "failed", message: text.failed(String(error)) });
    }
  }, [text]);

  useEffect(() => { void probe(); }, [probe]);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let disposed = false;
    void listenLiteratureZoteroProgress((event) => {
      if (!mounted.current || event.requestId !== requestId.current) return;
      setStep((current) => current.kind === "running" ? { ...current, progress: event } : current);
    }).then((stop) => {
      if (disposed) stop();
      else unlisten = stop;
    }).catch(() => undefined);
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !running) onClose();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [running, onClose]);

  const start = async () => {
    const id = newRequestId();
    requestId.current = id;
    setStep({ kind: "running", progress: null, stopping: false });
    try {
      const report = await importZotero(id, { attachments });
      onImported(report);
      if (mounted.current) setStep({ kind: "done", report });
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      if (mounted.current) setStep({ kind: "failed", message: text.failed(message) });
    } finally {
      requestId.current = null;
    }
  };

  const stop = () => {
    const id = requestId.current;
    if (!id) return;
    setStep((current) => current.kind === "running" ? { ...current, stopping: true } : current);
    void literatureZoteroCancel(id).catch(() => undefined);
  };

  const blockedMessage = (probe: ZoteroProbe) => {
    if (probe.localApi === "disabled") return text.blockedDisabled;
    if (!probe.databaseFound && probe.localApi === "notRunning") return text.blockedNotFound;
    return text.blockedOther(probe.blockedReason ?? "");
  };

  const body = () => {
    switch (step.kind) {
      case "probing":
        return <p className="lit-zotero-status" role="status"><SvgIcon name="spinner" size={14} /> {text.probing}</p>;
      case "ready": {
        const { probe } = step;
        if (!probe.source) {
          return <p className="lit-zotero-blocked" role="alert">{blockedMessage(probe)}</p>;
        }
        return (
          <>
            <div className="lit-zotero-source">
              <p>{probe.source === "localApi" ? text.sourceLocalApi : text.sourceDatabase}</p>
              {probe.dataDir && <p className="lit-zotero-path" title={probe.dataDir}>{text.dataDir(probe.dataDir)}</p>}
              {probe.counts && <p className="lit-zotero-counts">{text.counts(probe.counts)}</p>}
            </div>
            <fieldset className="lit-zotero-options">
              <legend>{text.attachmentsLabel}</legend>
              <label>
                <input type="radio" name="lit-zotero-attachments" value="copy"
                  checked={attachments === "copy"} onChange={() => setAttachments("copy")} />
                <span><strong>{text.attachmentsCopy}</strong><small>{text.attachmentsCopyHint}</small></span>
              </label>
              <label>
                <input type="radio" name="lit-zotero-attachments" value="link"
                  checked={attachments === "link"} onChange={() => setAttachments("link")} />
                <span><strong>{text.attachmentsLink}</strong><small>{text.attachmentsLinkHint}</small></span>
              </label>
            </fieldset>
            <p className="lit-zotero-note">{text.notImported}</p>
          </>
        );
      }
      case "running": {
        const { progress, stopping } = step;
        const phase = progress ? text.phase[progress.phase] ?? progress.phase : text.phase.reading;
        const ratio = progress && progress.total > 0 ? Math.min(1, progress.done / progress.total) : null;
        return (
          <div className="lit-zotero-progress" role="status" aria-live="polite">
            <p>
              <span>{stopping ? text.stopping : phase}</span>
              {progress && progress.total > 0 && <span>{text.progress(progress.done, progress.total)}</span>}
            </p>
            <div className={"lit-zotero-bar" + (ratio === null ? " indeterminate" : "")}
              role="progressbar" aria-valuemin={0} aria-valuemax={100}
              aria-valuenow={ratio === null ? undefined : Math.round(ratio * 100)} aria-label={phase}>
              <span style={ratio === null ? undefined : { width: `${ratio * 100}%` }} />
            </div>
          </div>
        );
      }
      case "done": {
        const { report } = step;
        return (
          <div className="lit-zotero-report" role="status">
            <h3>{report.cancelled ? text.cancelledHeading : text.doneHeading}</h3>
            <p>{text.report(report)}</p>
            {report.cancelled && <p>{text.cancelledHint}</p>}
            {(report.skipped > 0 || report.standaloneNotes > 0 || report.standaloneAttachments > 0
              || report.drawingAnnotations > 0) && (
              <p className="lit-zotero-note">{text.reportLeftOut(report)}</p>
            )}
            {report.warningCount > 0 && (
              <details>
                <summary>{text.warnings(report.warningCount)}</summary>
                <ul>{report.warnings.map((warning, index) => <li key={index}>{warning}</li>)}</ul>
              </details>
            )}
          </div>
        );
      }
      case "failed":
        return <p className="lit-zotero-blocked" role="alert">{step.message}</p>;
    }
  };

  const canStart = step.kind === "ready" && step.probe.source !== null;
  const canRecheck = step.kind === "ready" || step.kind === "failed";

  return createPortal(
    <div
      className="lit-new-item-overlay"
      role="presentation"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget && !running) onClose();
      }}
    >
      <div className="lit-new-item-modal lit-zotero-modal" role="dialog" aria-modal="true" aria-labelledby="lit-zotero-heading">
        <header className="lit-new-item-head">
          <div>
            <h2 id="lit-zotero-heading">{text.heading}</h2>
            <p>{text.intro}</p>
          </div>
          <button type="button" className="lit-card-browser-close" onClick={onClose} disabled={running} aria-label={copy.dismiss}>
            <SvgIcon name="close" size={16} />
          </button>
        </header>
        <div className="lit-zotero-body">{body()}</div>
        <footer className="lit-new-item-actions">
          {running ? (
            <button type="button" onClick={stop} disabled={step.stopping}>
              {step.stopping ? text.stopping : text.stop}
            </button>
          ) : (
            <>
              {canRecheck && <button type="button" onClick={() => void probe()}>{text.recheck}</button>}
              <button type="button" onClick={onClose}>{text.close}</button>
              {step.kind !== "done" && (
                <button type="button" className="primary" disabled={!canStart} onClick={() => void start()}>
                  {text.start}
                </button>
              )}
            </>
          )}
        </footer>
      </div>
    </div>,
    document.body,
  );
}
