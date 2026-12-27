import { useState } from "react";
import { PLUGIN_PANEL_OPEN_EVENT, type ActiveUiPanel, type PluginPanelOpen } from "../api/plugins";
import { tr } from "../language";
import type { Language } from "../store";
import { uiPanelKey, uiText } from "./useChatPluginPanels";

export default function PluginPanelShortcuts({ panels, projectPath, language }: {
  panels: ActiveUiPanel[]; projectPath: string; language: Language;
}) {
  const [unavailable, setUnavailable] = useState(false);
  const sidebar = panels.filter(panel => panel.slot === "chat.sidebar");
  if (!sidebar.length) return null;
  function open(panel: ActiveUiPanel) {
    const request = new CustomEvent<PluginPanelOpen>(PLUGIN_PANEL_OPEN_EVENT, {
      cancelable: true,
      detail: { projectPath, pluginName: panel.pluginName, panelId: panel.id, sessionId: "" },
    });
    // The primary Chat accepts only requests for its current local project.
    setUnavailable(window.dispatchEvent(request));
  }
  return (
    <section className="ext-section">
      <div className="ext-section-head">
        <h2>{tr(language, "聊天插件面板", "Chat plugin panels", "Paneles de plugins del chat")}</h2>
      </div>
      <div className="ext-head-actions" style={{ flexWrap: "wrap" }}>
        {sidebar.map(panel => (
          <button type="button" key={uiPanelKey(panel)} className="ext-secondary-btn"
            title={panel.pluginName} onClick={() => open(panel)}>{uiText(panel.title, language)}</button>
        ))}
      </div>
      {unavailable && <p role="status">{tr(language, "请先打开当前项目的本地对话，再重试。",
        "Open a local chat in this project and try again.", "Abre un chat local de este proyecto e inténtalo de nuevo.")}</p>}
    </section>
  );
}
