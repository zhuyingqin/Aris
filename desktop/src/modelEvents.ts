const CHAT_MODELS_UPDATED_EVENT = "somniq-chat-models-updated";

interface ChatModelsUpdatedOptions { refreshPricing?: boolean }

export function notifyChatModelsUpdated(options: ChatModelsUpdatedOptions = {}) {
  if (typeof window === "undefined") return;
  window.dispatchEvent(new CustomEvent(CHAT_MODELS_UPDATED_EVENT, { detail: options }));
}

export function onChatModelsUpdated(handler: (options: ChatModelsUpdatedOptions) => void): () => void {
  if (typeof window === "undefined") return () => undefined;
  const listener = (event: Event) => handler((event as CustomEvent<ChatModelsUpdatedOptions>).detail ?? {});
  window.addEventListener(CHAT_MODELS_UPDATED_EVENT, listener);
  return () => window.removeEventListener(CHAT_MODELS_UPDATED_EVENT, listener);
}

const REVIEW_PREFERENCE_UPDATED = "somniq:review-preference-updated";

export function notifyReviewPreferenceUpdated(enabled: boolean) {
  window.dispatchEvent(new CustomEvent(REVIEW_PREFERENCE_UPDATED, { detail: enabled }));
}

export function onReviewPreferenceUpdated(handler: (enabled: boolean) => void): () => void {
  const listener = (event: Event) => {
    const enabled = (event as CustomEvent<unknown>).detail;
    if (typeof enabled === "boolean") handler(enabled);
  };
  window.addEventListener(REVIEW_PREFERENCE_UPDATED, listener);
  return () => window.removeEventListener(REVIEW_PREFERENCE_UPDATED, listener);
}
