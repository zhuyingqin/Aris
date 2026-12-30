import { useEffect, useState } from "react";
import { isTauri, somniImageSettings, somniImageSettingsSet, type SomniImageSettingsView } from "../api/tauri";
import { formatUserFacingError } from "../errorMessage";
import { DEFAULT_IMAGE_QUALITY, DEFAULT_IMAGE_SIZE, imageQualitiesFor, imageQualityLabel, imageSizeLabel, imageSizePresetsFor, isImageGenerationModel } from "../imageModels";
import { tr, type Language } from "../language";
import { SettingRow, SettingsFeedback, SettingsSection } from "./SettingsPrimitives";

const COPY = {
  cn: { title: "Somni 绘图", description: "对话模型会整理你的要求，构建完整提示词后调用绘图服务。图片和生成记录保存在当前项目。",
    enabled: "通过 Somni 账号绘图", quota: "使用当前账号的模型服务与额度。", model: "绘图模型",
    empty: "登录后点击上方“同步模型”，获取可用的绘图模型。", ready: "已就绪，在对话中描述你想画的图片即可。",
    unavailable: "绘图尚未就绪，请登录并同步模型。", saving: "保存中…", saved: "已保存", preview: "浏览器预览不调用绘图服务。",
    size: "默认分辨率", sizeHint: "对话中未指定尺寸时使用；分辨率越高越耗额度。实际尺寸以服务返回为准，可能低于所选值。",
    quality: "默认画质", qualityHint: "对话中未指定画质时使用。“自动”由服务决定档位，花费不固定；固定一档更好控制额度。" },
  en: { title: "Somni drawing", description: "The chat model turns your request into a complete prompt, then calls the drawing service. Images and generation records stay in the current project.",
    enabled: "Draw with your Somni account", quota: "Uses your current account's model service and quota.", model: "Drawing model",
    empty: "Sign in and sync models above to load available drawing models.", ready: "Ready. Describe the image you want in Chat.",
    unavailable: "Drawing is not ready. Sign in and sync models.", saving: "Saving…", saved: "Saved", preview: "Browser preview does not call the drawing service.",
    size: "Default resolution", sizeHint: "Used when a chat request names no size; higher resolutions use more quota. The service decides the final size, which can be smaller than chosen.",
    quality: "Default quality", qualityHint: "Used when a chat request names no quality. Auto lets the service pick a tier, so cost varies; a fixed tier keeps quota predictable." },
  es: { title: "Dibujo con Somni", description: "El modelo del chat convierte tu petición en un prompt completo y luego llama al servicio de dibujo. Las imágenes y el historial de generación se guardan en el proyecto actual.",
    enabled: "Dibujar con tu cuenta de Somni", quota: "Usa el servicio de modelos y la cuota de tu cuenta actual.", model: "Modelo de dibujo",
    empty: "Inicia sesión y sincroniza los modelos arriba para cargar los modelos de dibujo disponibles.", ready: "Listo. Describe en Chat la imagen que quieres.",
    unavailable: "El dibujo no está listo. Inicia sesión y sincroniza los modelos.", saving: "Guardando…", saved: "Guardado", preview: "La vista previa en navegador no llama al servicio de dibujo.",
    size: "Resolución predeterminada", sizeHint: "Se usa cuando una petición del chat no indica tamaño; las resoluciones altas consumen más cuota. El servicio decide el tamaño final, que puede ser menor que el elegido.",
    quality: "Calidad predeterminada", qualityHint: "Se usa cuando una petición del chat no indica calidad. En automático el servicio elige el nivel y el coste varía; un nivel fijo mantiene la cuota predecible." },
} as const;

export default function SomniImageSettings({ language, models }: { language: Language; models: string[] }) {
  const copy = COPY[language];
  const [settings, setSettings] = useState<SomniImageSettingsView | null>(null);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState("");
  const [saved, setSaved] = useState(false);
  const modelKey = models.join("\n");
  useEffect(() => {
    let active = true;
    if (isTauri()) {
      void somniImageSettings().then((value) => { if (active) setSettings(value); })
        .catch((failure) => { if (active) setError(formatUserFacingError(failure, language)); });
    } else {
      const drawings = models.filter(isImageGenerationModel);
      setSettings({ enabled: true, model: drawings.includes("gpt-image-2") ? "gpt-image-2" : drawings[0] ?? null, models: drawings, available: false, size: DEFAULT_IMAGE_SIZE, quality: DEFAULT_IMAGE_QUALITY });
    }
    return () => { active = false; };
  }, [modelKey, language]);

  const save = async (enabled: boolean, model: string | null, size: string | null = null, quality: string | null = null) => {
    setSaving(true); setSaved(false); setError("");
    try { setSettings(await somniImageSettingsSet(enabled, model, size, quality)); setSaved(true); }
    catch (failure) { setError(formatUserFacingError(failure, language)); }
    finally { setSaving(false); }
  };

  return <SettingsSection title={copy.title} description={copy.description}>
    <SettingRow title={copy.enabled} description={copy.quota}>
      <button type="button" className="settings-switch" role="switch" aria-label={copy.enabled} aria-checked={settings?.enabled ?? false}
        disabled={!settings || saving || !isTauri()} onClick={() => void save(!settings?.enabled, settings?.model ?? null)}><span /></button>
    </SettingRow>
    <SettingRow title={copy.model}>
      {settings && settings.models.length > 0 ? <select className="sp-settings-select" aria-label={copy.model}
        value={settings.model ?? ""} disabled={saving || !isTauri()} onChange={(event) => void save(settings.enabled, event.target.value)}>
        {settings.model && !settings.models.includes(settings.model) && <option value={settings.model} disabled>{settings.model}</option>}
        {settings.models.map((model) => <option key={model} value={model}>{model}</option>)}
      </select> : <span className="sp-field-hint">{copy.empty}</span>}
    </SettingRow>
    {settings && settings.models.length > 0 && <SettingRow title={copy.size} description={copy.sizeHint}>
      <select className="sp-settings-select" aria-label={copy.size} value={settings.size ?? DEFAULT_IMAGE_SIZE}
        disabled={saving || !isTauri()} onChange={(event) => void save(settings.enabled, settings.model ?? null, event.target.value)}>
        {imageSizePresetsFor(settings.model).map((preset) => <option key={preset.value} value={preset.value}>
          {imageSizeLabel(preset, (cn, en, es) => tr(language, cn, en, es))}</option>)}
      </select>
    </SettingRow>}
    {settings && settings.models.length > 0 && <SettingRow title={copy.quality} description={copy.qualityHint}>
      <select className="sp-settings-select" aria-label={copy.quality} value={settings.quality ?? DEFAULT_IMAGE_QUALITY}
        disabled={saving || !isTauri()} onChange={(event) => void save(settings.enabled, settings.model ?? null, null, event.target.value)}>
        {imageQualitiesFor(settings.model).map((quality) => <option key={quality} value={quality}>
          {imageQualityLabel(quality, (cn, en, es) => tr(language, cn, en, es))}</option>)}
      </select>
    </SettingRow>}
    <p className="sp-field-hint">{!isTauri() ? copy.preview : settings?.available ? copy.ready : copy.unavailable}</p>
    <SettingsFeedback state={error ? "error" : saving ? "saving" : saved ? "saved" : "idle"}
      message={error || (saving ? copy.saving : copy.saved)} />
  </SettingsSection>;
}
