/** Plain text of a library note.
 *
 * Notes imported from Zotero are HTML, stored verbatim so they can travel back
 * to Zotero unchanged. They are never rendered as markup here: DOMParser builds
 * an inert document (scripts do not run, nothing is fetched) only to read its
 * text, and the result is shown as ordinary text. */
export function noteText(content: string, format?: string): string {
  if (format !== "html" && !looksLikeHtml(content)) return content;
  // Keep block boundaries as line breaks; textContent alone runs paragraphs
  // together.
  const marked = content.replace(/<(br|\/p|\/div|\/li|\/h[1-6]|\/blockquote|\/tr|\/pre)\b[^>]*>/gi, "$&\n");
  const text = typeof DOMParser === "undefined"
    ? decodeBasicEntities(marked.replace(/<(script|style|template)\b[\s\S]*?<\/\1\s*>/gi, "").replace(/<[^>]*>/g, ""))
    : bodyText(new DOMParser().parseFromString(marked, "text/html"));
  return text.replace(/[ \t]+\n/g, "\n").replace(/\n{3,}/g, "\n\n").trim();
}

/** Text a reader would see: code and styling are not note content. */
function bodyText(document: Document): string {
  for (const element of Array.from(document.querySelectorAll("script, style, template"))) element.remove();
  return document.body.textContent ?? "";
}

function looksLikeHtml(content: string): boolean {
  return /^\s*<(div|p|h[1-6]|ul|ol|blockquote|pre|table|span)\b[^>]*>/i.test(content)
    && /<\/[a-z][a-z0-9]*>/i.test(content);
}

function decodeBasicEntities(text: string): string {
  return text
    .replace(/&nbsp;/g, " ")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, "\"")
    .replace(/&#39;/g, "'")
    .replace(/&amp;/g, "&");
}
