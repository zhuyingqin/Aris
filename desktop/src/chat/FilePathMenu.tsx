import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { fileOpen, fileRead, fileReveal } from "../api/tauri";
import { SvgIcon } from "../SvgIcon";
import { workspaceFileOpenTarget } from "../editor/workspaceFiles";
import { isImagePath } from "../imageFiles";
import { copyImageToClipboard } from "../imageClipboard";
import { latexWorkspaceOn } from "../extensions/officialPlugins";
import { useStore } from "../store";
import { tr } from "../language";
import { stripPathLocationSuffix } from "./useChatComposer";

interface Props {
  x: number;
  y: number;
  path: string;
  image?: boolean;
  projectRoot?: string;
  onClose: () => void;
  onAttach: (path: string, content: string, options?: { image?: boolean }) => void;
  onOpenInWorkspace: (path: string) => void;
  /** Open the file as a reading tab in the chat side panel. */
  onOpenInSidePanel?: (path: string) => void;
}

function normalizeForPrefixCompare(value: string): string {
  const slashed = value.replace(/[\\/]+/g, "/").replace(/\/+$/, "");
  // Normalize Windows drive letter casing (`f:/...` vs `F:/...`) so relative path works reliably.
  return /^[a-z]:\//i.test(slashed) ? `${slashed[0].toLowerCase()}${slashed.slice(1)}` : slashed;
}

function computeRelativePath(path: string, projectRoot?: string): string {
  if (!projectRoot) return path;
  const normRoot = normalizeForPrefixCompare(projectRoot);
  const normPath = normalizeForPrefixCompare(path);
  if (normRoot && normPath.startsWith(`${normRoot}/`)) {
    return path.replace(/[\\/]+/g, "/").slice(normRoot.length + 1);
  }
  return path;
}

export default function FilePathMenu({
  x,
  y,
  path,
  image = false,
  projectRoot,
  onClose,
  onAttach,
  onOpenInWorkspace,
  onOpenInSidePanel,
}: Props) {
  const language = useStore((state) => state.language);
  const [openInOpen, setOpenInOpen] = useState(false);
  const [copyingImage, setCopyingImage] = useState(false);
  const [copyImageError, setCopyImageError] = useState(false);
  const [pos, setPos] = useState({ x, y });
  const [subPlacement, setSubPlacement] = useState<{ left: boolean; up: boolean }>({ left: false, up: false });
  const menuRef = useRef<HTMLDivElement>(null);

  const cleanPath = stripPathLocationSuffix(path);
  const isImage = image || isImagePath(cleanPath);
  const filename = cleanPath.split(/[\\/]/).pop() ?? cleanPath;
  const relativePath = computeRelativePath(cleanPath, projectRoot);
  const latexWorkspace = useStore((state) => latexWorkspaceOn(state.officialPlugins));
  const workspaceTarget = workspaceFileOpenTarget(cleanPath, { latexWorkspace });
  // PDFs are covered by the side-panel reader below, so only editable sources
  // offer a workspace tab here.
  const workspaceOpenLabel = workspaceTarget === "code"
    ? tr(language, "在 Code 页面打开", "Open in Code", "Abrir en Code")
    : tr(language, "在 LaTeX 页面打开", "Open in LaTeX", "Abrir en LaTeX");

  // Clamp to viewport whenever coordinates or content change.
  useLayoutEffect(() => {
    const el = menuRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    let nx = x;
    let ny = y;
    if (nx + rect.width > vw - 8) nx = vw - rect.width - 8;
    if (ny + rect.height > vh - 8) ny = vh - rect.height - 8;
    if (nx < 4) nx = 4;
    if (ny < 4) ny = 4;
    setPos((prev) => (prev.x === nx && prev.y === ny ? prev : { x: nx, y: ny }));
    setSubPlacement({
      left: nx + rect.width + 172 > vw - 8,
      up: ny + rect.height + 64 > vh - 8,
    });
  }, [x, y, cleanPath, isImage, copyImageError]);

  // Close on outside click, resize, or scroll outside the menu.
  useEffect(() => {
    let cleanup: (() => void) | null = null;
    const onResize = () => onClose();
    const onScroll = (e: Event) => {
      if (!menuRef.current?.contains(e.target as Node)) onClose();
    };
    window.addEventListener("resize", onResize);
    document.addEventListener("scroll", onScroll, true);
    const timer = window.setTimeout(() => {
      const handler = (e: MouseEvent) => {
        if (!menuRef.current?.contains(e.target as Node)) onClose();
      };
      document.addEventListener("mousedown", handler);
      cleanup = () => document.removeEventListener("mousedown", handler);
    }, 60);
    return () => {
      window.removeEventListener("resize", onResize);
      document.removeEventListener("scroll", onScroll, true);
      window.clearTimeout(timer);
      cleanup?.();
    };
  }, [onClose]);

  useEffect(() => {
    const handler = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      e.stopPropagation();
      onClose();
    };
    // A menu above the image viewer owns Escape until it closes.
    window.addEventListener("keydown", handler, true);
    return () => window.removeEventListener("keydown", handler, true);
  }, [onClose]);

  const copy = (text: string) => {
    void navigator.clipboard.writeText(text).catch(() => undefined);
    onClose();
  };

  const handleAttach = async () => {
    onClose();
    if (isImage) {
      onAttach(cleanPath, "", { image: true });
      return;
    }
    try {
      const content = await fileRead(cleanPath, 500);
      onAttach(cleanPath, content);
    } catch {
      onAttach(cleanPath, "");
    }
  };

  const handleCopyImage = async () => {
    if (copyingImage) return;
    setCopyingImage(true);
    setCopyImageError(false);
    try {
      await copyImageToClipboard(cleanPath);
      onClose();
    } catch {
      setCopyImageError(true);
    } finally {
      setCopyingImage(false);
    }
  };

  return (
    <div
      ref={menuRef}
      className="file-path-menu"
      style={{ left: pos.x, top: pos.y }}
      role="menu"
      aria-label={tr(language, "文件选项", "File options", "Opciones de archivo")}
      onContextMenu={(event) => event.preventDefault()}
    >
      {isImage && (
        <>
          <button type="button" role="menuitem" disabled={copyingImage} onClick={() => void handleCopyImage()}>
            {copyingImage
              ? tr(language, "正在复制图片…", "Copying image…", "Copiando imagen…")
              : tr(language, "复制图片", "Copy image", "Copiar imagen")}
          </button>
          {copyImageError && (
            <div className="file-path-menu-error" role="alert">
              {tr(language, "图片复制失败，请重试。", "Could not copy image. Try again.", "No se pudo copiar la imagen. Inténtalo de nuevo.")}
            </div>
          )}
          <div className="file-path-menu-divider" />
        </>
      )}
      <button type="button" role="menuitem" onClick={() => void handleAttach()}>
        {tr(language, "附加为上下文", "Attach as context", "Adjuntar como contexto")}
      </button>
      <div className="file-path-menu-divider" />
      <button type="button" role="menuitem" onClick={() => copy(cleanPath)}>
        {tr(language, "复制路径", "Copy path", "Copiar ruta")}
      </button>
      <button type="button" role="menuitem" onClick={() => copy(relativePath)}>
        {tr(language, "复制相对路径", "Copy relative path", "Copiar ruta relativa")}
      </button>
      <button type="button" role="menuitem" onClick={() => copy(filename)}>
        {tr(language, "复制文件名", "Copy file name", "Copiar nombre de archivo")}
      </button>
      <div className="file-path-menu-divider" />
      {onOpenInSidePanel && (
        <button type="button" role="menuitem" onClick={() => { onOpenInSidePanel(cleanPath); onClose(); }}>
          {tr(language, "在侧栏阅读", "Read in side panel", "Leer en el panel lateral")}
        </button>
      )}
      {(workspaceTarget === "code" || workspaceTarget === "latex") && (
        <button type="button" role="menuitem" onClick={() => { onOpenInWorkspace(cleanPath); onClose(); }}>
          {workspaceOpenLabel}
        </button>
      )}
      <div
        className={`file-path-menu-has-sub${openInOpen ? " open" : ""}`}
        onMouseEnter={() => setOpenInOpen(true)}
        onMouseLeave={() => setOpenInOpen(false)}
      >
        <button type="button" role="menuitem" aria-haspopup="menu" aria-expanded={openInOpen} onClick={() => setOpenInOpen((v) => !v)}>
          {tr(language, "在...中打开", "Open in…", "Abrir en…")}
          <span className="file-path-menu-arrow"><SvgIcon name="chevronRight" size={12} /></span>
        </button>
        {openInOpen && (
          <div
            className={`file-path-menu-sub${subPlacement.left ? " align-left" : ""}${subPlacement.up ? " align-up" : ""}`}
            role="menu"
            onContextMenu={(event) => event.preventDefault()}
          >
            <button
              type="button"
              role="menuitem"
              onClick={() => { void fileOpen(cleanPath).catch(() => undefined); onClose(); }}
            >
              {tr(language, "打开文件", "Open file", "Abrir archivo")}
            </button>
            <button
              type="button"
              role="menuitem"
              onClick={() => { void fileReveal(cleanPath).catch(() => undefined); onClose(); }}
            >
              {tr(language, "在资源管理器中显示", "Show in file manager", "Mostrar en el explorador de archivos")}
            </button>
          </div>
        )}
      </div>
    </div>
  );
}
