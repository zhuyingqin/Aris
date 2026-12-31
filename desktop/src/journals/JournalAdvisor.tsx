import { useRef, useState, type FormEvent } from "react";
import "./JournalAdvisor.css";

export type Search = { query: string; publisher: string; oa: boolean; maxFirstDays?: number; maxReviewDays?: number };
type Journal = {
  title: string; issn: string; publisherGroup: string; primaryField?: string; oa?: boolean;
  topics: string[]; url?: string; evidence?: string; firstDecisionDays?: number; decisionAfterReviewDays?: number;
  acceptanceDays?: number; submissionToPublicationWeeks?: number; sampleSize?: number;
};
export type Results = { edition: string; results: Journal[]; more: boolean };
type Props = {
  language: "cn" | "en" | "es";
  search: (input: Search) => Promise<Results>;
  open?: (url: string) => void;
  loginUrl?: string;
};

// Shared with the website. No request on mount, typing, filtering or expanding a match.
export default function JournalAdvisor({ language, search, open, loginUrl }: Props) {
  const t = (cn: string, en: string, es: string) => language === "cn" ? cn : language === "es" ? es : en;
  const [data, setData] = useState<Results | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const lock = useRef(false);
  const errors: Record<string, string> = {
    invalid: t("请填写至少 3 个字母或数字，或完整的 ISSN。", "Enter at least 3 letters or digits, or a full ISSN.", "Introduce al menos 3 letras o cifras, o un ISSN completo."),
    membership: t("请开通或续订 Go、Plus 或 Pro 会员。", "An active Go, Plus or Pro membership is required.", "Se requiere una suscripción activa Go, Plus o Pro."),
    quota: t("积分不足，请检查账户余额。", "Insufficient credits. Check your account.", "Créditos insuficientes. Revisa tu cuenta."),
    login: t("请先登录 SomniQ。", "Sign in to SomniQ first.", "Inicia sesión en SomniQ."),
    limited: t("查询次数已达上限，请稍后再试。", "Search limit reached. Try later.", "Límite de búsquedas alcanzado. Inténtalo más tarde."),
    unavailable: t("未收到结果。请先查看用量记录，再决定是否重试。", "No response. Check usage before retrying.", "Sin respuesta. Revisa el consumo antes de reintentar."),
  };
  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (lock.current) return;
    const fields = new FormData(event.currentTarget);
    const value = (name: string) => String(fields.get(name) ?? "").trim();
    setData(null);
    if (value("query").replace(/[^\p{L}\p{N}]/gu, "").length < 3) { setMessage("invalid"); return; }
    lock.current = true; setBusy(true); setMessage("");
    try {
      const result = await search({ query: value("query"), publisher: value("publisher"), oa: fields.has("oa"),
        maxFirstDays: Number(value("first")) || undefined, maxReviewDays: Number(value("review")) || undefined });
      if (!Array.isArray(result?.results) || result.results.length > 8) throw new Error();
      setData(result);
    } catch (error) {
      setMessage(typeof error === "string" && Object.prototype.hasOwnProperty.call(errors, error) ? error : "unavailable");
    } finally { lock.current = false; setBusy(false); }
  }
  function link(url: string | undefined, label: string) {
    if (!url?.startsWith("https://")) return null;
    return <a href={url} target="_blank" rel="noreferrer noopener" onClick={open ? event => { event.preventDefault(); open(url); } : undefined}>{label} ↗</a>;
  }
  const first = t("首次决定", "First decision", "Primera decisión");
  const review = t("外审后决定", "Decision after review", "Decisión tras revisión");
  const day = t("天", "d", "d");
  return <div className="ja-scroll"><section className="ja">
    <header><div className="ja-eyebrow">SOMNIQ &nbsp; / &nbsp; GO · PLUS · PRO</div>
      <h2>{t("选刊助手", "Journal Advisor", "Buscador de revistas")}</h2>
      <p>{t("按刊名、缩写、ISSN 或英文研究方向查找期刊。", "Search by title, acronym, ISSN or research topic in English.", "Busca por título, sigla, ISSN o tema en inglés.")}</p>
    </header>
    <form onSubmit={submit}>
      <div className="ja-search"><input name="query" type="search" required maxLength={100} autoComplete="off" aria-label={t("检索词", "Search term", "Término")} placeholder="T-FUZZ, 1063-6706, fuzzy systems…" />
        <button disabled={busy}>{busy ? t("查询中…", "Searching…", "Buscando…") : t("查询 · 1 积分", "Search · 1 credit", "Buscar · 1 crédito")}</button></div>
      <div className="ja-filters">
        <label>{t("出版方", "Publisher", "Editorial")}<input name="publisher" maxLength={60} placeholder="IEEE, Wiley…" /></label>
        <label>{first} ≤ ({day})<input name="first" type="number" min={1} max={730} placeholder="—" /></label>
        <label>{review} ≤ ({day})<input name="review" type="number" min={1} max={730} placeholder="—" /></label>
        <label><input name="oa" type="checkbox" /> {t("仅金色开放获取", "Gold OA only", "Solo acceso abierto dorado")}</label>
      </div>
      <small>{t("每次成功查询收取 0.01（1 积分），含零结果。只发送检索词及筛选条件，最多显示 8 本，不支持导出。", "0.01 (1 credit) per successful request, including zero matches. Only terms and filters are sent. Up to 8 matches, no export.", "0.01 (1 crédito) por consulta correcta, incluso sin resultados. Solo se envían términos y filtros. Hasta 8 revistas, sin exportación.")}</small>
    </form>
    {message && <p className="ja-error" role="alert">{errors[message]} {message === "login" && loginUrl && <a href={loginUrl}>{t("登录", "Sign in", "Iniciar sesión")} →</a>}</p>}
    {data && <div aria-live="polite">
      <div className="ja-summary"><strong>{data.results.length ? t(`匹配期刊 · ${data.results.length}`, `Matches · ${data.results.length}`, `Resultados · ${data.results.length}`) : t("没有匹配的期刊。", "No matches.", "Sin resultados.")}</strong> {data.more && t("仅显示最相关的结果", "Top results only", "Solo las más relevantes")} <span>{data.edition}</span></div>
      {data.results.map(row => <article key={row.issn}>
        <div className="ja-meta">{row.publisherGroup} · ISSN {row.issn}{row.oa && " · Gold OA"}</div>
        <h3>{row.title}</h3><p>{[row.primaryField, ...row.topics].filter(Boolean).join(" · ")}</p>
        <dl>{[[first, row.firstDecisionDays], [review, row.decisionAfterReviewDays],
          [t("投稿至录用", "To acceptance", "Hasta aceptación"), row.acceptanceDays],
          [t("投稿至出版", "To publication", "Hasta publicación"), row.submissionToPublicationWeeks]].map(([label, n], i) => <div key={label}><dt>{label}</dt><dd>{n ? `${n} ${i === 3 ? t("周", "wk", "sem") : day}` : "—"}</dd></div>)}</dl>
        {row.sampleSize && <small>{t("录用样本中位数", "Median for accepted papers", "Mediana de artículos aceptados")} · Manusights, n={row.sampleSize}</small>}
        <footer>{link(row.url, t("期刊页面", "Journal", "Revista"))}{link(row.evidence, t("时间来源", "Timing source", "Fuente"))}</footer>
      </article>)}
    </div>}
    <aside>{t("首次决定可能包括编辑拒稿。外审后决定从投稿算起，非审稿人用时。缺失值显示为 —，不参与天数筛选。", "First decisions can include desk rejections. Time after review is measured from submission. Missing values (—) fail time filters.", "La primera decisión incluye posibles rechazos editoriales. El plazo tras revisión cuenta desde el envío. Los datos ausentes (—) no superan los filtros.")}<br />
      OpenAlex · DOAJ · IEEE · Elsevier · MDPI · {link("https://doi.org/10.5281/zenodo.23966001", "Manusights (2026)")} · {link("https://doi.org/10.5281/zenodo.25667970", "Frontier (2026)")} · {link("https://creativecommons.org/licenses/by/4.0/", "CC BY 4.0")} ({t("按 ISSN 匹配整理", "matched by ISSN", "por ISSN")})
    </aside>
  </section></div>;
}
