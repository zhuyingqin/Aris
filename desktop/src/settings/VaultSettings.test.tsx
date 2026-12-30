// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useStore } from "../store";
import * as api from "../api/tauri";
import * as vault from "../api/vault";
import { VaultSettings } from "./VaultSettings";
import { resolveSettingsPageId } from "./settingsNav";
import type { ChatSession } from "../chat/types";

const account = "gmail:test@example.org";
const base: vault.VaultView = {
  accounts: [{ id: account, email: "test@example.org", provider: "gmail", displayName: "Test", connected: true }],
  gmailConfigured: false, outlookConfigured: false, outlookBundled: false,
  readOnly: [account], sites: [], grants: [], events: [], webSupported: true,
};
const project = { id: "p", name: "Research", path: "F:/Test", addedAt: 0, lastOpenedAt: 0 };
function mount() { render(<VaultSettings onMail={vi.fn()} />); }

describe("account settings", () => {
  beforeEach(() => {
    useStore.setState({ currentProject: project, hideMail: false, language: "cn" });
    vi.spyOn(api, "isTauri").mockReturnValue(true);
    vi.spyOn(api, "chatUiSessionsList").mockResolvedValue([
      { id: "local", projectId: "p", title: "Local" }, { id: "remote", projectId: "p", title: "Remote", remoteAgent: {} },
      { id: "other", projectId: "q", title: "Other" }, { id: "work", ownerKind: "work_task", title: "Task" },
    ] as ChatSession[]);
    vi.spyOn(api, "mailFolders").mockResolvedValue([{ id: "INBOX", name: "Inbox", kind: "inbox", unreadCount: 0 }]);
    vi.spyOn(vault, "vaultManage").mockResolvedValue(base);
  });
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });

  it("binds only a selected project chat and folder, defaults to headers, supports revocation", async () => {
    expect(resolveSettingsPageId("vault")).toBe("vault");
    mount();
    fireEvent.click(await screen.findByRole("button", { name: "授权" }));
    await screen.findByRole("option", { name: "Inbox" });
    expect(screen.getByRole("checkbox")).toHaveProperty("checked", false);
    expect(screen.getByText("确认授权")).toHaveProperty("disabled", true);
    expect(screen.queryByRole("option", {name: /Remote|Other|Task/})).toBeNull();
    fireEvent.change(screen.getByLabelText("授权对话"), { target: { value: "local" } });
    fireEvent.change(screen.getByLabelText("邮件文件夹"), { target: { value: "INBOX" } });
    const scope = { account, project: "p", session: "local", folder: "INBOX", body: false };
    vi.mocked(vault.vaultManage).mockResolvedValueOnce({...base, grants: [{...scope, id:"g", expires:100}]});
    fireEvent.click(screen.getByText("确认授权"));
    expect(vault.vaultManage).toHaveBeenCalledWith({kind:"grant", ...scope, hours:1});
    fireEvent.click(await screen.findByRole("button", {name:"撤销"}));
    expect(vault.vaultManage).toHaveBeenCalledWith({kind:"revoke", id:"g"});
    await waitFor(() => expect(screen.queryByText("撤销")).toBeNull());
  });
  it("saves only a site alias and URL and never opens it until requested", async () => {
    mount();
    fireEvent.click(await screen.findByRole("button", {name:"添加网站"}));
    const site = {name:"Publisher", url:"https://example.org/login"};
    fireEvent.change(screen.getByLabelText("账号别名"), {target:{value:site.name}});
    fireEvent.change(screen.getByLabelText("登录网址"), {target:{value:site.url}});
    vi.mocked(vault.vaultManage).mockResolvedValue({...base,sites:[{...site,id:"site"}]});
    fireEvent.click(screen.getByText("保存网站"));
    const open = await screen.findByText("打开登录窗口");
    expect(vault.vaultManage).toHaveBeenLastCalledWith({kind:"addSite",...site});
    fireEvent.click(open);
    expect(vault.vaultManage).toHaveBeenLastCalledWith({kind:"openSite",id:"site"});
    await waitFor(() => expect(open).toHaveProperty("disabled", false));
    fireEvent.click(screen.getByText("移除"));
    expect(vault.vaultManage).not.toHaveBeenCalledWith({kind:"removeSite",id:"site"});
    fireEvent.click(screen.getByText("确认移除"));
    await waitFor(() => expect(vault.vaultManage).toHaveBeenLastCalledWith({kind:"removeSite",id:"site"}));
  });
  it("keeps browsing opt-in and replaces task-specific permissions with one website grant", async () => {
    const site = {id:"site", name:"Journal", url:"https://journal.example/"};
    const data = {...base, accounts:[], sites:[site]};
    vi.mocked(vault.vaultManage).mockResolvedValue(data);
    mount();
    fireEvent.click(await screen.findByRole("button", {name:"授权"}));
    const browse = screen.getByLabelText("允许自主浏览");
    expect(browse).toHaveProperty("checked", false);
    expect(screen.queryByLabelText("查询投稿状态")).toBeNull();
    fireEvent.click(browse);
    fireEvent.change(screen.getByLabelText("授权对话"), {target:{value:"local"}});
    const scope = {account:"site",project:"p",session:"local",folder:"",body:false,browse:true};
    vi.mocked(vault.vaultManage).mockResolvedValueOnce({...data, grants:[{...scope,id:"g",expires:100}]});
    fireEvent.click(screen.getByText("确认授权"));
    expect(vault.vaultManage).toHaveBeenCalledWith({kind:"grant",...scope,hours:1});
    await screen.findByText("撤销");
    expect(screen.getByText(/Research · 自主浏览/)).toBeTruthy();
    expect(screen.queryByText(/网站导入 PDF/)).toBeNull();
  });
  it("clears OAuth secrets after submission without putting them in browser storage", async () => {
    vi.mocked(vault.vaultManage).mockResolvedValue({...base, accounts: []});
    mount();
    fireEvent.click(await screen.findByText("OAuth 客户端配置"));
    fireEvent.change(screen.getByLabelText("Client ID"), {target:{value:"my-client"}});
    const field=screen.getByLabelText("Client Secret");
    fireEvent.change(field, {target:{value:"example-test-secret"}});
    fireEvent.click(screen.getByText("保存客户端"));
    await waitFor(() => expect(vault.vaultManage).toHaveBeenLastCalledWith({kind:"oauthClient", provider:"gmail",client:"my-client",secret:"example-test-secret"}));
    expect(field).toHaveProperty("value", "");
    expect(JSON.stringify(localStorage)).not.toContain("example-test-secret");
  });
  it("shows a locked vault as an error rather than an empty account list", async () => {
    vi.mocked(vault.vaultManage).mockRejectedValueOnce("Vault locked");
    mount();
    expect((await screen.findByRole("alert")).textContent).toContain("Vault locked");
    expect(screen.queryByText("添加网站")).toBeNull();
  });
});
