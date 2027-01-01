// @vitest-environment jsdom
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { useStore } from "../store";
import AppDialogHost from "./AppDialogHost";
import { alertDialog, confirmDialog, promptDialog } from "./appDialog";

const originalState = useStore.getState();

beforeEach(() => {
  useStore.setState({ ...originalState, language: "cn" });
});

afterEach(() => {
  cleanup();
  useStore.setState(originalState, true);
});

describe("AppDialogHost", () => {
  it("handles confirmDialog accept, cancel, escape, and danger tone", async () => {
    const user = userEvent.setup();
    render(<AppDialogHost />);

    let result: Promise<boolean>;
    act(() => {
      result = confirmDialog({ message: "确定删除这个项目吗？", tone: "danger" });
    });

    const dialog = await screen.findByRole("dialog");
    expect(dialog.getAttribute("aria-modal")).toBe("true");
    expect(dialog.classList.contains("is-danger")).toBe(true);
    expect(screen.getByText("确定删除这个项目吗？")).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "确定" }));
    expect(await result!).toBe(true);
    expect(screen.queryByRole("dialog")).toBeNull();

    act(() => {
      result = confirmDialog("继续操作？");
    });
    await screen.findByRole("dialog");
    await user.keyboard("{Escape}");
    expect(await result!).toBe(false);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("handles promptDialog default value, Enter submit, and cancel", async () => {
    const user = userEvent.setup();
    render(<AppDialogHost />);

    let result: Promise<string | null>;
    act(() => {
      result = promptDialog("请输入新名称", "旧名称");
    });

    const input = await screen.findByRole("textbox");
    expect((input as HTMLInputElement).value).toBe("旧名称");
    await user.clear(input);
    await user.type(input, "新名称{Enter}");
    expect(await result!).toBe("新名称");
    expect(screen.queryByRole("dialog")).toBeNull();

    act(() => {
      result = promptDialog("输入链接");
    });
    await screen.findByRole("dialog");
    await user.click(screen.getByRole("button", { name: "取消" }));
    expect(await result!).toBeNull();
  });

  it("handles alertDialog and queues sequential dialogs", async () => {
    const user = userEvent.setup();
    render(<AppDialogHost />);

    let first: Promise<void>;
    let second: Promise<boolean>;
    act(() => {
      first = alertDialog("样式文件无效");
      second = confirmDialog("重试？");
    });

    expect(await screen.findByText("样式文件无效")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "知道了" }));
    await first!;

    await waitFor(() => expect(screen.getByText("重试？")).toBeTruthy());
    await user.click(screen.getByRole("button", { name: "确定" }));
    expect(await second!).toBe(true);
  });
});
