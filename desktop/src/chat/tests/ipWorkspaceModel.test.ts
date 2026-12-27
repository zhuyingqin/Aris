import { describe, expect, it } from "vitest";

import type { ChatTurn } from "../../types";
import {
  ipActivityInTurns, ipRefreshSignature, isIpPath, patentStageStatuses, scanIpWorkspace, summarizeClaims,
} from "../ipWorkspaceModel";

const user = (text: string): ChatTurn => ({ id: `u-${text}`, role: "user", blocks: [{ kind: "text", text }] } as ChatTurn);
const tool = (name: string, input: unknown, output?: string): ChatTurn => ({
  id: `a-${name}`, role: "assistant",
  blocks: [{ kind: "tool", id: "t1", name, input: JSON.stringify(input), output } as never],
} as ChatTurn);

describe("ipActivityInTurns", () => {
  it("sees the ip Skills, their slash commands and writes into their folders", () => {
    expect(ipActivityInTurns([user("帮我写一篇论文")])).toBe(false);
    expect(ipActivityInTurns([user("/soft-copyright SomniQ 科研工作台")])).toBe(true);
    expect(ipActivityInTurns([tool("Skill", { skill: "patent-pipeline", args: "x" })])).toBe(true);
    expect(ipActivityInTurns([tool("Skill", { skill: "paper-writing" })])).toBe(false);
    expect(ipActivityInTurns([tool("write_file", { path: "patent/CLAIMS.md", content: "" })])).toBe(true);
    expect(ipActivityInTurns([tool("write_file", { path: "notes/patent.md", content: "" })])).toBe(false);
  });

  it("matches IP folders in relative and absolute paths", () => {
    expect(isIpPath("copyright/out/源程序.pdf")).toBe(true);
    expect(isIpPath("C:\\work\\proj\\outputs\\docket\\a\\docket.yaml")).toBe(true);
    expect(isIpPath("outputs/figures/a.png")).toBe(false);
  });

  it("changes its refresh signature when a tool call finishes", () => {
    const running = [tool("write_file", { path: "patent/CLAIMS.md" })];
    const finished = [tool("write_file", { path: "patent/CLAIMS.md" }, "ok")];
    expect(ipRefreshSignature(running)).not.toBe(ipRefreshSignature(finished));
  });
});

describe("summarizeClaims", () => {
  it("counts independent and dependent claims in Chinese and English", () => {
    const cn = [
      "# 权利要求书", "", "1. 一种数据处理方法，其特征在于，包括：", "步骤一……", "",
      "2. 根据权利要求1所述的方法，其特征在于……", "3、如权利要求1或2所述的方法……", "4. 一种系统，包括处理器。",
    ].join("\n");
    expect(summarizeClaims(cn)).toEqual({ total: 4, independent: 2, dependent: 2, broken: [] });
    const en = "**1.** A method comprising X.\n**2.** The method of claim 1, wherein Y.\n";
    expect(summarizeClaims(en)).toMatchObject({ total: 2, independent: 1, dependent: 1 });
  });

  it("flags a claim that cites itself, a later or a missing claim", () => {
    const text = "1. 一种方法。\n2. 根据权利要求3所述的方法。\n3. 根据权利要求3所述的方法。\n";
    expect(summarizeClaims(text)?.broken).toEqual([{ claim: 2, ref: 3 }, { claim: 3, ref: 3 }]);
  });

  it("ignores numbered lists that do not run 1, 2, 3 from the top", () => {
    expect(summarizeClaims("说明\n3. 不是权利要求\n")).toBeNull();
  });
});

describe("scanIpWorkspace", () => {
  const tree: Record<string, { path: string; isDir: boolean }[]> = {
    patent: [
      { path: "patent/PATENT_STATE.json", isDir: false }, { path: "patent/INVENTION_BRIEF.md", isDir: false },
      { path: "patent/PRIOR_ART_REPORT.md", isDir: false }, { path: "patent/CLAIMS.md", isDir: false },
      { path: "patent/specification", isDir: true },
    ],
    "patent/specification": [{ path: "patent\\specification\\detailed_description.md", isDir: false }],
    copyright: [{ path: "copyright/软著登记-申请表填写模板.md", isDir: false }],
    "outputs/docket": [{ path: "outputs/docket/a", isDir: true }],
    "outputs/docket/a": [{ path: "outputs/docket/a/docket.yaml", isDir: false }],
  };
  const texts: Record<string, string> = {
    "patent/PATENT_STATE.json": JSON.stringify({ invention_title: "一种检索方法", jurisdiction: "CN", status: "in_progress" }),
    "patent/CLAIMS.md": "1. 一种方法。\n2. 根据权利要求1所述的方法。\n",
  };
  const access = {
    list: async (path: string) => {
      if (!tree[path]) throw new Error("not found");
      return tree[path];
    },
    read: async (path: string) => texts[path] ?? "",
  };

  it("reads the state, claims and every IP folder that exists", async () => {
    const workspace = await scanIpWorkspace(access);
    expect(workspace.patent?.state?.invention_title).toBe("一种检索方法");
    expect(workspace.patent?.claims?.total).toBe(2);
    expect(workspace.patent?.files).toContain("patent/specification/detailed_description.md");
    expect(workspace.copyright?.files).toEqual(["copyright/软著登记-申请表填写模板.md"]);
    expect(workspace.disclosure.map((group) => group.dir)).toEqual(["outputs/docket"]);
  });

  it("marks the first missing required stage as current", async () => {
    const workspace = await scanIpWorkspace(access);
    const statuses = patentStageStatuses(workspace.patent!.files, false);
    // brief, search done; structure missing → current; claims done; figures optional; spec done; review, format pending.
    expect(statuses).toEqual(["done", "done", "current", "done", "optional", "done", "pending", "pending"]);
    expect(patentStageStatuses([], true)).not.toContain("current");
  });

  it("returns an empty workspace when nothing was written", async () => {
    const none = await scanIpWorkspace({ list: async () => { throw new Error("missing"); }, read: async () => "" });
    expect(none).toEqual({ patent: null, copyright: null, disclosure: [] });
  });
});
