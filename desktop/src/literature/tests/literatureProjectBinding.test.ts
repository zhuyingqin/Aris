// @vitest-environment jsdom

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { LiteratureLibrary, LiteraturePaper } from "../literatureTypes";

const mocks = vi.hoisted(() => ({
  literatureLoad: vi.fn(),
  literatureLibraryModel: vi.fn(),
  literatureApplyDelta: vi.fn(),
  literatureUpdateItem: vi.fn(),
  literatureDownloadPdf: vi.fn(),
  literaturePreferences: vi.fn(),
  literatureRenameAttachments: vi.fn(),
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
import {
  boundProjectId,
  resetLiteratureStore,
  stageAfterFileArrives,
  useLiteratureStore,
} from "../literatureStore";

const paperA: LiteraturePaper = {
  id: "arxiv:2222.00001",
  title: "Paper in project A",
  authors: ["A. Author"],
  year: 2025,
  venue: "arXiv",
  arxivId: "2222.00001",
  url: "https://arxiv.org/abs/2222.00001",
  abstract: "",
  tags: [],
  collectionIds: [],
  searchIds: [],
  stage: "shortlist",
  starred: false,
  unread: true,
  source: "arXiv",
  addedAt: "2026-06-01T00:00:00.000Z",
  pdf: { status: "none", url: "https://arxiv.org/pdf/2222.00001.pdf" },
  evidence: [],
  answerChains: [],
  pdfAnnotations: [],
};

const paperB: LiteraturePaper = {
  ...paperA,
  id: "arxiv:3333.00001",
  title: "Paper in project B",
  arxivId: "3333.00001",
  url: "https://arxiv.org/abs/3333.00001",
  pdf: { status: "none" },
};

const libraryWith = (paper: LiteraturePaper): LiteratureLibrary => ({
  version: 1,
  papers: [structuredClone(paper)],
  searches: [],
  collections: [],
  reviewTasks: [],
  screenRuns: [],
});

const modelFor = (paper: LiteraturePaper, version: number) => ({
  items: [{
    item: {
      id: paper.id,
      key: "PAPERKEY",
      libraryId: "local",
      itemType: "journalArticle",
      version,
      deleted: false,
      trashed: false,
      dateAdded: paper.addedAt,
      dateModified: paper.addedAt,
    },
    fields: { title: paper.title },
    creators: [],
    tags: [],
    collectionIds: [],
    relations: [],
  }],
  collections: [],
  tags: [],
  savedSearches: [],
  specialCollections: [],
});

const project = (id: string) => ({
  id,
  name: id,
  path: `C:/${id}`,
  addedAt: 1,
  lastOpenedAt: 1,
});

/** A promise the test settles by hand, to finish a download mid-scenario. */
const deferred = <T>() => {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((settle) => {
    resolve = settle;
  });
  return { promise, resolve };
};

const store = () => useLiteratureStore.getState();
const flush = () => new Promise((settle) => setTimeout(settle, 0));

beforeEach(() => {
  vi.useRealTimers();
  resetLiteratureStore();
  useStore.setState({
    language: "en",
    projects: [project("project-a"), project("project-b")],
  });
  for (const mock of Object.values(mocks)) mock.mockReset();
  mocks.literatureLoad.mockImplementation(async () => libraryWith(paperA));
  mocks.literatureLibraryModel.mockResolvedValue(modelFor(paperA, 1));
  mocks.literatureApplyDelta.mockImplementation(async () => libraryWith(paperA));
  mocks.literaturePreferences.mockResolvedValue({ renameAttachmentsOnImport: false });
});

afterEach(() => {
  useStore.setState({ projects: [] });
});

describe("project binding", () => {
  it("revalidates the exact project snapshot without rebuilding an unchanged item graph", async () => {
    mocks.literatureLoad.mockResolvedValueOnce({ ...libraryWith(paperA), libraryRevision: "1:7" });
    await store().load("project-a");
    await flush();
    const { library, libraryModel } = store();
    mocks.literatureLoad.mockResolvedValueOnce({ unchanged: true, libraryRevision: "1:7" });
    await store().load("project-a");
    expect(mocks.literatureLoad).toHaveBeenLastCalledWith({ projectId: "project-a", knownRevision: "1:7" });
    expect(store().library).toBe(library);
    expect(store().libraryModel).toBe(libraryModel);
    expect(mocks.literatureLibraryModel).toHaveBeenCalledTimes(1);
    mocks.literatureLoad.mockResolvedValueOnce(libraryWith(paperB));
    await store().load("project-b");
    expect(mocks.literatureLoad).toHaveBeenLastCalledWith({ projectId: "project-b", knownRevision: "" });
    expect(store().library.papers[0].id).toBe(paperB.id);
  });

  it("ignores an older graph response after an Agent write refreshes the same project", async () => {
    const stale = deferred<ReturnType<typeof modelFor>>();
    mocks.literatureLibraryModel.mockReturnValueOnce(stale.promise).mockResolvedValueOnce(modelFor(paperA, 2));
    await store().load("project-a");
    await store().load("project-a", { quiet: true });
    await flush();
    const current = store().libraryModel;
    expect(current?.items[0].item.version).toBe(2);
    stale.resolve(modelFor(paperA, 1));
    await flush();
    expect(store().libraryModel).toBe(current);
  });

  it("only binds ids the project registry lists", () => {
    expect(boundProjectId("project-a")).toBe("project-a");
    // The page uses "default" as a placeholder until the registry loads.
    expect(boundProjectId("default")).toBeNull();
    expect(boundProjectId(null)).toBeNull();
    useStore.setState({ projects: [] });
    expect(boundProjectId("project-a")).toBeNull();
  });

  it("writes debounced edits to the project they were made in when the project changes", async () => {
    await store().load("project-a");
    store().toggleStar(paperA.id);

    mocks.literatureLoad.mockImplementation(async () => libraryWith(paperB));
    await store().load("project-b");
    await flush();

    expect(mocks.literatureApplyDelta).toHaveBeenCalledTimes(1);
    const [delta, projectId] = mocks.literatureApplyDelta.mock.calls[0];
    expect(projectId).toBe("project-a");
    expect(delta.upsertPapers).toEqual([
      expect.objectContaining({ id: paperA.id, starred: true }),
    ]);
    expect(store().library.papers.map((paper) => paper.id)).toEqual([paperB.id]);
  });

  it("records a PDF that finishes downloading after a project switch in its own project", async () => {
    await store().load("project-a");
    const download = deferred<{ relativePath: string; bytes: number }>();
    mocks.literatureDownloadPdf.mockReturnValue(download.promise);

    const running = store().downloadPdf(paperA.id);
    expect(mocks.literatureDownloadPdf).toHaveBeenCalledWith(
      "https://arxiv.org/pdf/2222.00001.pdf",
      "2222.00001.pdf",
      "project-a",
    );
    mocks.literatureLoad.mockImplementation(async () => libraryWith(paperB));
    await store().load("project-b");
    mocks.literatureApplyDelta.mockClear();

    download.resolve({ relativePath: "papers/2222.00001.pdf", bytes: 2048 });
    await running;

    expect(mocks.literatureApplyDelta).toHaveBeenCalledWith(
      {
        upsertPapers: [
          expect.objectContaining({
            id: paperA.id,
            // Fetching a file is not a screening decision.
            stage: "shortlist",
            pdf: expect.objectContaining({ status: "downloaded", path: "papers/2222.00001.pdf" }),
          }),
        ],
        hidePaperIds: [],
      },
      "project-a",
    );
    // Project B on screen is untouched.
    expect(store().library.papers).toEqual([expect.objectContaining({ id: paperB.id, pdf: { status: "none" } })]);
  });
});

describe("metadata edits", () => {
  it("are written once, through the canonical API, with the version they were based on", async () => {
    await store().load("project-a");
    mocks.literatureUpdateItem.mockResolvedValue({});

    store().updatePaperMetadata(paperA.id, { title: "Renamed in the info panel" });
    await vi.waitFor(() => expect(mocks.literatureUpdateItem).toHaveBeenCalled());

    // The projection must not also carry the edit: that write advanced the
    // item version and made the canonical write fail its own version check.
    expect(mocks.literatureApplyDelta).not.toHaveBeenCalled();
    expect(mocks.literatureUpdateItem).toHaveBeenCalledWith(
      paperA.id,
      expect.objectContaining({
        expectedVersion: 1,
        fields: expect.objectContaining({ title: "Renamed in the info panel" }),
      }),
      "project-a",
    );
  });

  it("re-read the item version when other unsaved edits to the record were flushed first", async () => {
    await store().load("project-a");
    mocks.literatureUpdateItem.mockResolvedValue({});
    store().toggleStar(paperA.id);
    // The flush of the star bumps the item to version 2 in SQLite.
    mocks.literatureLibraryModel.mockResolvedValue(modelFor(paperA, 2));

    store().updatePaperMetadata(paperA.id, { title: "Renamed after starring" });
    await vi.waitFor(() => expect(mocks.literatureUpdateItem).toHaveBeenCalled());

    // Deltas are per paper, so the star goes out with the whole record; what
    // matters is that the canonical write then uses the advanced version.
    expect(mocks.literatureApplyDelta).toHaveBeenCalledTimes(1);
    const [delta] = mocks.literatureApplyDelta.mock.calls[0];
    expect(delta.upsertPapers[0]).toMatchObject({ starred: true });
    expect(mocks.literatureUpdateItem).toHaveBeenCalledWith(
      paperA.id,
      expect.objectContaining({ expectedVersion: 2 }),
      "project-a",
    );
  });
});

describe("stage after a PDF arrives", () => {
  it("advances undecided papers and keeps decisions", () => {
    expect(stageAfterFileArrives("inbox")).toBe("downloaded");
    expect(stageAfterFileArrives("screened")).toBe("downloaded");
    expect(stageAfterFileArrives("shortlist")).toBe("shortlist");
    expect(stageAfterFileArrives("excluded")).toBe("excluded");
    expect(stageAfterFileArrives("read")).toBe("read");
  });
});
