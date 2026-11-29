// The file tree beside the editor: workspace listing, rename/delete/upload,
// drag-and-drop and the "new document" affordances.
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import {
  fileCreateDir,
  fileCreateText,
  fileDelete,
  fileDuplicate,
  fileListDir,
  fileOpen,
  fileRename,
  fileReveal,
  isTauri,
  typesetImportFile,
  type FileTreeEntry,
} from "../api/tauri";
import { useStore } from "../store";
import { FileIcon } from "./FileIcon";
import { canDropOn, moveDestination, remapExpandedPaths, type TreeDropTarget } from "./treeMove";
import { TYPESET_EDITOR_COPY } from "./i18n";
import { basename, dirname, escapeLatexText, extension, sameWorkspacePath } from "./latexText";
import { ToolIcon } from "./ToolIcon";
import type { TypesetTemplate } from "./TypesetLibraryCopy";
import { isBuildArtifactPath, TYPESET_IMAGE_EXTENSIONS, TYPESET_TEXT_SOURCE_EXTENSIONS, workDirForSource } from "./typesetPaths";

const DEFAULT_LATEX_DOCUMENT = `\\documentclass{article}
\\usepackage[margin=1in]{geometry}
\\usepackage{hyperref}

\\title{SomniQ LaTeX Draft}
\\author{}
\\date{\\today}

\\begin{document}
\\maketitle

This document is ready for TeX Live compilation inside SomniQ Studio.

\\section{Notes}

Edit the source and compile to refresh the PDF preview.

\\end{document}
`;
export type TypesetFileMutation =
  | { type: "delete"; path: string; isDir: boolean }
  | { type: "rename"; path: string; newPath: string; isDir: boolean };

export function isAuxiliaryFile(path: string): boolean {
  return isBuildArtifactPath(path);
}

/** Han, kana and Hangul: text pdflatex cannot typeset without extra setup. */
const CJK_TEXT = /[぀-ヿ㐀-䶿一-鿿가-힯豈-﫿]/;

/**
 * A new document whose title is Chinese (or Japanese/Korean) gets ctex and an
 * explicit XeLaTeX request. Without them it was `\documentclass{article}` +
 * a Chinese `\title`, which engine detection rightly sends to pdflatex — and
 * pdflatex fails on the very first character.
 */
function withCjkSupport(source: string): string {
  const lines = source.split("\n");
  const classLine = lines.findIndex((line) => line.startsWith("\\documentclass"));
  lines.splice(classLine + 1, 0, "\\usepackage[UTF8]{ctex}");
  return `% !TeX program = xelatex\n${lines.join("\n")}`;
}

export function defaultSourceFor(path: string, template: TypesetTemplate = "article", title = "SomniQ LaTeX Draft"): string {
  const source = templateSourceFor(path, template, title);
  return CJK_TEXT.test(title) ? withCjkSupport(source) : source;
}

function templateSourceFor(_path: string, template: TypesetTemplate, title: string): string {
  const escapedTitle = escapeLatexText(title.trim() || "Untitled document");
  if (template === "beamer") {
    return `\\documentclass[aspectratio=169]{beamer}
\\usetheme{metropolis}

\\title{${escapedTitle}}
\\author{}
\\date{\\today}

\\begin{document}

\\begin{frame}
  \\titlepage
\\end{frame}

\\begin{frame}{Overview}
  \\begin{itemize}
    \\item Start with the problem and motivation.
    \\item Add one idea per slide.
  \\end{itemize}
\\end{frame}

\\end{document}
`;
  }
  if (template === "report") {
    return `\\documentclass[11pt]{report}
\\usepackage[margin=1in]{geometry}
\\usepackage{hyperref}

\\title{${escapedTitle}}
\\author{}
\\date{\\today}

\\begin{document}
\\maketitle
\\tableofcontents

\\chapter{Introduction}

Start writing your report here.

\\end{document}
`;
  }
  if (template === "poster") {
    return `\\documentclass{beamer}
\\usepackage[size=a1,scale=1.1]{beamerposter}

\\title{${escapedTitle}}
\\author{}
\\date{}

\\begin{document}
\\begin{frame}[t]
  \\begin{columns}[t]
    \\begin{column}{.48\\textwidth}
      \\begin{block}{Motivation}
        Summarize the research question and why it matters.
      \\end{block}
    \\end{column}
    \\begin{column}{.48\\textwidth}
      \\begin{block}{Results}
        Add the main evidence, figures, and conclusions.
      \\end{block}
    \\end{column}
  \\end{columns}
\\end{frame}
\\end{document}
`;
  }
  return DEFAULT_LATEX_DOCUMENT.replace("SomniQ LaTeX Draft", escapedTitle);
}
export interface ExplorerProps {
  projectPath: string | null;
  rootPath: string;
  activeSourcePath: string | null;
  activePreviewPath: string | null;
  /** The file TeX is pointed at, marked in the tree; null means "detect it". */
  mainDocumentPath: string | null;
  refreshKey: number;
  /** Files changed by Chat, Git, or an external program and awaiting review. */
  reviewPaths?: readonly string[];
  reviewLabel?: string;
  onOpenPath: (path: string) => void;
  onFileMutation: (mutation: TypesetFileMutation) => void;
  onSetMainDocument: (path: string | null) => void;
}
export default function TypesetExplorer({
  projectPath,
  rootPath,
  activeSourcePath,
  activePreviewPath,
  mainDocumentPath,
  refreshKey,
  reviewPaths = [],
  reviewLabel = "Review",
  onOpenPath,
  onFileMutation,
  onSetMainDocument,
}: ExplorerProps) {
  const language = useStore((state) => state.language);
  const copy = TYPESET_EDITOR_COPY[language].explorer;
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set(["", "papers"]));
  const [children, setChildren] = useState<Record<string, FileTreeEntry[]>>({});
  const [loading, setLoading] = useState<Set<string>>(() => new Set());
  const [error, setError] = useState<string | null>(null);
  const [operationBusy, setOperationBusy] = useState(false);
  const [rowMenu, setRowMenu] = useState<
    | { x: number; y: number; entry: FileTreeEntry; isRoot?: false }
    | { x: number; y: number; isRoot: true }
    | null
  >(null);
  const [rowMenuPos, setRowMenuPos] = useState<{ left: number; top: number } | null>(null);
  const rowMenuRef = useRef<HTMLDivElement | null>(null);
  const [renameTarget, setRenameTarget] = useState<FileTreeEntry | null>(null);
  const [renameValue, setRenameValue] = useState("");
  const [createTarget, setCreateTarget] = useState<{ parent: string; isDir: boolean } | null>(null);
  const [createValue, setCreateValue] = useState("");
  const [deleteTarget, setDeleteTarget] = useState<FileTreeEntry | null>(null);
  const renameInputRef = useRef<HTMLInputElement | null>(null);
  // A refresh must not replace a newer project's children if an older directory
  // read happens to finish after the user has switched projects.
  const treeScopeEpochRef = useRef(0);
  const treeScopeRef = useRef<string | null>(null);
  const rootName = basename(rootPath) || basename(projectPath) || copy.rootFallback;

  const loadDir = useCallback(async (path: string, expectedScopeEpoch = treeScopeEpochRef.current) => {
    setLoading((items) => new Set(items).add(path));
    setError(null);
    try {
      const entries = await fileListDir(path || null);
      if (treeScopeEpochRef.current === expectedScopeEpoch) {
        setChildren((current) => ({ ...current, [path]: entries }));
      }
    } catch (loadError) {
      setError(String(loadError));
    } finally {
      setLoading((items) => {
        const next = new Set(items);
        next.delete(path);
        return next;
      });
    }
  }, []);

  useEffect(() => {
    const parentDir = workDirForSource(activeSourcePath);
    const dirs = parentDir && parentDir !== rootPath ? [rootPath, parentDir] : [rootPath];
    const scope = `${projectPath ?? ""}\u0000${rootPath}`;
    const scopeChanged = treeScopeRef.current !== scope;
    treeScopeRef.current = scope;
    if (scopeChanged) treeScopeEpochRef.current += 1;
    const scopeEpoch = treeScopeEpochRef.current;
    setExpanded((current) => {
      if (scopeChanged) return new Set(dirs);
      const next = new Set(current);
      for (const dir of dirs) next.add(dir);
      return next;
    });
    // Do not clear a live tree for an ordinary refresh (compile, bibliography
    // sync, or main-document selection). Emptying its children clamps the
    // scroll position and collapses user-opened folders, which looks like the
    // file tree jumped to the top. A real project/work-directory change still
    // starts with a clean tree.
    if (scopeChanged) setChildren({});
    void loadDir(rootPath, scopeEpoch);
    if (parentDir) void loadDir(parentDir, scopeEpoch);
  }, [loadDir, projectPath, refreshKey, activeSourcePath, rootPath]);

  useLayoutEffect(() => {
    if (!rowMenu || !rowMenuRef.current) {
      setRowMenuPos(null);
      return;
    }
    const rect = rowMenuRef.current.getBoundingClientRect();
    const margin = 8;
    const maxLeft = Math.max(margin, window.innerWidth - rect.width - margin);
    const maxTop = Math.max(margin, window.innerHeight - rect.height - margin);
    const left = Math.min(Math.max(margin, rowMenu.x), maxLeft);
    const top = Math.min(Math.max(margin, rowMenu.y), maxTop);
    setRowMenuPos((prev) => (prev && prev.left === left && prev.top === top ? prev : { left, top }));
  }, [rowMenu]);

  useEffect(() => {
    if (!rowMenu) return;
    const dismiss = () => setRowMenu(null);
    const onScroll = (event: Event) => {
      if (!rowMenuRef.current?.contains(event.target as Node)) setRowMenu(null);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        setRowMenu(null);
      }
    };
    window.addEventListener("pointerdown", dismiss);
    window.addEventListener("resize", dismiss);
    window.addEventListener("blur", dismiss);
    document.addEventListener("scroll", onScroll, true);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("pointerdown", dismiss);
      window.removeEventListener("resize", dismiss);
      window.removeEventListener("blur", dismiss);
      document.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [rowMenu]);

  useEffect(() => {
    if (!renameTarget) return;
    const frame = window.requestAnimationFrame(() => renameInputRef.current?.select());
    return () => window.cancelAnimationFrame(frame);
  }, [renameTarget]);

  const toggleDir = (path: string) => {
    setExpanded((items) => {
      const next = new Set(items);
      if (next.has(path)) next.delete(path);
      else {
        next.add(path);
        if (!children[path] && !loading.has(path)) void loadDir(path);
      }
      return next;
    });
  };

  const refreshAfterChange = useCallback(async (paths: string[]) => {
    await Promise.all(Array.from(new Set(paths)).map((path) => loadDir(path)));
  }, [loadDir]);

  const openRenameDialog = (entry: FileTreeEntry) => {
    setRenameValue(entry.name);
    setRenameTarget(entry);
    setRowMenu(null);
  };

  const renameEntry = async () => {
    if (!renameTarget) return;
    const nextName = renameValue.trim();
    if (!nextName || /[\\/]/.test(nextName)) {
      setError(copy.renameNameError);
      return;
    }
    if (nextName === renameTarget.name) {
      setRenameTarget(null);
      return;
    }
    const oldPath = renameTarget.path;
    const parent = dirname(oldPath);
    const newPath = parent ? `${parent}/${nextName}` : nextName;
    setOperationBusy(true);
    setError(null);
    try {
      const renamed = await fileRename(oldPath, newPath);
      setExpanded((items) => {
        const next = new Set<string>();
        const prefix = `${oldPath}/`;
        for (const path of items) {
          if (path === oldPath) next.add(renamed.path);
          else if (renameTarget.isDir && path.startsWith(prefix)) next.add(`${renamed.path}/${path.slice(prefix.length)}`);
          else next.add(path);
        }
        return next;
      });
      await refreshAfterChange([dirname(oldPath), dirname(renamed.path)]);
      onFileMutation({ type: "rename", path: oldPath, newPath: renamed.path, isDir: renameTarget.isDir });
      setRenameTarget(null);
    } catch (renameError) {
      setError(String(renameError));
    } finally {
      setOperationBusy(false);
    }
  };

  const deleteEntry = async () => {
    if (!deleteTarget) return;
    setOperationBusy(true);
    setError(null);
    try {
      await fileDelete(deleteTarget.path);
      setExpanded((items) => {
        const next = new Set<string>();
        const prefix = `${deleteTarget.path}/`;
        for (const path of items) {
          if (path !== deleteTarget.path && !path.startsWith(prefix)) next.add(path);
        }
        return next;
      });
      await refreshAfterChange([dirname(deleteTarget.path)]);
      onFileMutation({ type: "delete", path: deleteTarget.path, isDir: deleteTarget.isDir });
      setDeleteTarget(null);
    } catch (deleteError) {
      setError(String(deleteError));
    } finally {
      setOperationBusy(false);
    }
  };

  const duplicateEntry = async (entry: FileTreeEntry) => {
    setOperationBusy(true);
    setError(null);
    try {
      const duplicated = await fileDuplicate(entry.path);
      const parent = dirname(entry.path);
      setExpanded((items) => {
        const next = new Set(items);
        next.add(parent);
        if (duplicated.isDir) next.add(duplicated.path);
        return next;
      });
      await refreshAfterChange([parent]);
    } catch (duplicateError) {
      setError(String(duplicateError));
    } finally {
      setOperationBusy(false);
      setRowMenu(null);
    }
  };

  const copyPath = async (path: string) => {
    try {
      await navigator.clipboard?.writeText(path);
    } catch (copyError) {
      setError(copy.copyPathError(String(copyError)));
    } finally {
      setRowMenu(null);
    }
  };

  // --- Drag and drop: move an entry into another folder ------------------
  // The file tree is the only place a project's layout can be reorganised, and
  // renaming each file by hand to move it is what Overleaf's draggable tree
  // exists to avoid. The rules live in `treeMove.ts`; this is the wiring.
  const [dragged, setDragged] = useState<TreeDropTarget | null>(null);
  const [dropTarget, setDropTarget] = useState<string | null>(null);

  const moveEntry = async (source: TreeDropTarget, target: TreeDropTarget) => {
    const destination = moveDestination(source.path, target);
    if (!destination) return;
    setOperationBusy(true);
    setError(null);
    try {
      const moved = await fileRename(source.path, destination);
      setExpanded((items) => remapExpandedPaths(items, source.path, moved.path));
      await refreshAfterChange([dirname(source.path), dirname(moved.path)]);
      onFileMutation({ type: "rename", path: source.path, newPath: moved.path, isDir: source.isDir });
    } catch (moveError) {
      setError(String(moveError));
    } finally {
      setOperationBusy(false);
    }
  };

  /** Drag handlers for one row; the same set works for files and folders. */
  const dragHandlers = (entry: TreeDropTarget) => ({
    draggable: true,
    onDragStart: (event: React.DragEvent) => {
      setDragged(entry);
      event.dataTransfer.effectAllowed = "move";
      // Some platforms refuse to start a drag with no payload at all.
      event.dataTransfer.setData("text/plain", entry.path);
    },
    onDragEnd: () => {
      setDragged(null);
      setDropTarget(null);
    },
    onDragOver: (event: React.DragEvent) => {
      if (!canDropOn(dragged?.path ?? null, entry)) return;
      // Only `preventDefault` on a target that will accept the drop, so the
      // cursor says "no" over the ones that will not.
      event.preventDefault();
      event.dataTransfer.dropEffect = "move";
      const directory = entry.isDir ? entry.path : dirname(entry.path);
      if (dropTarget !== directory) setDropTarget(directory);
    },
    onDragLeave: () => {
      const directory = entry.isDir ? entry.path : dirname(entry.path);
      setDropTarget((current) => (current === directory ? null : current));
    },
    onDrop: (event: React.DragEvent) => {
      event.preventDefault();
      event.stopPropagation();
      const source = dragged;
      setDragged(null);
      setDropTarget(null);
      if (source) void moveEntry(source, entry);
    },
  });

  const openCreateDialog = (parent: string, isDir: boolean) => {
    setRowMenu(null);
    setCreateTarget({ parent, isDir });
    setCreateValue("");
  };

  const createEntry = async () => {
    if (!createTarget) return;
    const name = createValue.trim();
    if (!name || /[\\/]/.test(name)) {
      setError(copy.renameNameError);
      return;
    }
    const parent = createTarget.parent;
    const path = parent ? `${parent}/${name}` : name;
    setOperationBusy(true);
    setError(null);
    try {
      if (createTarget.isDir) {
        await fileCreateDir(path);
      } else {
        // A new .tex starts as a compilable document rather than an empty file
        // you have to remember the preamble for.
        await fileCreateText(path, extension(path) === ".tex" ? defaultSourceFor(path, "article", name.replace(/\.tex$/i, "")) : "");
      }
      setExpanded((items) => {
        const next = new Set(items);
        next.add(parent);
        if (createTarget.isDir) next.add(path);
        return next;
      });
      await refreshAfterChange([parent]);
      setCreateTarget(null);
      if (!createTarget.isDir) onOpenPath(path);
    } catch (createError) {
      setError(String(createError));
    } finally {
      setOperationBusy(false);
    }
  };

  /**
   * Overleaf's "upload" for a desktop app: pick files anywhere on disk and copy
   * them into the project, because a `\includegraphics` cannot reach outside it.
   */
  /** Copy files from anywhere on disk into `parent` (a clash gets `-2`, …). */
  const importSources = async (sources: readonly string[], parent: string) => {
    if (sources.length === 0) return;
    setOperationBusy(true);
    setError(null);
    try {
      for (const source of sources) {
        const name = source.split(/[\\/]/).pop();
        if (!name) continue;
        await typesetImportFile(source, parent ? `${parent}/${name}` : name);
      }
      setExpanded((items) => new Set(items).add(parent));
      await refreshAfterChange([parent]);
    } catch (importError) {
      setError(String(importError));
    } finally {
      setOperationBusy(false);
    }
  };
  const importSourcesRef = useRef(importSources);
  importSourcesRef.current = importSources;

  const importFiles = async (parent: string) => {
    setRowMenu(null);
    try {
      const picked = await openFileDialog({ multiple: true, title: copy.importFile });
      const sources = Array.isArray(picked) ? picked : typeof picked === "string" ? [picked] : [];
      await importSources(sources, parent);
    } catch (importError) {
      setError(String(importError));
    }
  };

  // Files dropped from the system file manager onto the tree are imported into
  // the folder under the pointer (or the project root). The drop is a window-
  // wide Tauri event, so it only counts when it lands on this visible tree.
  const treeRef = useRef<HTMLDivElement | null>(null);
  const rootPathRef = useRef(rootPath);
  rootPathRef.current = rootPath;
  useEffect(() => {
    if (!isTauri()) return;
    let disposed = false;
    let unlisten: (() => void) | null = null;
    void import("@tauri-apps/api/webview")
      .then(({ getCurrentWebview }) => getCurrentWebview().onDragDropEvent((event) => {
        if (disposed || event.payload.type !== "drop") return;
        const tree = treeRef.current;
        if (!tree || tree.offsetParent === null) return;
        const scale = window.devicePixelRatio || 1;
        const x = event.payload.position.x / scale;
        const y = event.payload.position.y / scale;
        const box = tree.getBoundingClientRect();
        if (x < box.left || x > box.right || y < box.top || y > box.bottom) return;
        const row = document.elementFromPoint(x, y)?.closest<HTMLElement>("[data-tree-path]");
        const parent = row
          ? row.dataset.treeDir === "true" ? row.dataset.treePath ?? "" : dirname(row.dataset.treePath ?? "")
          : rootPathRef.current;
        void importSourcesRef.current(event.payload.paths, parent);
      }))
      .then((cleanup) => {
        if (disposed) cleanup();
        else unlisten = cleanup;
      })
      .catch(() => undefined);
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  const renderEntry = (entry: FileTreeEntry, depth: number) => {
    const isExpanded = expanded.has(entry.path);
    const sourceActive = activeSourcePath === entry.path;
    const previewActive = !sourceActive && activePreviewPath === entry.path;
    const reviewPending = !entry.isDir && reviewPaths.some((path) => sameWorkspacePath(path, entry.path));
    const reviewChildren = entry.isDir
      ? reviewPaths.filter((path) => path.startsWith(`${entry.path.replace(/\/$/, "")}/`)).length
      : 0;
    const nested = children[entry.path] ?? [];
    const hasLoadedChildren = Object.prototype.hasOwnProperty.call(children, entry.path);
    const ext = extension(entry.path);
    const isAux = !entry.isDir && isAuxiliaryFile(entry.path);
    const openable = entry.isDir || ext === ".tex" || ext === ".pdf" || TYPESET_TEXT_SOURCE_EXTENSIONS.has(ext) || TYPESET_IMAGE_EXTENSIONS.has(ext);
    return (
      <div key={entry.path}>
        <button
          type="button"
          data-tree-path={entry.path}
          data-tree-dir={entry.isDir ? "true" : "false"}
          {...dragHandlers(entry)}
          className={`typeset-tree-row entity-name${entry.isDir ? " folder" : " file"}${isAux ? " is-aux" : ""}${sourceActive ? " active selected" : ""}${previewActive ? " preview-active" : ""}${reviewPending || reviewChildren ? " review-pending" : ""}${dragged?.path === entry.path ? " dragging" : ""}${dropTarget === (entry.isDir ? entry.path : dirname(entry.path)) ? " drop-target" : ""}`}
          style={{ paddingLeft: `${depth * 12 + 4}px` }}
          title={openable ? entry.path : copy.rightClickHint(entry.path)}
          onClick={() => {
            if (!openable) return;
            if (entry.isDir) toggleDir(entry.path);
            else onOpenPath(entry.path);
          }}
          onContextMenu={(event) => {
            event.preventDefault();
            setRowMenu({ x: event.clientX, y: event.clientY, entry });
          }}
        >
          <span className={`typeset-tree-caret${entry.isDir ? " is-dir" : " is-file"}${isExpanded ? " expanded" : ""}`}>
            {entry.isDir ? <ToolIcon name="chevron" /> : null}
          </span>
          <FileIcon path={entry.path} dir={entry.isDir} />
          <span className="typeset-tree-name">{entry.name}</span>
          {mainDocumentPath === entry.path && (
            <span className="typeset-tree-main-badge" title={copy.setAsMainDocument}>{copy.mainDocumentBadge}</span>
          )}
          {reviewPending && (
            <span className="typeset-tree-review-badge" title={reviewLabel}>{reviewLabel}</span>
          )}
          {reviewChildren > 0 && (
            <span className="typeset-tree-review-count" title={reviewLabel}>{reviewChildren}</span>
          )}
        </button>
        {entry.isDir && isExpanded && (
          <div>
            {loading.has(entry.path) && !hasLoadedChildren && (
              <div className="typeset-tree-muted" style={{ paddingLeft: `${(depth + 1) * 12 + 20}px` }}>
                {copy.loading}
              </div>
            )}
            {!loading.has(entry.path) && nested.length === 0 && hasLoadedChildren && (
              <div className="typeset-tree-muted" style={{ paddingLeft: `${(depth + 1) * 12 + 20}px` }}>
                {copy.empty}
              </div>
            )}
            {nested.map((child) => renderEntry(child, depth + 1))}
          </div>
        )}
      </div>
    );
  };

  const rootChildren = children[rootPath] ?? [];
  const rootHasLoadedChildren = Object.prototype.hasOwnProperty.call(children, rootPath);

  return (
    <aside className="typeset-sidebar file-tree ide-react-file-tree-panel editor-sidebar" aria-label={copy.fileTreeLabel}>
      <div className="file-tree-toolbar typeset-sidebar-head">
        <div className="file-tree-expand-collapse-button">
          <ToolIcon name="chevron" className="file-tree-expand-icon" />
          <h4>{copy.fileTreeHeading}</h4>
        </div>
        <div className="typeset-tree-actions">
          <button
            type="button"
            className="typeset-icon-btn"
            title={copy.newTexFile}
            aria-label={copy.newTexFile}
            disabled={operationBusy}
            onClick={() => openCreateDialog(rootPath, false)}
          >
            <ToolIcon name="new" />
          </button>
          <button
            type="button"
            className="typeset-icon-btn"
            title={copy.newFolder}
            aria-label={copy.newFolder}
            disabled={operationBusy}
            onClick={() => openCreateDialog(rootPath, true)}
          >
            <ToolIcon name="files" />
          </button>
          <button
            type="button"
            className="typeset-icon-btn"
            title={copy.importFile}
            aria-label={copy.importFile}
            disabled={operationBusy}
            onClick={() => void importFiles(rootPath)}
          >
            <ToolIcon name="download" />
          </button>
        </div>
      </div>
      <span className="typeset-sidebar-subpath" title={rootPath || rootName}>{rootPath || rootName}</span>
      {error && <div className="typeset-inline-error">{error}</div>}
      <div
        className="typeset-tree file-tree-inner"
        ref={treeRef}
        onContextMenu={(event) => {
          if ((event.target as HTMLElement | null)?.closest("[data-tree-path], .typeset-tree-root")) return;
          event.preventDefault();
          setRowMenu({ x: event.clientX, y: event.clientY, isRoot: true });
        }}
      >
        <button
          type="button"
          className="typeset-tree-root entity-name"
          onClick={() => toggleDir(rootPath)}
          onContextMenu={(event) => {
            event.preventDefault();
            event.stopPropagation();
            setRowMenu({ x: event.clientX, y: event.clientY, isRoot: true });
          }}
        >
          <span className={`typeset-tree-caret is-dir${expanded.has(rootPath) ? " expanded" : ""}`}>
            <ToolIcon name="chevron" />
          </span>
          <FileIcon path={rootName} dir />
          <span>{rootName}</span>
        </button>
        {expanded.has(rootPath) && (
          <div>
            {loading.has(rootPath) && !rootHasLoadedChildren && <div className="typeset-tree-muted root">{copy.loading}</div>}
            {rootChildren.map((entry) => renderEntry(entry, 0))}
          </div>
        )}
      </div>
      {rowMenu && typeof document !== "undefined" && createPortal(
        <div
          ref={rowMenuRef}
          className="typeset-tree-menu"
          style={{ left: rowMenuPos?.left ?? rowMenu.x, top: rowMenuPos?.top ?? rowMenu.y }}
          role="menu"
          aria-label={copy.fileActionsLabel}
          onPointerDown={(event) => event.stopPropagation()}
          onContextMenu={(event) => event.preventDefault()}
          onKeyDown={(event) => {
            const buttons = Array.from(rowMenuRef.current?.querySelectorAll<HTMLButtonElement>("button:not(:disabled)") ?? []);
            if (buttons.length === 0) return;
            const index = buttons.indexOf(document.activeElement as HTMLButtonElement);
            if (event.key === "ArrowDown") {
              event.preventDefault();
              buttons[(index + 1) % buttons.length]?.focus();
            } else if (event.key === "ArrowUp") {
              event.preventDefault();
              buttons[index <= 0 ? buttons.length - 1 : index - 1]?.focus();
            } else if (event.key === "Home") {
              event.preventDefault();
              buttons[0]?.focus();
            } else if (event.key === "End") {
              event.preventDefault();
              buttons[buttons.length - 1]?.focus();
            }
          }}
        >
          {rowMenu.isRoot ? (
            <>
              <button type="button" role="menuitem" disabled={operationBusy} onClick={() => openCreateDialog(rootPath, false)}>
                {copy.newTexFile}
              </button>
              <button type="button" role="menuitem" disabled={operationBusy} onClick={() => openCreateDialog(rootPath, true)}>
                {copy.newFolder}
              </button>
              <button type="button" role="menuitem" disabled={operationBusy} onClick={() => void importFiles(rootPath)}>
                {copy.importFile}
              </button>
              <button
                type="button"
                role="menuitem"
                disabled={operationBusy}
                onClick={() => {
                  void fileReveal(rootPath || ".").catch((revealError) => setError(String(revealError)));
                  setRowMenu(null);
                }}
              >
                {copy.showInFolder}
              </button>
            </>
          ) : (
            <>
              {rowMenu.entry.isDir && (
                <>
                  <button type="button" role="menuitem" disabled={operationBusy} onClick={() => openCreateDialog(rowMenu.entry.path, false)}>
                    {copy.newTexFile}
                  </button>
                  <button type="button" role="menuitem" disabled={operationBusy} onClick={() => openCreateDialog(rowMenu.entry.path, true)}>
                    {copy.newFolder}
                  </button>
                  <button type="button" role="menuitem" disabled={operationBusy} onClick={() => void importFiles(rowMenu.entry.path)}>
                    {copy.importFile}
                  </button>
                </>
              )}
              {!rowMenu.entry.isDir && extension(rowMenu.entry.path) === ".tex" && (
                <button
                  type="button"
                  role="menuitem"
                  disabled={operationBusy}
                  onClick={() => {
                    const path = rowMenu.entry.path;
                    setRowMenu(null);
                    onSetMainDocument(mainDocumentPath === path ? null : path);
                  }}
                >
                  {mainDocumentPath === rowMenu.entry.path ? copy.clearMainDocument : copy.setAsMainDocument}
                </button>
              )}
              <button type="button" role="menuitem" disabled={operationBusy} onClick={() => void copyPath(rowMenu.entry.path)}>
                {copy.copyPath}
              </button>
              <button type="button" role="menuitem" disabled={operationBusy} onClick={() => void duplicateEntry(rowMenu.entry)}>
                {copy.duplicate}
              </button>
              {!rowMenu.entry.isDir && (
                <button
                  type="button"
                  role="menuitem"
                  disabled={operationBusy}
                  onClick={() => {
                    void fileOpen(rowMenu.entry.path).catch((openError) => setError(String(openError)));
                    setRowMenu(null);
                  }}
                >
                  {copy.openWithSystem}
                </button>
              )}
              <button
                type="button"
                role="menuitem"
                disabled={operationBusy}
                onClick={() => {
                  void fileReveal(rowMenu.entry.path).catch((revealError) => setError(String(revealError)));
                  setRowMenu(null);
                }}
              >
                {copy.showInFolder}
              </button>
              <button type="button" role="menuitem" disabled={operationBusy} onClick={() => openRenameDialog(rowMenu.entry)}>
                {copy.rename}
              </button>
              <button
                type="button"
                role="menuitem"
                className="danger"
                disabled={operationBusy}
                onClick={() => {
                  setDeleteTarget(rowMenu.entry);
                  setRowMenu(null);
                }}
              >
                {copy.delete}
              </button>
            </>
          )}
        </div>,
        document.body,
      )}
      {renameTarget && typeof document !== "undefined" && createPortal(
        <div className="typeset-file-dialog-backdrop" role="presentation">
          <form
            className="typeset-file-dialog"
            role="dialog"
            aria-modal="true"
            aria-labelledby="typeset-rename-title"
            onSubmit={(event) => {
              event.preventDefault();
              void renameEntry();
            }}
          >
            <h3 id="typeset-rename-title">{copy.renameTitle(renameTarget.isDir)}</h3>
            <label>
              {copy.nameLabel}
              <input
                ref={renameInputRef}
                value={renameValue}
                disabled={operationBusy}
                onChange={(event) => setRenameValue(event.target.value)}
              />
            </label>
            <div className="typeset-file-dialog-actions">
              <button type="button" disabled={operationBusy} onClick={() => setRenameTarget(null)}>{copy.cancel}</button>
              <button type="submit" className="primary" disabled={operationBusy || !renameValue.trim()}>{copy.rename}</button>
            </div>
          </form>
        </div>,
        document.body,
      )}
      {createTarget && typeof document !== "undefined" && createPortal(
        <div className="typeset-file-dialog-backdrop" role="presentation">
          <form
            className="typeset-file-dialog"
            role="dialog"
            aria-modal="true"
            aria-labelledby="typeset-create-title"
            onSubmit={(event) => {
              event.preventDefault();
              void createEntry();
            }}
          >
            <h3 id="typeset-create-title">{createTarget.isDir ? copy.newFolderTitle : copy.newFileTitle}</h3>
            <label>
              {copy.nameLabel}
              <input
                autoFocus
                value={createValue}
                disabled={operationBusy}
                placeholder={createTarget.isDir ? copy.newFolderPlaceholder : copy.newFilePlaceholder}
                onChange={(event) => setCreateValue(event.target.value)}
              />
            </label>
            <div className="typeset-file-dialog-actions">
              <button type="button" disabled={operationBusy} onClick={() => setCreateTarget(null)}>{copy.cancel}</button>
              <button type="submit" className="primary" disabled={operationBusy || !createValue.trim()}>{copy.create}</button>
            </div>
          </form>
        </div>,
        document.body,
      )}
      {deleteTarget && typeof document !== "undefined" && createPortal(
        <div className="typeset-file-dialog-backdrop" role="presentation">
          <div className="typeset-file-dialog" role="alertdialog" aria-modal="true" aria-labelledby="typeset-delete-title">
            <h3 id="typeset-delete-title">{copy.deleteTitle(deleteTarget.isDir)}</h3>
            <p>{copy.deleteConfirmBody(deleteTarget.name)}</p>
            <div className="typeset-file-dialog-actions">
              <button type="button" disabled={operationBusy} onClick={() => setDeleteTarget(null)}>{copy.cancel}</button>
              <button type="button" className="danger" disabled={operationBusy} onClick={() => void deleteEntry()}>{copy.delete}</button>
            </div>
          </div>
        </div>,
        document.body,
      )}
    </aside>
  );
}
