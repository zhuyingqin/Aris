// @vitest-environment jsdom
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import type { OfficialPluginState } from "../extensions/officialPlugins";
import { useStore } from "../store";
import Settings from "./Settings";

const literature = (enabled: boolean): OfficialPluginState => ({
  id: "literature", scope: "project", toggleable: true, enabled,
  global: null, globalEnabled: true, project: enabled ? null : false, workspaceOff: false,
});

describe("Library settings live inside the literature workspace", () => {
  beforeEach(() => {
    sessionStorage.setItem("somniq-settings-tab-request", "literature");
    useStore.setState({ language: "en" });
  });

  afterEach(() => {
    cleanup();
    sessionStorage.clear();
    useStore.setState({ officialPlugins: null });
  });

  it.each([true, false])("does not expose a global page (plugin enabled: %s)", (enabled) => {
    useStore.setState({ officialPlugins: [literature(enabled)] });
    const { container } = render(<Settings />);
    expect(screen.queryByRole("tab", { name: "Literature" })).toBeNull();
    expect(container.querySelector('[data-settings-page="literature"]')).toBeNull();
    expect(screen.getByRole("tab", { name: "General" }).getAttribute("aria-selected")).toBe("true");
  });
});
