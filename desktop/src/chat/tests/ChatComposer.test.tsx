// @vitest-environment jsdom

import { useState, type ComponentProps } from "react";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { GitWorkspaceSnapshot } from "../../api/tauri";
import type { ChatAttachment, DesktopCommandSpec, PermissionModeView, SkillMeta } from "../../types";
import { useStore } from "../../store";
import ChatComposer, { attachmentFromFile, attachmentFromPath, resizeComposerTextarea } from "../ChatComposer";
import { ChatHeaderControls } from "../ChatSessionControls";
import { priceFixture, pricingCatalog, pricingState } from "../../tests/modelPricingFixture";

const attachmentApiMocks = vi.hoisted(() => ({
  isTauri: vi.fn(() => false),
  chatImportAttachment: vi.fn(),
  chatImportAttachmentData: vi.fn(),
}));

vi.mock("../../api/tauri", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../api/tauri")>()),
  ...attachmentApiMocks,
}));

class ResizeObserverMock {
  observe() {}
  unobserve() {}
  disconnect() {}
}

beforeEach(() => {
  localStorage.clear();
  useStore.setState({ language: "en" });
  vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
  attachmentApiMocks.isTauri.mockReturnValue(false);
  attachmentApiMocks.chatImportAttachment.mockReset();
  attachmentApiMocks.chatImportAttachmentData.mockReset();
  vi.stubGlobal("ResizeObserver", ResizeObserverMock);
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("ChatComposer textarea and attachments", () => {
  it.each([
    ["cn", "回答由 AI 生成，请核实引用和数据。对外发布时请注明 AI 生成。"],
    ["en", "AI-generated responses. Verify citations and data, and disclose AI use when publishing."],
    ["es", "Respuestas generadas por IA. Verifica las citas y los datos e indica el uso de IA al publicar."],
  ] as const)("keeps the %s AI notice while drafting and hides it off the home page", async (language, notice) => {
    useStore.setState({ language });
    const user = userEvent.setup();
    const { rerender } = render(<ComposerHarness showAiNotice />);
    const textbox = screen.getByRole("textbox", { description: notice });
    const label = screen.getByText(notice);
    expect(label.previousElementSibling).toBe(textbox.closest(".chat-input"));

    await user.type(textbox, "question");

    expect(screen.getByText(notice)).toBe(label);
    await user.keyboard("{Enter}");
    rerender(<ComposerHarness />);
    expect(screen.queryByText(notice)).toBeNull();
    expect(textbox.getAttribute("aria-describedby")).toBeNull();

    rerender(<ComposerHarness busy />);
    expect(screen.queryByText(notice)).toBeNull();
  });

  it.each(["papers.json", "runs.CSV"])("keeps the entire native table %s for local tools", async (name) => {
    attachmentApiMocks.isTauri.mockReturnValue(true);
    const path = `.somniq/uploads/123-${name}`;
    attachmentApiMocks.chatImportAttachmentData.mockResolvedValue({ name, path, bytes: 4 });
    const file = new File(["data"], name, { type: "text/plain" });
    const attachment = await attachmentFromFile(file);
    expect(attachment.path).toBe(path);
    expect(attachment.content).toBeUndefined();
    expect(Array.from(attachmentApiMocks.chatImportAttachmentData.mock.calls[0][1])).toEqual([100, 97, 116, 97]);
  });

  it("caps composer auto-growth and enables textarea scrolling", () => {
    const textarea = document.createElement("textarea");
    Object.defineProperty(textarea, "scrollHeight", { configurable: true, value: 240 });
    vi.spyOn(window, "getComputedStyle").mockReturnValue({ maxHeight: "100px" } as CSSStyleDeclaration);

    resizeComposerTextarea(textarea);

    expect(textarea.style.height).toBe("100px");
    expect(textarea.style.overflowY).toBe("auto");
  });

  it("omits dropped binary bodies without reading them into the renderer", async () => {
    const file = new File(["binary"], "archive.zip", { type: "application/zip" });
    const text = vi.fn();
    Object.defineProperty(file, "text", { configurable: true, value: text });

    const attachment = await attachmentFromFile(file);

    expect(text).not.toHaveBeenCalled();
    expect(attachment.content).toContain("Binary file content omitted");
  });

  it("keeps a dragged Tauri PDF as a readable path attachment", async () => {
    const file = new File(["%PDF-1.4"], "paper.pdf", { type: "application/pdf" });
    Object.defineProperty(file, "path", { configurable: true, value: "C:\\Project\\paper.pdf" });

    const attachment = await attachmentFromFile(file);

    expect(attachment.path).toBe("C:\\Project\\paper.pdf");
    expect(attachment.content).toBeUndefined();
    expect(attachment.name).toBe("paper.pdf");
  });

  it("persists a pathless PDF before adding it to a native chat", async () => {
    attachmentApiMocks.isTauri.mockReturnValue(true);
    attachmentApiMocks.chatImportAttachmentData.mockResolvedValue({
      path: ".somniq/uploads/123-third-paper.pdf",
      name: "third-paper.pdf",
      bytes: 8,
    });
    const file = new File(["%PDF-1.4"], "third-paper.pdf", { type: "application/pdf" });

    const attachment = await attachmentFromFile(file);

    expect(attachmentApiMocks.chatImportAttachmentData).toHaveBeenCalledOnce();
    const [name, bytes] = attachmentApiMocks.chatImportAttachmentData.mock.calls[0];
    expect(name).toBe("third-paper.pdf");
    expect(Array.from(bytes as Uint8Array)).toEqual(Array.from(new TextEncoder().encode("%PDF-1.4")));
    expect(attachment).toMatchObject({
      kind: "file",
      name: "third-paper.pdf",
      path: ".somniq/uploads/123-third-paper.pdf",
      mimeType: "application/pdf",
    });
    expect(attachment.content).toBeUndefined();
  });

  it("shows an upload error and does not create a fake attachment", async () => {
    attachmentApiMocks.isTauri.mockReturnValue(true);
    attachmentApiMocks.chatImportAttachmentData.mockRejectedValue(new Error("disk is full"));
    const user = userEvent.setup();
    render(<ComposerHarness />);

    await user.upload(
      screen.getByTestId("chat-file-input"),
      new File(["%PDF-1.4"], "paper.pdf", { type: "application/pdf" }),
    );

    expect((await screen.findByRole("alert")).textContent).toContain("paper.pdf: disk is full");
    expect(document.querySelector(".chat-attachment")).toBeNull();
  });

  it("keeps browser image previews as direct vision input without a stale fallback", async () => {
    const file = new File(["fake-png"], "shot.png", { type: "image/png" });

    const attachment = await attachmentFromFile(file);

    expect(attachment.kind).toBe("image");
    expect(attachment.preview).toMatch(/^data:image\/png;base64,/);
    expect(attachment.content).toBeUndefined();
  });

  it("persists a pathless image in native chat so tools receive its exact path", async () => {
    attachmentApiMocks.isTauri.mockReturnValue(true);
    attachmentApiMocks.chatImportAttachmentData.mockResolvedValue({
      path: ".somniq/uploads/456-shot.png",
      name: "shot.png",
      bytes: 8,
    });
    const file = new File(["fake-png"], "shot.png", { type: "image/png" });

    const attachment = await attachmentFromFile(file);

    expect(attachmentApiMocks.chatImportAttachmentData).toHaveBeenCalledOnce();
    expect(attachment).toMatchObject({
      kind: "image",
      name: "shot.png",
      path: ".somniq/uploads/456-shot.png",
      mimeType: "image/png",
    });
    expect(attachment.preview).toBeUndefined();
  });

  it("classifies a native image path as an image after importing it", async () => {
    attachmentApiMocks.chatImportAttachment.mockResolvedValue({
      path: ".somniq/uploads/789-diagram.webp",
      name: "diagram.webp",
      bytes: 12,
    });

    const attachment = await attachmentFromPath("C:\\Downloads\\diagram.webp");

    expect(attachmentApiMocks.chatImportAttachment).toHaveBeenCalledWith("C:\\Downloads\\diagram.webp");
    expect(attachment).toMatchObject({
      kind: "image",
      name: "diagram.webp",
      path: ".somniq/uploads/789-diagram.webp",
      mimeType: "image/webp",
    });
  });

  it("queues with Enter while answering and lets queued messages be edited, removed or resumed", async () => {
    const user = userEvent.setup();
    const onSubmit = vi.fn();
    const onEditQueued = vi.fn();
    const onRemoveQueued = vi.fn();
    const onResumeQueue = vi.fn();
    const props = {
      commands: [], skills: [], attachments: [], ready: true, editing: false,
      queuedMessages: [{ id: "q1", text: "Queued follow-up", attachments: [] }],
      onEditQueued, onRemoveQueued, onResumeQueue,
      onInputChange: () => undefined, onAttachmentsChange: () => undefined, onSubmit,
      onStop: () => undefined, onCancelEdit: () => undefined, onHeightChange: () => undefined,
    };
    const { rerender } = render(<ChatComposer {...props} input="Next question" busy />);

    expect(screen.getByRole("button", { name: "Stop response" })).toBeTruthy();
    // The input says what Enter does while a turn runs.
    expect(screen.getByRole("textbox").getAttribute("placeholder")).toBe("Answering… type your next message; Enter queues it for after this turn");
    await user.click(screen.getByRole("button", { name: "Add to queue" }));
    fireEvent.keyDown(screen.getByRole("textbox"), { key: "Enter" });
    expect(onSubmit).toHaveBeenCalledTimes(2);
    expect(screen.getByText("1 queued — sent in order after this turn")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Edit queued message: Queued follow-up" }));
    await user.click(screen.getByRole("button", { name: "Remove queued message: Queued follow-up" }));
    expect(onEditQueued).toHaveBeenCalledWith("q1");
    expect(onRemoveQueued).toHaveBeenCalledWith("q1");

    // An empty box keeps the send button in place, just greyed: never a lone Stop.
    rerender(<ChatComposer {...props} input="" busy />);
    expect((screen.getByRole("button", { name: "Add to queue" }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByRole("button", { name: "Stop response" })).toBeTruthy();

    rerender(<ChatComposer {...props} input="" busy={false} queuePaused />);
    expect(screen.queryByRole("button", { name: "Add to queue" })).toBeNull();
    expect(screen.getByRole("textbox").getAttribute("placeholder")).toBe("Message SomniQ");
    await user.click(screen.getByRole("button", { name: "Send next" }));
    expect(onResumeQueue).toHaveBeenCalledOnce();
  });

  it("disables attachments for a remote Agent session", () => {
    render(
      <ChatComposer
        input=""
        commands={[]}
        skills={[]}
        attachments={[]}
        busy={false}
        ready
        editing={false}
        attachmentsEnabled={false}
        onInputChange={() => undefined}
        onAttachmentsChange={() => undefined}
        onSubmit={() => undefined}
        onStop={() => undefined}
        onCancelEdit={() => undefined}
        onHeightChange={() => undefined}
      />,
    );

    expect((screen.getByRole("button", { name: "Attach files" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("keeps the Git action menu inside the viewport when its toolbar trigger is near the edge", async () => {
    vi.stubGlobal("innerWidth", 360);
    const rectangle = (left: number, top: number, width: number, height: number) => ({
      left, top, right: left + width, bottom: top + height, x: left, y: top, width, height, toJSON() {},
    });
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      if (this.classList.contains("chat-git-menu-anchor")) return rectangle(260, 180, 80, 30);
      if (this.classList.contains("chat-git-menu")) return rectangle(260, 0, 340, 220);
      return rectangle(0, 0, 0, 0);
    });
    render(<ChatComposer
      input="" commands={[]} skills={[]} attachments={[]} busy={false} ready editing={false} gitWorkspace={null}
      onInputChange={() => undefined} onAttachmentsChange={() => undefined} onSubmit={() => undefined}
      onStop={() => undefined} onCancelEdit={() => undefined} onHeightChange={() => undefined}
    />);
    await userEvent.setup().click(screen.getByRole("button", { name: /Git menu/ }));
    const menu = screen.getByRole("menu", { name: "Git actions" });
    const left = 260 + Number.parseFloat(menu.style.left);
    expect(left).toBeGreaterThanOrEqual(8);
    expect(left + 340).toBeLessThanOrEqual(352);
    expect(Number.parseFloat(menu.style.maxHeight)).toBeLessThan(180);
  });

  it("shows Git in the composer toolbar and preserves branch actions", async () => {
    const user = userEvent.setup();
    const onOpenGit = vi.fn();
    const onSwitchGitBranch = vi.fn();
    const onCreateGitBranch = vi.fn();
    render(
      <ChatComposer
        input=""
        commands={[]}
        skills={[]}
        attachments={[]}
        busy={false}
        ready
        editing={false}
        gitWorkspace={{
          gitAvailable: true,
          isRepository: true,
          workspacePath: "F:\\Agent\\Aris",
          repositoryRoot: "F:\\Agent\\Aris",
          branch: "task/5",
          detached: false,
          ahead: 0,
          behind: 0,
          files: [{
            path: "desktop/src/chat/Chat.tsx",
            staged: false,
            unstaged: true,
            untracked: false,
            conflicted: false,
          }],
          branches: [
            { name: "task/5", current: true },
            { name: "main", current: false },
          ],
          hasConflicts: false,
        }}
        onOpenGit={onOpenGit}
        onRefreshGit={() => undefined}
        onSwitchGitBranch={onSwitchGitBranch}
        onCreateGitBranch={onCreateGitBranch}
        onInputChange={() => undefined}
        onAttachmentsChange={() => undefined}
        onSubmit={() => undefined}
        onStop={() => undefined}
        onCancelEdit={() => undefined}
        onHeightChange={() => undefined}
      />,
    );

    const workspaceBar = screen.getByLabelText("Git workspace");
    expect(workspaceBar.closest(".chat-input-footer")).not.toBeNull();
    expect(within(workspaceBar).queryByText("Aris")).toBeNull();
    expect(within(workspaceBar).getByText("task/5")).toBeTruthy();
    expect(within(workspaceBar).getByText("1")).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "Git menu, task/5" }));
    expect(screen.getByRole("menu", { name: "Git actions" })).toBeTruthy();
    expect(screen.getByPlaceholderText("Search branches and actions")).toBeTruthy();

    await user.click(screen.getByRole("button", { name: /Local branches/ }));
    await user.click(screen.getByRole("menuitem", { name: "main" }));
    expect(onSwitchGitBranch).toHaveBeenCalledWith("main");

    await user.click(screen.getByRole("button", { name: "Git menu, task/5" }));
    await user.click(screen.getByRole("menuitem", { name: "New branch…" }));
    await user.type(screen.getByLabelText("New branch name"), "feature/menu");
    await user.click(screen.getByRole("button", { name: "Create" }));
    expect(onCreateGitBranch).toHaveBeenCalledWith("feature/menu");

    await user.click(screen.getByRole("button", { name: "Git menu, task/5" }));
    await user.click(screen.getByRole("menuitem", { name: "View changes and commit…" }));
    expect(onOpenGit).toHaveBeenCalledOnce();
  });
});

describe("Session controls in the window header", () => {
  const permission = { mode: "danger-full-access", label: "Auto-approve" } as PermissionModeView;
  const repository: GitWorkspaceSnapshot = {
    gitAvailable: true,
    isRepository: true,
    workspacePath: "F:\\Agent\\Aris",
    repositoryRoot: "F:\\Agent\\Aris",
    branch: "main",
    detached: false,
    ahead: 0,
    behind: 0,
    files: [],
    branches: [{ name: "main", current: true }],
    hasConflicts: false,
  };

  it("leaves permission, Git and context out of the composer toolbar but keeps computer use there", () => {
    render(<ChatComposer
      input="" commands={[]} skills={[]} attachments={[]} busy={false} ready editing={false}
      sessionControlsInHeader
      permission={permission} onPermissionChange={vi.fn()}
      computerUse={{ enabled: false, busy: false, controlling: false, controlSinceMs: null, onChange: vi.fn(), onStop: vi.fn() }}
      gitWorkspace={repository} contextUsed={1000} contextMax={200_000}
      onInputChange={() => undefined} onAttachmentsChange={() => undefined} onSubmit={() => undefined}
      onStop={() => undefined} onCancelEdit={() => undefined} onHeightChange={() => undefined}
    />);
    expect(screen.queryByRole("button", { name: /Auto-approve/ })).toBeNull();
    // Computer use moved out of the header: an icon-only switch beside attach.
    const computerUse = screen.getByRole("button", { name: "Computer use" });
    expect(computerUse.classList.contains("is-compact")).toBe(true);
    expect(computerUse.textContent).toBe("");
    expect(screen.queryByLabelText("Git workspace")).toBeNull();
    expect(document.querySelector(".ctx-ring")).toBeNull();
    expect(screen.getByRole("button", { name: "Attach files" })).toBeTruthy();
  });

  it("shows them in one header row with working menus", async () => {
    const user = userEvent.setup();
    const onPermissionChange = vi.fn();
    const onComputerUse = vi.fn();
    render(<ChatHeaderControls
      busy={false}
      permission={permission} onPermissionChange={onPermissionChange}
      computerUse={{ enabled: false, busy: false, onChange: onComputerUse }}
      gitWorkspace={repository} onRefreshGit={vi.fn()}
      contextUsed={50_000} contextMax={200_000}
    />);
    const row = document.querySelector(".chat-head-session") as HTMLElement;
    expect(row).toBeTruthy();
    expect(within(row).getByText("25%")).toBeTruthy();

    await user.click(within(row).getByRole("button", { name: /Auto-approve/ }));
    await user.click(screen.getByRole("menuitem", { name: "Ask" }));
    expect(onPermissionChange).toHaveBeenCalledWith("prompt");

    await user.click(within(row).getByRole("button", { name: /Computer use/ }));
    expect(onComputerUse).toHaveBeenCalledWith(true);

    await user.click(within(row).getByRole("button", { name: "Git menu, main" }));
    expect(screen.getByRole("menu", { name: "Git actions" })).toBeTruthy();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu", { name: "Git actions" })).toBeNull();
  });

  it("locks permission and computer use while a turn runs", () => {
    render(<ChatHeaderControls
      busy
      permission={permission} onPermissionChange={vi.fn()}
      computerUse={{ enabled: true, busy: false, onChange: vi.fn() }}
    />);
    expect((screen.getByRole("button", { name: /Auto-approve/ }) as HTMLButtonElement).disabled).toBe(true);
    expect((screen.getByRole("button", { name: /Computer use/ }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("shows a fixed permission as a label, not a menu", () => {
    render(<ChatComposer
      input="" commands={[]} skills={[]} attachments={[]} busy={false} ready editing={false}
      permission={{ mode: "read-only", label: "Read-only", description: "Side tasks only inspect and search" }}
      onInputChange={() => undefined} onAttachmentsChange={() => undefined} onSubmit={() => undefined}
      onStop={() => undefined} onCancelEdit={() => undefined} onHeightChange={() => undefined}
    />);
    const chip = screen.getByText("Read-only");
    expect(chip.closest("button")).toBeNull();
    expect(chip.closest(".chat-input-footer")).not.toBeNull();
    expect(chip.getAttribute("title")).toBe("Side tasks only inspect and search");
  });

  it("omits the entire tools row for side tasks while keeping the model and send button", () => {
    const { container } = render(<ChatComposer
      input="Question" commands={[]} skills={[]} attachments={[]} busy={false} ready editing={false}
      hideFooterTools modelName="DeepSeek-Flash"
      permission={{ mode: "read-only", label: "Read-only", description: "Inspect only" }}
      onInputChange={() => undefined} onAttachmentsChange={() => undefined} onSubmit={() => undefined}
      onStop={() => undefined} onCancelEdit={() => undefined} onHeightChange={() => undefined}
    />);
    expect(container.querySelector(".chat-footer-left")).toBeNull();
    expect(screen.queryByText("Read-only")).toBeNull();
    expect(screen.queryByRole("button", { name: "Attach files" })).toBeNull();
    expect(screen.getByText("DeepSeek-Flash")).toBeTruthy();
    expect(container.querySelector(".chat-send-btn")).toBeTruthy();
  });

  it("renders nothing for a chat without any of them", () => {
    const { container } = render(<ChatHeaderControls busy={false} />);
    expect(container.innerHTML).toBe("");
  });
});

const SKILLS: SkillMeta[] = [
  { name: "paper-plan", description: "Plan a paper", path: "paper-plan/SKILL.md" },
  { name: "review", description: "Review code", path: "review/SKILL.md" },
];

const GROUPED_MODELS = [
  "MiniMax-M3", "gpt-5.6-luna", "deepseek-v4.1-flash", "MiniMax-M3.1-Flash-Preview",
  "gpt-6-astra", "gpt-6.1-sol", "laya-triage", "longcat-2.5-preview-free", "mimo-v2.6-flash",
].map((value) => ({ value, label: value }));

function modelComposer(overrides: Partial<ComponentProps<typeof ChatComposer>> = {}) {
  return <ChatComposer input="" commands={[]} skills={[]} attachments={[]} busy={false} ready editing={false}
    onInputChange={() => undefined} onAttachmentsChange={() => undefined} onSubmit={() => undefined}
    onStop={() => undefined} onCancelEdit={() => undefined} onHeightChange={() => undefined}
    modelName="gpt-6.1-sol" modelOptions={GROUPED_MODELS} canSwitchModel onModelChange={vi.fn()} {...overrides} />;
}

describe("ChatComposer relative model prices", () => {
  it("orders prices numerically within each series and keeps ties and unknown prices stable", async () => {
    const user = userEvent.setup();
    const onModelChange = vi.fn();
    const modelIds = ["gpt-unknown-a", "deepseek-v4.1-flash", "gpt-ten", "gpt-two-b",
      "gpt-per-request", "gpt-free", "gpt-tiny", "gpt-two-a", "gpt-unknown-b"];
    const modelOptions = modelIds.map((value) => ({ value, label: value }));
    const modelPricing = pricingState({ catalog: pricingCatalog({ models: [
      priceFixture("gpt-ten", 10, 40), priceFixture("gpt-two-a", 2, 8), priceFixture("gpt-two-b", 2, 8),
      { ...priceFixture("gpt-per-request", 0, 0), billing: "per_request" },
      priceFixture("gpt-free", 0, 0), priceFixture("gpt-tiny", 0.00001, 0.00004),
    ] }) });
    render(modelComposer({ modelName: "gpt-ten", modelOptions, modelPricing, onModelChange }));
    await user.click(screen.getByRole("button", { name: "gpt-ten" }));
    const menu = screen.getByRole("menu", { name: "Switch model" });
    expect(within(menu).getAllByRole("group").map((group) => group.getAttribute("aria-label")))
      .toEqual(["GPT", "DeepSeek"]);
    expect(within(menu).getAllByRole("menuitemradio").map((item) => item.querySelector(".chat-model-option-name")?.textContent))
      .toEqual(["gpt-free", "gpt-tiny", "gpt-per-request", "gpt-two-b", "gpt-two-a", "gpt-ten", "gpt-unknown-a", "gpt-unknown-b"]);
    expect(screen.getByRole("menuitemradio", { name: "gpt-ten" }).getAttribute("aria-checked")).toBe("true");
    expect(modelOptions.map((option) => option.value)).toEqual(modelIds);
    await user.click(screen.getByRole("menuitemradio", { name: "gpt-two-a" }));
    expect(onModelChange).toHaveBeenCalledWith("gpt-two-a");
  });

  it("updates an open category when prices load or change without changing the selected model", async () => {
    const user = userEvent.setup();
    const onModelChange = vi.fn();
    const props = { modelName: "gpt-high", onModelChange,
      modelOptions: ["gpt-high", "gpt-low"].map((value) => ({ value, label: value })) };
    const { rerender } = render(modelComposer({ ...props, modelPricing: pricingState({ catalog: null, loading: true }) }));
    await user.click(screen.getByRole("button", { name: "gpt-high" }));
    const order = () => screen.getAllByRole("menuitemradio").map((item) => item.querySelector(".chat-model-option-name")?.textContent);
    expect(order()).toEqual(["gpt-high", "gpt-low"]);
    const stateFor = (highInput: number) => pricingState({ catalog: pricingCatalog({ models: [
      priceFixture("gpt-high", highInput, highInput * 4), priceFixture("gpt-low", 2, 8),
    ] }) });
    rerender(modelComposer({ ...props, modelPricing: stateFor(10) }));
    expect(order()).toEqual(["gpt-low", "gpt-high"]);
    rerender(modelComposer({ ...props, modelPricing: stateFor(1) }));
    expect(order()).toEqual(["gpt-high", "gpt-low"]);
    expect(screen.getByRole("menuitemradio", { name: "gpt-high" }).getAttribute("aria-checked")).toBe("true");
    expect(onModelChange).not.toHaveBeenCalled();
  });

  it("shows active and option prices without changing submitted model IDs", async () => {
    const user = userEvent.setup();
    const onModelChange = vi.fn();
    render(modelComposer({ modelPricing: pricingState(), onModelChange }));
    const trigger = screen.getByRole("button", { name: "gpt-6.1-sol" });
    expect(trigger.textContent).toContain("18×");
    expect(trigger.title).toContain("Input 10× · Output 20×");
    await user.click(trigger);
    expect(screen.queryByText(/deepseek-v4.1-flash peak = 1×/)).toBeNull();
    expect(trigger.title).toContain("deepseek-v4.1-flash peak = 1×");
    expect(screen.getByRole("menuitemradio", { name: "gpt-6.1-sol" }).textContent).toContain("18×");
    await user.click(screen.getByRole("menuitem", { name: "DeepSeek" }));
    const baseline = screen.getByRole("menuitemradio", { name: "deepseek-v4.1-flash" });
    expect(baseline.textContent).toContain("1×");
    await user.click(baseline);
    expect(onModelChange).toHaveBeenCalledWith("deepseek-v4.1-flash");
  });

  it("keeps models selectable when prices are unavailable", async () => {
    const user = userEvent.setup();
    render(modelComposer({ modelPricing: pricingState({ catalog: null, failed: true }) }));
    const trigger = screen.getByRole("button", { name: "gpt-6.1-sol" });
    expect(trigger.textContent).toContain("Price unavailable");
    await user.click(trigger);
    expect((screen.getByRole("menuitemradio", { name: "gpt-6.1-sol" }) as HTMLButtonElement).disabled).toBe(false);
  });
});

describe("ChatComposer model series", () => {
  it("opens the current series and folds every other series, including single-model series", async () => {
    const user = userEvent.setup();
    render(modelComposer());
    const trigger = screen.getByRole("button", { name: "gpt-6.1-sol" });
    await user.click(trigger);
    const menu = screen.getByRole("menu", { name: "Switch model" });
    const groups = within(menu).getAllByRole("group");
    expect(groups.map((group) => group.getAttribute("aria-label"))).toEqual(["MiniMax", "GPT", "DeepSeek", "Laya", "LongCat", "MiMo"]);
    expect(within(groups[1]).getAllByRole("menuitemradio").map((item) => item.textContent)).toEqual(["gpt-5.6-luna", "gpt-6-astra", "gpt-6.1-sol"]);
    expect(within(menu).getAllByRole("menuitemradio")).toHaveLength(3);
    for (const label of ["DeepSeek", "Laya", "LongCat", "MiMo"]) {
      const group = within(menu).getByRole("group", { name: label });
      expect(within(group).getByRole("menuitem", { name: label }).getAttribute("aria-expanded")).toBe("false");
      expect(group.querySelector(".chat-model-group-count")?.textContent).toBe("1");
      expect(within(group).queryByRole("menuitemradio")).toBeNull();
    }
    expect(within(menu).getByRole("menuitem", { name: "GPT" }).getAttribute("aria-expanded")).toBe("true");
    expect(within(menu).getByRole("menuitem", { name: "MiniMax" }).getAttribute("aria-expanded")).toBe("false");
    expect(within(menu).getByRole("menuitemradio", { name: "gpt-6.1-sol" }).getAttribute("aria-checked")).toBe("true");
    expect(within(menu).queryByRole("textbox")).toBeNull();
    expect(trigger.getAttribute("aria-expanded")).toBe("true");
  });

  it("switches between series, collapses them, and restores the current series when reopening", async () => {
    const user = userEvent.setup();
    render(modelComposer());
    const trigger = screen.getByRole("button", { name: "gpt-6.1-sol" });
    await user.click(trigger);
    const menu = screen.getByRole("menu", { name: "Switch model" });
    const minimax = within(menu).getByRole("menuitem", { name: "MiniMax" });
    await user.click(minimax);
    expect(within(menu).getAllByRole("menuitemradio").map((item) => item.textContent)).toEqual([
      "MiniMax-M3", "MiniMax-M3.1-Flash-Preview",
    ]);
    expect(within(menu).getByRole("menuitem", { name: "GPT" }).getAttribute("aria-expanded")).toBe("false");
    expect(screen.getByRole("menu")).toBe(menu);
    await user.click(minimax);
    expect(within(menu).queryAllByRole("menuitemradio")).toHaveLength(0);
    expect(minimax.getAttribute("aria-expanded")).toBe("false");
    minimax.focus();
    await user.keyboard("{Enter}");
    expect(minimax.getAttribute("aria-expanded")).toBe("true");
    await user.click(document.body);
    expect(screen.queryByRole("menu")).toBeNull();
    await user.click(trigger);
    expect(screen.getByRole("menuitemradio", { name: "gpt-6.1-sol" }).getAttribute("aria-checked")).toBe("true");
    expect(screen.getByRole("menuitem", { name: "MiniMax" }).getAttribute("aria-expanded")).toBe("false");
  });

  it("keeps routed and unknown models selectable and sends the original model ID", async () => {
    useStore.setState({ language: "cn" });
    const user = userEvent.setup();
    const onModelChange = vi.fn();
    render(modelComposer({
      onModelChange,
      modelOptions: [
        { value: "openai/GPT-6.1-sol", label: "Gateway GPT" },
        { value: "custom-research", label: "My research model" },
      ],
      modelName: "custom-research",
    }));
    await user.click(screen.getByRole("button", { name: "custom-research" }));
    const unknown = screen.getByRole("group", { name: "其他模型" });
    expect(within(unknown).getByRole("menuitemradio", { name: "My research model" }).getAttribute("aria-checked")).toBe("true");
    await user.click(screen.getByRole("menuitem", { name: "GPT" }));
    await user.click(within(screen.getByRole("group", { name: "GPT" })).getByRole("menuitemradio", { name: "Gateway GPT" }));
    expect(onModelChange).toHaveBeenCalledOnce();
    expect(onModelChange).toHaveBeenCalledWith("openai/GPT-6.1-sol");
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("keeps the model control disabled while saving or when switching is unavailable", async () => {
    const user = userEvent.setup();
    const { rerender } = render(modelComposer({ modelBusy: true }));
    const trigger = screen.getByRole("button", { name: "gpt-6.1-sol" }) as HTMLButtonElement;
    expect(trigger.disabled).toBe(true);
    await user.click(trigger);
    expect(screen.queryByRole("menu")).toBeNull();
    rerender(modelComposer({ canSwitchModel: false }));
    expect(trigger.disabled).toBe(true);
  });
});

describe("ChatComposer combined model and reasoning panel", () => {
  const reasoning = {
    reasoningSupported: true,
    reasoningEffort: "high",
    reasoningOptions: ["none", "low", "medium", "high", "xhigh", "max"],
    onReasoningEffortChange: vi.fn(),
  };

  it("keeps models selectable when reasoning is provider-controlled or unsupported", async () => {
    const user = userEvent.setup();
    const { rerender } = render(modelComposer({ ...reasoning, reasoningApplied: false }));
    const trigger = screen.getByRole("button", { name: "gpt-6.1-sol · Provider default" }) as HTMLButtonElement;
    expect(trigger.disabled).toBe(false);
    await user.click(trigger);
    const panel = screen.getByRole("dialog", { name: "Model and reasoning effort" });
    expect(within(panel).getByRole("menu", { name: "Switch model" })).toBeTruthy();
    expect(within(panel).getByText("Provider default")).toBeTruthy();
    expect(within(panel).queryByRole("slider")).toBeNull();
    rerender(modelComposer({ ...reasoning, reasoningSupported: false }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryByRole("button", { name: "Reasoning effort" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "gpt-6.1-sol" }));
    expect(screen.getByRole("menu", { name: "Switch model" })).toBeTruthy();
    expect(screen.queryByRole("slider")).toBeNull();
  });

  it("shows one entry and one panel with folded models and a slider, then restores focus on Escape", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(modelComposer({ ...reasoning, onReasoningEffortChange: onChange }));
    const trigger = screen.getByRole("button", { name: "gpt-6.1-sol · High" });
    expect(screen.queryByRole("button", { name: "gpt-6.1-sol" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Reasoning effort" })).toBeNull();
    await user.click(trigger);
    const panel = screen.getByRole("dialog", { name: "Model and reasoning effort" });
    expect(screen.getAllByRole("dialog")).toHaveLength(1);
    expect(within(panel).getByRole("slider").getAttribute("max")).toBe("5");
    expect(within(panel).getByRole("menuitem", { name: "GPT" }).getAttribute("aria-expanded")).toBe("true");
    expect(within(panel).getAllByRole("menuitemradio")).toHaveLength(3);
    expect(within(panel).queryByRole("textbox")).toBeNull();
    within(panel).getByRole("slider").focus();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.queryByRole("menu")).toBeNull();
    expect(document.activeElement).toBe(trigger);
    expect(onChange).not.toHaveBeenCalled();
  });

  it("allows reasoning for a fixed model and updates the combined label after saving", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    function FixedModel() {
      const [effort, setEffort] = useState("high");
      return modelComposer({ ...reasoning, canSwitchModel: false, reasoningEffort: effort,
        onReasoningEffortChange: (value) => { onChange(value); setEffort(value); } });
    }
    render(<FixedModel />);
    await user.click(screen.getByRole("button", { name: "gpt-6.1-sol · High" }));
    expect(screen.queryByRole("menu")).toBeNull();
    const slider = screen.getByRole("slider", { name: "Reasoning effort" });
    slider.focus();
    fireEvent.change(slider, { target: { value: "5" } });
    expect(onChange).not.toHaveBeenCalled();
    fireEvent.pointerUp(slider);
    await waitFor(() => expect(screen.getByRole("button", { name: "gpt-6.1-sol · Max" })).toBeTruthy());
    expect(onChange).toHaveBeenCalledOnce();
    expect(onChange).toHaveBeenCalledWith("max");
    expect(screen.getAllByRole("dialog")).toHaveLength(1);
    await user.click(document.body);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("locks reasoning during a response while allowing the next-turn model choice", async () => {
    const user = userEvent.setup();
    const { rerender } = render(modelComposer({ ...reasoning, busy: true }));
    await user.click(screen.getByRole("button", { name: "gpt-6.1-sol · High" }));
    expect((screen.getByRole("slider") as HTMLInputElement).disabled).toBe(true);
    expect(screen.getByText("Adjust after the response finishes")).toBeTruthy();
    expect((screen.getByRole("menuitemradio", { name: "gpt-6-astra" }) as HTMLButtonElement).disabled).toBe(false);
    for (const state of [{ modelBusy: true }, { reasoningBusy: true }]) {
      rerender(modelComposer({ ...reasoning, ...state }));
      expect((screen.getByRole("button", { name: "gpt-6.1-sol · High" }) as HTMLButtonElement).disabled).toBe(true);
      expect((screen.getByRole("slider") as HTMLInputElement).disabled).toBe(true);
      expect((screen.getByRole("menuitemradio", { name: "gpt-6-astra" }) as HTMLButtonElement).disabled).toBe(true);
    }
  });

  it("reopens with the new model's actual levels and never saves a strength when selecting a model", async () => {
    useStore.setState({ language: "cn" });
    const user = userEvent.setup();
    const onChange = vi.fn();
    const onModelChange = vi.fn();
    const { rerender } = render(modelComposer({ ...reasoning, onModelChange, onReasoningEffortChange: onChange }));
    await user.click(screen.getByRole("button", { name: "gpt-6.1-sol · 高" }));
    const levelLabels = () => Array.from(document.querySelectorAll(".chat-reasoning-limits span"), node => node.textContent);
    expect(levelLabels()).toEqual(["无", "轻", "中", "高", "极高", "Max"]);
    await user.click(screen.getByRole("menuitem", { name: "DeepSeek" }));
    await user.click(screen.getByRole("menuitemradio", { name: "deepseek-v4.1-flash" }));
    expect(onModelChange).toHaveBeenCalledWith("deepseek-v4.1-flash");
    expect(onChange).not.toHaveBeenCalled();
    expect(screen.queryByRole("dialog")).toBeNull();
    rerender(modelComposer({ ...reasoning, modelName: "deepseek-v4.1-flash", reasoningOptions: ["low", "medium", "high"],
      reasoningEffort: "medium", onReasoningEffortChange: onChange }));
    await user.click(screen.getByRole("button", { name: "deepseek-v4.1-flash · 中" }));
    expect(levelLabels()).toEqual(["轻", "中", "高"]);
    expect(screen.getByRole("slider").getAttribute("max")).toBe("2");
    expect(screen.getByRole("slider").getAttribute("aria-valuetext")).toBe("中");
    expect(screen.getByRole("menuitem", { name: "DeepSeek" }).getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByRole("menuitemradio", { name: "deepseek-v4.1-flash" }).getAttribute("aria-checked")).toBe("true");
  });
});

function ComposerHarness({
  showAiNotice = false,
  commands = [],
  skills = SKILLS,
  busy = false,
  onSubmit = () => undefined,
  onStop = () => undefined,
}: {
  showAiNotice?: boolean;
  commands?: DesktopCommandSpec[];
  skills?: SkillMeta[];
  busy?: boolean;
  onSubmit?: () => void;
  onStop?: () => void;
}) {
  const [input, setInput] = useState("");
  const [attachments, setAttachments] = useState<ChatAttachment[]>([]);
  return (
    <ChatComposer
      showAiNotice={showAiNotice}
      input={input}
      commands={commands}
      skills={skills}
      attachments={attachments}
      busy={busy}
      ready
      editing={false}
      onInputChange={setInput}
      onAttachmentsChange={setAttachments}
      onSubmit={onSubmit}
      onStop={onStop}
      onCancelEdit={() => undefined}
      onHeightChange={() => undefined}
    />
  );
}

function RerenderComposerHarness() {
  const [renderCount, setRenderCount] = useState(0);
  return (
    <>
      <button type="button" onClick={() => setRenderCount((count) => count + 1)}>
        Rerender {renderCount}
      </button>
      <ComposerHarness />
    </>
  );
}

describe("ChatComposer picker keyboard operation", () => {
  it("loads recent picker entries only once across unrelated renders", async () => {
    localStorage.setItem("somniq-chat-recent-skills", JSON.stringify(["paper-plan"]));
    localStorage.setItem("somniq-chat-recent-files", JSON.stringify(["src/chat/Chat.tsx"]));
    const getItem = vi.spyOn(Storage.prototype, "getItem");
    const user = userEvent.setup();
    render(<RerenderComposerHarness />);

    expect(getItem).toHaveBeenCalledTimes(2);
    await user.click(screen.getByRole("button", { name: /Rerender/ }));
    expect(getItem).toHaveBeenCalledTimes(2);
  });

  it("allows a second chat to submit while another chat is running", async () => {
    const user = userEvent.setup();
    const onSubmit = vi.fn();
    render(<ComposerHarness onSubmit={onSubmit} />);
    const textbox = screen.getByRole("textbox") as HTMLTextAreaElement;

    await user.type(textbox, "draft for later");

    expect(textbox.disabled).toBe(false);
    expect(textbox.value).toBe("draft for later");
    const sendButton = screen.getByRole("button", { name: "Send message" }) as HTMLButtonElement;
    expect(sendButton.disabled).toBe(false);
    await user.keyboard("{Enter}");
    expect(onSubmit).toHaveBeenCalledOnce();
  });

  it("allows drafting while the current response finishes and hands Enter to the queue", async () => {
    const user = userEvent.setup();
    const onSubmit = vi.fn();
    const onStop = vi.fn();
    const { rerender } = render(
      <ComposerHarness busy onSubmit={onSubmit} onStop={onStop} />,
    );
    const textbox = screen.getByRole("textbox") as HTMLTextAreaElement;

    expect(textbox.disabled).toBe(false);
    expect(textbox.getAttribute("aria-busy")).toBe("true");
    await user.type(textbox, "question for the next turn");
    await user.keyboard("{Enter}");

    // Enter while answering queues the draft (the parent clears it); Stop stays.
    expect(onSubmit).toHaveBeenCalledOnce();
    onSubmit.mockClear();
    const stopButton = screen.getByRole("button", { name: "Stop response" });
    await user.click(stopButton);
    expect(onStop).toHaveBeenCalledOnce();

    rerender(<ComposerHarness busy={false} onSubmit={onSubmit} onStop={onStop} />);
    expect(textbox.value).toBe("question for the next turn");
    // Stop leaves with the turn, so focus returns to the box before Enter.
    await user.click(textbox);
    await user.keyboard("{Enter}");
    expect(onSubmit).toHaveBeenCalledOnce();
  });

  it("selects a fuzzy-matched slash skill with Enter", async () => {
    const user = userEvent.setup();
    render(<ComposerHarness />);
    const textbox = screen.getByRole("textbox");

    await user.type(textbox, "/ppln");
    await user.keyboard("{Enter}");

    expect((textbox as HTMLTextAreaElement).value).toBe("/paper-plan ");
  });

  it("surfaces literature skills for /lit", async () => {
    const user = userEvent.setup();
    render(
      <ComposerHarness
        skills={[
          { name: "utility-cleanup", description: "General maintenance helpers", path: "utility-cleanup/SKILL.md" },
          { name: "research-lit", description: "Search and analyze research papers", path: "research-lit/SKILL.md" },
          { name: "comm-lit-review", description: "Communications-domain literature review", path: "comm-lit-review/SKILL.md" },
        ]}
      />,
    );
    const textbox = screen.getByRole("textbox");

    await user.type(textbox, "/lit");

    const picker = screen.getByRole("listbox");
    const names = within(picker).getAllByText(/^\/.+/).map((item) => item.textContent);
    expect(names.slice(0, 2)).toEqual(["/comm-lit-review", "/research-lit"]);
    expect(within(picker).getByText("/research-lit")).toBeTruthy();
  });

  it("submits an exact built-in slash command with Enter", async () => {
    const user = userEvent.setup();
    const onSubmit = vi.fn();
    render(
      <ComposerHarness
        onSubmit={onSubmit}
        commands={[
          {
            name: "model",
            description: "Show or switch model",
          },
        ]}
      />,
    );
    const textbox = screen.getByRole("textbox");

    await user.type(textbox, "/model");
    await user.keyboard("{Enter}");

    expect(onSubmit).toHaveBeenCalledOnce();
    expect((textbox as HTMLTextAreaElement).value).toBe("/model");
  });

  it("submits an unmatched slash command instead of trapping Enter in the picker", async () => {
    const user = userEvent.setup();
    const onSubmit = vi.fn();
    render(<ComposerHarness onSubmit={onSubmit} commands={[]} skills={[]} />);
    const textbox = screen.getByRole("textbox");

    await user.type(textbox, "/some-custom-command");
    await user.keyboard("{Enter}");

    expect(onSubmit).toHaveBeenCalledOnce();
  });

  it("groups desktop commands separately from skills", async () => {
    const user = userEvent.setup();
    render(
      <ComposerHarness
        commands={[
          {
            name: "help",
            description: "Show commands",
          },
        ]}
        skills={[{ name: "paper-plan", description: "Plan a paper", path: "paper-plan/SKILL.md" }]}
      />,
    );
    const textbox = screen.getByRole("textbox");

    await user.type(textbox, "/");

    const picker = screen.getByRole("listbox");
    expect(within(picker).getByText("Slash menu")).toBeTruthy();
    expect(within(picker).getByText("System commands")).toBeTruthy();
    expect(within(picker).getByText("All skills")).toBeTruthy();
  });

  it("scrolls the active picker item into view when arrowing", async () => {
    const user = userEvent.setup();
    const scrollIntoView = vi.fn();
    Object.defineProperty(HTMLElement.prototype, "scrollIntoView", {
      configurable: true,
      value: scrollIntoView,
    });
    render(
      <ComposerHarness
        commands={[
          { name: "help", description: "Show commands" },
          { name: "model", description: "Switch model" },
        ]}
        skills={[{ name: "paper-plan", description: "Plan a paper", path: "paper-plan/SKILL.md" }]}
      />,
    );
    const textbox = screen.getByRole("textbox");

    await user.type(textbox, "/");
    scrollIntoView.mockClear();
    await user.keyboard("{ArrowDown}");

    expect(scrollIntoView).toHaveBeenCalled();
  });

  it("attaches a recent @ file with Enter instead of inserting its body", async () => {
    localStorage.setItem("somniq-chat-recent-files", JSON.stringify(["src/chat/Chat.tsx"]));
    const user = userEvent.setup();
    render(<ComposerHarness />);
    const textbox = screen.getByRole("textbox");

    await user.type(textbox, "@Chat");
    await user.keyboard("{Enter}");

    expect((textbox as HTMLTextAreaElement).value).toBe("");
    expect(screen.getByText("Chat.tsx")).toBeTruthy();
  });

  it("attaches an uploaded image with a preview", async () => {
    const user = userEvent.setup();
    render(<ComposerHarness />);

    const fileInput = screen.getByTestId("chat-file-input") as HTMLInputElement;
    const clickInput = vi.spyOn(fileInput, "click");
    await user.click(screen.getByRole("button", { name: "Attach files" }));
    expect(clickInput).toHaveBeenCalledOnce();

    const file = new File(["fake-png"], "shot.png", { type: "image/png" });
    await user.upload(fileInput, file);

    expect(await screen.findByText("shot.png")).toBeTruthy();
    const preview = await screen.findByRole("img", { name: "shot.png" });
    expect((preview as HTMLImageElement).src).toMatch(/^data:image\/png;base64,/);
    expect(screen.getByRole("button", { name: "Remove shot.png" })).toBeTruthy();
  });
});


describe("attachment image opening", () => {
  it("lets a pasted image open in-app before the message is sent", async () => {
    const user = userEvent.setup();
    render(<ComposerHarness />);
    await user.upload(screen.getByTestId("chat-file-input"), new File(["fake-png"], "pasted.png", { type: "image/png" }));
    const preview = await screen.findByRole("img", { name: "pasted.png" });
    await user.click(preview);
    expect(screen.getByRole("dialog", { name: "pasted.png" })).toBeTruthy();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByRole("img", { name: "pasted.png" })).toBeTruthy();
  });
});
