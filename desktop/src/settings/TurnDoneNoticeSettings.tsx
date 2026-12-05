import { tr, type Language } from "../store";
import { playTurnDoneChime, setTurnDoneNoticePrefs, useTurnDoneNoticePrefs } from "../chat/turnDoneNotice";
import { SettingRow } from "./SettingsPrimitives";

export default function TurnDoneNoticeSettings({ language }: { language: Language }) {
  const prefs = useTurnDoneNoticePrefs();
  const soundLabel = tr(language, "对话结束提示音", "Sound when a chat finishes", "Sonido al terminar un chat");
  const bubbleLabel = tr(language, "对话结束弹出提示", "Pop-up when a chat finishes", "Aviso al terminar un chat");
  const systemLabel = tr(language, "对话结束系统通知", "System notification when a chat finishes", "Notificación del sistema al terminar un chat");
  return <>
    <SettingRow
      title={soundLabel}
      description={tr(language,
        "回合完成或出错时播放一声提示音；窗口在后台时任务栏图标会闪烁。",
        "Plays a short chime when a turn finishes or fails; the taskbar icon flashes while the window is in the background.",
        "Reproduce un breve sonido cuando un turno termina o falla; el icono de la barra de tareas parpadea si la ventana está en segundo plano.")}
    >
      <button type="button" className="settings-switch" role="switch" aria-label={soundLabel}
        aria-checked={prefs.sound}
        onClick={() => {
          const next = !prefs.sound;
          setTurnDoneNoticePrefs({ sound: next });
          if (next) playTurnDoneChime();
        }}><span /></button>
    </SettingRow>
    <SettingRow
      title={bubbleLabel}
      description={tr(language,
        "在右下角弹出气泡，显示会话名和回复开头，点击跳到该会话。正在看的会话不弹。",
        "Shows a bubble in the corner with the chat title and the start of the reply; click it to open the chat. Not shown for the chat you are reading.",
        "Muestra una burbuja en la esquina con el título del chat y el inicio de la respuesta; haz clic para abrirlo. No aparece para el chat que estás leyendo.")}
    >
      <button type="button" className="settings-switch" role="switch" aria-label={bubbleLabel}
        aria-checked={prefs.bubble}
        onClick={() => setTurnDoneNoticePrefs({ bubble: !prefs.bubble })}><span /></button>
    </SettingRow>
    <SettingRow
      title={systemLabel}
      description={tr(language,
        "窗口在后台或最小化时，在系统通知中心发一条通知。",
        "Posts to the system notification center while the window is in the background or minimized.",
        "Publica en el centro de notificaciones del sistema cuando la ventana está en segundo plano o minimizada.")}
    >
      <button type="button" className="settings-switch" role="switch" aria-label={systemLabel}
        aria-checked={prefs.system}
        onClick={() => setTurnDoneNoticePrefs({ system: !prefs.system })}><span /></button>
    </SettingRow>
  </>;
}
