// @vitest-environment jsdom
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import SomniImageSettings from "./SomniImageSettings";

const api = vi.hoisted(() => ({ isTauri: vi.fn(), somniImageSettings: vi.fn(), somniImageSettingsSet: vi.fn() }));
vi.mock("../api/tauri", () => api);
const initial = { enabled: true, model: "gpt-image-2", models: ["gpt-image-2", "gpt-image-2.5-flare"], available: true, size: "1024x1024", quality: "auto" };
beforeEach(() => {
  vi.resetAllMocks();
  api.isTauri.mockReturnValue(true);
  api.somniImageSettings.mockResolvedValue(initial);
  api.somniImageSettingsSet.mockImplementation(async (enabled, model, size, quality) => ({ ...initial, enabled, model, available: enabled, size: size ?? initial.size, quality: quality ?? initial.quality }));
});
afterEach(cleanup);

describe("SomniImageSettings", () => {
  it("shows drawing models and the agent prompt workflow without credential fields", async () => {
    render(<SomniImageSettings language="en" models={["gpt-6.1-sol", ...initial.models]} />);
    const select = await screen.findByRole("combobox", { name: "Drawing model" });
    expect((select as HTMLSelectElement).value).toBe("gpt-image-2");
    expect(screen.queryByRole("option", { name: "gpt-6.1-sol" })).toBeNull();
    expect(screen.getByText(/chat model turns your request into a complete prompt/i)).toBeTruthy();
    expect(screen.queryByLabelText(/api key/i)).toBeNull();
  });

  it("persists drawing model choice and disables generation independently", async () => {
    const user = userEvent.setup();
    render(<SomniImageSettings language="en" models={initial.models} />);
    await user.selectOptions(await screen.findByRole("combobox", { name: "Drawing model" }), "gpt-image-2.5-flare");
    // A model change keeps the saved resolution (null = unchanged).
    await waitFor(() => expect(api.somniImageSettingsSet).toHaveBeenCalledWith(true, "gpt-image-2.5-flare", null, null));
    await user.click(screen.getByRole("switch"));
    await waitFor(() => expect(api.somniImageSettingsSet).toHaveBeenLastCalledWith(false, "gpt-image-2.5-flare", null, null));
  });

  it("keeps the saved model when persistence fails", async () => {
    api.somniImageSettingsSet.mockRejectedValue(new Error("Quota service unavailable"));
    render(<SomniImageSettings language="en" models={initial.models} />);
    await userEvent.selectOptions(await screen.findByRole("combobox", { name: "Drawing model" }), "gpt-image-2.5-flare");
    expect(await screen.findByRole("alert")).toBeTruthy();
    expect((screen.getByRole("combobox", { name: "Drawing model" }) as HTMLSelectElement).value).toBe("gpt-image-2");
  });

  it("reloads drawing availability after the gateway models are synced", async () => {
    api.somniImageSettings.mockResolvedValueOnce({ enabled: true, model: null, models: [], available: false });
    const { rerender } = render(<SomniImageSettings language="en" models={[]} />);
    expect(await screen.findByText(/Sign in and sync models above/)).toBeTruthy();
    rerender(<SomniImageSettings language="en" models={initial.models} />);
    await screen.findByRole("combobox", { name: "Drawing model" });
    expect(api.somniImageSettings).toHaveBeenCalledTimes(2);
  });

  it("saves a default resolution and offers only 1K sizes to older models", async () => {
    const user = userEvent.setup();
    render(<SomniImageSettings language="en" models={initial.models} />);
    const size = await screen.findByRole("combobox", { name: "Default resolution" }) as HTMLSelectElement;
    expect(size.value).toBe("1024x1024");
    expect(screen.getByRole("option", { name: "4K · 16:9 · 3840×2160" })).toBeTruthy();
    await user.selectOptions(size, "3840x2160");
    await waitFor(() => expect(api.somniImageSettingsSet).toHaveBeenLastCalledWith(true, "gpt-image-2", "3840x2160", null));
    await waitFor(() => expect((screen.getByRole("combobox", { name: "Default resolution" }) as HTMLSelectElement).value).toBe("3840x2160"));
    cleanup();
    api.somniImageSettings.mockResolvedValue({ ...initial, model: "gpt-image-1", models: ["gpt-image-1"] });
    render(<SomniImageSettings language="en" models={["gpt-image-1"]} />);
    await screen.findByRole("combobox", { name: "Default resolution" });
    expect(screen.queryByRole("option", { name: /2K|4K/ })).toBeNull();
  });

  it("saves a default quality and offers xhigh/max only to models that support them", async () => {
    const user = userEvent.setup();
    render(<SomniImageSettings language="en" models={initial.models} />);
    const quality = await screen.findByRole("combobox", { name: "Default quality" }) as HTMLSelectElement;
    expect(quality.value).toBe("auto");
    expect(within(quality).queryByRole("option", { name: "Max (most quota)" })).toBeNull();
    await user.selectOptions(quality, "medium");
    await waitFor(() => expect(api.somniImageSettingsSet).toHaveBeenLastCalledWith(true, "gpt-image-2", null, "medium"));
    cleanup();
    api.somniImageSettings.mockResolvedValue({ ...initial, model: "gpt-image-2.6-sunburst", models: ["gpt-image-2.6-sunburst"] });
    render(<SomniImageSettings language="en" models={["gpt-image-2.6-sunburst"]} />);
    const extended = await screen.findByRole("combobox", { name: "Default quality" });
    expect(within(extended).getByRole("option", { name: "Max (most quota)" })).toBeTruthy();
  });

  it("does not invoke backend commands in browser preview", async () => {
    api.isTauri.mockReturnValue(false);
    render(<SomniImageSettings language="en" models={initial.models} />);
    expect(await screen.findByText("Browser preview does not call the drawing service.")).toBeTruthy();
    expect(api.somniImageSettings).not.toHaveBeenCalled();
    expect((screen.getByRole("switch") as HTMLInputElement).disabled).toBe(true);
  });
});
