// Plugin updates waiting for the conversation: shown above the composer, and
// handed to the next turn the user (or a plugin page's ask) starts. The user
// can dismiss any of them, or send them now.
import { useCallback, useEffect, useRef, useState } from "react";
import { PLUGIN_EVENTS_CHANGED_EVENT, pluginsEventsPending, pluginsEventsTake, samePluginProject, type PluginEvent } from "../api/plugins";
import { hasNativeBackend } from "../api/transport";
import { tr } from "../language";
import type { Language } from "../store";
import { SvgIcon } from "../SvgIcon";
import { officialPluginName } from "../extensions/officialPlugins";
import "./PluginEventsBar.css";

/** The project's pending plugin updates, kept current. */
export function usePluginEvents(projectPath: string | undefined) {
  const [events, setEvents] = useState<PluginEvent[]>([]);
  const path = useRef(projectPath); path.current = projectPath;
  const refresh = useCallback(async (): Promise<PluginEvent[]> => {
    const asked = path.current;
    if (!asked || !hasNativeBackend()) { setEvents([]); return []; }
    const pending = await pluginsEventsPending(asked).catch(() => null);
    if (pending && path.current === asked) setEvents(pending);
    return pending ?? [];
  }, []);
  useEffect(() => {
    void refresh();
    if (!projectPath) return;
    const changed = (event: Event) => {
      const project = (event as CustomEvent<string>).detail;
      if (!project || samePluginProject(project, path.current)) void refresh();
    };
    // A server writes its outbox without telling anyone: look again when the
    // user comes back to the window, and now and then while it is open.
    const focus = () => { void refresh(); };
    window.addEventListener(PLUGIN_EVENTS_CHANGED_EVENT, changed);
    window.addEventListener("focus", focus);
    const timer = window.setInterval(focus, 20_000);
    return () => {
      window.removeEventListener(PLUGIN_EVENTS_CHANGED_EVENT, changed);
      window.removeEventListener("focus", focus);
      window.clearInterval(timer);
    };
  }, [projectPath, refresh]);
  /** Remove these from the pending list and return them (for a turn). */
  const take = useCallback(async (ids?: string[]): Promise<PluginEvent[]> => {
    const asked = path.current;
    if (!asked || !hasNativeBackend()) return [];
    const wanted = ids ?? (await refresh()).map((event) => event.id);
    if (!wanted.length) return [];
    const taken = await pluginsEventsTake(asked, wanted).catch(() => [] as PluginEvent[]);
    setEvents((current) => current.filter((event) => !taken.some((item) => item.id === event.id)));
    return taken;
  }, [refresh]);
  return { events, refresh, take };
}

const MAX_SHOWN = 4;

export default function PluginEventsBar({ events, language, busy, onDismiss, onSend }: {
  events: PluginEvent[];
  language: Language;
  busy: boolean;
  onDismiss: (ids: string[]) => void;
  onSend: () => void;
}) {
  const [open, setOpen] = useState(false);
  const [expandedData, setExpandedData] = useState<Record<string, boolean>>({});
  if (!events.length) return null;
  const shown = open ? events : events.slice(-MAX_SHOWN);
  const toggleData = (id: string) => setExpandedData((current) => ({ ...current, [id]: !current[id] }));
  return (
    <section className="chat-plugin-events" aria-label={tr(language, "插件更新", "Plugin updates", "Actualizaciones de plugins")}>
      <header className="chat-plugin-events-head">
        <SvgIcon name="bell" size={13} />
        <strong>{tr(language, `插件更新 ${events.length} 条`, `${events.length} plugin update${events.length > 1 ? "s" : ""}`, `${events.length} actualizaci${events.length > 1 ? "ones" : "ón"} de plugins`)}</strong>
        <span className="chat-plugin-events-hint">{tr(language, "会随下一条消息交给 SomniQ", "go to SomniQ with your next message", "irán a SomniQ con tu próximo mensaje")}</span>
        <span className="chat-plugin-events-actions">
          {/* While answering, the click lines the hand-over up after this turn
              (the composer's queue); the updates are attached when it starts. */}
          <button
            type="button"
            className="chat-plugin-button"
            onClick={onSend}
            title={busy ? tr(language, "本轮结束后自动交给 SomniQ", "Hand over when this turn ends", "Pasar a SomniQ al terminar este turno") : undefined}
          >
            {busy ? tr(language, "排队交给 SomniQ", "Queue for SomniQ", "Poner en cola") : tr(language, "交给 SomniQ 处理", "Hand to SomniQ", "Pasar a SomniQ")}
          </button>
          <button type="button" className="chat-plugin-events-clear" onClick={() => onDismiss(events.map((event) => event.id))}>{tr(language, "全部忽略", "Dismiss all", "Descartar todo")}</button>
        </span>
      </header>
      <ul>
        {shown.map((event) => {
          const hasData = event.data != null;
          const showData = Boolean(expandedData[event.id]);
          return (
            <li key={event.id}>
              <div className="chat-plugin-events-row">
                <span className="chat-plugin-events-source">
                  {event.source === "official" ? officialPluginName(event.plugin, language) : event.plugin.replace(/^@[^/]+\//, "")}
                </span>
                <span className="chat-plugin-events-text">{event.title ? <b>{event.title}：</b> : null}{event.text}</span>
                {hasData && (
                  <button
                    type="button"
                    className="chat-plugin-events-data-toggle"
                    aria-expanded={showData}
                    onClick={() => toggleData(event.id)}
                  >
                    {showData ? tr(language, "收起数据", "Hide data", "Ocultar datos") : tr(language, "附带数据", "Data", "Datos")}
                  </button>
                )}
                <button type="button" aria-label={tr(language, "忽略这条", "Dismiss", "Descartar")} onClick={() => onDismiss([event.id])}>
                  <SvgIcon name="close" size={11} />
                </button>
              </div>
              {hasData && showData && (
                <pre className="chat-plugin-events-data">{JSON.stringify(event.data, null, 2)}</pre>
              )}
            </li>
          );
        })}
      </ul>
      {events.length > MAX_SHOWN && (
        <button type="button" className="chat-plugin-events-more" onClick={() => setOpen((value) => !value)}>
          {open ? tr(language, "收起", "Show fewer", "Mostrar menos") : tr(language, `还有 ${events.length - MAX_SHOWN} 条`, `${events.length - MAX_SHOWN} more`, `${events.length - MAX_SHOWN} más`)}
        </button>
      )}
    </section>
  );
}

/** What the user's "hand to SomniQ" click sends: the updates go with it. */
export function pluginEventsPrompt(language: Language): string {
  return tr(language,
    "请查看附带的插件更新：核对它们指向的实际文件和结果，再按已授权的下一步继续；仅凭更新本身不算验收。",
    "Look at the attached plugin updates: check the actual files and results they point to, then continue the next step already authorized. An update by itself is not acceptance.",
    "Revisa las actualizaciones de plugins adjuntas: comprueba los archivos y resultados reales a los que apuntan y continúa el siguiente paso ya autorizado. Una actualización por sí sola no es una aceptación.");
}
