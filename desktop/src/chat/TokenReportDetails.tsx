import { useEffect, useId, useState } from "react";
import type { TokenReport } from "../api/tauri";
import { tr, type Language } from "../language";
import "./TokenReportDetails.css";

function tokenReportTitle(language: Language) {
  return tr(language, "上一轮 Token 统计", "Last turn tokens", "Tokens del último turno");
}

export default function TokenReportDetails({
  report,
  language,
}: {
  report: TokenReport;
  language: Language;
}) {
  const [selected, select] = useState<number | null>(null);
  const requestId = useId();
  useEffect(() => { select(null); }, [report]);
  const t = (cn: string, en: string, es: string) => tr(language, cn, en, es);
  const n = (value: number) => value.toLocaleString(language === "cn" ? "zh-CN" : language);
  const rows = report.attempts;
  const index = selected !== null && selected < rows.length ? selected : rows.length - 1;
  const row = rows[index];
  if (!row) return null;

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
  const outcomes: Record<string, string> = {
    ok: t("完成", "Completed", "Completado"),
    resent: t("重新发送", "Resent", "Reenviado"),
    error: t("失败", "Failed", "Fallido"),
  };
  const breakdown = <>
    <label className="token-report-request-label" htmlFor={requestId}>{t("请求", "Request", "Solicitud")}</label>
    <select id={requestId} className="token-report-request" value={index}
      onChange={event => select(Number(event.target.value))}>
      {rows.map((attempt, i) => <option key={i} value={i}>
        #{attempt.send} · {attempt.model || attempt.protocol} · {outcomes[attempt.outcome] ?? attempt.outcome}
      </option>)}
    </select>
    {row.usage ? <dl className="token-report-rows">
      <div><dt>{t("输入 / 输出", "Input / output", "Entrada / salida")}</dt><dd>{n(row.usage.prompt)} / {n(row.usage.output)}</dd></div>
      <div><dt>{t("缓存读取 / 写入", "Cache read / write", "Caché leída / escrita")}</dt><dd>{n(row.usage.read)} / {n(row.usage.write)}</dd></div>
    </dl> : <p className="token-report-note">{t("此请求未返回用量，不计入合计。", "This request returned no usage and is excluded from totals.", "Esta solicitud no devolvió datos de uso y se excluye del total.")}</p>}
    {report.projection?.skillBefore != null && report.projection.skillAfter != null && <dl className="token-report-rows">
      <div><dt>{report.projection.shadow ? t("技能试算", "Skills preview", "Simulación") : t("技能预算前后", "Skills before / after", "Habilidades antes / después")}</dt>
        <dd>{n(report.projection.skillBefore)} → {n(report.projection.skillAfter)}</dd></div>
    </dl>}
    <h4 className="token-report-subheading">{t("输入分项估算", "Estimated input", "Entrada estimada")}</h4>
    <dl className="token-report-rows">
      {(Object.keys(labels) as Array<keyof typeof labels>).map(key =>
        <div key={key}><dt>{labels[key]}</dt><dd>{n(row.estimate[key])}</dd></div>)}
      {row.estimate.images > 0 && <div><dt>{reasons.images}</dt><dd>× {n(row.estimate.images)}</dd></div>}
      <div><dt>{t("公共前缀估算", "Shared prefix estimate", "Prefijo estimado")}</dt><dd>{n(row.estimate.commonPrefix)}</dd></div>
      <div><dt>{t("首个变化", "First change", "Primer cambio")}</dt><dd>{reasons[row.estimate.change] ?? row.estimate.change}</dd></div>
    </dl>
    <p className="token-report-note">{t("前缀变化不代表缓存未命中。缺失用量不计入合计。", "Prefix changes do not prove a cache miss. Totals exclude missing usage.", "Los cambios no confirman fallos de caché. El total excluye datos faltantes.")}</p>
  </>;

  return <div className="token-report-details">
    <h3 className="token-report-heading">{tokenReportTitle(language)}</h3>
    <div className="token-report-totals">
      <div><span>{t("已报告用量", "Reported usage", "Uso registrado")}</span>
        <strong>{report.measured > 0 ? n(report.tokens) : "—"}</strong><small>tokens</small></div>
      {report.measured > 0 && report.estimatedUsd != null && <div>
        <span>{t("预估费用", "Estimated cost", "Coste estimado")}</span>
        <strong>≈ ${report.estimatedUsd.toFixed(4)}</strong>
      </div>}
    </div>
    <p className="token-report-coverage">{t("已报告用量的请求", "Requests reporting usage", "Solicitudes con datos de uso")} <b>{report.measured} / {rows.length}</b></p>
    <details className="token-report-breakdown">
      <summary>{t("查看请求明细", "View request details", "Ver detalles de las solicitudes")}</summary>
      {breakdown}
    </details>
  </div>;
}
