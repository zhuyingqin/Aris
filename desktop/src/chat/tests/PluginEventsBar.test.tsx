// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import PluginEventsBar from "../PluginEventsBar";
import type { PluginEvent } from "../../api/plugins";

afterEach(cleanup);

const event: PluginEvent = { id: "e1", at: 0, plugin: "@somniq/superaris-team", source: "server", title: "sort-bench", text: "Registered files changed." };

describe("PluginEventsBar", () => {
  it("hands updates over now when idle and queues the hand-over while answering", async () => {
    const user = userEvent.setup();
    const onSend = vi.fn();
    const { rerender } = render(<PluginEventsBar events={[event]} language="en" busy={false} onDismiss={vi.fn()} onSend={onSend} />);
    await user.click(screen.getByRole("button", { name: "Hand to SomniQ" }));

    rerender(<PluginEventsBar events={[event]} language="en" busy onDismiss={vi.fn()} onSend={onSend} />);
    const queued = screen.getByRole("button", { name: "Queue for SomniQ" });
    expect((queued as HTMLButtonElement).disabled).toBe(false);
    await user.click(queued);
    expect(onSend).toHaveBeenCalledTimes(2);
  });
});
