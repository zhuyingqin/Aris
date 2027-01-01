// @vitest-environment jsdom

import { act, cleanup, fireEvent, render, renderHook, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import * as api from "../../api/tauri";
import { formatElapsed, indicatorCopy } from "../../computerControl/indicatorCopy";
import {
  ComputerAccessCard,
  ComputerUseBanner,
  ComputerUsePill,
  useComputerUse,
  type ComputerAccessRequest,
} from "../ComputerUseControls";

vi.mock("../../api/tauri", () => ({
  isTauri: vi.fn(() => false),
  chatComputerUseGet: vi.fn(),
  chatComputerUseSet: vi.fn(),
  computerControlStatus: vi.fn(),
  computerControlStop: vi.fn(),
  computerAccessPending: vi.fn(),
  computerAccessRespond: vi.fn(),
}));

afterEach(() => {
  cleanup();
  vi.mocked(api.isTauri).mockReturnValue(false);
});

describe("computer-control indicator copy", () => {
  it("formats elapsed time as m:ss and h:mm:ss", () => {
    expect(formatElapsed(0)).toBe("0:00");
    expect(formatElapsed(65_400)).toBe("1:05");
    expect(formatElapsed(3_726_000)).toBe("1:02:06");
    expect(formatElapsed(-5)).toBe("0:00");
  });

  it("names the window being read in every UI language", () => {
    expect(indicatorCopy("cn", 1, "draft.txt - 记事本").title).toBe("SomniQ 正在查看「draft.txt - 记事本」");
    expect(indicatorCopy("en", 1, "Notes").title).toBe("SomniQ is viewing “Notes”");
    expect(indicatorCopy("es", 1, "Notas").title).toBe("SomniQ está viendo «Notas»");
    expect(indicatorCopy("cn", 1).title).toBe("SomniQ 电脑操作模式运行中");
    expect(indicatorCopy("cn", 2).title).toContain("2 个对话");
    expect(indicatorCopy("es", 1).stop).toBe("Detener");
    // An unknown code from the backend falls back to Chinese, the app default.
    expect(indicatorCopy("xx", 1).stop).toBe("停止");
  });
});

describe("ComputerUsePill", () => {
  it("toggles and reports its state", () => {
    const onChange = vi.fn();
    const { rerender } = render(<ComputerUsePill language="cn" enabled={false} disabled={false} onChange={onChange} />);
    const pill = screen.getByRole("button", { name: /电脑操作/ });
    expect(pill.getAttribute("aria-pressed")).toBe("false");
    fireEvent.click(pill);
    expect(onChange).toHaveBeenCalledWith(true);

    rerender(<ComputerUsePill language="cn" enabled disabled={false} onChange={onChange} />);
    expect(screen.getByRole("button", { name: /电脑操作/ }).getAttribute("aria-pressed")).toBe("true");
    fireEvent.click(screen.getByRole("button", { name: /电脑操作/ }));
    expect(onChange).toHaveBeenLastCalledWith(false);
  });

  it("explains what the mode disables in its tooltip while on", () => {
    render(<ComputerUsePill language="cn" enabled disabled={false} onChange={vi.fn()} />);
    const title = screen.getByRole("button", { name: /电脑操作/ }).getAttribute("title") ?? "";
    expect(title).toContain("电脑操作模式已开启");
    expect(title).toContain("账号与授权");
    expect(title).toContain("自主浏览");
    expect(title).toContain("Shell、代码执行、MCP、插件和项目 hooks 已停用");
  });

  it("cannot be switched while disabled (a turn is running)", () => {
    const onChange = vi.fn();
    render(<ComputerUsePill language="en" enabled={false} disabled onChange={onChange} />);
    const pill = screen.getByRole("button", { name: /Computer use/ });
    expect((pill as HTMLButtonElement).disabled).toBe(true);
  });
});

describe("ComputerUseBanner", () => {
  it("names the window being read and stops the turn", () => {
    const onStop = vi.fn();
    render(
      <ComputerUseBanner
        language="cn"
        controlSinceMs={Date.now() - 5_000}
        observingTitle="draft.txt - 记事本"
        onStop={onStop}
      />,
    );
    expect(screen.getByText(/SomniQ 正在查看「draft.txt - 记事本」/)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "停止" }));
    expect(onStop).toHaveBeenCalledTimes(1);
  });
});

describe("ComputerAccessCard", () => {
  const request: ComputerAccessRequest = {
    sessionId: "s1",
    toolUseId: "toolu_1",
    reason: "确认草稿里的标题",
    model: "deepseek-v4 · https://gateway.example",
    hiddenByPolicy: 9,
    windows: [
      { hwnd: 11, pid: 1, exe: "notepad.exe", title: "draft.txt - 记事本", tier: "requires_grant", tierReason: "", minimized: false },
      { hwnd: 22, pid: 2, exe: "msedge.exe", title: "论文页面", tier: "read_only", tierReason: "", minimized: true },
    ],
  };

  it("authorizes a website turn separately from a window or PDF", () => {
    const respond = vi.fn();
    const website = {origin:"https://journal.example",name:"Journal",project:"Project",preview:{browse:true as const}};
    render(<ComputerAccessCard language="cn" request={{...request, intent:"website", website}} onRespond={respond} />);
    expect(screen.getByText(/60 步或 10 分钟/)).toBeTruthy();
    expect(screen.queryByRole("radio")).toBeNull();
    fireEvent.click(screen.getByText("允许本轮浏览"));
    expect(respond).toHaveBeenCalledWith(request.toolUseId,1);
  });
  it("shows exactly the local site preview, not a desktop window selector", () => {
    const respond = vi.fn();
    const website = {origin:"https://journal.example", name:"My journal",project:"Research"};
    const card = {...request, toolUseId:"site-one",intent:"website" as const, windows:[],website:{...website,preview:{rows:[{number:"A-1",title:"Paper",status:"Under Review",updated:""}]}}};
    const {rerender} = render(<ComputerAccessCard language="cn" request={card} onRespond={respond} />);
    expect(screen.getByText(website.origin)).toBeTruthy();
    expect(screen.getByText("Under Review")).toBeTruthy();
    expect(screen.getByText(/gateway.example/)).toBeTruthy();
    expect(screen.queryByRole("radio")).toBeNull();
    fireEvent.click(screen.getByText("仅发送这次预览"));
    expect(respond).toHaveBeenCalledWith("site-one",1);
    rerender(<ComputerAccessCard language="cn" request={{...card, toolUseId:"site-two",website:{...website,preview:{title:"Paper"}}}} onRespond={respond} />);
    expect(screen.getByText("确认并导入一次")).toBeTruthy();
    expect(screen.queryByText("Under Review")).toBeNull();
    fireEvent.click(screen.getByText("拒绝"));
    expect(respond).toHaveBeenLastCalledWith("site-two",null);
  });

  it("shows the reason, the disclosure and every offered window", () => {
    render(<ComputerAccessCard language="cn" request={request} onRespond={vi.fn()} />);
    expect(screen.getByText("确认草稿里的标题")).toBeTruthy();
    expect(screen.getByText(/会发送给 deepseek-v4 · https:\/\/gateway.example/)).toBeTruthy();
    // Every place screen content goes, and where it does not.
    expect(screen.getByText(/同一服务的摘要模型/)).toBeTruthy();
    expect(screen.getByText(/不会交给审查模型或插件页面，也不会写入项目记忆/)).toBeTruthy();
    expect(screen.getByText("draft.txt - 记事本")).toBeTruthy();
    expect(screen.getByText("已最小化")).toBeTruthy();
    expect(screen.getByText(/另有 9 个窗口不能被查看/)).toBeTruthy();
  });

  it("keeps browser windows view-only when the request asks for control", () => {
    const controlRequest = { ...request, intent: "control" as const, toolUseId: "toolu_control" };
    render(<ComputerAccessCard language="cn" request={controlRequest} onRespond={vi.fn()} />);
    expect(screen.getByRole("button", { name: "允许操作所选窗口" })).toBeTruthy();
    const browser = screen.getByLabelText(/论文页面/);
    expect((browser as HTMLInputElement).disabled).toBe(true);
    const notepad = screen.getByLabelText(/draft.txt - 记事本/);
    expect((notepad as HTMLInputElement).disabled).toBe(false);
  });

  it("allows only after a window is picked, and can refuse", () => {
    const onRespond = vi.fn();
    render(<ComputerAccessCard language="cn" request={request} onRespond={onRespond} />);
    const allow = screen.getByRole("button", { name: "允许查看所选窗口" }) as HTMLButtonElement;
    expect(allow.disabled).toBe(true);
    fireEvent.click(screen.getByLabelText(/draft.txt - 记事本/));
    expect(allow.disabled).toBe(false);
    fireEvent.click(allow);
    expect(onRespond).toHaveBeenCalledWith("toolu_1", 11);

    fireEvent.click(screen.getByRole("button", { name: "拒绝" }));
    expect(onRespond).toHaveBeenLastCalledWith("toolu_1", null);
  });
});

describe("useComputerUse", () => {
  it("answers a card with its own session id", async () => {
    vi.mocked(api.isTauri).mockReturnValue(true);
    vi.mocked(api.chatComputerUseGet).mockResolvedValue(true);
    vi.mocked(api.computerControlStatus).mockResolvedValue({
      active: true, sessionIds: ["s1"], sinceMs: null, observing: null, language: "cn",
    });
    // Tool use ids are model-generated and can repeat across sessions.
    vi.mocked(api.computerAccessPending).mockResolvedValue([
      { sessionId: "s1", toolUseId: "call_0", reason: "s1", model: "m", windows: [] },
    ]);
    vi.mocked(api.computerAccessRespond).mockResolvedValue(undefined);
    const { result } = renderHook(() => useComputerUse("s1", vi.fn()));
    await waitFor(() => expect(result.current.pendingAccess?.reason).toBe("s1"));
    await act(() => result.current.respondAccess("call_0", 11));
    expect(api.computerAccessRespond).toHaveBeenCalledWith("s1", "call_0", 11);
    expect(result.current.pendingAccess).toBeNull();
  });
});
