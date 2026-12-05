// @vitest-environment jsdom

import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { TeamSnapshot } from "../api/team";
import PluginEventsBar from "../chat/PluginEventsBar";
import TeamPage, { presetModel } from "./TeamPage";

const mocks = vi.hoisted(() => ({
  teamSnapshot: vi.fn(),
  teamRoleSet: vi.fn(),
  chatModelOptions: vi.fn(),
}));

vi.mock("../api/team", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../api/team")>()),
  teamSnapshot: mocks.teamSnapshot,
  teamRoleSet: mocks.teamRoleSet,
}));
vi.mock("../api/tauri", () => ({
  chatModelOptions: mocks.chatModelOptions,
  onWorkTaskChanged: vi.fn(() => Promise.resolve(() => undefined)),
}));
vi.mock("../api/transport", () => ({
  hasNativeBackend: () => true,
  listen: vi.fn(() => Promise.resolve(() => undefined)),
}));

const OPTIONS = [
  { value: "claude-opus-5-5", label: "Claude Opus 5.5", description: null },
  { value: "gpt-5.5-codex", label: "GPT-5.5 Codex", description: null },
  { value: "gemini-3-pro", label: "Gemini 3 Pro", description: null },
];

const snapshot = (roles: TeamSnapshot["roles"], waits: TeamSnapshot["ledger"]["waits"] = []): TeamSnapshot => ({
  enabled: true,
  roles,
  ledger: { project: "/p", waits, reports: [], counts: { waiting: waits.length, new_evidence: 0, blocked: 0, closed: 0 } },
});

beforeEach(() => {
  mocks.chatModelOptions.mockResolvedValue({ provider: "gateway", current: "claude-opus-5-5", options: OPTIONS });
  mocks.teamRoleSet.mockImplementation(async (role: string, binding: { model: string; scope?: string | null } | null) =>
    snapshot(binding ? [{ role, model: binding.model, scope: binding.scope ?? undefined }] : []));
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("TeamPage", () => {
  it("lets the user bind a role's model and open its conversation", async () => {
    const user = userEvent.setup();
    const onOpenSession = vi.fn();
    mocks.teamSnapshot.mockResolvedValue(snapshot(
      [{ role: "engineer", model: "gpt-5.5-codex", scope: "code/", session: "team-engineer-1", busyTask: "t1", busyWait: "baseline-1" }],
      [{
        id: "baseline-1", active: true, title: "Reproduce baseline", worker_role: "engineer", wait_for: "RESULT.md",
        deliverables: ["outputs/RESULT.md"], new_reports: [], changed_files: [], state: "waiting",
        last_report: { id: "baseline-1", outcome: "reply", message: "finished in worktree" },
      }],
    ));
    render(<TeamPage language="en" onOpenSession={onOpenSession} />);
    expect(await screen.findByText("Engineer")).toBeTruthy();
    expect(screen.getByText("Working · baseline-1")).toBeTruthy();
    expect(screen.getByText("Reproduce baseline")).toBeTruthy();
    expect(screen.getByText("finished in worktree")).toBeTruthy();
    expect((screen.getByRole("button", { name: "Remove" }) as HTMLButtonElement).disabled).toBe(true);

    await waitFor(() => expect(screen.getAllByRole("option").length).toBe(3));
    mocks.teamRoleSet.mockResolvedValueOnce(snapshot([{ role: "engineer", model: "gemini-3-pro", scope: "code/", session: "team-engineer-1" }]));
    await user.selectOptions(screen.getByRole("combobox"), "gemini-3-pro");
    expect(mocks.teamRoleSet).toHaveBeenCalledWith("engineer", { model: "gemini-3-pro", scope: "code/" });

    await user.click(await screen.findByRole("button", { name: "Open conversation" }));
    expect(onOpenSession).toHaveBeenCalledWith(expect.objectContaining({ role: "engineer", session: "team-engineer-1" }));
  });

  it("offers the preset on an empty team with different models per role", async () => {
    const user = userEvent.setup();
    mocks.teamSnapshot.mockResolvedValue(snapshot([]));
    render(<TeamPage language="en" onOpenSession={vi.fn()} />);
    await user.click(await screen.findByRole("button", { name: /recommended preset/ }));
    expect(mocks.teamRoleSet).toHaveBeenCalledWith("engineer", expect.objectContaining({ model: "gpt-5.5-codex" }));
    expect(mocks.teamRoleSet).toHaveBeenCalledWith("writer", expect.objectContaining({ model: "gemini-3-pro" }));
  });

  it("refuses role names that are not short lowercase names, and main", async () => {
    const user = userEvent.setup();
    mocks.teamSnapshot.mockResolvedValue(snapshot([]));
    render(<TeamPage language="en" onOpenSession={vi.fn()} />);
    const input = await screen.findByLabelText("New role name");
    const add = screen.getByRole("button", { name: "Add role" });
    await user.type(input, "main");
    expect((add as HTMLButtonElement).disabled).toBe(true);
    await user.clear(input);
    await user.type(input, "figure");
    await waitFor(() => expect((add as HTMLButtonElement).disabled).toBe(false));
    await user.click(add);
    expect(mocks.teamRoleSet).toHaveBeenCalledWith("figure", { model: "claude-opus-5-5", scope: null });
  });

  it("presetModel skips taken models and falls back", () => {
    expect(presetModel(OPTIONS, [/gpt/i], new Set(), "x")).toBe("gpt-5.5-codex");
    expect(presetModel(OPTIONS, [/gpt/i], new Set(["gpt-5.5-codex"]), "x")).toBe("claude-opus-5-5");
    expect(presetModel([], [/gpt/i], new Set(), "x")).toBe("x");
  });
});

describe("PluginEventsBar with official updates", () => {
  it("names the official plugin instead of its id", () => {
    render(
      <PluginEventsBar
        events={[{ id: "e1", at: 0, plugin: "team", source: "official", title: "engineer · baseline-1: reply", text: "Finished in worktree" }]}
        language="en"
        busy={false}
        onDismiss={vi.fn()}
        onSend={vi.fn()}
      />,
    );
    expect(screen.getByText("Research team")).toBeTruthy();
  });
});
