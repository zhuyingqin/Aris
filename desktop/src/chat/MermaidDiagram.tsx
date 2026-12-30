import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { improveMermaidContrast } from "./mermaidContrast";
import { tr, useStore, type Theme } from "../store";
import { mermaidSizeKey, readRenderedHeight, rememberRenderedHeight } from "./renderSizeCache";

type RenderState =
  | { status: "idle"; svg: string; error: string; width: number; height: number }
  | { status: "loading"; svg: string; error: string; width: number; height: number }
  | { status: "ready"; svg: string; error: string; width: number; height: number }
  | { status: "error"; svg: string; error: string; width: number; height: number };

const DEFAULT_WIDTH = 960;
const DEFAULT_HEIGHT = 540;
const MIN_ZOOM = 0.5;
const MAX_ZOOM = 2.5;
const ZOOM_STEP = 0.25;

let renderSequence = 0;
let initializedTheme: Theme | null = null;
let renderQueue: Promise<void> = Promise.resolve();

function nextRenderId() {
  renderSequence += 1;
  return `aris-mermaid-${renderSequence}`;
}

export function mermaidThemeVariables(theme: Theme) {
  return theme === "light"
    ? {
        background: "#f8fafc",
        primaryColor: "#ffffff",
        primaryTextColor: "#1f2937",
        primaryBorderColor: "#8ca1ba",
        lineColor: "#62758a",
        secondaryColor: "#eef5ee",
        tertiaryColor: "#fff5dd",
        fontFamily: "var(--font-sans)",
        fontSize: "14px",
      }
    : {
        background: "transparent",
        primaryColor: "#162233",
        primaryTextColor: "#e5edf7",
        primaryBorderColor: "#5b78a0",
        lineColor: "#9fb8d8",
        secondaryColor: "#14251d",
        tertiaryColor: "#2b2416",
        fontFamily: "var(--font-sans)",
        fontSize: "14px",
      };
}

/** Render Mermaid source to SVG with the app theme, one diagram at a time. */
export async function renderMermaid(code: string, theme: Theme): Promise<string> {
  let resolveRender: (svg: string) => void;
  let rejectRender: (reason?: unknown) => void;
  const result = new Promise<string>((resolve, reject) => {
    resolveRender = resolve;
    rejectRender = reject;
  });
  renderQueue = renderQueue.then(async () => {
    const { default: mermaid } = await import("mermaid");
    if (initializedTheme !== theme) {
      mermaid.initialize({
      startOnLoad: false,
      securityLevel: "strict",
      suppressErrorRendering: true,
      theme: "base",
      themeVariables: mermaidThemeVariables(theme),
      flowchart: {
        curve: "basis",
        htmlLabels: false,
        padding: 14,
        useMaxWidth: true,
      },
      sequence: {
        showSequenceNumbers: false,
        useMaxWidth: true,
      },
      });
      initializedTheme = theme;
    }
    const parsed = await mermaid.parse(code, { suppressErrors: true });
    if (!parsed) {
      throw new Error(tr(useStore.getState().language, "Mermaid 语法错误。", "Mermaid syntax error.", "Error de sintaxis de Mermaid."));
    }
    // Mermaid measures a live SVG. Keep its temporary nodes out of the
    // document flow without display:none, which would break text measurement.
    const host = document.createElement("div");
    host.setAttribute("aria-hidden", "true");
    host.style.cssText = "position:fixed;inset:0;contain:strict;visibility:hidden;pointer-events:none";
    document.body.appendChild(host);
    try {
      const rendered = await mermaid.render(nextRenderId(), code, host);
      resolveRender(rendered.svg);
    } finally {
      host.remove();
    }
  }).catch((error: unknown) => {
    rejectRender(error);
  });
  return result;
}

function parseSvgLength(value: string | null | undefined): number | null {
  if (!value) return null;
  const match = value.trim().match(/^([0-9]*\.?[0-9]+)/);
  if (!match) return null;
  const number = Number(match[1]);
  return Number.isFinite(number) && number > 0 ? number : null;
}

export function extractSvgMetrics(svg: string): { svg: string; width: number; height: number } {
  // Mermaid flowcharts use XHTML inside SVG foreignObject labels. The emitted
  // markup is valid HTML (for example `<br>`) but not necessarily strict XML.
  // Parsing it as image/svg+xml silently truncated every node after the first
  // HTML line break in Chromium. A template uses the same HTML parser as the
  // eventual innerHTML insertion and preserves the complete diagram.
  const template = document.createElement("template");
  template.innerHTML = svg.trim();
  const root = template.content.querySelector("svg");
  if (!root) {
    return { svg, width: DEFAULT_WIDTH, height: DEFAULT_HEIGHT };
  }
  const viewBox = root.getAttribute("viewBox");
  let width = DEFAULT_WIDTH;
  let height = DEFAULT_HEIGHT;
  if (viewBox) {
    const parts = viewBox.trim().split(/[\s,]+/).map((value) => Number(value));
    if (parts.length === 4 && parts.slice(2).every((value) => Number.isFinite(value) && value > 0)) {
      width = parts[2];
      height = parts[3];
    }
  } else {
    width = parseSvgLength(root.getAttribute("width")) ?? DEFAULT_WIDTH;
    height = parseSvgLength(root.getAttribute("height")) ?? Math.max(DEFAULT_HEIGHT, Math.round(width * 0.56));
  }
  root.setAttribute("width", "100%");
  root.setAttribute("height", "100%");
  root.setAttribute("preserveAspectRatio", "xMidYMin meet");
  root.setAttribute("focusable", "false");
  // `useMaxWidth: true` makes mermaid emit `style="max-width: <intrinsic>px"`.
  // That cap silently pins the rendered SVG to its intrinsic width, so zooming
  // past 100% grew the stage while the drawing stayed the same size. We do our
  // own fitting below, so the cap has to go.
  const inlineStyle = root.getAttribute("style");
  if (inlineStyle) {
    const stripped = inlineStyle.replace(/(?:^|;)\s*max-width\s*:[^;]*/gi, "").replace(/^;+/, "").trim();
    if (stripped) {
      root.setAttribute("style", stripped);
    } else {
      root.removeAttribute("style");
    }
  }
  return {
    svg: root.outerHTML,
    width,
    height,
  };
}

function clampZoom(value: number): number {
  return Math.max(MIN_ZOOM, Math.min(MAX_ZOOM, Number(value.toFixed(2))));
}

function formatZoom(scale: number): string {
  return `${Math.round(scale * 100)}%`;
}

export default function MermaidDiagram({
  code,
  streaming = false,
}: {
  code: string;
  streaming?: boolean;
}) {
  const theme = useStore((store) => store.theme);
  const language = useStore((store) => store.language);
  const [state, setState] = useState<RenderState>({
    status: "idle",
    svg: "",
    error: "",
    width: DEFAULT_WIDTH,
    height: DEFAULT_HEIGHT,
  });
  const [sourceOpen, setSourceOpen] = useState(false);
  const [copied, setCopied] = useState(false);
  const [zoom, setZoom] = useState(1);
  const [availableWidth, setAvailableWidth] = useState(0);
  const canvasRef = useRef<HTMLDivElement | null>(null);
  const latestCode = useRef(code);
  const latestTheme = useRef(theme);
  latestCode.current = code;
  latestTheme.current = theme;
  const displayed = useRef<{ code: string; theme: Theme } | null>(null);
  const svg = state.svg;
  const markup = useMemo(() => ({ __html: svg }), [svg]);
  useLayoutEffect(() => {
    if (svg && canvasRef.current) improveMermaidContrast(canvasRef.current);
  }, [svg]);

  // Track the canvas content box so a diagram wider than the chat column is
  // scaled down to fit instead of overflowing into a horizontal scrollbar,
  // which cut wide flowcharts in half and looked like broken edges.
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || typeof ResizeObserver === "undefined") return;
    const measure = () => {
      const style = window.getComputedStyle(canvas);
      const padding = parseFloat(style.paddingLeft || "0") + parseFloat(style.paddingRight || "0");
      const next = Math.max(0, canvas.clientWidth - padding);
      setAvailableWidth((previous) => (Math.abs(previous - next) < 0.5 ? previous : next));
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(canvas);
    return () => observer.disconnect();
  }, []);

  // Baseline: shrink-to-fit, never upscale on its own. `zoom` multiplies on top,
  // so "100%" means "as large as the column allows" and +/- work from there.
  const fitScale =
    availableWidth > 0 && state.width > 0 ? Math.min(1, availableWidth / state.width) : 1;
  const scale = fitScale * zoom;
  const stageWidth = Math.max(1, Math.round(state.width * scale));
  const stageHeight = Math.max(1, Math.round(state.height * scale));

  useEffect(() => {
    const trimmed = code.trim();
    // Finishing a response is not a new version of an already rendered graph.
    if (displayed.current?.code === trimmed && displayed.current.theme === theme) {
      setState(previous => previous.status === "ready" ? previous : { ...previous, status: "ready" });
      return;
    }
    if (!trimmed) {
      displayed.current = null;
      setState({
        status: "idle",
        svg: "",
        error: "",
        width: DEFAULT_WIDTH,
        height: DEFAULT_HEIGHT,
      });
      return;
    }

    let cancelled = false;
    const delay = streaming ? 350 : 0;
    setState((previous) => ({
      status: "loading",
      svg: previous.svg,
      error: "",
      width: previous.width,
      height: previous.height,
    }));
    const timeout = window.setTimeout(() => {
      void renderMermaid(trimmed, theme)
        .then((svg) => {
          if (
            !cancelled
            && latestCode.current.trim() === trimmed
            && latestTheme.current === theme
          ) {
            const metrics = extractSvgMetrics(svg);
            displayed.current = { code: trimmed, theme };
            setState({ status: "ready", ...metrics, error: "" });
          }
        })
        .catch((error: unknown) => {
          if (
            !cancelled
            && latestCode.current.trim() === trimmed
            && latestTheme.current === theme
          ) {
            // Incomplete syntax is normal mid-stream. Keep the last good
            // frame and only show the error/source once the answer is final.
            if (streaming) return;
            displayed.current = null;
            const message = error instanceof Error ? error.message : String(error);
            setState({
              status: "error",
              svg: "",
              error: message,
              width: DEFAULT_WIDTH,
              height: DEFAULT_HEIGHT,
            });
          }
        });
    }, delay);

    return () => {
      cancelled = true;
      window.clearTimeout(timeout);
    };
  }, [code, streaming, theme]);

  const showSource = sourceOpen || state.status === "error";
  const hasDiagram = Boolean(svg);
  const sizeKey = useMemo(() => mermaidSizeKey(code), [code]);
  const reservedHeight = readRenderedHeight(sizeKey);

  useEffect(() => {
    // The scrollable canvas includes padding and caps tall graphs. The inner
    // stage can be thousands of pixels taller than the visible transcript row.
    if (state.status === "ready" && displayed.current?.code === code.trim() && canvasRef.current) {
      rememberRenderedHeight(sizeKey, canvasRef.current.offsetHeight);
    }
  }, [state.status, code, sizeKey, stageHeight]);

  return (
    <div className={`md-mermaid${state.status === "error" ? " has-error" : ""}`}>
      <div className="md-mermaid-header">
        <span className="md-mermaid-lang">mermaid</span>
        <div className="md-mermaid-toolbar">
          <div className="md-mermaid-zoom" aria-label={tr(language, "图表缩放", "Diagram zoom", "Zoom del diagrama")}>
            <button
              type="button"
              className="md-mermaid-zoom-btn"
              title={tr(language, "缩小", "Zoom out", "Alejar")}
              onClick={() => setZoom((value) => clampZoom(value - ZOOM_STEP))}
            >
              -
            </button>
            <span className="md-mermaid-zoom-label" title={tr(language, "当前缩放", "Current zoom", "Zoom actual")}>
              {formatZoom(zoom)}
            </span>
            <button
              type="button"
              className="md-mermaid-zoom-btn"
              title={tr(language, "放大", "Zoom in", "Acercar")}
              onClick={() => setZoom((value) => clampZoom(value + ZOOM_STEP))}
            >
              +
            </button>
            <button
              type="button"
              className="md-mermaid-zoom-btn"
              title={tr(language, "重置缩放", "Reset zoom", "Restablecer zoom")}
              onClick={() => setZoom(1)}
            >
              100%
            </button>
          </div>
          <div className="md-mermaid-actions">
          <button
            type="button"
            className="md-mermaid-btn"
            onClick={() => {
              void navigator.clipboard.writeText(code).then(() => {
                setCopied(true);
                window.setTimeout(() => setCopied(false), 1400);
              });
            }}
          >
            {copied ? tr(language, "已复制", "Copied", "Copiado") : tr(language, "复制", "Copy", "Copiar")}
          </button>
          <button
            type="button"
            className="md-mermaid-btn"
            aria-expanded={showSource}
            onClick={() => setSourceOpen((value) => !value)}
          >
            {showSource ? tr(language, "隐藏源码", "Hide source", "Ocultar código") : tr(language, "源码", "Source", "Código")}
          </button>
          </div>
        </div>
      </div>
      {/* A diagram is rendered asynchronously and then scaled to fit the column,
          so the row it sits in measures short and grows twice. Replaying the
          height this source rendered at last time keeps the transcript still. */}
      <div
        className="md-mermaid-canvas"
        ref={canvasRef}
        style={reservedHeight && !hasDiagram && state.status !== "error"
          ? { height: reservedHeight } : undefined}
      >
        {state.status === "loading" && !svg && (
          <div className="md-mermaid-placeholder">{tr(language, "正在渲染图表…", "Rendering diagram...", "Renderizando diagrama…")}</div>
        )}
        {hasDiagram && (
          <div className="md-mermaid-stage" style={{ width: stageWidth, height: stageHeight }}>
            <div
              className="md-mermaid-diagram"
              data-testid="mermaid-diagram"
              dangerouslySetInnerHTML={markup}
            />
          </div>
        )}
        {state.status === "error" && (
          <div className="md-mermaid-error-wrap">
            <div className="md-mermaid-error-title">{tr(language, "Mermaid 语法错误", "Mermaid syntax error", "Error de sintaxis de Mermaid")}</div>
            <div className="md-mermaid-error">
              {tr(
                language,
                "图表未能渲染。可在下方源码视图中查看或修改代码。",
                "The diagram was not rendered. Use the source view below to inspect or edit the code.",
                "No se pudo renderizar el diagrama. Revisa o edita el código en la vista de código de abajo.",
              )}
            </div>
            {state.error && <div className="md-mermaid-error-detail">{state.error}</div>}
          </div>
        )}
      </div>
      {showSource && <pre className="md-mermaid-source">{code}</pre>}
    </div>
  );
}
