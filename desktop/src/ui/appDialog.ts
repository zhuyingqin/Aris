export type AppDialogTone = "default" | "danger";

export interface ConfirmDialogOptions {
  message: string;
  title?: string;
  confirmLabel?: string;
  cancelLabel?: string;
  tone?: AppDialogTone;
}

export interface PromptDialogOptions {
  message: string;
  title?: string;
  defaultValue?: string;
  placeholder?: string;
  confirmLabel?: string;
  cancelLabel?: string;
  tone?: AppDialogTone;
}

export interface AlertDialogOptions {
  message: string;
  title?: string;
  confirmLabel?: string;
}

export type AppDialogRequest =
  | {
      id: number;
      kind: "confirm";
      message: string;
      title?: string;
      confirmLabel?: string;
      cancelLabel?: string;
      tone: AppDialogTone;
      resolve: (confirmed: boolean) => void;
    }
  | {
      id: number;
      kind: "prompt";
      message: string;
      title?: string;
      defaultValue: string;
      placeholder?: string;
      confirmLabel?: string;
      cancelLabel?: string;
      tone: AppDialogTone;
      resolve: (value: string | null) => void;
    }
  | {
      id: number;
      kind: "alert";
      message: string;
      title?: string;
      confirmLabel?: string;
      resolve: () => void;
    };

type DialogListener = (request: AppDialogRequest) => void;

const listeners = new Set<DialogListener>();
let nextDialogId = 1;

export function subscribeAppDialogs(listener: DialogListener): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

function dispatchDialog(request: AppDialogRequest): boolean {
  const first = listeners.values().next().value;
  if (!first) return false;
  first(request);
  return true;
}

export function confirmDialog(options: string | ConfirmDialogOptions): Promise<boolean> {
  const normalized: ConfirmDialogOptions = typeof options === "string" ? { message: options } : options;
  if (listeners.size === 0) {
    return Promise.resolve(
      typeof window !== "undefined" && typeof window.confirm === "function"
        ? window.confirm(normalized.message)
        : false,
    );
  }
  return new Promise<boolean>((resolve) => {
    const dispatched = dispatchDialog({
      id: nextDialogId++,
      kind: "confirm",
      message: normalized.message,
      title: normalized.title,
      confirmLabel: normalized.confirmLabel,
      cancelLabel: normalized.cancelLabel,
      tone: normalized.tone ?? "default",
      resolve,
    });
    if (!dispatched) resolve(false);
  });
}

export function promptDialog(
  options: string | PromptDialogOptions,
  defaultValue?: string,
): Promise<string | null> {
  const normalized: PromptDialogOptions = typeof options === "string"
    ? { message: options, defaultValue }
    : options;
  if (listeners.size === 0) {
    return Promise.resolve(
      typeof window !== "undefined" && typeof window.prompt === "function"
        ? window.prompt(normalized.message, normalized.defaultValue ?? "")
        : null,
    );
  }
  return new Promise<string | null>((resolve) => {
    const dispatched = dispatchDialog({
      id: nextDialogId++,
      kind: "prompt",
      message: normalized.message,
      title: normalized.title,
      defaultValue: normalized.defaultValue ?? "",
      placeholder: normalized.placeholder,
      confirmLabel: normalized.confirmLabel,
      cancelLabel: normalized.cancelLabel,
      tone: normalized.tone ?? "default",
      resolve,
    });
    if (!dispatched) resolve(null);
  });
}

export function alertDialog(options: string | AlertDialogOptions): Promise<void> {
  const normalized: AlertDialogOptions = typeof options === "string" ? { message: options } : options;
  if (listeners.size === 0) {
    if (typeof window !== "undefined" && typeof window.alert === "function") {
      window.alert(normalized.message);
    }
    return Promise.resolve();
  }
  return new Promise<void>((resolve) => {
    const dispatched = dispatchDialog({
      id: nextDialogId++,
      kind: "alert",
      message: normalized.message,
      title: normalized.title,
      confirmLabel: normalized.confirmLabel,
      resolve,
    });
    if (!dispatched) resolve();
  });
}
