import { useEffect, useState } from "react";
import { ocrModelsStatus, setOcrModel, type OcrPack, type OcrStatus } from "../api/ocrModels";
import { formatUserFacingError } from "../errorMessage";
import type { Language } from "../language";
import { SettingRow, SettingsFeedback, SettingsSection } from "./SettingsPrimitives";

const copy = {
  cn: {
    title: "文档文字识别（OCR）", description: "内置 RapidOCRLite + Tiny，可离线识别。可选模型从 ModelScope 下载，不上传文档。停用后保留本地文件。",
    unavailable: "此版本未包含可用的内置引擎，将尝试系统 OCR。",
    small: "识别密集文字或小字时，可用 Small 替代 Tiny。", orientation: "文字方向校正", rotation: "检测并校正倒置的文字行。",
    download: "下载并启用", enable: "启用", disable: "停用", working: "处理中…", downloading: "下载中…", repair: "重新下载并启用", retry: "重试",
  },
  en: {
    title: "Document text recognition (OCR)", description: "RapidOCRLite + Tiny works offline. Optional models download from ModelScope without uploading documents. Disabled models stay on this device.",
    unavailable: "The bundled engine is unavailable in this build. System OCR will be tried instead.",
    small: "Use Small instead of Tiny for dense or fine print.", orientation: "Text orientation", rotation: "Detect and correct upside-down lines of text.",
    download: "Download and enable", enable: "Enable", disable: "Disable", working: "Working…", downloading: "Downloading…", repair: "Download again and enable", retry: "Retry",
  },
  es: {
    title: "Reconocimiento de texto (OCR)", description: "RapidOCRLite + Tiny funciona sin conexión. Los modelos opcionales se descargan de ModelScope sin subir documentos. Al desactivarlos, se conservan en el dispositivo.",
    unavailable: "El motor integrado no está disponible en esta versión. Se intentará usar el OCR del sistema.",
    small: "Usa Small en lugar de Tiny para texto denso o letra pequeña.", orientation: "Orientación del texto", rotation: "Detecta y corrige las líneas de texto invertidas.",
    download: "Descargar y activar", enable: "Activar", disable: "Desactivar", working: "Procesando…", downloading: "Descargando…", repair: "Volver a descargar y activar", retry: "Reintentar",
  },
};

export default function OcrModelSettings({ language }: { language: Language }) {
  const t = copy[language];
  const [status, setStatus] = useState<OcrStatus>();
  const [busy, setBusy] = useState<OcrPack>();
  const [error, setError] = useState<unknown>();
  const [retry, setRetry] = useState(0);
  const [repair, setRepair] = useState<OcrPack>();

  useEffect(() => {
    let active = true;
    ocrModelsStatus().then(value => { if (active) setStatus(value); }, err => { if (active) setError(err); });
    return () => { active = false; };
  }, [retry]);

  async function change(pack: OcrPack, enabled: boolean, download: boolean) {
    setError(undefined);
    setBusy(pack);
    try {
      setStatus(await setOcrModel(pack, enabled, download));
      if (pack === repair) setRepair(undefined);
    } catch (err) {
      setError(err);
      if (enabled && !download && String(err).includes("missing or damaged")) setRepair(pack);
    } finally {
      setBusy(undefined);
    }
  }

  if (!status && !error) return null;
  return <SettingsSection title={t.title} description={status ? (status.bundled ? t.description : t.unavailable) : undefined}>
    {status?.bundled && (["small", "orientation"] as const).map(pack => {
      const { installed, enabled } = status[pack];
      const download = !installed || repair === pack;
      const title = pack === "small" ? "PP-OCRv6 Small · 31.24 MB" : `${t.orientation} · 1.02 MB`;
      const action = busy === pack ? (download ? t.downloading : t.working)
        : enabled ? t.disable : repair === pack ? t.repair : installed ? t.enable : t.download;
      return <SettingRow key={pack} title={title} description={pack === "small" ? t.small : t.rotation}>
        <button className="sp-btn sp-btn-secondary" type="button" disabled={!!busy} aria-label={`${action} · ${title}`}
          onClick={() => void change(pack, !enabled, download)}>{action}</button>
      </SettingRow>;
    })}
    {!!error && <SettingsFeedback state="error" message={formatUserFacingError(error, language)} retryLabel={t.retry}
      onRetry={status ? undefined : () => { setError(undefined); setRetry(value => value + 1); }} />}
  </SettingsSection>;
}
