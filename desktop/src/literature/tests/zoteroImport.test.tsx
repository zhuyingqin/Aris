// @vitest-environment jsdom

import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ZoteroImportProgressEvent, ZoteroImportReport, ZoteroProbe } from "../../api/tauri";
import type { LiteratureLibrary, LiteraturePaper } from "../literatureTypes";

const mocks = vi.hoisted(() => ({
  literatureLoad: vi.fn(),
  literatureLibraryModel: vi.fn(),
  literatureApplyDelta: vi.fn(),
  literaturePreferences: vi.fn(),
  literatureZoteroImport: vi.fn(),
  literatureZoteroProbe: vi.fn(),
  literatureZoteroCancel: vi.fn(),
  listenLiteratureZoteroProgress: vi.fn(),
}));

vi.mock("../../api/tauri", () => ({
  isTauri: () => true,
  ...mocks,
}));

vi.mock("../../pdf/pdfExtraction", () => ({
  extractPdfTextByPage: vi.fn(),
  extractPdfPageImages: vi.fn(),
}));

import { useStore } from "../../store";
import { noteText } from "../noteText";
import { resetLiteratureStore, useLiteratureStore } from "../literatureStore";
import ZoteroImportDialog from "../ZoteroImportDialog";

const paper: LiteraturePaper = {
  id: "doi:10.1/zotero",
  title: "Grounded agents",
  authors: [],
  year: 2024,
  venue: "",
  url: "",
  abstract: "",
  tags: [],
  collectionIds: [],
  searchIds: [],
  stage: "inbox",
  starred: false,
  unread: true,
  source: "Zotero",
  addedAt: "2026-06-01T00:00:00.000Z",
  pdf: { status: "none" },
  evidence: [],
  answerChains: [],
  pdfAnnotations: [],
};

const library = (papers: LiteraturePaper[]): LiteratureLibrary => ({
  version: 1,
  papers: structuredClone(papers),
  searches: [],
  collections: [],
  reviewTasks: [],
  screenRuns: [],
});

const report = (overrides: Partial<ZoteroImportReport> = {}): ZoteroImportReport => ({
  source: "database",
  imported: 12,
  merged: 3,
  skipped: 1,
  attachments: 9,
  notes: 4,
  annotations: 5,
  collections: 2,
  standaloneNotes: 2,
  standaloneAttachments: 3,
  drawingAnnotations: 1,
  warnings: ["Skipped a Zotero child item without a parent record."],
  warningCount: 1,
  total: 12,
  cancelled: false,
  ...overrides,
});

const probe = (overrides: Partial<ZoteroProbe> = {}): ZoteroProbe => ({
  dataDir: "C:/Users/me/Zotero",
  databaseFound: true,
  localApi: "notRunning",
  source: "database",
  counts: { items: 15, notes: 4, standaloneNotes: 2, standaloneAttachments: 3, attachments: 9, annotations: 6, collections: 2 },
  blockedReason: null,
  ...overrides,
});

const deferred = <T,>() => {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((settle) => { resolve = settle; });
  return { promise, resolve };
};

let progressHandler: ((event: ZoteroImportProgressEvent) => void) | null = null;

beforeEach(async () => {
  resetLiteratureStore();
  useStore.setState({
    language: "en",
    projects: [{ id: "project-a", name: "A", path: "C:/a", addedAt: 1, lastOpenedAt: 1 }],
  });
  for (const mock of Object.values(mocks)) mock.mockReset();
  mocks.literatureLoad.mockResolvedValue(library([paper]));
  mocks.literatureLibraryModel.mockResolvedValue({
    items: [], collections: [], tags: [], savedSearches: [], specialCollections: [],
  });
  mocks.literatureApplyDelta.mockImplementation(async () => library([paper]));
  mocks.literaturePreferences.mockResolvedValue({ renameAttachmentsOnImport: false });
  mocks.literatureZoteroProbe.mockResolvedValue(probe());
  mocks.literatureZoteroCancel.mockResolvedValue(true);
  progressHandler = null;
  mocks.listenLiteratureZoteroProgress.mockImplementation(async (handler) => {
    progressHandler = handler;
    return () => { progressHandler = null; };
  });
  await useLiteratureStore.getState().load("project-a");
});

afterEach(() => {
  cleanup();
  useStore.setState({ projects: [] });
});

describe("noteText", () => {
  it("reads Zotero note HTML as text with paragraph breaks", () => {
    const html = '<div data-schema-version="9"><h1>Claim</h1><p>Agents <b>plan</b> first.</p><p>Then&nbsp;search.</p></div>';
    expect(noteText(html, "html")).toBe("Claim\nAgents plan first.\nThen\u00a0search.");
  });

  it("never runs markup it reads", () => {
    const html = '<p>safe</p><img src="x" onerror="globalThis.__zoteroXss = true"><script>globalThis.__zoteroXss = true</script>';
    expect(noteText(html, "html")).toBe("safe");
    expect((globalThis as { __zoteroXss?: boolean }).__zoteroXss).toBeUndefined();
  });

  it("leaves plain notes alone, including ones that start with a bracket", () => {
    expect(noteText("Plain note\nsecond line")).toBe("Plain note\nsecond line");
    expect(noteText("<5% error rate in <b> tags")).toBe("<5% error rate in <b> tags");
  });

  it("recognizes untagged Zotero HTML in raw item fields", () => {
    expect(noteText("<p>From a snapshot</p>")).toBe("From a snapshot");
  });
});

describe("importZotero", () => {
  it("saves pending edits, imports into the bound project, then reloads", async () => {
    const order: string[] = [];
    mocks.literatureApplyDelta.mockImplementation(async () => {
      order.push("save");
      return library([{ ...paper, starred: true }]);
    });
    mocks.literatureZoteroImport.mockImplementation(async () => {
      order.push("import");
      return report();
    });
    mocks.literatureLoad.mockImplementation(async () => {
      order.push("load");
      return library([paper]);
    });
    useLiteratureStore.getState().toggleStar(paper.id);

    const result = await useLiteratureStore.getState().importZotero("req-1", { attachments: "link" });

    expect(result.imported).toBe(12);
    expect(mocks.literatureZoteroImport).toHaveBeenCalledWith("project-a", "req-1", { attachments: "link" });
    expect(order.slice(0, 2)).toEqual(["save", "import"]);
    expect(order).toContain("load");
    expect(order.indexOf("load")).toBeGreaterThan(order.indexOf("import"));
  });

  it("reloads after a failed import too, since part of it may have been written", async () => {
    mocks.literatureZoteroImport.mockRejectedValue("database copy failed");
    mocks.literatureLoad.mockClear();
    await expect(useLiteratureStore.getState().importZotero("req-2", {})).rejects.toBe("database copy failed");
    expect(mocks.literatureLoad).toHaveBeenCalled();
  });

  it("refuses to run without a registered project", async () => {
    useStore.setState({ projects: [] });
    await expect(useLiteratureStore.getState().importZotero("req-3", {})).rejects.toThrow(
      "Open a project before importing from Zotero.",
    );
    expect(mocks.literatureZoteroImport).not.toHaveBeenCalled();
  });
});

describe("ZoteroImportDialog", () => {
  it("shows what an import brings in and runs it with progress and a stop button", async () => {
    const pending = deferred<ZoteroImportReport>();
    mocks.literatureZoteroImport.mockReturnValue(pending.promise);
    const onImported = vi.fn();
    render(<ZoteroImportDialog onClose={() => undefined} onImported={onImported} />);

    expect(await screen.findByText("Zotero is closed; a copy of its database will be read.")).toBeTruthy();
    expect(screen.getByText(/15 items · 9 attachments · 4 notes/)).toBeTruthy();
    expect(mocks.literatureZoteroProbe).toHaveBeenCalledWith(true);

    fireEvent.click(screen.getByLabelText(/Leave in the Zotero folder/));
    fireEvent.click(screen.getByRole("button", { name: "Start import" }));
    await waitFor(() => expect(mocks.literatureZoteroImport).toHaveBeenCalled());
    const [, requestId, options] = mocks.literatureZoteroImport.mock.calls[0];
    expect(options).toEqual({ attachments: "link" });
    // The dialog cannot be dismissed while the import runs.
    expect((screen.getByRole("button", { name: "Dismiss" }) as HTMLButtonElement).disabled).toBe(true);

    act(() => {
      progressHandler?.({ requestId: "someone-else", projectId: null, phase: "saving", done: 1, total: 2 });
      progressHandler?.({ requestId, projectId: "project-a", phase: "items", done: 25, total: 100 });
    });
    expect(screen.getByText("Writing items")).toBeTruthy();
    expect(screen.getByText("25 / 100")).toBeTruthy();
    expect(screen.getByRole("progressbar").getAttribute("aria-valuenow")).toBe("25");

    fireEvent.click(screen.getByRole("button", { name: "Stop import" }));
    expect(mocks.literatureZoteroCancel).toHaveBeenCalledWith(requestId);
    expect(screen.getAllByText("Stopping…").length).toBeGreaterThan(0);

    await act(async () => { pending.resolve(report({ cancelled: true })); });
    expect(await screen.findByText("Import stopped")).toBeTruthy();
    expect(screen.getByText(/12 added, 3 duplicates merged/)).toBeTruthy();
    expect(screen.getByText(/2 standalone notes, 3 standalone files, 1 ink\/image annotations; 1 unreadable/)).toBeTruthy();
    expect(onImported).toHaveBeenCalledWith(expect.objectContaining({ cancelled: true }));
  });

  it("explains how to proceed when Zotero runs with its local API off", async () => {
    mocks.literatureZoteroProbe.mockResolvedValue(probe({
      localApi: "disabled",
      source: null,
      counts: null,
      blockedReason: "Zotero is running with its local API switched off.",
    }));
    render(<ZoteroImportDialog onClose={() => undefined} onImported={() => undefined} />);
    expect(await screen.findByRole("alert")).toHaveProperty(
      "textContent",
      expect.stringContaining("Allow other applications on this computer to communicate with Zotero"),
    );
    expect((screen.getByRole("button", { name: "Start import" }) as HTMLButtonElement).disabled).toBe(true);

    mocks.literatureZoteroProbe.mockResolvedValue(probe());
    fireEvent.click(screen.getByRole("button", { name: "Check again" }));
    await waitFor(() =>
      expect((screen.getByRole("button", { name: "Start import" }) as HTMLButtonElement).disabled).toBe(false),
    );
  });
});
