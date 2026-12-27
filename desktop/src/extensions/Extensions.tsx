import { useEffect, useMemo, useState } from "react";
import {
  fileReveal,
  isTauri,
  mcpConfigGet,
  mcpConfigSet,
  mcpConfigTest,
  openExternalUrl,
  pptMasterInstall,
  pptMasterStatus,
  pptMasterUninstall,
  skillView,
  skillsList,
} from "../api/tauri";
import { useStore } from "../store";
import type { ActiveUiPanel } from "../api/plugins";
import PluginPanelShortcuts from "./PluginPanelShortcuts";
import { tr } from "../language";
import { SvgIcon, type SvgIconName } from "../SvgIcon";
import { confirmDialog } from "../ui/appDialog";
import OracleWebSettings from "../settings/OracleWebSettings";
import {
  EXTENSIONS_COPY,
  asPptMasterError,
  pptMasterErrorText,
  pptMasterFixLabel,
} from "./i18n";
import PptMasterPreview from "./PptMasterPreview";
import OfficialPluginsSection from "./OfficialPluginsSection";
import PluginPackages from "./PluginPackages";
import type {
  McpConfigView,
  ManagedMcpServerSummary,
  McpServerSummary,
  McpPresetSummary,
  McpStdioServerInput,
  McpTestResult,
  PptMasterError,
  PptMasterFix,
  PptMasterStatus,
  SkillMeta,
} from "../types";

// ── Plugins (MCP) helpers ──────────────────────────────────────────────────────

type ExtTab = "plugins" | "skills";
type ExtensionsCopy = (typeof EXTENSIONS_COPY)[keyof typeof EXTENSIONS_COPY];

function sourceLabel(source: string, copy: ExtensionsCopy) {
  if (source === "project") return copy.sourceLabels.project;
  if (source === "user") return copy.sourceLabels.user;
  if (source === "local") return copy.sourceLabels.local;
  if (source === "global") return copy.sourceLabels.global;
  if (source === "managed") return copy.sourceLabels.managed;
  return source;
}

function envText(env: Record<string, string>) {
  return Object.entries(env).map(([key, value]) => `${key}=${value}`).join("\n");
}

function parseEnv(text: string) {
  return Object.fromEntries(
    text
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter(Boolean)
      .map((line) => {
        const index = line.indexOf("=");
        return index < 0 ? [line, ""] : [line.slice(0, index).trim(), line.slice(index + 1)];
      })
      .filter(([key]) => Boolean(key)),
  );
}

type DisplayMcpServer = McpServerSummary | ManagedMcpServerSummary;

function serverKey(server: Pick<DisplayMcpServer, "source" | "name">) {
  return `${server.source}:${server.name}`;
}

function isManagedServer(server: DisplayMcpServer): server is ManagedMcpServerSummary {
  return "status" in server;
}

function skillSourceLabel(skill: SkillMeta, copy: ExtensionsCopy) {
  return skill.path.startsWith("<bundled") ? copy.skillSourceBundled : copy.skillSourceLocal;
}

const NEW_KEY = "__new__";

const emptyDraft = (): McpStdioServerInput => ({
  name: "",
  command: "",
  args: [],
  env: {},
  requestTimeoutSecs: undefined,
});

interface CatalogItem {
  id: string;
  name: string;
  description: string;
  icon: SvgIconName;
}

function mcpCatalog(copy: ExtensionsCopy): CatalogItem[] {
  return [
    {
      id: "codex",
      name: "Codex",
      description: copy.catalog.codexDescription,
      icon: "openai",
    },
    {
      id: "claude",
      name: "Claude Code",
      description: copy.catalog.claudeDescription,
      icon: "claude",
    },
    {
      id: "playwright",
      name: "Playwright",
      description: copy.catalog.playwrightDescription,
      icon: "playwright",
    },
  ];
}

export default function Extensions({ panels = [] }: { panels?: ActiveUiPanel[] }) {
  const setError = useStore((state) => state.setError);
  const currentProject = useStore((state) => state.currentProject);
  const language = useStore((state) => state.language);
  const copy = EXTENSIONS_COPY[language];

  const [extTab, setExtTab] = useState<ExtTab>("plugins");

  // MCP state
  const [view, setView] = useState<McpConfigView | null>(null);
  const [selectedKey, setSelectedKey] = useState<string | null>(null);
  const [draft, setDraft] = useState<McpStdioServerInput | null>(null);
  const [editorOpen, setEditorOpen] = useState(false);
  const [saving, setSaving] = useState(false);
  const [testing, setTesting] = useState(false);
  const [testResult, setTestResult] = useState<McpTestResult | null>(null);

  // Skills state
  const [skills, setSkills] = useState<SkillMeta[]>([]);
  const [selectedSkill, setSelectedSkill] = useState<string | null>(null);
  const [skillSearch, setSkillSearch] = useState("");
  const [skillContent, setSkillContent] = useState("");
  const [pptMaster, setPptMaster] = useState<PptMasterStatus | null>(null);
  const [pptMasterAction, setPptMasterAction] = useState<"install" | "remove" | null>(null);
  // Rendered inline on the PPT Master card rather than through `setError`: the
  // failure belongs to one row, and the shared banner cannot host the
  // remediation button a structured error carries.
  const [pptMasterFailure, setPptMasterFailure] = useState<PptMasterError | null>(null);
  const [pptPreviewOpen, setPptPreviewOpen] = useState(false);

  const isNew = selectedKey === NEW_KEY;

  // ── Load MCP + Skills on project change ──────────────────────────────────────
  useEffect(() => {
    if (!isTauri()) return;
    setView(null);
    setSelectedKey(null);
    setDraft(null);
    setEditorOpen(false);
    setTestResult(null);
    setSelectedSkill(null);
    setSkillContent("");
    mcpConfigGet()
      .then((next) => {
        setView(next);
        setTestResult(next.verification?.result ?? null);
      })
      .catch((error) => setError(String(error)));
  }, [currentProject?.id, setError]);

  // Skill discovery scans user, project, bundled, and plugin roots. Do not do
  // that work when the user only opened the Plugins tab; the Skills tab is an
  // explicit opt-in and can show its own loading state.
  useEffect(() => {
    if (extTab !== "skills" || !isTauri()) return;
    let cancelled = false;
    skillsList()
      .then((next) => { if (!cancelled) setSkills(next); })
      .catch((error) => { if (!cancelled) setError(String(error)); });
    pptMasterStatus()
      .then((next) => { if (!cancelled) setPptMaster(next); })
      .catch((error) => { if (!cancelled) setError(String(error)); });
    return () => { cancelled = true; };
  }, [extTab, currentProject?.id, setError]);

  // ── Skill content lazy-load ──────────────────────────────────────────────────
  const activeSkillName = selectedSkill ?? (skills.length > 0 ? skills[0].name : null);

  useEffect(() => {
    if (!activeSkillName) {
      setSkillContent("");
      return;
    }
    let cancelled = false;
    setSkillContent(copy.loadingSkillContent);
    skillView(activeSkillName)
      .then((value) => !cancelled && setSkillContent(value))
      .catch((error) => !cancelled && setSkillContent(`Error: ${error}`));
    return () => {
      cancelled = true;
    };
  }, [activeSkillName, copy.loadingSkillContent]);

  const servers = useMemo<DisplayMcpServer[]>(
    () => view ? [...view.mergedServers, ...view.managedServers] : [],
    [view],
  );
  const configuredNames = useMemo(
    () => new Set(servers.map((server) => server.name)),
    [servers],
  );

  const selected = useMemo(
    () => (isNew ? null : servers.find((server) => serverKey(server) === selectedKey) ?? null),
    [selectedKey, servers, isNew],
  );
  const selectedGlobalServer =
    selected?.source === "global" && selected.transport === "stdio"
      ? view?.servers.find((server) => server.name === selected.name) ?? null
      : null;
  const selectedManaged = selected && isManagedServer(selected) ? selected : null;
  const selectedTest = selected
    ? testResult?.servers.find((server) => server.name === selected.name) ?? null
    : null;

  const openServer = (server: DisplayMcpServer) => {
    setSelectedKey(serverKey(server));
    const globalServer =
      server.source === "global" && server.transport === "stdio"
        ? view?.servers.find((candidate) => candidate.name === server.name) ?? null
        : null;
    setDraft(
      globalServer
        ? { ...globalServer, args: [...globalServer.args], env: { ...globalServer.env } }
        : null,
    );
    setEditorOpen(true);
  };

  const startAdd = () => {
    setSelectedKey(NEW_KEY);
    setDraft(emptyDraft());
    setEditorOpen(true);
  };

  const closeEditor = () => {
    setEditorOpen(false);
    setSelectedKey(null);
    setDraft(null);
  };

  const addCatalog = async (item: CatalogItem, preset?: McpPresetSummary) => {
    if (!view || configuredNames.has(item.id) || !preset?.available || !preset.server) return;
    setSaving(true);
    try {
      const next = await mcpConfigSet([...view.servers, preset.server]);
      setView(next);
      setTestResult(null);
    } catch (error) {
      setError(String(error));
    } finally {
      setSaving(false);
    }
  };

  const save = async () => {
    if (!view || !draft) return;
    setSaving(true);
    try {
      const nextServers = isNew
        ? [...view.servers, draft]
        : view.servers.map((server) =>
            server.name === selectedGlobalServer?.name ? draft : server,
          );
      const next = await mcpConfigSet(nextServers);
      setView(next);
      setSelectedKey(`global:${draft.name}`);
      setDraft(next.servers.find((server) => server.name === draft.name) ?? draft);
      setTestResult(null);
    } catch (error) {
      setError(String(error));
    } finally {
      setSaving(false);
    }
  };

  const deleteServer = async () => {
    if (!view || !selectedGlobalServer) return;
    setSaving(true);
    try {
      const next = await mcpConfigSet(
        view.servers.filter((server) => server.name !== selectedGlobalServer.name),
      );
      setView(next);
      closeEditor();
      setTestResult(null);
    } catch (error) {
      setError(String(error));
    } finally {
      setSaving(false);
    }
  };

  const testTools = async () => {
    setTesting(true);
    try {
      setTestResult(await mcpConfigTest());
    } catch (error) {
      setError(String(error));
    } finally {
      setTesting(false);
    }
  };

  // A `PptMasterError` rejection is an object; `String(error)` would render it
  // as "[object Object]". Narrow first, and only fall back to the shared error
  // banner for rejections that are not ours (a transport failure, say).
  const reportPptMasterFailure = (error: unknown) => {
    const structured = asPptMasterError(error);
    if (structured) setPptMasterFailure(structured);
    else setError(String(error));
  };

  const installManagedPptMaster = async () => {
    setPptMasterAction("install");
    setPptMasterFailure(null);
    try {
      const status = await pptMasterInstall();
      setPptMaster(status);
      setSkills(await skillsList());
      setSelectedSkill("ppt-master");
    } catch (error) {
      reportPptMasterFailure(error);
      setPptMaster(await pptMasterStatus().catch(() => pptMaster));
    } finally {
      setPptMasterAction(null);
    }
  };

  const removeManagedPptMaster = async () => {
    if (!(await confirmDialog({ message: copy.removePptMasterConfirm, tone: "danger" }))) return;
    setPptMasterAction("remove");
    setPptMasterFailure(null);
    try {
      const status = await pptMasterUninstall();
      setPptMaster(status);
      setSkills(await skillsList());
      if (selectedSkill === "ppt-master") setSelectedSkill(null);
    } catch (error) {
      reportPptMasterFailure(error);
      setPptMaster(await pptMasterStatus().catch(() => pptMaster));
    } finally {
      setPptMasterAction(null);
    }
  };

  const runPptMasterFix = async (fix: PptMasterFix) => {
    try {
      if (fix.kind === "retry") await installManagedPptMaster();
      else if (fix.kind === "openUrl") await openExternalUrl(fix.url);
      else await fileReveal(fix.path);
    } catch (error) {
      setError(String(error));
    }
  };

  const showForm = isNew || (selectedGlobalServer !== null && draft !== null);

  const shownConnected = servers;
  const shownCatalog = useMemo(() => mcpCatalog(copy), [copy]);
  const presetById = useMemo(
    () => new Map((view?.presets ?? []).map((preset) => [preset.id, preset])),
    [view?.presets],
  );
  const shownSkills = useMemo(() => {
    if (!skillSearch.trim()) return skills;
    const q = skillSearch.toLowerCase().trim();
    return skills.filter(
      (skill) =>
        skill.name.toLowerCase().includes(q)
        || (skill.description && skill.description.toLowerCase().includes(q))
        || (skill.argument_hint && skill.argument_hint.toLowerCase().includes(q)),
    );
  }, [skills, skillSearch]);

  const selectedSkillMeta = useMemo(
    () => (activeSkillName ? skills.find((skill) => skill.name === activeSkillName) ?? null : null),
    [activeSkillName, skills],
  );
  const draftDirty = useMemo(() => {
    if (!draft) return false;
    if (isNew) {
      return Boolean(
        draft.name.trim()
        || draft.command.trim()
        || draft.args.length
        || Object.keys(draft.env).length,
      );
    }
    if (!selectedGlobalServer) return false;
    return draft.name !== selectedGlobalServer.name
      || draft.command !== selectedGlobalServer.command
      || draft.requestTimeoutSecs !== selectedGlobalServer.requestTimeoutSecs
      || draft.args.join("\n") !== selectedGlobalServer.args.join("\n")
      || envText(draft.env) !== envText(selectedGlobalServer.env);
  }, [draft, isNew, selectedGlobalServer]);

  if (!isTauri()) {
    return (
      <div className="board">
        <div className="empty">
          {copy.desktopOnlyPrefix}
          <code>npm run tauri dev</code>
          {copy.desktopOnlySuffix}
        </div>
      </div>
    );
  }

  return (
    <div className="ext-page">
      <header className="ext-head">
        <div className="ext-head-inner">
          <div className="ext-head-controls">
            <h1 className="ext-headline" title={copy.subtitle}>{copy.title}</h1>
            <div className="ext-tabs" role="tablist" aria-label={copy.tabsAriaLabel}>
              <button
                type="button"
                role="tab"
                aria-selected={extTab === "plugins"}
                className={`ext-tab${extTab === "plugins" ? " active" : ""}`}
                onClick={() => setExtTab("plugins")}
              >
                {copy.pluginsTab}
              </button>
              <button
                type="button"
                role="tab"
                aria-selected={extTab === "skills"}
                className={`ext-tab${extTab === "skills" ? " active" : ""}`}
                onClick={() => setExtTab("skills")}
              >
                {copy.skillsTab}
              </button>
            </div>
            {extTab === "plugins" && view && (
              <div className="ext-head-actions">
                <button type="button" className="ext-secondary-btn" disabled={testing} onClick={() => void testTools()}>
                  <SvgIcon name={testing ? "spinner" : "refresh"} size={14} />
                  {testing ? copy.checkingTools : copy.testAll}
                </button>
                <button type="button" className="ext-primary-btn" onClick={startAdd}>
                  <SvgIcon name="plus" size={14} /> {copy.addCustomMcp}
                </button>
              </div>
            )}
          </div>
        </div>
      </header>

      <div className="ext-scroll">
        {extTab === "plugins" && currentProject && <PluginPanelShortcuts key={currentProject.path}
          panels={panels} projectPath={currentProject.path} language={language} />}
        {extTab === "plugins" && <OfficialPluginsSection language={language} />}
        {extTab === "plugins" && <PluginPackages
          projectPath={currentProject?.path}
          language={language}
          onChanged={() => {
            if (extTab === "skills") {
              skillsList().then(setSkills).catch((error) => setError(String(error)));
              pptMasterStatus().then(setPptMaster).catch((error) => setError(String(error)));
            }
            mcpConfigGet().then(setView).catch((error) => setError(String(error)));
            setTestResult(null);
          }}
        />}
        {extTab === "plugins" ? (
          !view ? (
            <div className="ext-empty">{copy.loadingMcp}</div>
          ) : (
            <>
              <section className="ext-section">
                <div className="ext-section-head">
                  <h2>{copy.configuredHeading}</h2>
                </div>
                {shownConnected.length === 0 ? (
                  <div className="ext-empty">{copy.noConnectedPlugins}</div>
                ) : (
                  <div className="ext-server-list">
                    {shownConnected.map((server) => {
                      const result = testResult?.servers.find((candidate) => candidate.name === server.name);
                      const managedReady = isManagedServer(server) && server.status === "ready";
                      const state = result ? (result.ok ? "verified" : "failed") : managedReady ? "ready" : "configured";
                      const stateLabel = result
                        ? (result.ok ? copy.verified : copy.failed)
                        : isManagedServer(server)
                          ? (managedReady ? copy.ready : copy.needsSetup)
                          : copy.notTested;
                      return (
                        <button
                          type="button"
                          className="ext-server-row"
                          key={serverKey(server)}
                          onClick={() => openServer(server)}
                        >
                          <span className={`ext-server-state ${state}`} aria-hidden="true" />
                          <span className="ext-server-main">
                            <strong>{server.name}</strong>
                            <span>{sourceLabel(server.source, copy)} · {server.transport.toUpperCase()}</span>
                          </span>
                          <span className={`ext-status-badge ${state}`}>{stateLabel}</span>
                          <SvgIcon name="chevronRight" size={14} />
                        </button>
                      );
                    })}
                  </div>
                )}
              </section>

              {shownCatalog.length > 0 && (
                <section className="ext-section">
                  <div className="ext-section-head">
                    <h2>{copy.recommended}</h2>
                  </div>
                  <div className="ext-catalog">
                    {shownCatalog.map((item) => {
                      const added = configuredNames.has(item.id);
                      const preset = presetById.get(item.id);
                      return (
                        <div
                          className={`ext-card ext-card-${item.id}`}
                          key={item.id}
                          title={[preset?.message, preset?.installPath].filter(Boolean).join("\n")}
                        >
                          <span className={`ext-card-icon ext-card-icon-${item.id}`} aria-hidden="true">
                            <SvgIcon name={item.icon} size={22} />
                          </span>
                          <div className="ext-card-copy">
                            <div className="ext-card-title">
                              <strong>{item.name}</strong>
                              <span className={`ext-preset-availability ${preset?.available ? "available" : "unavailable"}`}>
                                {preset?.available ? copy.available : copy.unavailable}
                              </span>
                            </div>
                            <span>{item.description}</span>
                          </div>
                          <button
                            type="button"
                            className={`ext-add-btn${added ? " added" : ""}`}
                            disabled={added || saving || !preset?.available}
                            onClick={() => void addCatalog(item, preset)}
                          >
                            {added ? (
                              <>
                                <SvgIcon name="check" size={13} />
                                {copy.added}
                              </>
                            ) : preset?.available ? (
                              <>
                                <SvgIcon name="plus" size={13} />
                                {copy.add}
                              </>
                            ) : (
                              copy.unavailable
                            )}
                          </button>
                        </div>
                      );
                    })}
                  </div>
                </section>
              )}
            </>
          )
        ) : (
          <section className="ext-section ext-skills-section">
            <div className="ext-managed-skills">
              <div className="ext-section-head">
                <div>
                  <h2>{copy.managedSkillsHeading}</h2>
                  <p className="ext-section-sub">{copy.managedSkillsSubtitle}</p>
                </div>
              </div>
              <div className="ext-card ext-managed-skill-card">
                <span className="ext-card-icon ext-card-icon-managed" aria-hidden="true">
                  <SvgIcon name="sparkle" size={20} />
                </span>
                <div className="ext-card-copy">
                  <div className="ext-managed-skill-title-row">
                    <strong>PPT Master</strong>
                    <span className={`ext-managed-skill-pill ${pptMaster?.status === "ready" ? "ready" : "normal"}`}>
                      {pptMaster ? copy.pptMasterVersion(pptMaster.availableVersion) : copy.loadingMcp}
                      {pptMaster?.status === "ready" ? ` · ${copy.pptMasterReady}` : ""}
                      {pptMaster?.status === "broken" ? ` · ${copy.pptMasterNeedsRepair}` : ""}
                      {pptMaster?.status === "unmanaged" ? ` · ${copy.pptMasterUnmanaged}` : ""}
                    </span>
                  </div>
                  <span className="ext-managed-skill-desc">{copy.pptMasterDescription}</span>
                  {pptMaster?.skillPath && (
                    <div className="ext-managed-skill-path-row">
                      <span>{copy.pathLabel}</span>
                      <code title={pptMaster.skillPath}>{pptMaster.skillPath}</code>
                    </div>
                  )}
                  {pptMasterFailure && (
                    <div className="ext-managed-skill-failure" role="alert">
                      <p className="ext-managed-skill-failure-text">
                        {pptMasterErrorText(pptMasterFailure, copy)}
                      </p>
                      {/* Untranslated subprocess output, folded away. It is
                          evidence for a bug report, not the explanation — the
                          sentence above already carries that. */}
                      {pptMasterFailure.detail && (
                        <details className="ext-managed-skill-failure-detail">
                          <summary>{copy.pptMasterEvidence}</summary>
                          <pre>{pptMasterFailure.detail}</pre>
                        </details>
                      )}
                      {pptMasterFailure.fix && (
                        <button
                          type="button"
                          className="ext-secondary-btn"
                          disabled={pptMasterAction !== null}
                          onClick={() => void runPptMasterFix(pptMasterFailure.fix as PptMasterFix)}
                        >
                          {pptMasterFixLabel(pptMasterFailure, copy)}
                        </button>
                      )}
                    </div>
                  )}
                </div>
                <div className="ext-managed-skill-actions">
                  <button
                    type="button"
                    className="ext-secondary-btn"
                    onClick={() => setPptPreviewOpen(true)}
                  >
                    <SvgIcon name="image" size={14} />
                    {copy.openPptPreview}
                  </button>
                  {pptMaster?.managed && pptMaster.installed && (
                    <button
                      type="button"
                      className="ext-remove-btn"
                      disabled={pptMasterAction !== null}
                      onClick={() => void removeManagedPptMaster()}
                    >
                      {pptMasterAction === "remove" ? copy.removingPptMaster : copy.removePptMaster}
                    </button>
                  )}
                  {pptMaster?.installSupported && pptMaster.status !== "ready" && (
                    <button
                      type="button"
                      className="ext-primary-btn"
                      disabled={pptMasterAction !== null}
                      onClick={() => void installManagedPptMaster()}
                    >
                      {pptMasterAction === "install"
                        ? copy.installingPptMaster
                        : pptMaster.status === "updateAvailable"
                          ? copy.updatePptMaster
                          : pptMaster.status === "broken"
                            ? copy.repairPptMaster
                            : copy.installPptMaster}
                    </button>
                  )}
                </div>
              </div>
            </div>

            <div className="ext-section-head">
              <div>
                <h2>{copy.skillsHeading}</h2>
              </div>
              <span className="ext-section-count">{skills.length}</span>
            </div>

            {skills.length === 0 ? (
              <div className="ext-empty">{copy.noSkillsFound}</div>
            ) : (
              <div className="ext-skills-layout">
                <div className="ext-skills-sidebar">
                  <div className="ext-skills-search-bar">
                    <SvgIcon name="search" size={14} />
                    <input
                      type="text"
                      value={skillSearch}
                      onChange={(e) => setSkillSearch(e.target.value)}
                      placeholder={tr(language, `搜索 ${skills.length} 个技能...`, `Search ${skills.length} skills…`, `Buscar en ${skills.length} skills…`)}
                    />
                    {skillSearch && (
                      <button
                        type="button"
                        onClick={() => setSkillSearch("")}
                        className="ext-skills-search-clear"
                        aria-label={tr(language, "清除", "Clear", "Borrar")}
                      >
                        <SvgIcon name="close" size={12} />
                      </button>
                    )}
                  </div>
                  <div className="ext-skills-list" role="list">
                    {shownSkills.length === 0 ? (
                      <div className="ext-empty" style={{ padding: "20px 12px" }}>
                        {tr(language, "未找到匹配技能", "No matching skills", "No hay skills que coincidan")}
                      </div>
                    ) : (
                      shownSkills.map((skill) => (
                        <button
                          type="button"
                          className={`ext-card-btn ext-skill-card${
                            activeSkillName === skill.name ? " active" : ""
                          }`}
                          key={skill.name}
                          onClick={() => setSelectedSkill(skill.name)}
                          aria-pressed={activeSkillName === skill.name}
                        >
                          <span className="ext-card-icon ext-card-icon-skill" aria-hidden="true">
                            <SvgIcon name="code" size={15} />
                          </span>
                          <div className="ext-card-copy">
                            <div className="ext-skill-card-top">
                              <strong>/{skill.name}</strong>
                              <span className="ext-card-tag">{skillSourceLabel(skill, copy)}</span>
                            </div>
                            {skill.description && <span>{skill.description}</span>}
                            {skill.argument_hint && (
                              <span className="ext-card-muted">
                                {copy.argumentHintPrefix(skill.argument_hint)}
                              </span>
                            )}
                          </div>
                          <SvgIcon name="chevronRight" size={13} className="ext-skill-chevron" />
                        </button>
                      ))
                    )}
                  </div>
                </div>

                {selectedSkillMeta ? (
                  <aside className="ext-skill-detail" aria-label={copy.skillDetailsAria}>
                    <div className="ext-skill-detail-head">
                      <div>
                        <span className="ext-drawer-eyebrow">SKILL.md</span>
                        <h3>/{selectedSkillMeta.name}</h3>
                      </div>
                      <span className="ext-card-tag">{skillSourceLabel(selectedSkillMeta, copy)}</span>
                    </div>

                    {selectedSkillMeta.description && (
                      <p className="ext-skill-description">{selectedSkillMeta.description}</p>
                    )}

                    <dl className="ext-skill-meta">
                      <div>
                        <dt>{copy.pathLabel}</dt>
                        <dd>{selectedSkillMeta.path}</dd>
                      </div>
                      {selectedSkillMeta.argument_hint && (
                        <div>
                          <dt>{copy.argumentsMetaLabel}</dt>
                          <dd>{selectedSkillMeta.argument_hint}</dd>
                        </div>
                      )}
                      {selectedSkillMeta.allowed_tools && (
                        <div>
                          <dt>{copy.toolsMetaLabel}</dt>
                          <dd>{selectedSkillMeta.allowed_tools}</dd>
                        </div>
                      )}
                    </dl>

                    <pre className="md-view ext-skill-content">{skillContent}</pre>
                  </aside>
                ) : (
                  <aside className="ext-skill-placeholder" aria-label={copy.skillDetailsAria}>
                    <SvgIcon name="code" size={28} className="ext-skill-placeholder-icon" />
                    <strong>{copy.selectASkill}</strong>
                    <span>{copy.selectSkillHint}</span>
                  </aside>
                )}
              </div>
            )}
          </section>
        )}
      </div>

      {/* ── MCP editor drawer ─────────────────────────────────────────────── */}
      {editorOpen && (selected || isNew) && (
        <>
          <button type="button" className="ext-overlay" aria-label={copy.closeAria} onClick={closeEditor} />
          <aside className={`ext-drawer${selectedManaged?.name === "oracle-web" ? " ext-drawer-oracle" : ""}`} aria-label={copy.mcpDetailsAria}>
            <div className="ext-drawer-head">
              <div>
                <span className="ext-drawer-eyebrow">
                  {isNew
                    ? copy.globalStdio
                    : `${sourceLabel(selected!.source, copy)} · ${selected!.transport.toUpperCase()}`}
                </span>
                <h2>{isNew ? draft?.name || copy.newMcpFallbackName : selected!.name}</h2>
              </div>
              <button type="button" className="ext-drawer-close" onClick={closeEditor} aria-label={copy.closeAria} title={copy.closeAria}>
                <SvgIcon name="close" size={16} />
              </button>
            </div>

            <div className="ext-drawer-body">
              {selectedManaged?.name === "oracle-web" ? (
                <OracleWebSettings language={language} embedded />
              ) : (
                <>
              {!isNew && (
                <div className="ext-drawer-actions">
                  <span className={selectedGlobalServer ? "mcp-editable" : "mcp-readonly"}>
                    {selectedGlobalServer ? copy.editable : copy.readonly}
                  </span>
                  <button type="button" disabled={testing || saving || draftDirty} onClick={() => void testTools()}>
                    {testing ? copy.checkingTools : draftDirty ? copy.saveBeforeTest : copy.testTools}
                  </button>
                  {selectedGlobalServer && (
                    <button
                      type="button"
                      className="mcp-delete-btn"
                      disabled={saving}
                      onClick={() => void deleteServer()}
                    >
                      {copy.delete}
                    </button>
                  )}
                </div>
              )}

              {!isNew && (
                <div
                  className={`mcp-runtime-status${selectedTest?.ok ? " ok" : selectedTest ? " failed" : ""}`}
                >
                  {!selectedTest ? (
                    <span>{draftDirty ? copy.unsavedTestHint : copy.runtimeStatusHint(copy.testTools)}</span>
                  ) : (
                    <>
                      <strong>{selectedTest.ok ? copy.toolsLoadedOk : copy.toolsLoadedFailed}</strong>
                      <span>{selectedTest.message}</span>
                      {selectedTest.tools.length > 0 && <code>{selectedTest.tools.join("\n")}</code>}
                    </>
                  )}
                </div>
              )}

              {showForm && draft ? (
                <div className="mcp-detail-form">
                  <label>
                    <span>{copy.nameLabel}</span>
                    <input
                      value={draft.name}
                      onChange={(event) => setDraft({ ...draft, name: event.currentTarget.value })}
                    />
                  </label>
                  <label>
                    <span>{copy.commandLabel}</span>
                    <input
                      value={draft.command}
                      onChange={(event) => setDraft({ ...draft, command: event.currentTarget.value })}
                    />
                  </label>
                  <label>
                    <span>{copy.argsPerLineLabel}</span>
                    <textarea
                      value={draft.args.join("\n")}
                      onChange={(event) =>
                        setDraft({
                          ...draft,
                          args: event.currentTarget.value.split(/\r?\n/).filter(Boolean),
                        })
                      }
                    />
                  </label>
                  <label>
                    <span>{copy.envVarsLabel}</span>
                    <textarea
                      value={envText(draft.env)}
                      onChange={(event) =>
                        setDraft({ ...draft, env: parseEnv(event.currentTarget.value) })
                      }
                    />
                  </label>
                  <label>
                    <span>{copy.timeoutSecondsLabel}</span>
                    <input
                      type="number"
                      min={1}
                      max={1800}
                      value={draft.requestTimeoutSecs ?? 300}
                      onChange={(event) =>
                        setDraft({
                          ...draft,
                          requestTimeoutSecs: Number(event.currentTarget.value) || 300,
                        })
                      }
                    />
                  </label>
                  <div className="mcp-form-actions">
                    <button type="button" className="primary" disabled={saving || !draftDirty} onClick={() => void save()}>
                      {saving ? copy.saving : !draftDirty ? copy.saved : isNew ? copy.addMcp : copy.saveSettings}
                    </button>
                    <button type="button" onClick={closeEditor}>
                      {copy.cancel}
                    </button>
                  </div>
                  <p className="mcp-reload-note">{copy.reloadNote}</p>
                </div>
              ) : (
                <dl className="mcp-detail-readonly">
                  <div>
                    <dt>{copy.nameLabel}</dt>
                    <dd>{selected!.name}</dd>
                  </div>
                  <div>
                    <dt>{copy.sourceLabelHeading}</dt>
                    <dd>{sourceLabel(selected!.source, copy)}</dd>
                  </div>
                  <div>
                    <dt>{copy.connectionTypeLabel}</dt>
                    <dd>{selected!.transport.toUpperCase()}</dd>
                  </div>
                  {selected!.command && (
                    <div>
                      <dt>{copy.commandLabel}</dt>
                      <dd>{selected!.command}</dd>
                    </div>
                  )}
                  <p>{copy.viewOnlyNote}</p>
                </dl>
              )}
                </>
              )}
            </div>
          </aside>
        </>
      )}

      {pptPreviewOpen && <PptMasterPreview onClose={() => setPptPreviewOpen(false)} />}

    </div>
  );
}
