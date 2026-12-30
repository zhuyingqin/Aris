import type { Language } from "../store";
import type { RemoteScope } from "../types";

// Shared across SettingsProvidersCopy and SettingsMailCopy, which both need
// their own `testTesting` field (different domains, same label) — kept as
// one source of truth so the two copies can't drift apart.
const TEST_TESTING_LABEL: Record<Language, string> = { cn: "测试中...", en: "Testing…", es: "Probando…" };

export interface SettingsGeneralCopy {
  settingsCategories: string;
  loading: string;
  languageTitle: string;
  themeLabel: string;
  fontSizeLabel: string;
  fontSizeModeLabel: string;
  fontSizeAuto: string;
  fontSizeManual: string;
  fontSizeCurrent: (size: number) => string;
  fontSizeAutoHint: string;
  fontSizeManualHint: string;
  fontSizePreviewTitle: string;
  fontSizePreviewHeading: string;
  fontSizePreviewBody: string;
  light: string;
  dark: string;
  localBehaviorTitle: string;
  screenshotTitle: string;
  screenshotUnavailable: (error: string) => string;
  confirmBeforeWrite: string;
  autoWrite: string;
  moduleMailTitle: string;
  moduleWorkflowsTitle: string;
  systemPromptTitle: string;
  userPromptTitle: string;
  promptView: string;
  promptHide: string;
  promptModel: string;
  promptUnknown: string;
  promptSections: (count: number) => string;
  promptChars: (count: string) => string;
  promptFullTools: string;
  promptLimitedTools: string;
  promptLoading: string;
  promptRefresh: string;
  systemPromptLoading: string;
  userPromptEmpty: string;
  userPromptSource: string;
  userPromptNoSource: string;
  userPromptNotCaptured: string;
  userPromptBlocks: (count: number) => string;
  userPromptImages: (count: number) => string;
  userPromptLoading: string;
  creditUnit: string;
  accountUsedQuota: string;
  accountBalance: string;
  accountTotalQuota: string;
  accountUsageRatio: string;
  subscriptionUsed: string;
  subscriptionBalance: string;
  subscriptionUsageRatio: string;
  callDetails: string;
  usageRange: (start: number, end: number, total: number) => string;
  usageNoRecords: string;
  usageLoading: string;
  usageStatusSuccess: string;
  usageStatusFailed: string;
  usageTypeConsume: string;
  usageHeaders: {
    time: string;
    model: string;
    token: string;
    tokens: string;
    quota: string;
    request: string;
  };
  usagePageSummary: (pageSize: number, page: number, pageCount: number) => string;
  usagePrev: string;
  usageNext: string;
  usageEmpty: string;
  authRefresh: string;
  authRefreshing: string;
  authLogout: string;
  authChangePassword: string;
  authSubscriptionLabel: string;
  authGroupTag: (group: string) => string;
  aboutCheck: string;
  aboutChecking: string;
  aboutDownloadInstall: string;
  aboutRestart: string;
  aboutUpdateAvailable: (version: string) => string;
  aboutUpdateReady: (version: string) => string;
  aboutInstalling: string;
  aboutCurrentVersion: (version: string) => string;
  aboutRemoteVersion: (version: string) => string;
  envTitle: string;
  envDetectingSub: string;
  envReadySummary: (ready: number, total: number, checkedAt?: string) => string;
  envSub: string;
  envRefresh: string;
  envDetecting: string;
  pythonEnvironmentTitle: string;
  pythonEnvironmentHint: string;
  pythonEnvironmentPlaceholder: string;
  pythonEnvironmentBrowseTitle: string;
  pythonEnvironmentBrowse: string;
  pythonEnvironmentUse: string;
  pythonEnvironmentSaving: string;
  pythonEnvironmentSaved: string;
  envEmpty: string;
  envStatusReady: string;
  envStatusWarning: string;
  envStatusMissing: string;
  envVersion: string;
  envPath: string;
  envUnknownVersion: string;
  envNotOnPath: string;
  envInstallInChat: string;
  envCategories: Record<"python" | "jupyter" | "matlab" | "node" | "uv" | "tesseract" | "pdftoppm" | "latex", string>;
  envExecutableWarning: string;
  envAvailable: string;
  envMissingInstallable: (label: string) => string;
  envMissing: (label: string) => string;
  updateMsgNewVersion: (version: string) => string;
  updateMsgUpToDate: string;
  updateMsgDownloading: string;
  updateMsgInstalled: string;
  updateMsgNoUpdateToInstall: string;
  updateDownloaded: (size: string) => string;
  previewConfigPath: string;
  previewDisplayName: string;
  previewSubscriptionName: string;
  previewSubscriptionDescription: string;
  previewStandardGroupDescription: string;
  previewUsageType: string;
  previewSystemPrompt: string;
  previewUserPrompt: string;
  previewUserPromptSurface: string;
}

export interface SettingsProvidersCopy {
  currentModelFallback: string;
  modelServiceTitle: string;
  modelSync: string;
  modelSyncing: string;
  executorModel: string;
  transportResponses: string;
  transportChat: string;
  transportHint: string;
  reviewerModel: string;
  reviewEnabled: string;
  reviewEnabledOn: string;
  reviewEnabledOff: string;
  reviewEnabledHint: string;
  reviewerModelOff: string;
  reviewMode: string;
  reviewModeThread: string;
  reviewModeOneshot: string;
  reviewModeThreadHint: string;
  reviewModeOneshotHint: string;
  modelSyncAfterLogin: string;
  currentExecutor: (model: string) => string;
  currentReviewer: (model: string) => string;
  reviewerOff: string;
  modelSyncingStatus: string;
  modelSynced: (count: number) => string;
  modelSyncAfterLoginStatus: string;
  sectionAuxiliaryModels: string;
  sectionLiteratureServices: string;
  sectionWebSearchServices: string;
  sectionWebSearchServicesSub: string;
  summaryModel: string;
  summaryModelHint: string;
  retrievalCardModel: string;
  retrievalCardModelHint: string;
  retrievalCardFollowExecutor: string;
  testTesting: string;
  fieldConfigFile: string;
  openalexGatewayHint: string;
  scopusSchoolRouteHint: string;
  fieldWebProxyUrl: string;
  webProxyHint: string;
  webProxyPlaceholder: string;
  presetCustom: string;
  presetOfficial: string;
  presetHints: Record<string, string>;
  managedModelServerLabel: string;
  summaryAutoLabel: string;
  summaryOffLabel: string;
  protocolOpenAiCompatible: string;
  automaticPlaceholder: string;
  previewMode: string;
}

export interface SettingsProfileCopy {
  signedOut: string;
  avatarChoose: string;
  avatarChange: string;
  avatarRemove: string;
  avatarProcessing: string;
  avatarUnsupported: string;
  avatarTooLarge: string;
  avatarSaveFailed: string;
  statsUnavailable: string;
  statsRefreshFailed: string;
  accountRefreshFailed: string;
  utcDays: string;
  less: string;
  more: string;
  insightTurns: string;
  insightDays: string;
  modelsTitle: string;
  modelsHint: string;
  modelsEmpty: string;
  modelTurns: (n: number) => string;
  tokenUnit: string;
  days: (n: number) => string;
  activityTitle: string;
  modeDaily: string;
  recentUsage: (days: number) => string;
  usagePeriod: string;
  customPeriod: string;
  startDate: string;
  endDate: string;
  invalidPeriod: string;
  emptyPeriod: string;
  cacheRate: string;
  cacheHint: string;
  modeWeekly: string;
  modeCumulative: string;
  activityChartHint: string;
  activityEmpty: string;
  activitySince: (date: string) => string;
  insightsTitle: string;
  insightReasoning: string;
  insightSkills: string;
  insightTools: string;
  topSkillsTitle: string;
  topSkillsEmpty: string;
  skillRunsTitle: string;
  unavailable: string;
  metaHint: string;
  loading: string;
  compactBillions: (value: string) => string;
  compactMillions: (value: string) => string;
  compactThousands: (value: string) => string;
  compactHundredMillions: (value: string) => string;
  compactTenThousands: (value: string) => string;
}

export interface SettingsMailCopy {
  /** Shown instead of a native IPC error when the app runs in browser preview. */
  desktopOnly: string;
  connected: string;
  notConnected: string;
  accountSummaryEmpty: string;
  accountSummary: (connected: number, total: number) => string;
  connectedCount: (count: number) => string;
  oauthTitle: string;
  oauthSub: string;
  connecting: string;
  genericTitle: string;
  genericSub: string;
  emailAddress: string;
  displayName: string;
  displayNamePlaceholder: string;
  discoverTitle: string;
  discoverUsed: (source: string, notes: string[]) => string;
  discovering: string;
  discover: string;
  defaultEmail: string;
  passwordPlaceholder: string;
  enableSmtp: string;
  enableSmtpSub: string;
  defaultImapUser: string;
  reuseImapPassword: string;
  testTesting: string;
  testConnection: string;
  connectMailbox: string;
  connectedAccounts: string;
  disconnect: string;
  noConnectedAccounts: string;
  emailRequired: string;
  gmailNotice: string;
  outlookNotice: string;
  neteaseNotice: string;
  providerApiBadge: string;
  continueWithGmail: string;
  continueWithOutlook: string;
  mailboxConnectedMessage: string;
  incomingImapTitle: string;
  outgoingSmtpTitle: string;
  fieldHost: string;
  fieldPort: string;
  fieldSecurity: string;
  fieldUsername: string;
  fieldPassword: string;
  disconnectedSuffix: string;
  securityNoneOption: string;
}

export interface SettingsRemoteCopy {
  title: string;
  subtitle: string;
  tabRemote: string;
  tabCapabilities: string;
  /** Endpoint type labels used in the unified inventory and approval region. */
  phoneDevice: string;
  computerDevice: string;
  pairingFlowTitle: string;
  refreshing: string;
  enabled: string;
  disabled: string;
  enabledDescription: string;
  disabledDescription: string;
  addDevice: string;
  addDeviceAction: string;
  addDeviceDescription: string;
  creatingInvitation: string;
  refreshPairing: string;
  refreshingPairing: string;
  disable: string;
  disabling: string;
  endpointIdentity: string;
  pairingTitle: string;
  pairingDescription: string;
  pairingExpires: (time: string) => string;
  waitingForDevice: string;
  thisDevice: string;
  renameDevice: string;
  renameDeviceHint: string;
  renameSave: string;
  renameCancel: string;
  renameDone: string;
  pairingRequestArrived: string;
  pairingExpired: string;
  identityResetTitle: string;
  identityResetBody: (pairedDeviceCount: number) => string;
  identityResetConfirm: string;
  identityResetCancel: string;
  identityResetDone: string;
  pairingCodeTitle: string;
  pairingCodeDescription: string;
  pairingCodeLabel: string;
  copyPairingCode: string;
  pairingCodeCopied: string;
  joinDeviceTitle: string;
  joinDeviceDescription: string;
  pasteConnectionCodeHere: string;
  claimInvitation: string;
  waitingForApprovalThenAuto: string;
  connectionCompleted: string;
  joinApprovalExpired: string;
  joinPreviewOnly: string;
  joinRequestSent: string;
  pairingRequest: string;
  requestedBy: string;
  approvePairing: string;
  approvingPairing: string;
  discardPairing: string;
  discardingPairing: string;
  pairingPreview: string;
  devicesTitle: string;
  devicesSummary: (active: number, paired: number) => string;
  noDevices: string;
  paired: string;
  revoked: string;
  fingerprint: string;
  permissions: string;
  pairedAt: string;
  lastSeen: string;
  never: string;
  revoke: string;
  revokePrompt: string;
  revokeConfirm: string;
  cancel: string;
  revoking: string;
  loadFailed: string;
  enabledPreview: string;
  transportSecureFallback: string;
  statusColumnHeader: string;
  systemColumnHeader: string;
  online: string;
  offline: string;
  connect: string;
  scopeLabels: Record<RemoteScope, string>;
}

export interface SettingsLocalCapabilitiesCopy {
  loading: string;
  title: string;
  subtitle: string;
  badgeAccepting: string;
  badgeLocalOnly: string;
  maxParallelJobsLabel: string;
  detectingCapabilities: string;
  acceptRemoteJobsTitle: string;
  acceptRemoteJobsDesc: string;
  acceptRemoteAgentChatsTitle: string;
  acceptRemoteAgentChatsDesc: string;
  acceptBatchJobsTitle: string;
  acceptBatchJobsDesc: string;
  ownerPolicyTitle: string;
  ownerPolicyDesc: string;
  ownerPolicyLowPriority: string;
  ownerPolicyIdleOnly: string;
  pauseOnBatteryTitle: string;
  pauseOnBatteryDesc: string;
  acceptImageHelpTitle: string;
  acceptImageHelpDesc: string;
  imageAssistRosterTitle: string;
  imageAssistRosterDesc: string;
  preferImageHelpTitle: string;
  preferImageHelpDesc: string;
}

export interface SettingsMemoryExplorerCopy {
  layerNames: Record<"l0" | "l1" | "l2" | "l3", string>;
  collapseFull: string;
  expandFull: string;
  contextLabel: string;
  artifactsLabel: string;
  sourceEventsLabel: string;
  knowledgeUpdateLabel: string;
  supersedes: string;
  sourceSessionLabel: string;
  noSourceSessionRecorded: string;
  cancel: string;
  edit: string;
  delete: string;
  deleteConfirm: string;
  title: string;
  subtitle: string;
  loadingEllipsis: string;
  refreshLibrary: string;
  memoryLayersAriaLabel: string;
  searchPlaceholder: string;
  clear: string;
  search: string;
  somePartialUnavailable: string;
  searchResults: string;
  resultsCount: (count: number) => string;
  noMatchingMemories: string;
  layerEmptyContent: string;
  loadedLabel: string;
  entriesPerLayerNote: (limit: number) => string;
}

export interface SettingsMemoryRecallPreviewCopy {
  layerLabel: Record<"R0" | "R1" | "R2" | "R3", string>;
  reasonLabel: Record<"duplicate" | "budget" | "not_standing", string>;
  matchLabel: string;
  title: string;
  subtitle: string;
  queryPlaceholder: string;
  queryAriaLabel: string;
  assembling: string;
  previewRecall: string;
  charsInjected: string;
  budgetAllocationAriaLabel: string;
  injectionLayersTitle: string;
  injectionLayersSubtitle: string;
  charsUnit: string;
  injectedCountLabel: (kept: number, candidates: number) => string;
  sharedRemainingBudget: string;
  nothingRecalled: string;
  injected: string;
  dropped: string;
  nothingDropped: string;
  hide: string;
  raw: string;
}

export interface SettingsMemoryCopy {
  exportedTo: (path: string) => string;
  unavailable: string;
  loadingStatus: string;
  pending: string;
  refresh: string;
  cancel: string;
  exportMemory: string;
}

export interface SettingsNavCopy {
  labels: {
    profile: string;
    general: string;
    account: string;
    models: string;
    memory: string;
    vault: string;
    mail: string;
    remote: string;
    environment: string;
    about: string;
    update: string;
  };
  groupLabels: {
    personal: string;
    integration: string;
    system: string;
  };
  misc: {
    back: string;
  };
}

export interface SettingsCopy {
  general: SettingsGeneralCopy;
  providers: SettingsProvidersCopy;
  profile: SettingsProfileCopy;
  mail: SettingsMailCopy;
  remote: SettingsRemoteCopy;
  localCapabilities: SettingsLocalCapabilitiesCopy;
  memoryExplorer: SettingsMemoryExplorerCopy;
  memoryRecallPreview: SettingsMemoryRecallPreviewCopy;
  memory: SettingsMemoryCopy;
  nav: SettingsNavCopy;
}

export const SETTINGS_COPY: Record<Language, SettingsCopy> = {
  cn: {
    general: {
      settingsCategories: "设置分类",
      loading: "加载中...",
      languageTitle: "界面语言",
      themeLabel: "主题",
      fontSizeLabel: "整体字体大小",
      fontSizeModeLabel: "字号模式",
      fontSizeAuto: "自动适应",
      fontSizeManual: "自定义",
      fontSizeCurrent: (size) => `当前字号 ${size}px`,
      fontSizeAutoHint: "根据可用屏幕和窗口空间自动调整，窗口大小变化时更新。",
      fontSizeManualHint: "自定义字号保持固定；选择自动适应可恢复推荐值。",
      fontSizePreviewTitle: "文字预览",
      fontSizePreviewHeading: "SomniQ，让研究更清晰",
      fontSizePreviewBody: "从想法、文献到实验和写作，让每一步都有据可查。",
      light: "浅色",
      dark: "深色",
      localBehaviorTitle: "记忆策略",
      screenshotTitle: "截图快捷键",
      screenshotUnavailable: (error) => error ? `截图快捷键未能注册：${error}` : "截图快捷键尚未注册，请重试或选择其他快捷键。",
      confirmBeforeWrite: "写入前确认",
      autoWrite: "自动写入",
      moduleMailTitle: "邮箱 (Mail)",
      moduleWorkflowsTitle: "研究流程 (Workflows)",
      systemPromptTitle: "系统提示词",
      userPromptTitle: "用户提示词",
      promptView: "查看",
      promptHide: "收起",
      promptModel: "模型",
      promptUnknown: "未知",
      promptSections: (count) => `${count} 个段落`,
      promptChars: (count) => `${count} 字符`,
      promptFullTools: "完整工具",
      promptLimitedTools: "有限工具",
      promptLoading: "加载中...",
      promptRefresh: "刷新",
      systemPromptLoading: "正在加载系统提示词...",
      userPromptEmpty: "这个应用会话中还没有发送过用户提示词。",
      userPromptSource: "来源",
      userPromptNoSource: "无",
      userPromptNotCaptured: "尚未捕获",
      userPromptBlocks: (count) => `${count} 个文本块`,
      userPromptImages: (count) => `${count} 张图片`,
      userPromptLoading: "正在加载用户提示词...",
      creditUnit: "额度",
      accountUsedQuota: "当前账号已用额度",
      accountBalance: "账户余额",
      accountTotalQuota: "账户总额度",
      accountUsageRatio: "账户消耗比例",
      subscriptionUsed: "订阅已用",
      subscriptionBalance: "订阅余额",
      subscriptionUsageRatio: "订阅消耗比例",
      callDetails: "调用明细",
      usageRange: (start, end, total) => `第 ${start}-${end} 条 / 共 ${total} 条`,
      usageNoRecords: "暂无记录",
      usageLoading: "加载中...",
      usageStatusSuccess: "成功",
      usageStatusFailed: "失败",
      usageTypeConsume: "消耗",
      usageHeaders: { time: "时间", model: "模型", token: "令牌", tokens: "令牌数", quota: "额度", request: "请求" },
      usagePageSummary: (pageSize, page, pageCount) => `每页 ${pageSize} 条，当前第 ${page} / ${pageCount} 页`,
      usagePrev: "上一页",
      usageNext: "下一页",
      usageEmpty: "暂无调用记录。",
      authRefresh: "刷新",
      authRefreshing: "刷新中...",
      authLogout: "退出登录",
      authChangePassword: "修改密码",
      authSubscriptionLabel: "订阅套餐",
      authGroupTag: (group) => `分组 ${group}`,
      aboutCheck: "检查更新",
      aboutChecking: "检查中...",
      aboutDownloadInstall: "下载并安装",
      aboutRestart: "重启应用",
      aboutUpdateAvailable: (version) => `可更新到 v${version}`,
      aboutUpdateReady: (version) => `v${version} 已安装`,
      aboutInstalling: "正在安装更新",
      aboutCurrentVersion: (version) => `当前版本 v${version}`,
      aboutRemoteVersion: (version) => `远端版本 v${version}`,
      envTitle: "本地环境检查",
      envDetectingSub: "正在检测本机运行环境...",
      envReadySummary: (ready, total, checkedAt) => `${ready}/${total} 项可用${checkedAt ? ` · 上次检测 ${checkedAt}` : ""}`,
      envSub: "查看 Python、MATLAB、LaTeX 等运行环境。",
      envRefresh: "刷新",
      envDetecting: "检测中...",
      pythonEnvironmentTitle: "首选 Python / Conda 环境",
      pythonEnvironmentHint: "信任所选本机环境，供新对话命令和 Lab 内核使用。",
      pythonEnvironmentPlaceholder: "例如 C:\\Users\\name\\anaconda3 或环境中的 python.exe",
      pythonEnvironmentBrowseTitle: "选择 Python、Anaconda 或 Conda 环境目录",
      pythonEnvironmentBrowse: "选择目录",
      pythonEnvironmentUse: "使用此环境",
      pythonEnvironmentSaving: "正在应用...",
      pythonEnvironmentSaved: "已应用",
      envEmpty: "点击刷新检测本机环境。",
      envStatusReady: "可用",
      envStatusWarning: "需检查",
      envStatusMissing: "未检测到",
      envVersion: "版本",
      envPath: "路径",
      envUnknownVersion: "未获取",
      envNotOnPath: "未加入 PATH",
      envInstallInChat: "前往对话安装",
      envCategories: { python: "运行环境", jupyter: "笔记本", matlab: "数值计算", node: "MCP", uv: "MCP / Python", tesseract: "文献识别", pdftoppm: "文献识别", latex: "论文排版" },
      envExecutableWarning: "已找到可执行文件，但版本检查未完成。",
      envAvailable: "已检测到可用环境。",
      envMissingInstallable: (label) => `未检测到 ${label}，可以转到对话完成安装与验证。`,
      envMissing: (label) => `未检测到 ${label}。`,
      updateMsgNewVersion: (version) => `发现新版本 v${version}`,
      updateMsgUpToDate: "当前已是最新版本",
      updateMsgDownloading: "正在下载安装包",
      updateMsgInstalled: "更新已安装，重启后生效",
      updateMsgNoUpdateToInstall: "没有可安装的更新",
      updateDownloaded: (size) => `已下载 ${size}`,
      previewConfigPath: "浏览器预览 — 未加载 Tauri 配置",
      previewDisplayName: "预览用户",
      previewSubscriptionName: "团队套餐",
      previewSubscriptionDescription: "浏览器预览数据",
      previewStandardGroupDescription: "标准分组",
      previewUsageType: "消耗",
      previewSystemPrompt: "# 系统\n预览模式：Tauri 未连接，因此无法显示实时系统提示词。\n\n# 环境上下文\n - 模型：MiniMax-M3\n - 工作目录：浏览器预览\n\n# 桌面对话\n完整工具注册表：已启用。",
      previewUserPrompt: "预览模式：此面板显示最近一次从对话输入框发送的用户提示词。",
      previewUserPromptSurface: "对话",
    },
    providers: {
      currentModelFallback: "未选择",
      modelServiceTitle: "模型服务",
      modelSync: "同步模型",
      modelSyncing: "同步中...",
      executorModel: "执行模型",
      transportResponses: "Responses 接口",
      transportChat: "Chat 接口",
      transportHint: "测试连接时检测接口，不支持时自动回退。",
      reviewerModel: "Reviewer 模型",
      reviewEnabled: "自动 Reviewer",
      reviewEnabledOn: "开启",
      reviewEnabledOff: "关闭",
      reviewEnabledHint: "开启后，执行模型仅在判断有必要时才请求独立复核，例如核对代码、界面或论文是否按要求修改。",
      reviewerModelOff: "关闭 Reviewer 模型",
      reviewMode: "审查方式",
      reviewModeThread: "常驻 Reviewer（默认）",
      reviewModeOneshot: "一次性审查",
      reviewModeThreadHint: "Reviewer 保留对话，每轮只收到新变化，并用只读工具自行核对项目文件",
      reviewModeOneshotHint: "每轮无状态，证据一次给全、不使用工具；Reviewer 模型不能调用工具时选此项",
      modelSyncAfterLogin: "登录后同步模型",
      currentExecutor: (model) => `当前执行：${model}`,
      currentReviewer: (model) => ` · Reviewer：${model}`,
      reviewerOff: " · Reviewer：关闭",
      modelSyncingStatus: "正在同步模型",
      modelSynced: (count) => `已同步 ${count} 个模型`,
      modelSyncAfterLoginStatus: "登录后将自动同步模型",
      sectionAuxiliaryModels: "辅助模型",
      sectionLiteratureServices: "学术文献检索",
      sectionWebSearchServices: "网络与社区搜索",
      sectionWebSearchServicesSub: "DeepSeek 搜索使用当前 SomniQ 账号；Go、Plus、Pro、千研可用，成功返回结果每次 1 积分，优先使用月度额度",
      summaryModel: "摘要模型",
      summaryModelHint: "用于生成对话摘要，默认自动选择。",
      retrievalCardModel: "PDF 检索卡模型",
      retrievalCardModelHint: "提取 PDF 中的关键概念，默认跟随执行模型。",
      retrievalCardFollowExecutor: "跟随执行模型",
      testTesting: TEST_TESTING_LABEL.cn,
      fieldConfigFile: "配置文件",
      openalexGatewayHint: "SomniQ 已内置，无需 API 密钥",
      scopusSchoolRouteHint: "登录后通过 SomniQ 学校通道检索 Scopus",
      fieldWebProxyUrl: "网络检索代理",
      webProxyHint: "可选；留空直接联网",
      webProxyPlaceholder: "例如 http://127.0.0.1:10808",
      presetCustom: "自定义 / 手动",
      presetOfficial: "官方",
      presetHints: {
        anthropic: "Anthropic",
        openaiCompatible: "OpenAI 兼容",
        googleOpenAiCompatible: "Google · OpenAI 兼容",
        zhipu: "智谱",
        minimax: "MiniMax",
        moonshot: "Moonshot",
        deepseek: "DeepSeek",
        dashscope: "DashScope",
        ark: "Ark",
        openai: "OpenAI",
        google: "Google",
        anthropicCompatible: "Anthropic 兼容",
      },
      managedModelServerLabel: "通用模型服务器",
      summaryAutoLabel: "自动",
      summaryOffLabel: "关闭",
      protocolOpenAiCompatible: "OpenAI 兼容",
      automaticPlaceholder: "自动",
      previewMode: "预览模式",
    },
    profile: {
      signedOut: "未登录",
      avatarChoose: "选择头像",
      avatarChange: "更换头像",
      avatarRemove: "移除",
      avatarProcessing: "处理中…",
      avatarUnsupported: "请选择有效的 PNG、JPG 或 WebP 图片。",
      avatarTooLarge: "图片不能超过 10 MB。",
      avatarSaveFailed: "头像无法保存到本机，请检查应用存储权限。",
      statsUnavailable: "暂时无法读取本机活动统计。",
      statsRefreshFailed: "刷新失败，当前显示上次成功读取的统计，稍后将自动重试。",
      accountRefreshFailed: "账户信息刷新失败。",
      utcDays: "按 UTC 日期统计",
      less: "少",
      more: "多",
      insightTurns: "对话回合",
      insightDays: "活跃天数",
      modelsTitle: "模型使用分布",
      modelsHint: "按累计令牌数排序，显示最常用的 6 个模型。",
      modelsEmpty: "尚无模型使用记录。",
      modelTurns: (n) => `${n.toLocaleString()} 个回合`,
      tokenUnit: "令牌",
      days: (n) => `${n} 天`,
      activityTitle: "令牌活动",
      modeDaily: "每日",
      recentUsage: (days) => `近 ${days} 天`,
      usagePeriod: "统计时间",
      customPeriod: "自定义日期",
      startDate: "开始日期",
      endDate: "结束日期",
      invalidPeriod: "请选择有效日期，开始日期不能晚于结束日期。",
      emptyPeriod: "所选时段暂无用量记录。",
      cacheRate: "缓存命中率",
      cacheHint: "缓存读取 Token ÷ 全部输入 Token（含缓存写入和读取）。无输入时显示 —。",
      modeWeekly: "每周",
      modeCumulative: "累计",
      activityChartHint: "悬停查看数值；聚焦图表后可用左右方向键切换日期。",
      activityEmpty: "暂无活动记录，开始对话后显示。",
      activitySince: (date) => `自 ${date} 起`,
      insightsTitle: "活动洞察",
      insightReasoning: "最常用的推理强度",
      insightSkills: "已探索的技能",
      insightTools: "工具调用",
      topSkillsTitle: "最常用的技能",
      topSkillsEmpty: "尚无技能调用记录。",
      skillRunsTitle: "运行次数",
      unavailable: "暂无数据",
      metaHint: "尚无可读取的技能与工具活动记录，运行后将自动显示。",
      loading: "加载中…",
      compactBillions: (value) => `${value}B`,
      compactMillions: (value) => `${value}M`,
      compactThousands: (value) => `${value}K`,
      compactHundredMillions: (value) => `${value}亿`,
      compactTenThousands: (value) => `${value}万`,
    },
    mail: {
      desktopOnly: "请在桌面应用中连接邮箱。",
      connected: "已连接",
      notConnected: "未连接",
      accountSummaryEmpty: "尚未连接邮箱",
      accountSummary: (connected, total) => `${connected}/${total} 个账户已连接`,
      connectedCount: (count) => `${count} 个已连接`,
      oauthTitle: "Gmail / Outlook 推荐连接方式",
      oauthSub: "通过服务商授权登录；下方 IMAP 表单请勿使用普通账户密码。",
      connecting: "连接中...",
      genericTitle: "通用 IMAP/SMTP",
      genericSub: "先发现服务器，再用授权码或应用专用密码连接。",
      emailAddress: "邮箱地址",
      displayName: "显示名称",
      displayNamePlaceholder: "发件时显示",
      discoverTitle: "自动发现 IMAP/SMTP",
      discoverUsed: (source, notes) => `已使用：${source}${notes.length > 0 ? ` · ${notes.join(" ")}` : ""}`,
      discovering: "发现中...",
      discover: "自动发现",
      defaultEmail: "默认使用邮箱地址",
      passwordPlaceholder: "密码或应用专用密码",
      enableSmtp: "启用 SMTP 发件",
      enableSmtpSub: "关闭后对话只能读取和整理邮件。",
      defaultImapUser: "默认复用 IMAP 用户名",
      reuseImapPassword: "留空复用 IMAP 密码",
      testTesting: TEST_TESTING_LABEL.cn,
      testConnection: "测试连接",
      connectMailbox: "连接邮箱",
      connectedAccounts: "已连接账户",
      disconnect: "断开连接",
      noConnectedAccounts: "没有已连接的邮箱账户。",
      emailRequired: "请先输入邮箱地址。",
      gmailNotice: "Gmail 请使用上方授权登录；通用 IMAP 需先启用 IMAP 并创建应用专用密码。",
      outlookNotice: "Outlook / Microsoft 365 请使用上方授权登录，不支持密码式连接。",
      neteaseNotice: "网易邮箱需在网页端开启 IMAP/SMTP，并使用客户端授权码。若报 Unsafe Login，请先完成网页端安全验证。",
      providerApiBadge: "服务商 API",
      continueWithGmail: "使用 Gmail 继续",
      continueWithOutlook: "使用 Outlook 继续",
      mailboxConnectedMessage: "邮箱已连接。",
      incomingImapTitle: "收件 IMAP",
      outgoingSmtpTitle: "发件 SMTP",
      fieldHost: "服务器地址",
      fieldPort: "端口",
      fieldSecurity: "加密方式",
      fieldUsername: "用户名",
      fieldPassword: "密码",
      disconnectedSuffix: " · 已断开",
      securityNoneOption: "无 / 本地桥接",
    },
    remote: {
      title: "远程控制",
      subtitle: "远程访问须经本机批准。",
      tabRemote: "远程控制",
      tabCapabilities: "本机能力",
      phoneDevice: "手机",
      computerDevice: "电脑",
      pairingFlowTitle: "添加设备",
      refreshing: "刷新中…",
      enabled: "已启用",
      disabled: "未启用",
      enabledDescription: "手机扫码或电脑使用连接码配对。",
      disabledDescription: "添加设备时自动启用。",
      addDevice: "添加设备",
      addDeviceAction: "添加",
      addDeviceDescription: "生成邀请，或使用另一台设备的连接码。",
      creatingInvitation: "正在生成邀请…",
      refreshPairing: "刷新二维码",
      refreshingPairing: "正在刷新二维码…",
      disable: "停用远程控制",
      disabling: "正在停用…",
      endpointIdentity: "本机设备",
      pairingTitle: "配对需要本机明确批准",
      pairingDescription: "只授予你明确批准的权限。",
      pairingExpires: (time) => `此配对二维码将在 ${time} 过期。`,
      waitingForDevice: "手机扫码，电脑使用下方连接码；随后在本机批准。",
      thisDevice: "本机设备",
      renameDevice: "重命名",
      renameDeviceHint: "显示在已配对设备和网页设备列表中。",
      renameSave: "保存",
      renameCancel: "取消",
      renameDone: "名字已更新，已同步到网页端。",
      pairingRequestArrived: "有设备请求连接，请核对下方信息后决定。",
      pairingExpired: "连接码已过期，请重新生成。",
      identityResetTitle: "网关不再认这台电脑的身份",
      identityResetBody: (count) =>
        `远程网关保留着这台电脑的注册记录，但本机的凭证已经对不上，只能换一个新身份才能重新连接。换身份会丢弃现有的 ${count} 台已配对设备（每台都要重新配对一次），且无法撤销。`,
      identityResetConfirm: "重置身份并重新配对",
      identityResetCancel: "先不重置",
      identityResetDone: "已换发新的远程身份。请为每台设备重新扫码或使用连接码配对。",
      pairingCodeTitle: "没有摄像头？改用连接码",
      pairingCodeDescription: "粘贴到网页配对框后，在本机批准。",
      pairingCodeLabel: "一次性连接码",
      copyPairingCode: "复制连接码",
      pairingCodeCopied: "连接码已复制。粘贴到网页端后仍需在这台电脑上批准。",
      joinDeviceTitle: "使用连接码加入设备",
      joinDeviceDescription: "粘贴另一台设备的连接码，等待对方批准。",
      pasteConnectionCodeHere: "在这里粘贴连接码",
      claimInvitation: "连接",
      waitingForApprovalThenAuto: "等待邀请方确认，之后将自动完成…",
      connectionCompleted: "设备连接完成，正在建立安全连接。",
      joinApprovalExpired: "配对批准等待已过期，请重新提交连接码。",
      joinPreviewOnly: "预览模式不会提交真实配对。",
      joinRequestSent: "请求已发送，正在等待邀请方确认；批准后会自动完成配对。",
      pairingRequest: "等待批准的设备",
      requestedBy: "请求的权限",
      approvePairing: "批准配对",
      approvingPairing: "正在批准…",
      discardPairing: "作废二维码",
      discardingPairing: "正在作废…",
      pairingPreview: "浏览器预览会显示示例二维码，不会建立真实连接。",
      devicesTitle: "已连接设备",
      devicesSummary: (active, paired) => `${active} 台可用 / ${paired} 条配对记录`,
      noDevices: "暂无设备，点击「添加」开始配对。",
      paired: "已配对",
      revoked: "已撤销",
      fingerprint: "设备指纹",
      permissions: "允许的操作",
      pairedAt: "配对时间",
      lastSeen: "最近连接",
      never: "从未连接",
      revoke: "撤销",
      revokePrompt: "撤销后，这台设备会立即失去远程访问权限。",
      revokeConfirm: "确认撤销设备",
      cancel: "取消",
      revoking: "正在撤销…",
      loadFailed: "无法加载远程控制状态。",
      enabledPreview: "浏览器预览：远程代理状态仅为模拟，不会建立连接。",
      transportSecureFallback: "安全连接",
      statusColumnHeader: "状态",
      systemColumnHeader: "系统",
      online: "在线",
      offline: "离线",
      connect: "连接",
      scopeLabels: {
        read_project_state: "查看项目状态",
        read_task_timeline: "查看任务时间线",
        send_chat_messages: "查看、继续并执行桌面对话任务",
        stop_runs: "停止运行",
        read_review_conclusions: "查看审核结论",
        compute_jobs: "交换并执行计算任务",
      },
    },
    localCapabilities: {
      loading: "正在加载本机能力…",
      title: "本机能力",
      subtitle: "本机设置 · 自动保存",
      badgeAccepting: "接收任务",
      badgeLocalOnly: "仅本机",
      maxParallelJobsLabel: "最大并行任务",
      detectingCapabilities: "正在检测本机能力",
      acceptRemoteJobsTitle: "接受可信设备的远程代码任务",
      acceptRemoteJobsDesc: "仅限可信设备；关闭后只运行本机任务。",
      acceptBatchJobsTitle: "加入多机算力池",
      acceptBatchJobsDesc: "配对电脑开启“多机算力”插件后，可把批次里的分片派到本机运行。需先开启上一项；关闭后只接单个远程任务。",
      ownerPolicyTitle: "什么时候借出这台电脑",
      ownerPolicyDesc: "别人的分片始终以低优先级运行，最多用本机八成内存。选“仅空闲时”则 5 分钟无键鼠操作才接分片，你一回来就把正在跑的分片交还给对方改派（Linux 读不到空闲时间，按随时处理）。",
      ownerPolicyLowPriority: "随时（低优先级）",
      ownerPolicyIdleOnly: "仅空闲时",
      pauseOnBatteryTitle: "用电池时暂停",
      pauseOnBatteryDesc: "笔记本拔掉电源时不接新分片，并交还正在跑的分片。",
      acceptRemoteAgentChatsTitle: "允许可信设备与本机 Agent 对话",
      acceptRemoteAgentChatsDesc: "可信设备可使用本机项目、模型和工具，遵守本机权限。",
      acceptImageHelpTitle: "为其他用户生成图片",
      acceptImageHelpDesc: "开启后，未配对用户的出图请求会自动执行，直到你关闭。使用本机 ChatGPT 账号，消耗额度并保留聊天记录。默认关闭。",
      preferImageHelpTitle: "出图时请求其他用户帮忙",
      preferImageHelpDesc: "优先请求在线用户出图；无人在线时回退本机账号。关闭后优先使用本机账号。",
      imageAssistRosterTitle: "在线的互助用户",
      imageAssistRosterDesc: "查看忙闲状态；默认匿名，位置仅在用户主动公开时显示。",
    },
    memoryExplorer: {
      layerNames: {
        l0: "权威对话",
        l1: "研究原子",
        l2: "研究情景",
        l3: "研究画像",
      },
      collapseFull: "收起全文",
      expandFull: "展开全文",
      contextLabel: "背景",
      artifactsLabel: "关联产物",
      sourceEventsLabel: "来源事件",
      knowledgeUpdateLabel: "知识更新",
      supersedes: "替代",
      sourceSessionLabel: "来源 Session",
      noSourceSessionRecorded: "没有记录来源 Session",
      cancel: "取消",
      edit: "修正",
      delete: "删除",
      deleteConfirm: "删除这条派生记忆？SomniQ 权威 Session 不会被删除。",
      title: "科研记忆库",
      subtitle: "查看项目记忆及其对话来源。",
      loadingEllipsis: "载入中…",
      refreshLibrary: "刷新记忆库",
      memoryLayersAriaLabel: "记忆层级",
      searchPlaceholder: "搜索事实、结论或对话",
      clear: "清除",
      search: "搜索",
      somePartialUnavailable: "部分层级暂不可用",
      searchResults: "搜索结果",
      resultsCount: (count) => `${count} 条`,
      noMatchingMemories: "没有找到匹配记忆。",
      layerEmptyContent: "这一层还没有内容。",
      loadedLabel: "最近加载",
      entriesPerLayerNote: (limit) => `每层仅显示最近 ${limit} 条；可搜索更早内容`,
    },
    memoryRecallPreview: {
      layerLabel: {
        R3: "项目画像",
        R1: "研究原子",
        R2: "研究情景",
        R0: "权威对话",
      },
      reasonLabel: {
        duplicate: "重复",
        budget: "超预算",
        not_standing: "非常驻",
      },
      matchLabel: "命中",
      title: "召回预览",
      subtitle: "预览召回结果，不发送对话。",
      queryPlaceholder: "例如：上次实验的 p95 是多少",
      queryAriaLabel: "召回预览查询",
      assembling: "组装中…",
      previewRecall: "预览注入",
      charsInjected: "字已注入",
      budgetAllocationAriaLabel: "预算分配",
      injectionLayersTitle: "本次注入分层",
      injectionLayersSubtitle: "已用字数 / 预算 · 注入条数 / 候选条数",
      charsUnit: "字",
      injectedCountLabel: (kept, candidates) => `注入 ${kept} / ${candidates} 条`,
      sharedRemainingBudget: "共享剩余预算",
      nothingRecalled: "没有召回到记忆，本轮不注入。",
      injected: "注入",
      dropped: "丢弃",
      nothingDropped: "没有丢弃。",
      hide: "收起",
      raw: "原文",
    },
    memory: {
      exportedTo: (path) => `已导出到 ${path}`,
      unavailable: "不可用",
      loadingStatus: "读取中",
      pending: "待提炼",
      refresh: "刷新",
      cancel: "取消",
      exportMemory: "导出记忆",
    },
    nav: {
      labels: {
        profile: "个人资料",
        general: "常规",
        account: "账户与用量",
        models: "模型服务",
        memory: "智能记忆",
        vault: "账号与授权",
        mail: "邮箱",
        remote: "远程控制",
        environment: "环境",
        about: "关于与环境",
        update: "更新",
      },
      groupLabels: { personal: "个人", integration: "模型与集成", system: "系统" },
      misc: { back: "返回应用" },
    },
  },
  en: {
    general: {
      settingsCategories: "Settings categories",
      loading: "Loading…",
      languageTitle: "Interface language",
      themeLabel: "Theme",
      fontSizeLabel: "Overall text size",
      fontSizeModeLabel: "Text size mode",
      fontSizeAuto: "Automatic",
      fontSizeManual: "Custom",
      fontSizeCurrent: (size) => `Current text size ${size}px`,
      fontSizeAutoHint: "Adapts to available screen and window space as the window size changes.",
      fontSizeManualHint: "Your custom size stays fixed. Select Automatic to restore the recommendation.",
      fontSizePreviewTitle: "Text preview",
      fontSizePreviewHeading: "SomniQ brings research into focus",
      fontSizePreviewBody: "From ideas and literature to experiments and writing, keep every step grounded in evidence.",
      light: "Light",
      dark: "Dark",
      localBehaviorTitle: "Memory policy",
      screenshotTitle: "Screenshot shortcut",
      screenshotUnavailable: (error) =>
        error ? `The screenshot shortcut could not be registered: ${error}` : "The screenshot shortcut is not registered. Retry or choose a different shortcut.",
      confirmBeforeWrite: "Confirm before writing",
      autoWrite: "Write automatically",
      moduleMailTitle: "Mail",
      moduleWorkflowsTitle: "Research workflows",
      systemPromptTitle: "System prompt",
      userPromptTitle: "User prompt",
      promptView: "View",
      promptHide: "Hide",
      promptModel: "Model",
      promptUnknown: "Unknown",
      promptSections: (count) => `${count} sections`,
      promptChars: (count) => `${count} chars`,
      promptFullTools: "Full tools",
      promptLimitedTools: "Limited tools",
      promptLoading: "Loading…",
      promptRefresh: "Refresh",
      systemPromptLoading: "Loading system prompt…",
      userPromptEmpty: "No user prompt has been sent in this app session yet.",
      userPromptSource: "Source",
      userPromptNoSource: "None",
      userPromptNotCaptured: "Not captured",
      userPromptBlocks: (count) => `${count} blocks`,
      userPromptImages: (count) => `${count} images`,
      userPromptLoading: "Loading user prompt…",
      creditUnit: "credits",
      accountUsedQuota: "Used by this account",
      accountBalance: "Balance",
      accountTotalQuota: "Total quota",
      accountUsageRatio: "Account usage",
      subscriptionUsed: "Subscription used",
      subscriptionBalance: "Subscription balance",
      subscriptionUsageRatio: "Subscription usage",
      callDetails: "Call details",
      usageRange: (start, end, total) => `${start}-${end} of ${total}`,
      usageNoRecords: "No records",
      usageLoading: "Loading…",
      usageStatusSuccess: "Success",
      usageStatusFailed: "Failed",
      usageTypeConsume: "Usage",
      usageHeaders: { time: "Time", model: "Model", token: "Token", tokens: "Tokens", quota: "Quota", request: "Request" },
      usagePageSummary: (pageSize, page, pageCount) => `${pageSize} per page, page ${page} of ${pageCount}`,
      usagePrev: "Previous",
      usageNext: "Next",
      usageEmpty: "No usage records yet.",
      authRefresh: "Refresh",
      authRefreshing: "Refreshing…",
      authLogout: "Sign out",
      authChangePassword: "Change password",
      authSubscriptionLabel: "Subscription",
      authGroupTag: (group) => `Group ${group}`,
      aboutCheck: "Check for updates",
      aboutChecking: "Checking…",
      aboutDownloadInstall: "Download and install",
      aboutRestart: "Restart app",
      aboutUpdateAvailable: (version) => `Update available: v${version}`,
      aboutUpdateReady: (version) => `v${version} installed`,
      aboutInstalling: "Installing update",
      aboutCurrentVersion: (version) => `Current version v${version}`,
      aboutRemoteVersion: (version) => `Remote version v${version}`,
      envTitle: "Local environment",
      envDetectingSub: "Checking local runtime environment…",
      envReadySummary: (ready, total, checkedAt) => `${ready}/${total} available${checkedAt ? ` · last checked ${checkedAt}` : ""}`,
      envSub: "Check Python, MATLAB, LaTeX, and other runtime tools.",
      envRefresh: "Refresh",
      envDetecting: "Checking…",
      pythonEnvironmentTitle: "Preferred Python / Conda environment",
      pythonEnvironmentHint: "Trust this local environment for new Chat commands and Lab kernels.",
      pythonEnvironmentPlaceholder: "For example C:\\Users\\name\\anaconda3 or an environment's python.exe",
      pythonEnvironmentBrowseTitle: "Choose a Python, Anaconda, or Conda environment directory",
      pythonEnvironmentBrowse: "Choose folder",
      pythonEnvironmentUse: "Use environment",
      pythonEnvironmentSaving: "Applying…",
      pythonEnvironmentSaved: "Applied",
      envEmpty: "Refresh to detect local environments.",
      envStatusReady: "Available",
      envStatusWarning: "Check required",
      envStatusMissing: "Not detected",
      envVersion: "Version",
      envPath: "Path",
      envUnknownVersion: "Not reported",
      envNotOnPath: "Not on PATH",
      envInstallInChat: "Install with Chat",
      envCategories: { python: "Runtime", jupyter: "Notebook", matlab: "Numerical computing", node: "MCP", uv: "MCP / Python", tesseract: "Document processing", pdftoppm: "Document processing", latex: "Typesetting" },
      envExecutableWarning: "The executable was found, but its version check did not complete.",
      envAvailable: "The runtime is available.",
      envMissingInstallable: (label) => `${label} was not detected. Open Chat to install and verify it.`,
      envMissing: (label) => `${label} was not detected.`,
      updateMsgNewVersion: (version) => `New version available: v${version}`,
      updateMsgUpToDate: "You are on the latest version",
      updateMsgDownloading: "Downloading the installer",
      updateMsgInstalled: "Update installed. Restart to apply.",
      updateMsgNoUpdateToInstall: "No update available to install",
      updateDownloaded: (size) => `${size} downloaded`,
      previewConfigPath: "Browser preview — Tauri configuration is not loaded",
      previewDisplayName: "Preview user",
      previewSubscriptionName: "Team plan",
      previewSubscriptionDescription: "Browser preview data",
      previewStandardGroupDescription: "Standard group",
      previewUsageType: "Usage",
      previewSystemPrompt: "# System\nPreview mode: Tauri is not connected, so the live system prompt is unavailable.\n\n# Environment context\n - Model: MiniMax-M3\n - Working directory: browser preview\n\n# Desktop Chat\nFull tool registry: enabled.",
      previewUserPrompt: "Preview mode: this panel shows the most recent user prompt sent from the Chat composer.",
      previewUserPromptSurface: "Chat",
    },
    providers: {
      currentModelFallback: "Not selected",
      modelServiceTitle: "Model service",
      modelSync: "Sync models",
      modelSyncing: "Syncing…",
      executorModel: "Executor model",
      transportResponses: "Responses API",
      transportChat: "Chat API",
      transportHint: "Test connection checks API support; unsupported APIs fall back automatically.",
      reviewerModel: "Reviewer model",
      reviewEnabled: "Automatic Reviewer",
      reviewEnabledOn: "On",
      reviewEnabledOff: "Off",
      reviewEnabledHint: "The Executor requests an independent check only when needed, for example to verify that code, UI or paper revisions meet your requirements.",
      reviewerModelOff: "Turn off Reviewer model",
      reviewMode: "Review mode",
      reviewModeThread: "Resident Reviewer (default)",
      reviewModeOneshot: "One-shot review",
      reviewModeThreadHint: "The Reviewer keeps its conversation, receives only what changed each round, and checks project files itself with read-only tools",
      reviewModeOneshotHint: "Stateless every round: all evidence is sent at once and no tools are used; choose this if the Reviewer model cannot call tools",
      modelSyncAfterLogin: "Sync models after sign-in",
      currentExecutor: (model) => `Current Executor: ${model}`,
      currentReviewer: (model) => ` · Reviewer: ${model}`,
      reviewerOff: " · Reviewer: off",
      modelSyncingStatus: "Syncing models",
      modelSynced: (count) => `${count} models synced`,
      modelSyncAfterLoginStatus: "Models will sync automatically after sign-in",
      sectionAuxiliaryModels: "Auxiliary models",
      sectionLiteratureServices: "Literature search",
      sectionWebSearchServices: "Web & community search",
      sectionWebSearchServicesSub: "DeepSeek search uses your SomniQ account. Available to Go, Plus, Pro and Qianyan (千研); 1 credit per search with results, using the monthly allowance first.",
      summaryModel: "Summary model",
      summaryModelHint: "Summarizes conversations. The model is selected automatically by default.",
      retrievalCardModel: "Retrieval-card model",
      retrievalCardModelHint: "Extracts key concepts from PDFs. Uses the Executor model by default.",
      retrievalCardFollowExecutor: "Follow Executor model",
      testTesting: TEST_TESTING_LABEL.en,
      fieldConfigFile: "Config file",
      openalexGatewayHint: "Built into SomniQ; no API key required",
      scopusSchoolRouteHint: "After sign-in, Scopus searches use the SomniQ school route",
      fieldWebProxyUrl: "Web search proxy",
      webProxyHint: "Optional; leave blank for direct access",
      webProxyPlaceholder: "For example, http://127.0.0.1:10808",
      presetCustom: "Custom / manual",
      presetOfficial: "Official",
      presetHints: {
        anthropic: "Anthropic",
        openaiCompatible: "OpenAI-compatible",
        googleOpenAiCompatible: "Google OpenAI-compatible",
        zhipu: "Zhipu",
        minimax: "MiniMax",
        moonshot: "Moonshot",
        deepseek: "DeepSeek",
        dashscope: "DashScope",
        ark: "Ark",
        openai: "OpenAI",
        google: "Google",
        anthropicCompatible: "Anthropic-compatible",
      },
      managedModelServerLabel: "Managed model server",
      summaryAutoLabel: "Auto",
      summaryOffLabel: "Off",
      protocolOpenAiCompatible: "OpenAI-compatible",
      automaticPlaceholder: "Auto",
      previewMode: "Preview mode",
    },
    profile: {
      signedOut: "Not signed in",
      avatarChoose: "Choose avatar",
      avatarChange: "Change avatar",
      avatarRemove: "Remove",
      avatarProcessing: "Processing…",
      avatarUnsupported: "Choose a valid PNG, JPG, or WebP image.",
      avatarTooLarge: "The image must be no larger than 10 MB.",
      avatarSaveFailed: "The avatar could not be saved locally. Check the app's storage permissions.",
      statsUnavailable: "Local activity statistics are unavailable.",
      statsRefreshFailed: "Refresh failed. Showing the last successfully loaded statistics. Updates will retry automatically.",
      accountRefreshFailed: "Account refresh failed.",
      utcDays: "Days are counted in UTC",
      less: "Less",
      more: "More",
      insightTurns: "Conversation turns",
      insightDays: "Active days",
      modelsTitle: "Model usage",
      modelsHint: "The six most-used models, ranked by cumulative tokens.",
      modelsEmpty: "No model usage recorded yet.",
      modelTurns: (n) => `${n.toLocaleString()} turns`,
      tokenUnit: "tokens",
      days: (n) => `${n} d`,
      activityTitle: "Token activity",
      modeDaily: "Daily",
      recentUsage: (days) => `Last ${days} days`,
      usagePeriod: "Date range",
      customPeriod: "Custom dates",
      startDate: "Start date",
      endDate: "End date",
      invalidPeriod: "Choose valid dates with the start on or before the end.",
      emptyPeriod: "No usage recorded for this period.",
      cacheRate: "Cache hit rate",
      cacheHint: "Cache reads divided by all input tokens, including cache writes and reads. A dash means no input data.",
      modeWeekly: "Weekly",
      modeCumulative: "Cumulative",
      activityChartHint: "Hover to inspect values; focus the chart and use the arrow keys to move through dates.",
      activityEmpty: "No activity yet. Start a conversation to see it here.",
      activitySince: (date) => `Since ${date}`,
      insightsTitle: "Activity insights",
      insightReasoning: "Top reasoning effort",
      insightSkills: "Skills explored",
      insightTools: "Tool calls",
      topSkillsTitle: "Most used skills",
      topSkillsEmpty: "No skill invocations recorded yet.",
      skillRunsTitle: "Runs",
      unavailable: "No data",
      metaHint: "No readable skill or tool activity yet. Recorded activity will appear automatically.",
      loading: "Loading…",
      compactBillions: (value) => `${value}B`,
      compactMillions: (value) => `${value}M`,
      compactThousands: (value) => `${value}K`,
      compactHundredMillions: (value) => `${value} hundred million`,
      compactTenThousands: (value) => `${value} ten thousand`,
    },
    mail: {
      desktopOnly: "Connect mail accounts in the desktop app.",
      connected: "Connected",
      notConnected: "Not connected",
      accountSummaryEmpty: "No mailbox connected",
      accountSummary: (connected, total) => `${connected}/${total} accounts connected`,
      connectedCount: (count) => `${count} connected`,
      oauthTitle: "Recommended for Gmail / Outlook",
      oauthSub: "Sign in with your provider; do not use a regular password in the IMAP form below.",
      connecting: "Connecting…",
      genericTitle: "Generic IMAP/SMTP",
      genericSub: "Discover servers, then connect with an authorization code or app password.",
      emailAddress: "Email address",
      displayName: "Display name",
      displayNamePlaceholder: "Shown when sending",
      discoverTitle: "Discover IMAP/SMTP",
      discoverUsed: (source, notes) => `Using: ${source}${notes.length > 0 ? ` · ${notes.join(" ")}` : ""}`,
      discovering: "Discovering…",
      discover: "Auto-discover",
      defaultEmail: "Defaults to email address",
      passwordPlaceholder: "Password or app password",
      enableSmtp: "Enable SMTP sending",
      enableSmtpSub: "When off, Chat can only read and organize mail.",
      defaultImapUser: "Defaults to IMAP username",
      reuseImapPassword: "Leave blank to reuse IMAP password",
      testTesting: TEST_TESTING_LABEL.en,
      testConnection: "Test connection",
      connectMailbox: "Connect mailbox",
      connectedAccounts: "Connected accounts",
      disconnect: "Disconnect",
      noConnectedAccounts: "No connected mail accounts.",
      emailRequired: "Enter an email address first.",
      gmailNotice: "Use Gmail sign-in above; generic IMAP requires IMAP enabled and an app password.",
      outlookNotice: "Use Outlook sign-in above; Outlook / Microsoft 365 do not support password connections.",
      neteaseNotice: "Enable IMAP/SMTP in NetEase webmail and use a client authorization code. If you see an Unsafe Login error, complete the webmail security verification first.",
      providerApiBadge: "Provider API",
      continueWithGmail: "Continue with Gmail",
      continueWithOutlook: "Continue with Outlook",
      mailboxConnectedMessage: "Mailbox connected.",
      incomingImapTitle: "Incoming IMAP",
      outgoingSmtpTitle: "Outgoing SMTP",
      fieldHost: "Host",
      fieldPort: "Port",
      fieldSecurity: "Security",
      fieldUsername: "Username",
      fieldPassword: "Password",
      disconnectedSuffix: " · disconnected",
      securityNoneOption: "None / local bridge",
    },
    remote: {
      title: "Remote control",
      subtitle: "Remote access requires approval on this device.",
      tabRemote: "Remote control",
      tabCapabilities: "This device's capabilities",
      phoneDevice: "Phone",
      computerDevice: "Computer",
      pairingFlowTitle: "Add a device",
      refreshing: "Refreshing…",
      enabled: "Enabled",
      disabled: "Disabled",
      enabledDescription: "Pair by QR code on a phone or connection code on a computer.",
      disabledDescription: "Enables automatically when you add a device.",
      addDevice: "Add device",
      addDeviceAction: "Add",
      addDeviceDescription: "Create an invitation or use another device's connection code.",
      creatingInvitation: "Creating invitation…",
      refreshPairing: "Refresh pairing QR code",
      refreshingPairing: "Refreshing QR code…",
      disable: "Disable remote control",
      disabling: "Disabling…",
      endpointIdentity: "This device",
      pairingTitle: "Pairing requires explicit approval on this device",
      pairingDescription: "Only the permissions you approve are granted.",
      pairingExpires: (time) => `This pairing QR code expires ${time}.`,
      waitingForDevice: "Scan on a phone or use the code below on a computer, then approve here.",
      thisDevice: "This device",
      renameDevice: "Rename",
      renameDeviceHint: "Shown on paired devices and in the web device list.",
      renameSave: "Save",
      renameCancel: "Cancel",
      renameDone: "Name updated and synced to the web.",
      pairingRequestArrived: "A device is asking to connect. Check the details below before deciding.",
      pairingExpired: "The connection code expired. Generate a new one.",
      identityResetTitle: "The gateway no longer recognizes this device",
      identityResetBody: (count) =>
        `The gateway still holds a registration for this computer, but the local credential no longer matches it, so reconnecting needs a new identity. Resetting discards the ${count} currently paired ${count === 1 ? "device" : "devices"} — each must be paired again — and cannot be undone.`,
      identityResetConfirm: "Reset identity and re-pair",
      identityResetCancel: "Not now",
      identityResetDone: "A new remote identity was issued. Pair each device again by QR or connection code.",
      pairingCodeTitle: "No camera? Use a connection code",
      pairingCodeDescription: "Paste it into the web pairing box, then approve on this device.",
      pairingCodeLabel: "One-time connection code",
      copyPairingCode: "Copy code",
      pairingCodeCopied: "Code copied. After you paste it on the web, you still need to approve on this computer.",
      joinDeviceTitle: "Join with a connection code",
      joinDeviceDescription: "Paste another device's code and wait for its approval.",
      pasteConnectionCodeHere: "Paste connection code here",
      claimInvitation: "Connect",
      waitingForApprovalThenAuto: "Waiting for approval, then pairing will finish automatically…",
      connectionCompleted: "Device connected. Establishing a secure connection.",
      joinApprovalExpired: "Pairing approval expired. Submit a new connection code.",
      joinPreviewOnly: "Preview mode does not submit a real pairing.",
      joinRequestSent: "Request sent. Pairing will finish automatically after the inviting device approves it.",
      pairingRequest: "Device awaiting approval",
      requestedBy: "Requested permissions",
      approvePairing: "Approve pairing",
      approvingPairing: "Approving…",
      discardPairing: "Discard QR code",
      discardingPairing: "Discarding…",
      pairingPreview: "Browser preview shows a sample QR code and does not create a real connection.",
      devicesTitle: "Connected devices",
      devicesSummary: (active, paired) => `${active} active / ${paired} pairing records`,
      noDevices: "No devices yet. Choose Add to pair one.",
      paired: "Paired",
      revoked: "Revoked",
      fingerprint: "Device fingerprint",
      permissions: "Allowed actions",
      pairedAt: "Paired on",
      lastSeen: "Last seen",
      never: "Never connected",
      revoke: "Revoke",
      revokePrompt: "Revoking immediately removes this device's remote access.",
      revokeConfirm: "Confirm device revocation",
      cancel: "Cancel",
      revoking: "Revoking…",
      loadFailed: "Unable to load remote-control status.",
      enabledPreview: "Browser preview: remote-agent state is simulated and no connection is opened.",
      transportSecureFallback: "Secure",
      statusColumnHeader: "Status",
      systemColumnHeader: "System",
      online: "Online",
      offline: "Offline",
      connect: "Connect",
      scopeLabels: {
        read_project_state: "Project status",
        read_task_timeline: "Task timeline",
        send_chat_messages: "View, continue, and run desktop chat tasks",
        stop_runs: "Stop runs",
        read_review_conclusions: "Review conclusions",
        compute_jobs: "Exchange and execute compute jobs",
      },
    },
    localCapabilities: {
      loading: "Loading this device's capabilities…",
      title: "This device's capabilities",
      subtitle: "This device · Autosaved",
      badgeAccepting: "Accepting jobs",
      badgeLocalOnly: "Local only",
      maxParallelJobsLabel: "Maximum parallel jobs",
      detectingCapabilities: "Detecting local capabilities",
      acceptRemoteJobsTitle: "Accept remote code jobs from trusted devices",
      acceptRemoteJobsDesc: "Trusted devices only; when off, only local jobs can run.",
      acceptBatchJobsTitle: "Join the multi-machine pool",
      acceptBatchJobsDesc: "Paired computers using the Multi-machine plugin can send shards of their batches here. Needs the switch above; when off, only single remote jobs are accepted.",
      ownerPolicyTitle: "When to lend this computer",
      ownerPolicyDesc: "Other computers' shards always run at low priority and use at most 80% of this computer's memory. With “Only when idle”, shards start after 5 minutes without keyboard or mouse input and are handed back as soon as you return (Linux cannot tell idle time, so it counts as any time).",
      ownerPolicyLowPriority: "Any time (low priority)",
      ownerPolicyIdleOnly: "Only when idle",
      pauseOnBatteryTitle: "Pause on battery",
      pauseOnBatteryDesc: "While a laptop is unplugged, take no new shards and hand running ones back.",
      acceptRemoteAgentChatsTitle: "Allow trusted devices to chat with this device's agent",
      acceptRemoteAgentChatsDesc: "Trusted devices use local projects, models, and tools under this device's permissions.",
      acceptImageHelpTitle: "Generate images for other users",
      acceptImageHelpDesc: "Enabling lets unpaired users' requests run automatically until you turn it off. Uses this device's ChatGPT account and quota; results stay in its chat history. Off by default.",
      preferImageHelpTitle: "Ask other users to generate images",
      preferImageHelpDesc: "Prefer online helpers; fall back to the local account if none are online. When off, prefer the local account.",
      imageAssistRosterTitle: "Users online to help",
      imageAssistRosterDesc: "View availability. Users are anonymous by default; locations appear only when shared.",
    },
    memoryExplorer: {
      layerNames: {
        l0: "Authoritative sessions",
        l1: "Research atoms",
        l2: "Research episodes",
        l3: "Research profile",
      },
      collapseFull: "Collapse",
      expandFull: "Show full entry",
      contextLabel: "Context",
      artifactsLabel: "Artifacts",
      sourceEventsLabel: "Source events",
      knowledgeUpdateLabel: "Knowledge update",
      supersedes: "Supersedes",
      sourceSessionLabel: "Source session",
      noSourceSessionRecorded: "No source session recorded",
      cancel: "Cancel",
      edit: "Edit",
      delete: "Delete",
      deleteConfirm: "Delete this derived memory? The authoritative SomniQ session is not deleted.",
      title: "Research memory library",
      subtitle: "View project memory and its source conversations.",
      loadingEllipsis: "Loading…",
      refreshLibrary: "Refresh library",
      memoryLayersAriaLabel: "Memory layers",
      searchPlaceholder: "Search facts, conclusions, or conversations",
      clear: "Clear",
      search: "Search",
      somePartialUnavailable: "Some layers are unavailable",
      searchResults: "Search results",
      resultsCount: (count) => `${count} results`,
      noMatchingMemories: "No matching memories found.",
      layerEmptyContent: "This layer does not have any content yet.",
      loadedLabel: "Loaded",
      entriesPerLayerNote: (limit) => `showing the newest ${limit} entries per layer; search for older content`,
    },
    memoryRecallPreview: {
      layerLabel: {
        R3: "Project profile",
        R1: "Research atoms",
        R2: "Research episodes",
        R0: "Authoritative sessions",
      },
      reasonLabel: {
        duplicate: "Duplicate",
        budget: "Over budget",
        not_standing: "Not resident",
      },
      matchLabel: "match",
      title: "Recall preview",
      subtitle: "Preview recalled memory without sending a conversation.",
      queryPlaceholder: "e.g. what was the p95 last time",
      queryAriaLabel: "Recall preview query",
      assembling: "Assembling…",
      previewRecall: "Preview recall",
      charsInjected: "chars injected",
      budgetAllocationAriaLabel: "Budget allocation",
      injectionLayersTitle: "Injection layers",
      injectionLayersSubtitle: "Characters used / budget · injected / candidates",
      charsUnit: "chars",
      injectedCountLabel: (kept, candidates) => `${kept} / ${candidates} injected`,
      sharedRemainingBudget: "Shared remaining budget",
      nothingRecalled: "Nothing recalled; no memory section would be injected.",
      injected: "Injected",
      dropped: "Dropped",
      nothingDropped: "Nothing dropped.",
      hide: "Hide",
      raw: "Raw",
    },
    memory: {
      exportedTo: (path) => `Exported to ${path}`,
      unavailable: "unavailable",
      loadingStatus: "loading",
      pending: "Pending",
      refresh: "Refresh",
      cancel: "Cancel",
      exportMemory: "Export memory",
    },
    nav: {
      labels: {
        profile: "Profile",
        general: "General",
        account: "Account & usage",
        models: "Model service",
        memory: "Smart memory",
        vault: "Accounts & access",
        mail: "Mail",
        remote: "Remote control",
        environment: "Environment",
        about: "About & environment",
        update: "Update",
      },
      groupLabels: { personal: "Personal", integration: "Models & integration", system: "System" },
      misc: { back: "Back to app" },
    },
  },
  es: {
    general: {
      settingsCategories: "Categorías de ajustes",
      loading: "Cargando…",
      languageTitle: "Idioma de la interfaz",
      themeLabel: "Tema",
      fontSizeLabel: "Tamaño general del texto",
      fontSizeModeLabel: "Modo de tamaño de texto",
      fontSizeAuto: "Automático",
      fontSizeManual: "Personalizado",
      fontSizeCurrent: (size) => `Tamaño de texto actual: ${size}px`,
      fontSizeAutoHint: "Se adapta al espacio disponible de la pantalla y la ventana cuando cambia el tamaño de la ventana.",
      fontSizeManualHint: "Tu tamaño personalizado se mantiene fijo. Selecciona Automático para restaurar la recomendación.",
      fontSizePreviewTitle: "Vista previa del texto",
      fontSizePreviewHeading: "SomniQ pone tu investigación en foco",
      fontSizePreviewBody: "De las ideas y la literatura a los experimentos y la redacción, cada paso se apoya en evidencia.",
      light: "Claro",
      dark: "Oscuro",
      localBehaviorTitle: "Política de memoria",
      screenshotTitle: "Atajo de captura de pantalla",
      screenshotUnavailable: (error) =>
        error ? `No se pudo registrar el atajo de captura: ${error}` : "El atajo de captura no está registrado. Reinténtalo o elige otro atajo.",
      confirmBeforeWrite: "Confirmar antes de escribir",
      autoWrite: "Escribir automáticamente",
      moduleMailTitle: "Correo",
      moduleWorkflowsTitle: "Flujos de investigación",
      systemPromptTitle: "Prompt del sistema",
      userPromptTitle: "Prompt del usuario",
      promptView: "Ver",
      promptHide: "Ocultar",
      promptModel: "Modelo",
      promptUnknown: "Desconocido",
      promptSections: (count) => `${count} secciones`,
      promptChars: (count) => `${count} caracteres`,
      promptFullTools: "Todas las herramientas",
      promptLimitedTools: "Herramientas limitadas",
      promptLoading: "Cargando…",
      promptRefresh: "Actualizar",
      systemPromptLoading: "Cargando prompt del sistema…",
      userPromptEmpty: "Aún no se ha enviado ningún prompt de usuario en esta sesión de la app.",
      userPromptSource: "Origen",
      userPromptNoSource: "Ninguno",
      userPromptNotCaptured: "No capturado",
      userPromptBlocks: (count) => `${count} bloques`,
      userPromptImages: (count) => `${count} imágenes`,
      userPromptLoading: "Cargando prompt del usuario…",
      creditUnit: "créditos",
      accountUsedQuota: "Usado en la cuenta",
      accountBalance: "Saldo",
      accountTotalQuota: "Cuota total",
      accountUsageRatio: "Uso de la cuenta",
      subscriptionUsed: "Usado en la suscripción",
      subscriptionBalance: "Saldo de la suscripción",
      subscriptionUsageRatio: "Uso de la suscripción",
      callDetails: "Detalle de llamadas",
      usageRange: (start, end, total) => `${start}-${end} de ${total}`,
      usageNoRecords: "Sin registros",
      usageLoading: "Cargando…",
      usageStatusSuccess: "Correcto",
      usageStatusFailed: "Fallido",
      usageTypeConsume: "Consumo",
      usageHeaders: { time: "Hora", model: "Modelo", token: "Token", tokens: "Tokens", quota: "Cuota", request: "Solicitud" },
      usagePageSummary: (pageSize, page, pageCount) => `${pageSize} por página, página ${page} de ${pageCount}`,
      usagePrev: "Anterior",
      usageNext: "Siguiente",
      usageEmpty: "Aún no hay registros de uso.",
      authRefresh: "Actualizar",
      authRefreshing: "Actualizando…",
      authLogout: "Cerrar sesión",
      authChangePassword: "Cambiar contraseña",
      authSubscriptionLabel: "Suscripción",
      authGroupTag: (group) => `Grupo ${group}`,
      aboutCheck: "Buscar actualizaciones",
      aboutChecking: "Buscando…",
      aboutDownloadInstall: "Descargar e instalar",
      aboutRestart: "Reiniciar app",
      aboutUpdateAvailable: (version) => `Actualización disponible: v${version}`,
      aboutUpdateReady: (version) => `v${version} instalada`,
      aboutInstalling: "Instalando actualización",
      aboutCurrentVersion: (version) => `Versión actual v${version}`,
      aboutRemoteVersion: (version) => `Versión remota v${version}`,
      envTitle: "Entorno local",
      envDetectingSub: "Comprobando el entorno de ejecución local…",
      envReadySummary: (ready, total, checkedAt) => `${ready}/${total} disponibles${checkedAt ? ` · última comprobación ${checkedAt}` : ""}`,
      envSub: "Comprueba Python, MATLAB, LaTeX y otras herramientas de ejecución.",
      envRefresh: "Actualizar",
      envDetecting: "Comprobando…",
      pythonEnvironmentTitle: "Entorno Python / Conda preferido",
      pythonEnvironmentHint: "Usa este entorno local de confianza para los nuevos comandos de Chat y los kernels de Lab.",
      pythonEnvironmentPlaceholder: "Por ejemplo C:\\Users\\name\\anaconda3 o el python.exe de un entorno",
      pythonEnvironmentBrowseTitle: "Elige un directorio de entorno Python, Anaconda o Conda",
      pythonEnvironmentBrowse: "Elegir carpeta",
      pythonEnvironmentUse: "Usar entorno",
      pythonEnvironmentSaving: "Aplicando…",
      pythonEnvironmentSaved: "Aplicado",
      envEmpty: "Actualiza para detectar entornos locales.",
      envStatusReady: "Disponible",
      envStatusWarning: "Requiere revisión",
      envStatusMissing: "No detectado",
      envVersion: "Versión",
      envPath: "Ruta",
      envUnknownVersion: "No informada",
      envNotOnPath: "No está en PATH",
      envInstallInChat: "Instalar con Chat",
      envCategories: { python: "Ejecución", jupyter: "Cuadernos", matlab: "Cálculo numérico", node: "MCP", uv: "MCP / Python", tesseract: "Procesamiento de documentos", pdftoppm: "Procesamiento de documentos", latex: "Composición tipográfica" },
      envExecutableWarning: "Se encontró el ejecutable, pero la comprobación de versión no terminó.",
      envAvailable: "El entorno de ejecución está disponible.",
      envMissingInstallable: (label) => `No se detectó ${label}. Abre Chat para instalarlo y verificarlo.`,
      envMissing: (label) => `No se detectó ${label}.`,
      updateMsgNewVersion: (version) => `Nueva versión disponible: v${version}`,
      updateMsgUpToDate: "Tienes la versión más reciente",
      updateMsgDownloading: "Descargando el instalador",
      updateMsgInstalled: "Actualización instalada. Reinicia para aplicarla.",
      updateMsgNoUpdateToInstall: "No hay ninguna actualización para instalar",
      updateDownloaded: (size) => `${size} descargados`,
      previewConfigPath: "Vista previa en navegador: la configuración de Tauri no está cargada",
      previewDisplayName: "Usuario de prueba",
      previewSubscriptionName: "Plan de equipo",
      previewSubscriptionDescription: "Datos de vista previa en navegador",
      previewStandardGroupDescription: "Grupo estándar",
      previewUsageType: "Consumo",
      previewSystemPrompt: "# System\nModo de vista previa: Tauri no está conectado, así que el prompt del sistema real no está disponible.\n\n# Environment context\n - Model: MiniMax-M3\n - Working directory: browser preview\n\n# Desktop Chat\nFull tool registry: enabled.",
      previewUserPrompt: "Modo de vista previa: este panel muestra el último prompt de usuario enviado desde el compositor de Chat.",
      previewUserPromptSurface: "Chat",
    },
    providers: {
      currentModelFallback: "Sin seleccionar",
      modelServiceTitle: "Servicio de modelos",
      modelSync: "Sincronizar modelos",
      modelSyncing: "Sincronizando…",
      executorModel: "Modelo de ejecución",
      transportResponses: "Responses API",
      transportChat: "Chat API",
      transportHint: "Probar conexión comprueba qué API se admite; las no admitidas recurren automáticamente a la alternativa.",
      reviewerModel: "Modelo de revisión",
      reviewEnabled: "Revisor automático",
      reviewEnabledOn: "Activado",
      reviewEnabledOff: "Desactivado",
      reviewEnabledHint: "El Ejecutor solo solicita una revisión independiente cuando es necesaria, por ejemplo, para comprobar que los cambios en el código, la interfaz o un artículo cumplen tus requisitos.",
      reviewerModelOff: "Desactivar modelo de revisión",
      reviewMode: "Modo de revisión",
      reviewModeThread: "Revisor residente (predeterminado)",
      reviewModeOneshot: "Revisión única",
      reviewModeThreadHint: "El Revisor conserva su conversación, recibe solo lo que cambió en cada ronda y revisa él mismo los archivos del proyecto con herramientas de solo lectura",
      reviewModeOneshotHint: "Sin estado en cada ronda: toda la evidencia se envía de una vez y no se usan herramientas; elígelo si el modelo de revisión no puede llamar herramientas",
      modelSyncAfterLogin: "Sincroniza los modelos tras iniciar sesión",
      currentExecutor: (model) => `Ejecutor actual: ${model}`,
      currentReviewer: (model) => ` · Revisor: ${model}`,
      reviewerOff: " · Revisor: desactivado",
      modelSyncingStatus: "Sincronizando modelos",
      modelSynced: (count) => `${count} modelos sincronizados`,
      modelSyncAfterLoginStatus: "Los modelos se sincronizarán automáticamente tras iniciar sesión",
      sectionAuxiliaryModels: "Modelos auxiliares",
      sectionLiteratureServices: "Búsqueda de literatura",
      sectionWebSearchServices: "Búsqueda web y comunidad",
      sectionWebSearchServicesSub: "La búsqueda de DeepSeek usa tu cuenta de SomniQ. Disponible en Go, Plus, Pro y Qianyan (千研); 1 crédito por búsqueda con resultados, usando primero la asignación mensual.",
      summaryModel: "Modelo de resúmenes",
      summaryModelHint: "Resume las conversaciones. El modelo se elige automáticamente por defecto.",
      retrievalCardModel: "Modelo de fichas de recuperación",
      retrievalCardModelHint: "Extrae conceptos clave de los PDF. Por defecto usa el modelo del ejecutor.",
      retrievalCardFollowExecutor: "Seguir al ejecutor",
      testTesting: TEST_TESTING_LABEL.es,
      fieldConfigFile: "Archivo de configuración",
      openalexGatewayHint: "Integrado en SomniQ; no requiere API key",
      scopusSchoolRouteHint: "Tras iniciar sesión, las búsquedas en Scopus usan la ruta institucional de SomniQ",
      fieldWebProxyUrl: "Proxy web de investigación",
      webProxyHint: "Opcional; déjalo vacío para acceso directo",
      webProxyPlaceholder: "Por ejemplo, http://127.0.0.1:10808",
      presetCustom: "Personalizado / manual",
      presetOfficial: "Oficial",
      presetHints: {
        anthropic: "Anthropic",
        openaiCompatible: "Compatible con OpenAI",
        googleOpenAiCompatible: "Google compatible con OpenAI",
        zhipu: "Zhipu",
        minimax: "MiniMax",
        moonshot: "Moonshot",
        deepseek: "DeepSeek",
        dashscope: "DashScope",
        ark: "Ark",
        openai: "OpenAI",
        google: "Google",
        anthropicCompatible: "Compatible con Anthropic",
      },
      managedModelServerLabel: "Servidor de modelos gestionado",
      summaryAutoLabel: "Automático",
      summaryOffLabel: "Desactivado",
      protocolOpenAiCompatible: "Compatible con OpenAI",
      automaticPlaceholder: "Automático",
      previewMode: "Modo de vista previa",
    },
    profile: {
      signedOut: "Sin sesión iniciada",
      avatarChoose: "Elegir avatar",
      avatarChange: "Cambiar avatar",
      avatarRemove: "Quitar",
      avatarProcessing: "Procesando…",
      avatarUnsupported: "Elige una imagen PNG, JPG o WebP válida.",
      avatarTooLarge: "La imagen no puede superar los 10 MB.",
      avatarSaveFailed: "No se pudo guardar el avatar localmente. Revisa los permisos de almacenamiento de la app.",
      statsUnavailable: "Las estadísticas de actividad local no están disponibles.",
      statsRefreshFailed: "No se pudo actualizar. Se muestran las últimas estadísticas cargadas. Se reintentará automáticamente.",
      accountRefreshFailed: "No se pudo actualizar la cuenta.",
      utcDays: "Los días se cuentan en UTC",
      less: "Menos",
      more: "Más",
      insightTurns: "Turnos de conversación",
      insightDays: "Días activos",
      modelsTitle: "Uso de modelos",
      modelsHint: "Los seis modelos más usados, ordenados por tokens acumulados.",
      modelsEmpty: "Aún no hay uso de modelos registrado.",
      modelTurns: (n) => `${n.toLocaleString("es-ES")} turnos`,
      tokenUnit: "tokens",
      days: (n) => `${n} d`,
      activityTitle: "Actividad de tokens",
      modeDaily: "Diario",
      recentUsage: (days) => `Últimos ${days} días`,
      usagePeriod: "Intervalo",
      customPeriod: "Fechas personalizadas",
      startDate: "Fecha inicial",
      endDate: "Fecha final",
      invalidPeriod: "Elige fechas válidas con el inicio igual o anterior al fin.",
      emptyPeriod: "No hay uso registrado en este intervalo.",
      cacheRate: "Aciertos de caché",
      cacheHint: "Tokens leídos de la caché entre todos los tokens de entrada, incluidas lecturas y escrituras. Sin datos de entrada se muestra —.",
      modeWeekly: "Semanal",
      modeCumulative: "Acumulado",
      activityChartHint: "Pasa el cursor para ver los valores; enfoca el gráfico y usa las flechas para moverte entre fechas.",
      activityEmpty: "Aún no hay actividad. Empieza una conversación para verla aquí.",
      activitySince: (date) => `Desde ${date}`,
      insightsTitle: "Resumen de actividad",
      insightReasoning: "Esfuerzo de razonamiento más usado",
      insightSkills: "Skills exploradas",
      insightTools: "Llamadas a herramientas",
      topSkillsTitle: "Skills más usadas",
      topSkillsEmpty: "Aún no hay invocaciones de skills registradas.",
      skillRunsTitle: "Ejecuciones",
      unavailable: "Sin datos",
      metaHint: "Aún no hay actividad legible de skills o herramientas. La actividad registrada aparecerá automáticamente.",
      loading: "Cargando…",
      compactBillions: (value) => `${value} mil M`,
      compactMillions: (value) => `${value} M`,
      compactThousands: (value) => `${value} K`,
      compactHundredMillions: (value) => `${value} cientos de millones`,
      compactTenThousands: (value) => `${value} decenas de miles`,
    },
    mail: {
      desktopOnly: "Conecta cuentas de correo en la app de escritorio.",
      connected: "Conectado",
      notConnected: "Sin conectar",
      accountSummaryEmpty: "Ningún buzón conectado",
      accountSummary: (connected, total) => `${connected}/${total} cuentas conectadas`,
      connectedCount: (count) => `${count} conectadas`,
      oauthTitle: "Recomendado para Gmail / Outlook",
      oauthSub: "Inicia sesión con tu proveedor; no uses una contraseña normal en el formulario IMAP de abajo.",
      connecting: "Conectando…",
      genericTitle: "IMAP/SMTP genérico",
      genericSub: "Detecta los servidores y conéctate con un código de autorización o una contraseña de aplicación.",
      emailAddress: "Dirección de correo",
      displayName: "Nombre visible",
      displayNamePlaceholder: "Se muestra al enviar",
      discoverTitle: "Detectar IMAP/SMTP",
      discoverUsed: (source, notes) => `Usando: ${source}${notes.length > 0 ? ` · ${notes.join(" ")}` : ""}`,
      discovering: "Detectando…",
      discover: "Detectar automáticamente",
      defaultEmail: "Por defecto, la dirección de correo",
      passwordPlaceholder: "Contraseña o contraseña de aplicación",
      enableSmtp: "Activar envío SMTP",
      enableSmtpSub: "Si está desactivado, Chat solo puede leer y organizar el correo.",
      defaultImapUser: "Por defecto, el usuario IMAP",
      reuseImapPassword: "Déjalo vacío para reutilizar la contraseña IMAP",
      testTesting: TEST_TESTING_LABEL.es,
      testConnection: "Probar conexión",
      connectMailbox: "Conectar buzón",
      connectedAccounts: "Cuentas conectadas",
      disconnect: "Desconectar",
      noConnectedAccounts: "No hay cuentas de correo conectadas.",
      emailRequired: "Introduce primero una dirección de correo.",
      gmailNotice: "Usa el inicio de sesión de Gmail de arriba; IMAP genérico requiere IMAP activado y una contraseña de aplicación.",
      outlookNotice: "Usa el inicio de sesión de Outlook de arriba; Outlook / Microsoft 365 no admiten conexiones con contraseña.",
      neteaseNotice: "Activa IMAP/SMTP en el correo web de NetEase y usa un código de autorización de cliente. Si aparece Unsafe Login, completa la verificación de seguridad del correo web.",
      providerApiBadge: "API del proveedor",
      continueWithGmail: "Continuar con Gmail",
      continueWithOutlook: "Continuar con Outlook",
      mailboxConnectedMessage: "Buzón conectado.",
      incomingImapTitle: "IMAP entrante",
      outgoingSmtpTitle: "SMTP saliente",
      fieldHost: "Host",
      fieldPort: "Puerto",
      fieldSecurity: "Seguridad",
      fieldUsername: "Usuario",
      fieldPassword: "Contraseña",
      disconnectedSuffix: " · desconectado",
      securityNoneOption: "Ninguna / puente local",
    },
    remote: {
      title: "Control remoto",
      subtitle: "El acceso remoto requiere aprobación en este dispositivo.",
      tabRemote: "Control remoto",
      tabCapabilities: "Capacidades de este dispositivo",
      phoneDevice: "Teléfono",
      computerDevice: "Ordenador",
      pairingFlowTitle: "Añadir un dispositivo",
      refreshing: "Actualizando…",
      enabled: "Activado",
      disabled: "Desactivado",
      enabledDescription: "Empareja con un código QR en el teléfono o con un código de conexión en un ordenador.",
      disabledDescription: "Se activa automáticamente al añadir un dispositivo.",
      addDevice: "Añadir dispositivo",
      addDeviceAction: "Añadir",
      addDeviceDescription: "Crea una invitación o usa el código de conexión de otro dispositivo.",
      creatingInvitation: "Creando invitación…",
      refreshPairing: "Actualizar código QR de emparejamiento",
      refreshingPairing: "Actualizando código QR…",
      disable: "Desactivar control remoto",
      disabling: "Desactivando…",
      endpointIdentity: "Este dispositivo",
      pairingTitle: "El emparejamiento requiere aprobación explícita en este dispositivo",
      pairingDescription: "Solo se conceden los permisos que apruebes.",
      pairingExpires: (time) => `Este código QR de emparejamiento caduca ${time}.`,
      waitingForDevice: "Escanéalo con un teléfono o usa el código de abajo en un ordenador y apruébalo aquí.",
      thisDevice: "Este dispositivo",
      renameDevice: "Renombrar",
      renameDeviceHint: "Se muestra en los dispositivos emparejados y en la lista de dispositivos web.",
      renameSave: "Guardar",
      renameCancel: "Cancelar",
      renameDone: "Nombre actualizado y sincronizado con la web.",
      pairingRequestArrived: "Un dispositivo solicita conectarse. Revisa los detalles de abajo antes de decidir.",
      pairingExpired: "El código de conexión caducó. Genera uno nuevo.",
      identityResetTitle: "La pasarela ya no reconoce este dispositivo",
      identityResetBody: (count) =>
        `La pasarela aún conserva un registro de este ordenador, pero la credencial local ya no coincide, así que reconectar requiere una identidad nueva. Restablecerla descarta ${count === 1 ? "el dispositivo emparejado" : `los ${count} dispositivos emparejados`} actualmente (habrá que emparejar cada uno de nuevo) y no se puede deshacer.`,
      identityResetConfirm: "Restablecer identidad y volver a emparejar",
      identityResetCancel: "Ahora no",
      identityResetDone: "Se emitió una nueva identidad remota. Vuelve a emparejar cada dispositivo con QR o código de conexión.",
      pairingCodeTitle: "¿Sin cámara? Usa un código de conexión",
      pairingCodeDescription: "Pégalo en el cuadro de emparejamiento web y apruébalo en este dispositivo.",
      pairingCodeLabel: "Código de conexión de un solo uso",
      copyPairingCode: "Copiar código",
      pairingCodeCopied: "Código copiado. Después de pegarlo en la web, aún tendrás que aprobarlo en este ordenador.",
      joinDeviceTitle: "Unirse con un código de conexión",
      joinDeviceDescription: "Pega el código de otro dispositivo y espera su aprobación.",
      pasteConnectionCodeHere: "Pega aquí el código de conexión",
      claimInvitation: "Conectar",
      waitingForApprovalThenAuto: "Esperando aprobación; después el emparejamiento terminará automáticamente…",
      connectionCompleted: "Dispositivo conectado. Estableciendo una conexión segura.",
      joinApprovalExpired: "La aprobación del emparejamiento caducó. Envía un nuevo código de conexión.",
      joinPreviewOnly: "El modo de vista previa no envía un emparejamiento real.",
      joinRequestSent: "Solicitud enviada. El emparejamiento terminará automáticamente cuando el dispositivo que invita lo apruebe.",
      pairingRequest: "Dispositivo pendiente de aprobación",
      requestedBy: "Permisos solicitados",
      approvePairing: "Aprobar emparejamiento",
      approvingPairing: "Aprobando…",
      discardPairing: "Descartar código QR",
      discardingPairing: "Descartando…",
      pairingPreview: "La vista previa en navegador muestra un QR de ejemplo y no crea una conexión real.",
      devicesTitle: "Dispositivos conectados",
      devicesSummary: (active, paired) => `${active} activos / ${paired} registros de emparejamiento`,
      noDevices: "Aún no hay dispositivos. Elige Añadir para emparejar uno.",
      paired: "Emparejado",
      revoked: "Revocado",
      fingerprint: "Huella del dispositivo",
      permissions: "Acciones permitidas",
      pairedAt: "Emparejado el",
      lastSeen: "Última conexión",
      never: "Nunca conectado",
      revoke: "Revocar",
      revokePrompt: "Revocar elimina de inmediato el acceso remoto de este dispositivo.",
      revokeConfirm: "Confirmar revocación del dispositivo",
      cancel: "Cancelar",
      revoking: "Revocando…",
      loadFailed: "No se pudo cargar el estado del control remoto.",
      enabledPreview: "Vista previa en navegador: el estado del agente remoto es simulado y no se abre ninguna conexión.",
      transportSecureFallback: "Segura",
      statusColumnHeader: "Estado",
      systemColumnHeader: "Sistema",
      online: "En línea",
      offline: "Sin conexión",
      connect: "Conectar",
      scopeLabels: {
        read_project_state: "Estado del proyecto",
        read_task_timeline: "Cronología de tareas",
        send_chat_messages: "Ver, continuar y ejecutar tareas de chat del escritorio",
        stop_runs: "Detener ejecuciones",
        read_review_conclusions: "Conclusiones de revisión",
        compute_jobs: "Intercambiar y ejecutar trabajos de cómputo",
      },
    },
    localCapabilities: {
      loading: "Cargando las capacidades de este dispositivo…",
      title: "Capacidades de este dispositivo",
      subtitle: "Este dispositivo · Guardado automático",
      badgeAccepting: "Aceptando trabajos",
      badgeLocalOnly: "Solo local",
      maxParallelJobsLabel: "Máximo de trabajos en paralelo",
      detectingCapabilities: "Detectando capacidades locales",
      acceptRemoteJobsTitle: "Aceptar trabajos de código remotos de dispositivos de confianza",
      acceptRemoteJobsDesc: "Solo dispositivos de confianza; si está desactivado, solo se ejecutan trabajos locales.",
      acceptBatchJobsTitle: "Unirse al grupo multimáquina",
      acceptBatchJobsDesc: "Los equipos emparejados con el complemento Multimáquina pueden enviar aquí fragmentos de sus lotes. Requiere el interruptor anterior; si está desactivado, solo se aceptan trabajos remotos sueltos.",
      ownerPolicyTitle: "Cuándo prestar este equipo",
      ownerPolicyDesc: "Los fragmentos de otros equipos siempre se ejecutan con prioridad baja y usan como máximo el 80 % de la memoria. Con «Solo en reposo», empiezan tras 5 minutos sin teclado ni ratón y se devuelven en cuanto vuelves (en Linux no se puede saber el tiempo de reposo, así que cuenta como «en cualquier momento»).",
      ownerPolicyLowPriority: "En cualquier momento (prioridad baja)",
      ownerPolicyIdleOnly: "Solo en reposo",
      pauseOnBatteryTitle: "Pausar con batería",
      pauseOnBatteryDesc: "Con el portátil desenchufado no acepta fragmentos nuevos y devuelve los que estén en curso.",
      acceptRemoteAgentChatsTitle: "Permitir que dispositivos de confianza conversen con el agente de este dispositivo",
      acceptRemoteAgentChatsDesc: "Los dispositivos de confianza usan proyectos, modelos y herramientas locales con los permisos de este dispositivo.",
      acceptImageHelpTitle: "Generar imágenes para otros usuarios",
      acceptImageHelpDesc: "Al activarlo, las solicitudes de usuarios no emparejados se ejecutan automáticamente hasta que lo desactives. Usa la cuenta y la cuota de ChatGPT de este dispositivo; los resultados quedan en su historial de chat. Desactivado por defecto.",
      preferImageHelpTitle: "Pedir a otros usuarios que generen imágenes",
      preferImageHelpDesc: "Prefiere ayudantes en línea; si no hay ninguno, recurre a la cuenta local. Si está desactivado, prefiere la cuenta local.",
      imageAssistRosterTitle: "Usuarios en línea para ayudar",
      imageAssistRosterDesc: "Consulta la disponibilidad. Los usuarios son anónimos por defecto; la ubicación solo aparece si la comparten.",
    },
    memoryExplorer: {
      layerNames: {
        l0: "Sesiones de referencia",
        l1: "Átomos de investigación",
        l2: "Episodios de investigación",
        l3: "Perfil de investigación",
      },
      collapseFull: "Contraer",
      expandFull: "Ver entrada completa",
      contextLabel: "Contexto",
      artifactsLabel: "Artefactos",
      sourceEventsLabel: "Eventos de origen",
      knowledgeUpdateLabel: "Actualización de conocimiento",
      supersedes: "Reemplaza a",
      sourceSessionLabel: "Sesión de origen",
      noSourceSessionRecorded: "No hay sesión de origen registrada",
      cancel: "Cancelar",
      edit: "Editar",
      delete: "Eliminar",
      deleteConfirm: "¿Eliminar esta memoria derivada? La sesión de referencia de SomniQ no se elimina.",
      title: "Biblioteca de memoria de investigación",
      subtitle: "Consulta la memoria del proyecto y sus conversaciones de origen.",
      loadingEllipsis: "Cargando…",
      refreshLibrary: "Actualizar biblioteca",
      memoryLayersAriaLabel: "Capas de memoria",
      searchPlaceholder: "Busca hechos, conclusiones o conversaciones",
      clear: "Borrar",
      search: "Buscar",
      somePartialUnavailable: "Algunas capas no están disponibles",
      searchResults: "Resultados de búsqueda",
      resultsCount: (count) => `${count} resultados`,
      noMatchingMemories: "No se encontraron memorias coincidentes.",
      layerEmptyContent: "Esta capa aún no tiene contenido.",
      loadedLabel: "Cargado",
      entriesPerLayerNote: (limit) => `se muestran las ${limit} entradas más recientes por capa; busca para ver contenido más antiguo`,
    },
    memoryRecallPreview: {
      layerLabel: {
        R3: "Perfil del proyecto",
        R1: "Átomos de investigación",
        R2: "Episodios de investigación",
        R0: "Sesiones de referencia",
      },
      reasonLabel: {
        duplicate: "Duplicado",
        budget: "Fuera de presupuesto",
        not_standing: "No residente",
      },
      matchLabel: "coincidencia",
      title: "Vista previa de recuperación",
      subtitle: "Previsualiza la memoria recuperada sin enviar una conversación.",
      queryPlaceholder: "p. ej., cuál fue el p95 la última vez",
      queryAriaLabel: "Consulta de vista previa de recuperación",
      assembling: "Componiendo…",
      previewRecall: "Previsualizar recuperación",
      charsInjected: "caracteres inyectados",
      budgetAllocationAriaLabel: "Asignación de presupuesto",
      injectionLayersTitle: "Capas inyectadas",
      injectionLayersSubtitle: "Caracteres usados / presupuesto · inyectados / candidatos",
      charsUnit: "caracteres",
      injectedCountLabel: (kept, candidates) => `${kept} / ${candidates} inyectados`,
      sharedRemainingBudget: "Presupuesto restante compartido",
      nothingRecalled: "No se recuperó nada; no se inyectaría ninguna sección de memoria.",
      injected: "Inyectados",
      dropped: "Descartados",
      nothingDropped: "No se descartó nada.",
      hide: "Ocultar",
      raw: "Sin procesar",
    },
    memory: {
      exportedTo: (path) => `Exportado a ${path}`,
      unavailable: "no disponible",
      loadingStatus: "cargando",
      pending: "Pendientes",
      refresh: "Actualizar",
      cancel: "Cancelar",
      exportMemory: "Exportar memoria",
    },
    nav: {
      labels: {
        profile: "Perfil",
        general: "General",
        account: "Cuenta y uso",
        models: "Servicio de modelos",
        memory: "Memoria inteligente",
        vault: "Cuentas y permisos",
        mail: "Correo",
        remote: "Control remoto",
        environment: "Entorno",
        about: "Acerca de y entorno",
        update: "Actualizar",
      },
      groupLabels: { personal: "Personal", integration: "Modelos e integración", system: "Sistema" },
      misc: { back: "Volver a la app" },
    },
  },
};
