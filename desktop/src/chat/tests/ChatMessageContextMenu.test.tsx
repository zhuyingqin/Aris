// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ChatTurn } from "../../types";
import { useStore } from "../../store";

vi.mock("../../api/tauri", () => ({
  isTauri: () => false,
  fileOpen: vi.fn(() => Promise.resolve()),
  fileReveal: vi.fn(() => Promise.resolve()),
  chatChangeRevert: vi.fn(() => Promise.resolve()),
}));

import ChatMessage from "../ChatMessage";

const assistantTurn: ChatTurn = {
  id: "turn-a1",
  role: "assistant",
  blocks: [{ kind: "text", text: "See `notes/report.md` for details." }],
};

describe("ChatMessage context menu", () => {
  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
  });

  it("opens message actions on right-click and quotes into composer", async () => {
    useStore.setState({ language: "en" });
    const onRetry = vi.fn();
    const onQuote = vi.fn();
    const writeText = vi.fn(() => Promise.resolve());
    Object.assign(navigator, { clipboard: { writeText } });

    render(
      <ChatMessage
        turn={assistantTurn}
        canRetry
        onEdit={vi.fn()}
        onRetry={onRetry}
        onContinue={vi.fn()}
        onQuote={onQuote}
      />,
    );

    const article = document.querySelector("article.chat-turn") as HTMLElement;
    fireEvent.contextMenu(article, { clientX: 80, clientY: 90 });

    const menu = await screen.findByRole("menu", { name: "Message options" });
    expect(within(menu).getByRole("menuitem", { name: "Copy message" })).toBeTruthy();
    expect(within(menu).getByRole("menuitem", { name: "Quote reply" })).toBeTruthy();
    expect(within(menu).getByRole("menuitem", { name: "Retry" })).toBeTruthy();

    fireEvent.click(within(menu).getByRole("menuitem", { name: "Quote reply" }));
    expect(onQuote).toHaveBeenCalledWith("See `notes/report.md` for details.");
    expect(screen.queryByRole("menu")).toBeNull();

    fireEvent.contextMenu(article, { clientX: 80, clientY: 90 });
    fireEvent.click(screen.getByRole("menuitem", { name: "Retry" }));
    expect(onRetry).toHaveBeenCalledWith(assistantTurn);
  });

  it("defers right-click on file paths inside a message to the parent FilePathMenu handler", () => {
    useStore.setState({ language: "en" });
    const parentContextMenu = vi.fn();

    render(
      <div onContextMenu={parentContextMenu}>
        <ChatMessage
          turn={assistantTurn}
          canRetry
          onEdit={vi.fn()}
          onRetry={vi.fn()}
          onContinue={vi.fn()}
          onQuote={vi.fn()}
        />
      </div>,
    );

    fireEvent.contextMenu(screen.getByText("notes/report.md"), { clientX: 40, clientY: 50 });
    expect(screen.queryByRole("menu", { name: "Message options" })).toBeNull();
    expect(parentContextMenu).toHaveBeenCalledOnce();
  });
});
