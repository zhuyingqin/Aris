import { useEffect, useRef, useState } from "react";
import type { TokenReport } from "../api/tauri";
import { tr, type Language } from "../language";
import "./TokenReportMenu.css";

export default function TokenReportMenu({ report, language }: { report: TokenReport; language: Language }) {
  const [selected, select] = useState<number | null>(null);
  const anchor = useRef<HTMLDivElement>(null);
  useEffect(() => { select(null); }, [report]);
  const open = selected !== null;
  useEffect(() => {
    if (!open) return;
    const outside = (e: MouseEvent) => { if (!anchor.current?.contains(e.target as Node)) select(null); };
    const key = (e: KeyboardEvent) => { if (e.key === "Escape") select(null); };
    document.addEventListener("mousedown", outside);
    document.addEventListener("keydown", key);
    return () => {
      document.removeEventListener("mousedown", outside);
      document.removeEventListener("keydown", key);
    };
  }, [open]);
  const t = (cn: string, en: string, es: string) => tr(language, cn, en, es);
  const n = (v: number) => v.toLocaleString(language === "cn" ? "zh-CN" : language);
  const rows = report.attempts;
  const row = rows[selected ?? rows.length - 1];
  if (!row) return null;
  const e = row.estimate;
  const labels = {
    tools: t("工具定义", "Tool schemas", "Herramientas"),
    skills: t("技能目录", "Skills", "Habilidades"),
    instructions: t("项目指令", "Project rules", "Reglas del proyecto"),
    system: t("系统提示", "System", "Sistema"),
    messages: t("对话", "Messages", "Mensajes"),
    calls: t("工具调用", "Tool calls", "Llamadas"),
    results: t("工具结果", "Tool results", "Resultados"),
  };
  const reasons: Record<string, string> = {
    ...labels,
    initial: t("首次观测", "First observation", "Primera observación"),
    identical: t("内容相同", "Unchanged", "Sin cambios"),
    append: t("仅追加", "Append only", "Solo añadido"),
    protocol: t("协议切换", "Protocol switch", "Cambio de protocolo"),
    shortened: t("历史缩短", "Shorter history", "Historial reducido"),
    images: t("图像", "Images", "Imágenes"),
  };
  const title = t("上一轮 Token 诊断", "Last turn tokens", "Tokens del último turno");
  return <div className="token-report" ref={anchor}>
    <button type="button" aria-expanded={open} title={title} aria-label={title}
      onClick={() => select(open ? null : rows.length - 1)}>
      <svg viewBox="0 0 16 16" width="15" height="15" aria-hidden="true" stroke="currentColor" strokeWidth="2">
        <path d="M3 14V8 M8 14V2 M13 14V5"/>
      </svg>
    </button>
    {open && <section aria-label={title}>
      <strong>{title}</strong>
      <div>{t("已报告用量", "Reported usage", "Uso registrado")} · {report.measured}/{rows.length}
        <b>{report.measured ? n(report.tokens) : "—"} {report.estimatedUsd != null && "≈ $" + report.estimatedUsd.toFixed(4)}</b>
      </div>
      <select aria-label={t("请求", "Request", "Solicitud")} value={selected!}
        onChange={event => select(Number(event.target.value))}>
        {rows.map((r,i) => <option key={i} value={i}>#{r.send} · {r.model || r.protocol} · {r.outcome}</option>)}
      </select>
      {row.usage && <>
        <div>{t("输入 / 输出", "Input / output", "Entrada / salida")}<b>{n(row.usage.prompt)} / {n(row.usage.output)}</b></div>
        <div>{t("缓存读取 / 写入", "Cache read / write", "Caché leída / escrita")}<b>{row.usage.read ? n(row.usage.read) : "—"} / {row.usage.write ? n(row.usage.write) : "—"}</b></div>
      </>}
      {report.projection?.skillBefore != null && report.projection.skillAfter != null &&
        <div>{report.projection.shadow ? t("技能试算", "Skills preview", "Simulación") : t("技能预算前后", "Skills before / after", "Habilidades antes / después")}
          <b>{n(report.projection.skillBefore)} → {n(report.projection.skillAfter)}</b>
        </div>}
      <strong>{t("输入分项估算", "Estimated input", "Entrada estimada")}</strong>
      {(Object.keys(labels) as Array<keyof typeof labels>).map(key =>
        <div key={key}>{labels[key]}<b>{n(e[key])}</b></div>)}
      {e.images > 0 && <div>{reasons.images}<b>× {e.images}</b></div>}
      <div>{t("公共前缀估算", "Shared prefix estimate", "Prefijo estimado")}<b>{n(e.commonPrefix)}</b></div>
      <div>{t("首个变化", "First change", "Primer cambio")}<b>{reasons[e.change] ?? e.change}</b></div>
      <small>{t("前缀变化不代表缓存未命中。缺失用量不计入合计。", "Prefix changes do not prove a cache miss. Totals exclude missing usage.", "Los cambios no confirman fallos de caché. El total excluye datos faltantes.")}</small>
    </section>}
  </div>;
}
