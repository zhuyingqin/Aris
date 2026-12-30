import { createContext, isValidElement, memo, useContext, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import ReactMarkdown, { defaultUrlTransform, type Components } from "react-markdown";
import remarkGfm from "remark-gfm";
import remarkMath from "remark-math";
import remarkParse from "remark-parse";
import { unified } from "unified";
import rehypeHighlight from "rehype-highlight";
import rehypeKatex from "rehype-katex";
import "katex/dist/katex.min.css";
import "highlight.js/styles/github-dark.css";
import {
  wrapBareDisplayMathEnvironments,
} from "../math/latexMath";
import { SvgIcon } from "../SvgIcon";
import { useStore, type Language } from "../store";
import { languageLocale, tr } from "../language";
import { CHAT_COPY } from "./i18n";
import { isExplicitLocalFileHref, normalizeLocalFileHref } from "./localFileLinks";
import {
  useOpenChatEvidence,
  useOpenChatFile,
  type ChatEvidenceReference,
} from "./openChatFile";
import ChatImagePreview, { isDirectImageSource, isPreviewableImagePath, isRemoteImageSource } from "./ChatImagePreview";
import ChatImageReference from "./ChatImageReference";
import { imagePreviewKey, normalizeImagePreviewSource, type ImagePreviewScope } from "./imagePreviewIdentity";
import MermaidDiagram from "./MermaidDiagram";

const MAX_MARKDOWN_RENDER_CHARS = 80_000;
const LARGE_MARKDOWN_HEAD_CHARS = 48_000;
const LARGE_MARKDOWN_TAIL_CHARS = 16_000;
// Above this size we render full Markdown (structure, tables, math) but drop
// syntax highlighting. highlight.js runs synchronously inside the react-markdown
// pipeline and is the dominant blocking cost when opening a large conversation
// (several big blocks in the initial viewport get highlighted at once). Skipping
// it keeps code readable — just uncolored — and removes the open-time freeze.
const HIGHLIGHT_MAX_CHARS = 12_000;
const EVIDENCE_LINK_PREFIX = "somniq-evidence:";
const EVIDENCE_CITATION_RE =
  /\[(?:[PK]\d+\s+)?([^\]\r\n]+?)\s+p\.(\d+)(?:\s+raw-pdf-[^\]\r\n]+)?\]/g;

export type MarkdownEvidenceSource = ChatEvidenceReference;

interface MarkdownAstNode {
  type: string;
  value?: string;
  url?: string;
  identifier?: string;
  data?: { hProperties?: Record<string, unknown> };
  children?: MarkdownAstNode[];
}

const imageSourceParser = unified().use(remarkParse).use(remarkGfm).use(remarkMath);

/** Walk the same Markdown nodes that become previews, including reference
 * links. Code, definitions, raw HTML and hidden thinking never claim an image. */
function visitMarkdownImages(tree: MarkdownAstNode, visit: (node: MarkdownAstNode, source: string) => void) {
  const definitions = new Map<string, string>();
  const collectDefinitions = (node: MarkdownAstNode) => {
    if (node.type === "definition" && node.identifier && node.url && !definitions.has(node.identifier.toLowerCase())) {
      definitions.set(node.identifier.toLowerCase(), node.url);
    }
    node.children?.forEach(collectDefinitions);
  };
  collectDefinitions(tree);
  const walk = (node: MarkdownAstNode) => {
    const reference = node.type === "imageReference" || node.type === "linkReference";
    const source = reference ? definitions.get(node.identifier?.toLowerCase() ?? "") : node.url;
    if (source && (reference || node.type === "image" || node.type === "link")
      && isPreviewableImagePath(normalizeImagePreviewSource(source))) {
      visit(node, source);
      // Markdown image links render their own preview instead of their children.
      return;
    }
    node.children?.forEach(walk);
  };
  walk(tree);
}

export function markdownImageSources(text: string): string[] {
  if (text.length > MAX_MARKDOWN_RENDER_CHARS || !/[\[<]/.test(text)
    || (!/(?:\.(?:png|jpe?g|gif|webp|svg|bmp)\b|data:image\/|blob:)/i.test(text) && !text.includes("%"))) return [];
  const sources: string[] = [];
  for (const segment of parseThinkBlocks(text)) {
    if (segment.kind !== "text") continue;
    const tree = imageSourceParser.parse(normalizeMathDelimiters(formatDenseMarkdown(segment.content)));
    visitMarkdownImages(tree, (_node, source) => sources.push(source));
  }
  return sources;
}

function remarkImagePreviewReferences(scope: ImagePreviewScope) {
  return () => (tree: MarkdownAstNode) => {
    // Clone for each pipeline invocation. React replays renders in StrictMode
    // and virtual rows remount; neither may consume another render's claims.
    const seen = new Set(scope.precedingKeys);
    visitMarkdownImages(tree, (node, source) => {
      const key = imagePreviewKey(source, scope.projectPath);
      if (seen.has(key)) {
        node.data = { ...node.data, hProperties: { ...node.data?.hProperties, "data-chat-image-reference": true } };
      }
      seen.add(key);
    });
  };
}

function evidenceHref(source: MarkdownEvidenceSource): string {
  return `${EVIDENCE_LINK_PREFIX}${encodeURIComponent(JSON.stringify({
    paperId: source.paperId,
    page: source.page,
    pdfPath: source.pdfPath,
  }))}`;
}

function evidenceFromHref(
  href: string,
  sources: MarkdownEvidenceSource[] | undefined,
): MarkdownEvidenceSource | undefined {
  try {
    const identity = JSON.parse(decodeURIComponent(href.slice(EVIDENCE_LINK_PREFIX.length))) as {
      paperId?: unknown;
      page?: unknown;
      pdfPath?: unknown;
    };
    return sources?.find((source) => (
      source.paperId === identity.paperId
      && source.page === identity.page
      && source.pdfPath === identity.pdfPath
    ));
  } catch {
    return undefined;
  }
}

/** Turn canonical and legacy paper/page labels into links only in prose nodes. */
function remarkEvidenceCitations(sources: MarkdownEvidenceSource[]) {
  return () => (tree: MarkdownAstNode) => {
    const transform = (parent: MarkdownAstNode) => {
      if (!parent.children) return;
      for (let index = 0; index < parent.children.length; index += 1) {
        const child = parent.children[index];
        if (child.type === "text" && child.value) {
          const replacement: MarkdownAstNode[] = [];
          let cursor = 0;
          EVIDENCE_CITATION_RE.lastIndex = 0;
          let match: RegExpExecArray | null;
          while ((match = EVIDENCE_CITATION_RE.exec(child.value)) !== null) {
            const paperId = match[1].trim();
            const page = Number.parseInt(match[2], 10);
            const source = sources.find(
              (source) => source.paperId === paperId && source.page === page && source.pdfPath,
            );
            if (!source) continue;
            if (match.index > cursor) {
              replacement.push({ type: "text", value: child.value.slice(cursor, match.index) });
            }
            replacement.push({
              type: "link",
              url: evidenceHref(source),
              children: [{ type: "text", value: match[0] }],
            });
            cursor = match.index + match[0].length;
          }
          if (replacement.length > 0) {
            if (cursor < child.value.length) {
              replacement.push({ type: "text", value: child.value.slice(cursor) });
            }
            parent.children.splice(index, 1, ...replacement);
            index += replacement.length - 1;
            continue;
          }
        }
        if (
          child.children
          && child.type !== "link"
          && child.type !== "linkReference"
          && child.type !== "code"
          && child.type !== "inlineCode"
        ) {
          transform(child);
        }
      }
    };
    transform(tree);
  };
}

interface Segment {
  kind: "text" | "think";
  content: string;
  open?: boolean;
}

interface MarkdownChunk {
  kind: "markdown" | "code";
  content: string;
}

interface ExtractedThinking {
  visibleText: string;
  thinkingText: string;
  thinkingOpen: boolean;
}

const DENSE_PARAGRAPH_MIN_CHARS = 360;
const DENSE_PARAGRAPH_TARGET_CHARS = 260;

function charCount(text: string): number {
  return Array.from(text).length;
}

// The Chinese UI keeps the English large-preview notice: MarkdownContent tests
// assert that exact text while the store language is "cn".
function largeTextExcerpt(text: string, language: Language): string {
  if (text.length <= LARGE_MARKDOWN_HEAD_CHARS + LARGE_MARKDOWN_TAIL_CHARS) return text;
  const omitted = (text.length - LARGE_MARKDOWN_HEAD_CHARS - LARGE_MARKDOWN_TAIL_CHARS).toLocaleString(languageLocale(language));
  const notice = tr(language,
    `SomniQ is showing a lightweight preview of this large message; ${omitted} characters are hidden here. Use Copy on the message for the full text.`,
    `SomniQ is showing a lightweight preview of this large message; ${omitted} characters are hidden here. Use Copy on the message for the full text.`,
    `SomniQ muestra una vista previa ligera de este mensaje largo; aquí se ocultan ${omitted} caracteres. Usa Copiar en el mensaje para ver el texto completo.`);
  return [
    text.slice(0, LARGE_MARKDOWN_HEAD_CHARS),
    `\n\n[${notice}]\n\n`,
    text.slice(-LARGE_MARKDOWN_TAIL_CHARS),
  ].join("");
}

function markdownLinesWithEndings(raw: string): string[] {
  return raw.match(/[^\r\n]*(?:\r\n|\n|\r|$)/g)?.filter((line) => line.length > 0) ?? [];
}

function closingFencePattern(marker: string, length: number): RegExp {
  return new RegExp(`^ {0,3}${marker}{${length},}\\s*$`);
}

function splitMarkdownFences(raw: string): MarkdownChunk[] {
  const chunks: MarkdownChunk[] = [];
  let markdown = "";
  let code = "";
  let fence: { marker: "`" | "~"; length: number } | null = null;
  const flushMarkdown = () => {
    if (markdown) chunks.push({ kind: "markdown", content: markdown });
    markdown = "";
  };
  const flushCode = () => {
    if (code) chunks.push({ kind: "code", content: code });
    code = "";
  };

  for (const line of markdownLinesWithEndings(raw)) {
    const body = line.replace(/(?:\r\n|\n|\r)$/, "");
    if (fence) {
      code += line;
      if (closingFencePattern(fence.marker, fence.length).test(body)) {
        flushCode();
        fence = null;
      }
      continue;
    }

    const open = body.match(/^ {0,3}(`{3,}|~{3,})/);
    if (open) {
      flushMarkdown();
      const sequence = open[1];
      fence = { marker: sequence[0] as "`" | "~", length: sequence.length };
      code += line;
    } else {
      markdown += line;
    }
  }

  if (fence) flushCode();
  else flushMarkdown();
  return chunks;
}

function isMarkdownStructureBlock(block: string): boolean {
  return /(^|\n)\s*(#{1,6}\s|[-*+]\s+|\d+[.)]\s+|>\s|\|)/.test(block)
    || /^\s*(<\w|<\/\w|```|~~~)/.test(block);
}

function splitLongReadableParagraph(text: string): string {
  if (charCount(text) <= DENSE_PARAGRAPH_MIN_CHARS) return text;
  const sentences = text.match(/[^。！？!?；;]+[。！？!?；;]?/g);
  if (!sentences || sentences.length < 3) return text;

  const chunks: string[] = [];
  let current = "";
  for (const sentence of sentences) {
    const next = sentence.trimStart();
    if (current && charCount(current + next) > DENSE_PARAGRAPH_TARGET_CHARS) {
      chunks.push(current.trim());
      current = next;
    } else {
      current += next;
    }
  }
  if (current.trim()) chunks.push(current.trim());
  return chunks.length > 1 ? chunks.join("\n\n") : text;
}

function formatDenseParagraphBlock(block: string): string {
  if (charCount(block.trim()) < DENSE_PARAGRAPH_MIN_CHARS || isMarkdownStructureBlock(block)) {
    return block;
  }

  const prefix = block.match(/^\s*/)?.[0] ?? "";
  const suffix = block.match(/\s*$/)?.[0] ?? "";
  const transitionPattern =
    "(?:第[一二三四五六七八九十\\d]+步|首先|其次|然后|最后|另外|不过|因此|所以|总体|总之|核心|关键|具体|效果|实验|消融|注意|换句话说|简单说|也就是说|只训|严格冻结)";
  const withBreaks = block
    .trim()
    .replace(new RegExp(`([。！？!?；;])\\s*(?=${transitionPattern})`, "g"), "$1\n\n");
  const paragraphs = withBreaks
    .split(/\n{2,}/)
    .map((paragraph) => splitLongReadableParagraph(paragraph.trim()))
    .filter(Boolean);
  return `${prefix}${paragraphs.join("\n\n")}${suffix}`;
}

function formatDenseMarkdown(raw: string): string {
  return splitMarkdownFences(raw)
    .map((chunk) => {
      if (chunk.kind === "code") return chunk.content;
      return chunk.content
        .split(/(\n{2,})/)
        .map((part) => (/^\n{2,}$/.test(part) ? part : formatDenseParagraphBlock(part)))
        .join("");
    })
    .join("");
}

function normalizeMathDelimiters(raw: string): string {
  return splitMarkdownFences(raw)
    .map((chunk) => {
      if (chunk.kind === "code") return chunk.content;
      return wrapBareDisplayMathEnvironments(chunk.content
        .replace(/\\\[([\s\S]+?)\\\]/g, (_match, formula: string) => `\n$$\n${formula.trim()}\n$$\n`)
        .replace(/(^|\n)[ \t]*\$\$([^\n][\s\S]*?[^\n])\$\$[ \t]*(?=\n|$)/g, (_match, prefix: string, formula: string) => `${prefix}$$\n${formula.trim()}\n$$`)
        .replace(/\\\(([\s\S]+?)\\\)/g, (_match, formula: string) => `$${formula}$`));
    })
    .join("");
}

function extractThinking(raw: string): ExtractedThinking {
  const thoughts: string[] = [];
  let visibleText = "";
  let currentThought = "";
  let inThink = false;
  const tagPattern = /<\s*\/\s*think(?:ing)?\s*>|<\s*think(?:ing)?\b[^>]*>/gi;

  const closeThought = () => {
    const trimmed = currentThought.trim();
    if (trimmed) thoughts.push(trimmed);
    currentThought = "";
    inThink = false;
  };

  for (const chunk of splitMarkdownFences(raw)) {
    if (chunk.kind === "code") {
      if (inThink) currentThought += chunk.content;
      else visibleText += chunk.content;
      continue;
    }

    tagPattern.lastIndex = 0;
    let last = 0;
    let match: RegExpExecArray | null;
    while ((match = tagPattern.exec(chunk.content)) !== null) {
      const tag = match[0];
      const isClose = /^<\s*\//.test(tag);
      const before = chunk.content.slice(last, match.index);
      if (inThink) currentThought += before;
      else visibleText += before;

      if (isClose) {
        if (inThink) closeThought();
        // Orphan closing tags are provider noise; swallow them instead of
        // leaking raw </think> into the answer and breaking Markdown structure.
      } else if (inThink) {
        currentThought += tag;
      } else {
        inThink = true;
        currentThought = "";
      }
      last = match.index + tag.length;
    }

    const tail = chunk.content.slice(last);
    if (inThink) currentThought += tail;
    else visibleText += tail;
  }

  if (inThink) {
    const trimmed = currentThought.trim();
    if (trimmed) thoughts.push(trimmed);
  }

  return {
    visibleText,
    thinkingText: thoughts.join("\n\n"),
    thinkingOpen: inThink,
  };
}

function parseThinkBlocks(raw: string): Segment[] {
  const extracted = extractThinking(raw);
  const segments: Segment[] = [];
  if (extracted.thinkingText || extracted.thinkingOpen) {
    segments.push({ kind: "think", content: extracted.thinkingText, open: extracted.thinkingOpen });
  }
  if (extracted.visibleText) segments.push({ kind: "text", content: extracted.visibleText });
  return segments;
}

function useThrottledText(text: string, streaming: boolean) {
  const [rendered, setRendered] = useState(text);
  const latest = useRef(text);
  const timer = useRef<number | null>(null);
  latest.current = text;

  useEffect(() => {
    if (!streaming) {
      if (timer.current !== null) window.clearTimeout(timer.current);
      timer.current = null;
      setRendered(text);
      return;
    }
    if (timer.current === null) {
      timer.current = window.setTimeout(() => {
        timer.current = null;
        setRendered(latest.current);
      }, 100);
    }
  }, [streaming, text]);

  useEffect(() => () => {
    if (timer.current !== null) window.clearTimeout(timer.current);
  }, []);

  return rendered;
}

function textFromReactNode(node: ReactNode): string {
  if (node === null || node === undefined || typeof node === "boolean") return "";
  if (typeof node === "string" || typeof node === "number") return String(node);
  if (Array.isArray(node)) return node.map(textFromReactNode).join("");
  if (isValidElement<{ children?: ReactNode }>(node)) return textFromReactNode(node.props.children);
  return "";
}

function CodeBlock({ className, children }: { className?: string; children?: React.ReactNode }) {
  const [copied, setCopied] = useState(false);
  const uiLanguage = useStore((state) => state.language);
  const language = languageFromCode(className, undefined);
  const code = textFromReactNode(children).replace(/\n$/, "");
  const lines = code.length > 0 ? code.split("\n") : [""];
  return (
    <div className="md-code-block">
      <div className="md-code-header">
        <div className="md-code-header-left">
          <span className="md-code-dots" aria-hidden="true">
            <span className="md-code-dot md-code-dot-r" />
            <span className="md-code-dot md-code-dot-y" />
            <span className="md-code-dot md-code-dot-g" />
          </span>
          <span className="md-code-lang">{language}</span>
        </div>
        <button
          className="md-code-copy"
          onClick={() => {
            void navigator.clipboard.writeText(code).then(() => {
              setCopied(true);
              window.setTimeout(() => setCopied(false), 1400);
            });
          }}
        >
          {copied ? CHAT_COPY[uiLanguage].copied : CHAT_COPY[uiLanguage].copy}
        </button>
      </div>
      <div className="md-code-body">
        <div className="md-code-gutter" aria-hidden="true">
          {lines.map((_, index) => (
            <span key={index}>{index + 1}</span>
          ))}
        </div>
        <code className={`${className ?? ""} md-code-content`}>{children}</code>
      </div>
    </div>
  );
}

function classNameFromNode(node: unknown): string | undefined {
  const properties = (node as { properties?: { className?: unknown } } | null)?.properties;
  const className = properties?.className;
  if (typeof className === "string") return className;
  if (Array.isArray(className)) return className.filter((value) => typeof value === "string").join(" ");
  return undefined;
}

function languageFromCode(className: string | undefined, node: unknown): string {
  const classes = className ?? classNameFromNode(node) ?? "";
  return classes
    .split(/\s+/)
    .find((value) => value.startsWith("language-"))
    ?.replace("language-", "") ?? "text";
}

function isBlockCode(className: string | undefined, node: unknown, children: ReactNode): boolean {
  const classes = (className ?? classNameFromNode(node) ?? "").split(/\s+/);
  if (classes.some((value) => value === "hljs" || value.startsWith("language-"))) return true;
  const position = (node as {
    position?: { start?: { line?: number }; end?: { line?: number } };
  } | null)?.position;
  if (
    typeof position?.start?.line === "number"
    && typeof position?.end?.line === "number"
    && position.end.line > position.start.line
  ) {
    return true;
  }
  return textFromReactNode(children).includes("\n");
}

function isExternalHref(href: string): boolean {
  return href.startsWith("#") || /^(https?:|mailto:)/i.test(href);
}

function decodeLocalHref(href: string): string {
  return normalizeLocalFileHref(href);
}

function markdownUrlTransform(url: string, key: string): string {
  if (key === "src" && /^(data:image\/|blob:)/i.test(url)) return url;
  if (key === "href" && /^(data:image\/|blob:)/i.test(url) && isPreviewableImagePath(url)) return url;
  if (key === "href" && url.startsWith(EVIDENCE_LINK_PREFIX)) return url;
  if ((key === "href" || key === "src") && isExplicitLocalFileHref(url)) return url;
  return defaultUrlTransform(url);
}

/** The same, for text the app must not fetch images for by itself: an image
 *  on another machine keeps no address, so nothing is requested. */
function localImagesUrlTransform(url: string, key: string): string {
  const next = markdownUrlTransform(url, key);
  return key === "src" && isRemoteImageSource(next) ? "" : next;
}

/** An image on another machine, in text whose images stay local: named, never loaded. */
function BlockedRemoteImage({ src, label }: { src: string; label?: string }) {
  const language = useStore((state) => state.language);
  const host = (() => {
    try {
      return new URL(src, "https://invalid.invalid/").host || src;
    } catch {
      return src;
    }
  })();
  const note = tr(language, "外部图片未加载", "External image not loaded", "Imagen externa no cargada");
  return <span className="md-blocked-image" title={src}>{label ? `${label} · ` : ""}{note} · {host}</span>;
}

function MarkdownLink({
  href,
  children,
  evidenceSources,
  imageReference = false,
  remoteImages = true,
}: {
  href?: string;
  children?: React.ReactNode;
  evidenceSources?: MarkdownEvidenceSource[];
  imageReference?: boolean;
  /** false: a link to an image on another machine stays a link, never a preview. */
  remoteImages?: boolean;
}) {
  const language = useStore((state) => state.language);
  const openChatFile = useOpenChatFile();
  const openChatEvidence = useOpenChatEvidence();
  if (href?.startsWith(EVIDENCE_LINK_PREFIX)) {
    const evidence = evidenceFromHref(href, evidenceSources);
    if (!evidence) {
      return <span className="md-evidence-citation md-evidence-citation-unavailable" title={tr(language, "证据来源不可用", "Evidence source unavailable", "Fuente de evidencia no disponible")}>{children}</span>;
    }
    return (
      <button
        type="button"
        className="md-evidence-citation"
        title={tr(language, "在 PDF 中打开这条证据", "Open this evidence in the PDF", "Abrir esta evidencia en el PDF")}
        onClick={() => openChatEvidence(evidence)}
      >
        <span>{evidence.paperId}</span>
        <span>p.{evidence.page}</span>
        <SvgIcon name="chevronRight" size={11} />
      </button>
    );
  }
  if (href && isPreviewableImagePath(normalizeImagePreviewSource(href)) && (remoteImages || !isRemoteImageSource(href))) {
    const title = textFromReactNode(children) || decodeLocalHref(href);
    if (imageReference) return <ChatImageReference src={href} label={title} />;
    return (
      <ChatImagePreview
        src={normalizeImagePreviewSource(href)}
        alt={title}
        title={title}
        openPath={isDirectImageSource(href) ? undefined : decodeLocalHref(href)}
        className="chat-markdown-image-link"
      />
    );
  }
  if (!href || isExternalHref(href)) {
    return <a href={href} target="_blank" rel="noreferrer" className="md-link">{children}</a>;
  }
  return (
    <a
      href={href}
      className="md-link md-local-link"
      title={tr(language, "打开本地文件", "Open local file", "Abrir archivo local")}
      onClick={(event) => {
        event.preventDefault();
        openChatFile(decodeLocalHref(href));
      }}
    >
      {children}<SvgIcon name="externalLink" size={12} className="md-local-link-icon" />
    </a>
  );
}

export const ThinkBlock = memo(function ThinkBlock({
  content,
  streaming = false,
  revealWhileTurnStreaming = false,
  remoteImages = true,
}: {
  content: string;
  streaming?: boolean;
  revealWhileTurnStreaming?: boolean;
  remoteImages?: boolean;
}) {
  const autoOpen = streaming || revealWhileTurnStreaming;
  const language = useStore((state) => state.language);
  const copy = CHAT_COPY[language];
  const [open, setOpen] = useState(autoOpen);
  const [elapsedSec, setElapsedSec] = useState(0);
  const startRef = useRef<number | null>(null);
  const wasAutoOpen = useRef(autoOpen);
  const bodyRef = useRef<HTMLDivElement>(null);
  const followingBodyRef = useRef(true);

  useEffect(() => {
    if (!streaming) {
      if (startRef.current !== null) {
        setElapsedSec(Math.round((Date.now() - startRef.current) / 1000));
        startRef.current = null;
      }
      return;
    }
    startRef.current = Date.now();
    setElapsedSec(0);
    const id = window.setInterval(() => {
      setElapsedSec(Math.round((Date.now() - startRef.current!) / 1000));
    }, 1000);
    return () => window.clearInterval(id);
  }, [streaming]);

  // A provider can finish thinking and begin answer text inside one batched
  // React update. Keep the newest thinking phase revealed for the rest of the
  // active turn, then collapse it when the whole turn finishes.
  useEffect(() => {
    if (!wasAutoOpen.current && autoOpen) {
      followingBodyRef.current = true;
      setOpen(true);
    }
    else if (wasAutoOpen.current && !autoOpen) setOpen(false);
    wasAutoOpen.current = autoOpen;
  }, [autoOpen]);

  // Follow before paint so each token does not briefly show the previous offset.
  // Reading earlier reasoning releases following until the reader returns down.
  useLayoutEffect(() => {
    if (streaming && open && followingBodyRef.current && bodyRef.current) {
      bodyRef.current.scrollTop = bodyRef.current.scrollHeight;
    }
  }, [content, streaming, open]);

  const previewText = content.slice(0, 320)
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/(^|\n)\s*#{1,6}\s+/g, "$1")
    .replace(/\*\*|__|~~|`/g, "")
    .replace(/\s+/g, " ").trim();
  const preview = previewText.slice(0, 80);
  const label = `${streaming ? copy.thinking : copy.thought}${elapsedSec > 0 ? ` · ${elapsedSec}s` : ""}`;

  return (
    <div className={`md-think${streaming ? " md-think-active" : ""}`}>
      <button type="button" className="md-think-toggle" aria-expanded={open} onClick={() => {
        followingBodyRef.current = true;
        setOpen((value) => !value);
      }}>
        <span className="md-think-icon"><SvgIcon name={open ? "chevronDown" : "chevronRight"} size={12} /></span>
        {streaming && <span className="md-think-spinner" aria-hidden="true" />}
        <span className="md-think-label">{label}</span>
        {!streaming && !open && content && (
          <span className="md-think-preview">{preview}{previewText.length > 80 ? "…" : ""}</span>
        )}
      </button>
      {open && (
        <div className="md-think-body" ref={bodyRef}
          onScroll={(event) => {
            const body = event.currentTarget;
            followingBodyRef.current = body.scrollHeight - body.scrollTop - body.clientHeight <= 24;
          }}
          onWheel={(event) => {
            // The bounded reasoning pane owns this input. Letting it reach the
            // transcript would release the page's following even without a page scroll.
            if (event.currentTarget.scrollHeight > event.currentTarget.clientHeight) event.stopPropagation();
          }}
        >
          <ReactMarkdown
            remarkPlugins={[remarkGfm, remarkMath]}
            rehypePlugins={[[rehypeKatex, { throwOnError: false }]]}
            urlTransform={remoteImages ? markdownUrlTransform : localImagesUrlTransform}
          >
            {normalizeMathDelimiters(content)}
          </ReactMarkdown>
        </div>
      )}
    </div>
  );
});

// ReactMarkdown uses these functions as component types. Recreating either
// on each streamed chunk unmounts the diagram, losing its SVG and zoom.
const MarkdownStreaming = createContext(false);
const markdownCodeComponents: Components = {
  pre: ({ children }) => <>{children}</>,
  code: function MarkdownCode({ className, children, node, ...props }) {
    const streaming = useContext(MarkdownStreaming);
    if (languageFromCode(className, node).toLowerCase() === "mermaid") {
      const code = textFromReactNode(children).replace(/\n$/, "");
      return <MermaidDiagram code={code} streaming={streaming} />;
    }
    return isBlockCode(className, node, children)
      ? <CodeBlock className={className}>{children}</CodeBlock>
      : <code className="md-inline-code" {...props}>{children}</code>;
  },
};

function MarkdownContent({
  text,
  streaming = false,
  evidenceSources = [],
  imagePreviewScope,
  remoteImages = true,
}: {
  text: string;
  streaming?: boolean;
  evidenceSources?: MarkdownEvidenceSource[];
  imagePreviewScope?: ImagePreviewScope;
  /** false for text the app shows without anyone asking for it, such as a
   *  plugin panel's: an image on another machine is named, never fetched. */
  remoteImages?: boolean;
}) {
  const language = useStore((state) => state.language);
  const rendered = useThrottledText(text, streaming);
  if (rendered.length > MAX_MARKDOWN_RENDER_CHARS) {
    return (
      <div className="md-content md-content-large">
        <div className="md-large-notice">
          {tr(language, "Large response preview", "Large response preview", "Vista previa de respuesta larga")}
        </div>
        <pre className="md-large-text">{largeTextExcerpt(rendered, language)}</pre>
      </div>
    );
  }
  const segments = parseThinkBlocks(rendered);
  const content = (
    <div className="md-content">
      {segments.map((segment, index) => {
        if (segment.kind === "think") {
          return (
            <ThinkBlock
              key={index}
              content={segment.content}
              streaming={Boolean(streaming && segment.open && index === segments.length - 1)}
              remoteImages={remoteImages}
            />
          );
        }
        if (!segment.content.trim()) return null;
        // Drop highlight.js on large blocks — it is the main synchronous cost
        // when a big conversation mounts its recent turns. Small blocks (the
        // common case) keep full syntax highlighting.
        const rehypePlugins: Parameters<typeof ReactMarkdown>[0]["rehypePlugins"] =
          segment.content.length > HIGHLIGHT_MAX_CHARS
            ? [[rehypeKatex, { throwOnError: false }]]
            : [[rehypeKatex, { throwOnError: false }], rehypeHighlight];
        return (
          <ReactMarkdown
            key={index}
            remarkPlugins={[remarkGfm, remarkMath, remarkEvidenceCitations(evidenceSources),
              ...(imagePreviewScope ? [remarkImagePreviewReferences(imagePreviewScope)] : [])]}
            rehypePlugins={rehypePlugins}
            urlTransform={markdownUrlTransform}
            components={{
              ...markdownCodeComponents,
              a({ href, children, node }) {
                return (
                  <MarkdownLink href={href} evidenceSources={evidenceSources} imageReference={Boolean(node?.properties?.["data-chat-image-reference"])} remoteImages={remoteImages}>
                    {children}
                  </MarkdownLink>
                );
              },
              img({ src, alt, title, node }) {
                if (!src) return null;
                if (!remoteImages && isRemoteImageSource(src)) return <BlockedRemoteImage src={src} label={alt ?? title} />;
                if (node?.properties?.["data-chat-image-reference"]) return <ChatImageReference src={src} label={alt ?? title} />;
                return (
                  <ChatImagePreview
                    src={normalizeImagePreviewSource(src)}
                    alt={alt ?? title ?? ""}
                    title={title ?? alt ?? src}
                    openPath={isDirectImageSource(src) ? undefined : decodeLocalHref(src)}
                    className="chat-markdown-image"
                  />
                );
              },
            }}
          >
            {normalizeMathDelimiters(formatDenseMarkdown(segment.content))}
          </ReactMarkdown>
        );
      })}
    </div>
  );
  return <MarkdownStreaming.Provider value={streaming}>{content}</MarkdownStreaming.Provider>;
}

export default memo(MarkdownContent);
