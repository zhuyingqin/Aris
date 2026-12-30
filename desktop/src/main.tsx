import React, { useEffect, useState } from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import AuthChecking from "./auth/AuthChecking";
import LanguageChoice from "./auth/LanguageChoice";
import Login from "./auth/Login";
import ChatCompanion, { isChatCompanionMode } from "./chat/ChatCompanion";
import ScreenshotOverlay, { isScreenshotOverlayMode } from "./screenshot/ScreenshotOverlay";
import PluginRender, { isPluginRenderMode } from "./extensions/PluginRender";
import { isTauri } from "./api/tauri";
import ErrorBoundary from "./ErrorBoundary";
import { ImageAssistApproval } from "./remote/ImageAssistApproval";
import { RemoteAccountConnectionApproval } from "./remote/RemoteAccountConnectionApproval";
import { RemoteP2pBridge } from "./remote/RemoteP2pBridge";
import { useStore } from "./store";
import { useUiTypography } from "./useUiTypography";
import { useUiColors } from "./useUiColors";
import { useAppearanceEffects } from "./useAppearance";
import { installMathClipboard } from "./math/mathClipboard";
import { installExternalLinkRouting } from "./externalLinks";
import { installContextMenuGuard } from "./contextMenuGuard";
import "./styles.css";
import "./AppNavigationRail.css";
import "./AppAccountMenu.css";
import "./AppChrome.css";
import "./chat/ChatHome.css";
import "./uiColors.css";
import "./appearance.css";
import "./settings/SettingsLayout.css";

/** Browser-preview escape hatch: ?loginPreview=1 forces the sign-in screen
 * (plain browsers are always "authed", so Login is otherwise unreachable). */
function isLoginPreviewMode(): boolean {
  if (typeof window === "undefined") return false;
  return new URLSearchParams(window.location.search).get("loginPreview") === "1";
}

/** Gate the primary desktop workspace behind its NewAPI account login. */
function AuthenticatedRoot() {
  const authed = useStore((state) => state.authed);
  const languagePreferenceSet = useStore((state) => state.languagePreferenceSet);
  const themePreferenceSet = useStore((state) => state.themePreferenceSet);
  const validateAuth = useStore((state) => state.validateAuth);
  const [checkingAuth, setCheckingAuth] = useState(false);

  useEffect(() => {
    let cancelled = false;
    if (!authed) {
      setCheckingAuth(false);
      return () => {
        cancelled = true;
      };
    }
    setCheckingAuth(true);
    validateAuth().finally(() => {
      if (!cancelled) setCheckingAuth(false);
    });
    return () => {
      cancelled = true;
    };
  }, [authed, validateAuth]);

  if (authed && checkingAuth) {
    return <AuthChecking />;
  }

  if (!authed || isLoginPreviewMode()) return <Login />;
  return languagePreferenceSet && themePreferenceSet ? <App /> : <LanguageChoice />;
}

function Root() {
  useEffect(() => installMathClipboard(), []);
  useEffect(() => installExternalLinkRouting(), []);
  useEffect(() => installContextMenuGuard(), []);
  useUiTypography();
  useUiColors();
  useAppearanceEffects();
  // Same reasoning as the companion below: the overlay is only ever created by
  // the authenticated main process, and it must paint instantly.
  if (isScreenshotOverlayMode()) return <ScreenshotOverlay />;
  // A draft plugin page drawn off screen for the agent's preview; only the
  // backend opens these windows, for the project already open here.
  if (isPluginRenderMode()) return <PluginRender />;
  // The companion can only be created by the already-authenticated main
  // process. Do not make every auxiliary WebView repeat a localStorage-based
  // login gate; it shares the same backend executor/session state.
  return isChatCompanionMode() ? <ChatCompanion /> : <AuthenticatedRoot />;
}

/** Auxiliary surfaces (companion, screenshot overlay) reuse the primary
 * window's backend state; only the primary window hosts the shared singletons
 * below. */
const primaryWindow = !isChatCompanionMode() && !isScreenshotOverlayMode() && !isPluginRenderMode();

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <ErrorBoundary>
      <>
        {/* Remote pairing uses its own device credential, not the desktop account. */}
        {isTauri() && primaryWindow && <RemoteP2pBridge />}
        {/* Same-account browser requests still require a visible local approval. */}
        {isTauri() && primaryWindow && <RemoteAccountConnectionApproval />}
        {/* Mounted beside the bridge so a brokered request can never reach the
            ChatGPT account without this dialog being on screen first. */}
        {isTauri() && primaryWindow && <ImageAssistApproval />}
        <Root />
      </>
    </ErrorBoundary>
  </React.StrictMode>,
);
