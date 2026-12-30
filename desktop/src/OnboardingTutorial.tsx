import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { useStore, type Language } from "./store";

export const ONBOARDING_STORAGE_KEY = "somniq-onboarding-v2";
/** Dispatched on `window` to show the tour again (account menu → Tour). */
export const ONBOARDING_REPLAY_EVENT = "somniq:onboarding-replay";

export function replayOnboarding() {
  window.dispatchEvent(new Event(ONBOARDING_REPLAY_EVENT));
}

const PRIOR_USAGE_STORAGE_KEYS = [
  "somniq-sidebar-w",
  "somniq-sidebar-collapsed",
  "somniq-chat-sessions-v2",
  "somniq-chat-current-id",
  "somniq-chat-sidebar-w",
  "somniq-chat-recent-files",
  "somniq-chat-recent-skills",
  "somniq-lab-side-w",
  "somniq-lab-assistant-w",
  "somniq-lab-assistant-sessions-v1",
  "somniq-mail-list-width",
  "somniq-mail-assistant-width",
  "somniq-providers-v1",
  "aris-onboarding-v2",
  "aris-sidebar-w",
  "aris-sidebar-collapsed",
  "aris-chat-sessions-v2",
  "aris-chat-sessions",
  "aris-chat-current-id",
  "aris-chat-sidebar-w",
  "aris-chat-recent-files",
  "aris-chat-recent-skills",
  "aris-lab-side-w",
  "aris-lab-assistant-w",
  "aris-lab-assistant-sessions-v1",
  "aris-mail-list-width",
  "aris-mail-assistant-width",
  "aris-providers-v1",
];

export type OnboardingPlacement = "right" | "left" | "top" | "bottom";

export interface Rect {
  top: number;
  right: number;
  bottom: number;
  left: number;
  width: number;
  height: number;
}

type StepId = "welcome" | "project" | "composer" | "starters" | "permission" | "modules" | "settings";

interface StepCopy {
  kicker: string;
  title: string;
  body: string;
  points?: string[];
}

interface StepLayout {
  id: StepId;
  /** Tried in order; the first element that is on screen is highlighted.
   * No targets: a centered card. */
  targets?: string[];
  /** Left out of the tour when its target is not on screen. */
  optional?: boolean;
  /** Where the card goes, best first. */
  placements?: OnboardingPlacement[];
}

const target = (name: string) => `[data-onboarding-target="${name}"]`;

const STEP_LAYOUT: StepLayout[] = [
  { id: "welcome" },
  { id: "project", targets: [target("project-switcher")], placements: ["bottom", "left", "right"] },
  { id: "composer", targets: [target("composer")], placements: ["top", "right", "left"] },
  { id: "starters", targets: [target("starters")], optional: true, placements: ["top", "bottom", "right"] },
  { id: "permission", targets: [target("permission")], optional: true, placements: ["bottom", "left"] },
  { id: "modules", targets: [target("module-navigation")], placements: ["right"] },
  { id: "settings", targets: [target("account-area"), target("user-settings"), target("user-menu")], placements: ["right", "top"] },
];

interface Copy {
  steps: Record<StepId, StepCopy>;
  flow: string[];
  modulesMore: string;
  progress: (current: number, total: number) => string;
  back: string;
  skip: string;
  next: string;
  begin: string;
  start: string;
  close: string;
}

const COPY: Record<Language, Copy> = {
  cn: {
    steps: {
      welcome: {
        kicker: "欢迎",
        title: "欢迎使用 SomniQ Studio",
        body: "这是一个本地优先的科研工作台：执行代理动手做事，独立审稿代理检查结果，帮你把研究从选题、文献、实验一路推进到成稿。花一分钟认识几个常用位置。",
      },
      project: {
        kicker: "第一步",
        title: "先选好项目文件夹",
        body: "代理读写的文件都在当前项目里。开始任务前，先确认这里是你要处理的文件夹。",
        points: ["点击项目名，可以切换项目或添加本地文件夹", "每个项目的对话记录分开保存"],
      },
      composer: {
        kicker: "第二步",
        title: "在这里交代研究任务",
        body: "像给同事布置工作一样，写清目标、材料和要求。代理会边做边展示每一步，你可以随时停止。",
        points: ["点 + 添加文件或图片，也可以直接拖进来", "输入 / 调用技能，比如文献检索、论文写作", "Enter 发送，Shift + Enter 换行"],
      },
      starters: {
        kicker: "不知道从哪开始",
        title: "试试任务模板",
        body: "点一个模板，写好的任务说明会放进输入框。按你的情况改一改，再发送。",
      },
      permission: {
        kicker: "权限",
        title: "决定代理能自己做多少",
        body: "每个对话都可以单独设置，随时可改。",
        points: ["计划：只查看和搜索，不改文件", "询问：需要更高权限的操作先问你", "接受编辑：可以直接读写项目文件", "自动批准：命令和工具调用不再逐个询问"],
      },
      modules: {
        kicker: "工作区",
        title: "左侧图标栏：切换工作区",
        body: "对话之外，绘图、排版、代码、文献都在这里，当前所在的模块会高亮。",
      },
      settings: {
        kicker: "最后",
        title: "设置与账户",
        body: "点击头像查看套餐额度，或选择「设置」调整主题、语言、模型和要显示的模块。",
        points: ["想再看一遍引导，在头像菜单里选「新手引导」"],
      },
    },
    flow: ["选项目", "交代任务", "审阅结果"],
    modulesMore: "「更多」里还有定时任务、待办等",
    progress: (current, total) => `第 ${current} 步，共 ${total} 步`,
    back: "上一步",
    skip: "跳过引导",
    next: "下一步",
    begin: "开始了解",
    start: "开始使用",
    close: "关闭引导",
  },
  en: {
    steps: {
      welcome: {
        kicker: "Welcome",
        title: "Welcome to SomniQ Studio",
        body: "A local-first research workspace: an executor agent does the work and an independent reviewer checks it, taking your research from idea and literature through experiments to a finished paper. Take a minute to meet the places you will use most.",
      },
      project: {
        kicker: "Step 1",
        title: "Pick your project folder",
        body: "The agent reads and writes files in the current project. Before you start a task, make sure this is the folder you want to work on.",
        points: ["Click the project name to switch projects or add a local folder", "Each project keeps its own conversations"],
      },
      composer: {
        kicker: "Step 2",
        title: "Describe your research task here",
        body: "Write it the way you would brief a colleague: the goal, the material, and what you expect. The agent shows each step as it works, and you can stop it at any time.",
        points: ["Click + to add files or images, or drag them in", "Type / to use a skill, such as literature search or paper writing", "Enter sends; Shift + Enter starts a new line"],
      },
      starters: {
        kicker: "Not sure where to start?",
        title: "Try a task template",
        body: "Click a template to put a ready-made task description in the message box. Adjust it to your case, then send it.",
      },
      permission: {
        kicker: "Permissions",
        title: "Decide how much the agent does on its own",
        body: "Each conversation has its own setting, and you can change it at any time.",
        points: ["Plan: inspect and search only, no file changes", "Ask: asks you before elevated actions", "Accept edits: reads and edits project files directly", "Auto-approve: runs commands and tools without asking each time"],
      },
      modules: {
        kicker: "Workspaces",
        title: "Left icon bar: switch workspaces",
        body: "Beyond Chat, figures, typesetting, code, and literature live here. The module you are in stays highlighted.",
      },
      settings: {
        kicker: "Last step",
        title: "Settings and account",
        body: "Click your avatar to check your plan allowance or open Settings to change your theme, language, models, and visible modules.",
        points: ["To see this tour again, choose Tour in the avatar menu"],
      },
    },
    flow: ["Pick a project", "Describe the task", "Review the results"],
    modulesMore: "More holds Scheduled tasks, To-dos, and the rest",
    progress: (current, total) => `Step ${current} of ${total}`,
    back: "Back",
    skip: "Skip tour",
    next: "Next",
    begin: "Show me around",
    start: "Get started",
    close: "Close tour",
  },
  es: {
    steps: {
      welcome: {
        kicker: "Bienvenida",
        title: "Te damos la bienvenida a SomniQ Studio",
        body: "Un espacio de investigación local: un agente ejecutor hace el trabajo y un revisor independiente lo comprueba, para llevar tu investigación desde la idea y la literatura hasta los experimentos y el artículo terminado. Dedica un minuto a conocer los lugares que más usarás.",
      },
      project: {
        kicker: "Paso 1",
        title: "Elige la carpeta del proyecto",
        body: "El agente lee y escribe archivos en el proyecto actual. Antes de empezar una tarea, comprueba que esta es la carpeta con la que quieres trabajar.",
        points: ["Haz clic en el nombre del proyecto para cambiar de proyecto o añadir una carpeta local", "Cada proyecto guarda sus propias conversaciones"],
      },
      composer: {
        kicker: "Paso 2",
        title: "Describe aquí tu tarea de investigación",
        body: "Escríbela como si se la explicaras a un colega: el objetivo, el material y lo que esperas. El agente muestra cada paso mientras trabaja y puedes detenerlo cuando quieras.",
        points: ["Haz clic en + para añadir archivos o imágenes, o arrástralos", "Escribe / para usar una habilidad, como búsqueda de literatura o redacción", "Intro envía; Mayús + Intro añade una línea"],
      },
      starters: {
        kicker: "¿No sabes por dónde empezar?",
        title: "Prueba una plantilla de tarea",
        body: "Haz clic en una plantilla para poner una descripción de tarea ya escrita en el cuadro de mensaje. Ajústala a tu caso y envíala.",
      },
      permission: {
        kicker: "Permisos",
        title: "Decide cuánto hace el agente por su cuenta",
        body: "Cada conversación tiene su propio ajuste y puedes cambiarlo cuando quieras.",
        points: ["Planificar: solo consulta y busca, sin cambiar archivos", "Preguntar: te consulta antes de acciones con más permisos", "Aceptar ediciones: lee y edita directamente los archivos del proyecto", "Aprobar automáticamente: ejecuta comandos y herramientas sin preguntar cada vez"],
      },
      modules: {
        kicker: "Espacios",
        title: "Barra de iconos izquierda: cambia de espacio",
        body: "Además del chat, aquí están las figuras, la composición, el código y la literatura. El módulo actual queda resaltado.",
      },
      settings: {
        kicker: "Último paso",
        title: "Configuración y cuenta",
        body: "Haz clic en tu avatar para consultar la cuota de tu plan o abre Configuración en ese menú para cambiar el tema, el idioma, los modelos y los módulos visibles.",
        points: ["Para ver este recorrido otra vez, elige Recorrido en el menú del avatar"],
      },
    },
    flow: ["Elige un proyecto", "Describe la tarea", "Revisa los resultados"],
    modulesMore: "En Más están las tareas programadas, los pendientes y el resto",
    progress: (current, total) => `Paso ${current} de ${total}`,
    back: "Atrás",
    skip: "Omitir recorrido",
    next: "Siguiente",
    begin: "Muéstrame",
    start: "Empezar",
    close: "Cerrar recorrido",
  },
};

function readSeenFlag() {
  if (typeof window === "undefined") return true;
  try {
    const params = new URLSearchParams(window.location.search);
    if (params.get("typesetPreview") === "1" || params.get("tab") != null || params.get("settings") != null || params.get("settingsTab") != null) {
      writeSeenFlag();
      return true;
    }
    if (window.localStorage.getItem(ONBOARDING_STORAGE_KEY) === "done") return true;
    if (PRIOR_USAGE_STORAGE_KEYS.some((key) => window.localStorage.getItem(key) != null)) {
      writeSeenFlag();
      return true;
    }
    return false;
  } catch {
    return false;
  }
}

function writeSeenFlag() {
  if (typeof window === "undefined") return;
  try {
    window.localStorage.setItem(ONBOARDING_STORAGE_KEY, "done");
    window.localStorage.removeItem("aris-onboarding-v2");
  } catch {
    // The tutorial can still close for the current session if storage is unavailable.
  }
}

function findTarget(selectors: string[] | undefined): Element | null {
  if (!selectors) return null;
  const width = window.innerWidth || 0;
  const height = window.innerHeight || 0;
  for (const selector of selectors) {
    for (const element of Array.from(document.querySelectorAll(selector))) {
      const style = window.getComputedStyle(element);
      if (style.display === "none" || style.visibility === "hidden") continue;
      const rect = element.getBoundingClientRect();
      if (rect.width < 8 || rect.height < 8) continue;
      if (rect.right <= 0 || rect.bottom <= 0 || rect.left >= width || rect.top >= height) continue;
      return element;
    }
  }
  return null;
}

function toRect(element: Element): Rect {
  const { top, right, bottom, left, width, height } = element.getBoundingClientRect();
  return { top, right, bottom, left, width, height };
}

const sameRect = (a: Rect | null, b: Rect | null) =>
  a === b || (!!a && !!b && Math.abs(a.top - b.top) < 0.5 && Math.abs(a.left - b.left) < 0.5
    && Math.abs(a.width - b.width) < 0.5 && Math.abs(a.height - b.height) < 0.5);

const VIEWPORT_MARGIN = 12;
const CARD_GAP = 14;
const SPOTLIGHT_PAD = 6;

function clamp(value: number, min: number, max: number) {
  return Math.min(Math.max(value, min), Math.max(min, max));
}

function overlap(a: Rect, b: Rect) {
  const width = Math.min(a.right, b.right) - Math.max(a.left, b.left);
  const height = Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top);
  return width > 0 && height > 0 ? width * height : 0;
}

function rectAt(left: number, top: number, width: number, height: number): Rect {
  return { left, top, width, height, right: left + width, bottom: top + height };
}

/**
 * Where the card goes next to `target`: the first placement that fits on
 * screen without covering the target; otherwise the screen corner that covers
 * the least of it. Small screens therefore never get a card on top of the
 * thing it is pointing at when there is room anywhere else.
 */
export function placeCard(
  target: Rect,
  card: { width: number; height: number },
  placements: OnboardingPlacement[],
  viewport: { width: number; height: number },
): { left: number; top: number; placement: OnboardingPlacement | "corner" } {
  const m = VIEWPORT_MARGIN;
  const maxLeft = viewport.width - card.width - m;
  const maxTop = viewport.height - card.height - m;
  const pad = SPOTLIGHT_PAD;
  const centerX = target.left + target.width / 2 - card.width / 2;
  const centerY = target.top + target.height / 2 - card.height / 2;
  for (const placement of placements) {
    let left: number;
    let top: number;
    if (placement === "right") {
      left = target.right + pad + CARD_GAP;
      top = clamp(centerY, m, maxTop);
      if (left > maxLeft) continue;
    } else if (placement === "left") {
      left = target.left - pad - CARD_GAP - card.width;
      top = clamp(centerY, m, maxTop);
      if (left < m) continue;
    } else if (placement === "bottom") {
      left = clamp(centerX, m, maxLeft);
      top = target.bottom + pad + CARD_GAP;
      if (top > maxTop) continue;
    } else {
      left = clamp(centerX, m, maxLeft);
      top = target.top - pad - CARD_GAP - card.height;
      if (top < m) continue;
    }
    if (maxTop < m && top > m) continue;
    return { left, top: Math.max(m, top), placement };
  }
  const corners = [
    rectAt(maxLeft, maxTop, card.width, card.height),
    rectAt(maxLeft, m, card.width, card.height),
    rectAt(m, maxTop, card.width, card.height),
    rectAt(m, m, card.width, card.height),
  ];
  let best = corners[0];
  for (const corner of corners) if (overlap(corner, target) < overlap(best, target)) best = corner;
  return { left: Math.max(m, best.left), top: Math.max(m, best.top), placement: "corner" };
}

function spotlightStyle(rect: Rect): CSSProperties {
  const inset = 4;
  const top = Math.max(inset, rect.top - SPOTLIGHT_PAD);
  const left = Math.max(inset, rect.left - SPOTLIGHT_PAD);
  const bottom = Math.min(window.innerHeight - inset, rect.bottom + SPOTLIGHT_PAD);
  const right = Math.min(window.innerWidth - inset, rect.right + SPOTLIGHT_PAD);
  return { top, left, width: Math.max(0, right - left), height: Math.max(0, bottom - top) };
}

interface Props {
  /** Labels of the modules on the left icon bar, in order. */
  modules?: string[];
}

export default function OnboardingTutorial({ modules = [] }: Props) {
  const language = useStore((s) => s.language);
  const copy = COPY[language];
  const [open, setOpen] = useState(() => !readSeenFlag());
  const [index, setIndex] = useState(0);
  // Optional steps whose target is missing are dropped when the tour opens.
  const [skipped, setSkipped] = useState<ReadonlySet<StepId>>(() => new Set());
  const steps = useMemo(() => STEP_LAYOUT.filter((step) => !skipped.has(step.id)), [skipped]);
  const step = steps[Math.min(index, steps.length - 1)];
  const text = copy.steps[step.id];
  const isFirstStep = index === 0;
  const isLastStep = index >= steps.length - 1;

  const [targetRect, setTargetRect] = useState<Rect | null>(null);
  const [cardSize, setCardSize] = useState<{ width: number; height: number } | null>(null);
  const cardRef = useRef<HTMLElement>(null);
  const primaryRef = useRef<HTMLButtonElement>(null);

  const close = useCallback(() => {
    writeSeenFlag();
    setOpen(false);
  }, []);
  const next = useCallback(() => {
    if (isLastStep) close();
    else setIndex((current) => current + 1);
  }, [close, isLastStep]);
  const previous = useCallback(() => setIndex((current) => Math.max(current - 1, 0)), []);

  // Replays come from the account menu.
  useEffect(() => {
    const onReplay = () => {
      setSkipped(new Set());
      setIndex(0);
      setOpen(true);
    };
    window.addEventListener(ONBOARDING_REPLAY_EVENT, onReplay);
    return () => window.removeEventListener(ONBOARDING_REPLAY_EVENT, onReplay);
  }, []);

  // Pages load lazily: decide which optional steps to drop once the page has
  // had a moment to render.
  useEffect(() => {
    if (!open) return;
    const timer = window.setTimeout(() => {
      const missing = STEP_LAYOUT.filter((item) => item.optional && !findTarget(item.targets)).map((item) => item.id);
      if (missing.length) setSkipped(new Set(missing));
    }, 350);
    return () => window.clearTimeout(timer);
  }, [open]);

  // Follow the highlighted element as the layout settles or the window resizes.
  useEffect(() => {
    if (!open) return;
    let frame = 0;
    const update = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        const element = findTarget(step.targets);
        const rect = element ? toRect(element) : null;
        setTargetRect((current) => (sameRect(current, rect) ? current : rect));
      });
    };
    update();
    const timers = [80, 300, 800].map((delay) => window.setTimeout(update, delay));
    const resizeObserver = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(update);
    resizeObserver?.observe(document.body);
    const element = findTarget(step.targets);
    if (element) resizeObserver?.observe(element);
    window.addEventListener("resize", update);
    window.addEventListener("scroll", update, true);
    return () => {
      cancelAnimationFrame(frame);
      timers.forEach((timer) => window.clearTimeout(timer));
      resizeObserver?.disconnect();
      window.removeEventListener("resize", update);
      window.removeEventListener("scroll", update, true);
    };
  }, [open, step]);

  // The card's real size decides where it fits.
  useLayoutEffect(() => {
    if (!open) return;
    const card = cardRef.current;
    if (!card) return;
    const measure = () => {
      const width = card.offsetWidth;
      const height = card.offsetHeight;
      setCardSize((current) => (current && current.width === width && current.height === height ? current : { width, height }));
    };
    measure();
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure);
    observer?.observe(card);
    return () => observer?.disconnect();
  }, [open, step.id, language]);

  useEffect(() => {
    if (open) primaryRef.current?.focus({ preventScroll: true });
  }, [open, step.id]);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        close();
      } else if (event.key === "ArrowLeft") {
        event.preventDefault();
        previous();
      } else if (event.key === "ArrowRight") {
        event.preventDefault();
        next();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [close, next, open, previous]);

  if (!open) return null;

  const anchored = targetRect != null && step.targets != null;
  let cardStyle: CSSProperties | undefined;
  let placement: string = "center";
  if (anchored && targetRect) {
    if (cardSize) {
      const position = placeCard(
        targetRect,
        cardSize,
        step.placements ?? ["right", "bottom", "left", "top"],
        { width: window.innerWidth, height: window.innerHeight },
      );
      cardStyle = { left: position.left, top: position.top };
      placement = position.placement;
    } else {
      cardStyle = { left: VIEWPORT_MARGIN, top: VIEWPORT_MARGIN, visibility: "hidden" };
    }
  }

  const progressLabel = copy.progress(index + 1, steps.length);
  const moduleChips = step.id === "modules" ? modules.filter(Boolean) : [];

  return (
    <div className={`onboarding-layer${anchored ? "" : " centered"}`} role="presentation">
      {anchored && targetRect && (
        <div className="onboarding-spotlight" style={spotlightStyle(targetRect)} aria-hidden="true" />
      )}
      <section
        ref={cardRef}
        className={`onboarding-card${anchored ? " anchored" : ""}${step.id === "welcome" ? " welcome" : ""}`}
        data-placement={placement}
        style={cardStyle}
        role="dialog"
        aria-modal="true"
        aria-labelledby="onboarding-title"
        aria-describedby="onboarding-body"
      >
        <header className="onboarding-head">
          <span className="onboarding-kicker">{text.kicker}</span>
          <span className="onboarding-count" aria-label={progressLabel}>{index + 1} / {steps.length}</span>
          <button type="button" className="onboarding-close" aria-label={copy.close} title={copy.close} onClick={close}>
            <svg width="14" height="14" viewBox="0 0 14 14" fill="none" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" aria-hidden="true">
              <path d="M3.5 3.5l7 7M10.5 3.5l-7 7" />
            </svg>
          </button>
        </header>

        <div className="onboarding-content">
          <h2 id="onboarding-title">{text.title}</h2>
          <p id="onboarding-body">{text.body}</p>
          {step.id === "welcome" && (
            <ol className="onboarding-flow">
              {copy.flow.map((item, itemIndex) => (
                <li key={item}><span aria-hidden="true">{itemIndex + 1}</span>{item}</li>
              ))}
            </ol>
          )}
          {moduleChips.length > 0 && (
            <>
              <ul className="onboarding-chips">
                {moduleChips.map((label) => <li key={label}>{label}</li>)}
              </ul>
              <p className="onboarding-note">{copy.modulesMore}</p>
            </>
          )}
          {text.points && text.points.length > 0 && (
            <ul className="onboarding-points">
              {text.points.map((point) => <li key={point}>{point}</li>)}
            </ul>
          )}
        </div>

        <footer className="onboarding-foot">
          <div className="onboarding-dots" aria-hidden="true">
            {steps.map((item, itemIndex) => (
              <span key={item.id} className={itemIndex === index ? "current" : itemIndex < index ? "done" : undefined} />
            ))}
          </div>
          <div className="onboarding-actions">
            {isFirstStep ? (
              <button type="button" className="onboarding-secondary" onClick={close}>{copy.skip}</button>
            ) : (
              <button type="button" className="onboarding-secondary" onClick={previous}>{copy.back}</button>
            )}
            <button ref={primaryRef} type="button" className="primary onboarding-primary" onClick={next}>
              {isFirstStep ? copy.begin : isLastStep ? copy.start : copy.next}
            </button>
          </div>
        </footer>
      </section>
    </div>
  );
}
