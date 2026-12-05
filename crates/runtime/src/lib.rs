// Bundled ARIS skills compiled in from assets/skills/ via build.rs
include!(concat!(env!("OUT_DIR"), "/bundled_skills.rs"));

pub mod agent_control;
pub mod agent_trace;
mod atomic_file;
pub mod background_log;
mod bash;
pub mod bulk_job;
mod cache;
mod change_ledger;
pub mod client_identity;
mod compact;
mod config;
mod conversation;
pub mod docx;
pub mod document_export;
pub mod document_safety;
pub mod event_sink;
mod evidence_ledger;
mod execution_context;
mod file_ops;
mod focus_trace;
mod hooks;
mod hot_memory;
mod json;
mod knowledge_memory;
mod lesson_memory;
pub mod literature;
pub mod paper_reading;
pub mod figures;
pub mod paper_evidence;
pub mod paper_guide;
mod managed_job;
mod mcp;
mod mcp_client;
mod mcp_health;
mod mcp_stdio;
mod oauth;
mod paths;
pub mod pdf_render;
mod pdf_text;
mod permissions;
pub mod plugins;
mod process;
mod process_registry;
mod project_activity;
mod project_goal;
mod project_intent;
mod prompt;
mod remote;
mod reports;
mod research_memory;
mod research_memory_v2;
mod retrieval_guard;
pub mod review_workflow;
pub mod review_workflow_driver;
pub mod sandbox;
mod session;
mod session_index;
pub mod skill_registry;
pub mod team;
mod task_plan;
mod tool_outcome;
mod tool_recovery;
pub mod ui_lang;
mod tool_output_artifact;
mod tool_result_projection;
mod usage;

pub use atomic_file::{
    with_path_lock, write_replace as write_file_atomically,
    write_replace_unlocked as write_file_atomically_while_locked,
};
pub use pdf_text::{
    extract_pdf_text_from_bytes, extract_pdf_text_with_quality, PdfExtractionMetadata,
    PdfTextExtraction, PdfTextQuality,
};
pub use bash::{
    adopted_background_note, apply_windows_utf8_env, background_pipe_note, execute_bash,
    execute_bash_with_cancel,
    execute_bash_with_cancel_and_progress, resolve_foreground_shell_timeout_ms, BashCommandInput,
    BashCommandOutput, BACKGROUND_PIPE_NOTE, BACKGROUND_PIPE_TRUNCATED_NOTE,
};
pub use client_identity::{
    client_outdated_error, client_outdated_message, client_user_agent, CLIENT_OUTDATED_CODE,
    CLIENT_VERSION,
};
pub use cache::{extract_bundle, extraction_report, ExtractionError, ExtractionReport};
pub use change_ledger::{
    change_ledger_root_for_path, change_ledger_root_from_env, compare_and_replace_text_file,
    file_changes_for_turn, file_snapshot_content_for_workspace, get_file_change,
    get_file_change_for_workspace, list_file_changes, list_file_changes_for_workspace,
    record_text_file_change, revert_file_change, FileChangeGetInput, FileChangeGetOutput,
    FileChangeListInput, FileChangeListOutput, FileChangeOperation, FileChangeRecord,
    FileChangeRevertInput, FileChangeRevertOutput, FileChangeStatus, FileMutationContext,
    FileSnapshot,
};
pub use compact::{
    estimate_session_tokens, estimate_text_tokens, format_compact_summary,
    get_compact_continuation_message, should_compact, CompactionConfig, CompactionResult,
    CompactionSource, CompactionSummarySource, CompactionTokenEstimateSource,
};
pub use config::{
    ConfigEntry, ConfigError, ConfigLoader, ConfigSource, McpClaudeAiProxyServerConfig,
    McpConfigCollection, McpOAuthConfig, McpRemoteServerConfig, McpSdkServerConfig,
    McpServerConfig, McpStdioServerConfig, McpTransport, McpWebSocketServerConfig, OAuthConfig,
    ResolvedPermissionMode, RuntimeConfig, RuntimeFeatureConfig, RuntimeHookConfig,
    ScopedMcpServerConfig, CLAUDE_CODE_SETTINGS_SCHEMA_NAME,
};
pub use conversation::{
    assistant_text_from_turn_summary, auto_compaction_threshold_from_env,
    autonomous_max_turn_duration_from_env, autonomous_max_turn_iterations_from_env,
    is_inter_agent_message, max_turn_duration_from_env, max_turn_iterations_from_env,
    soft_checkpoint_context_ratio_from_env, soft_checkpoint_token_growth_ratio_from_env,
    soft_checkpoint_tool_call_interval_from_env, strip_trailing_internal_continuation_messages,
    ApiClient, ApiRequest, AssistantEvent, AutoCompactionEvent, ConversationRuntime,
    DynamicToolRouting, RuntimeError, StaticToolExecutor, ToolError, ToolExecution, ToolExecutor,
    ToolInvocation, ToolMedia, ToolOutput, TurnInput, TurnInputSource, TurnSummary,
};
pub use event_sink::{
    epoch_secs_now, iso8601_from_epoch_secs, now_iso8601, today_iso, CompactionPhase, EventSink,
    EventType, JsonlEventSink, MetaLoggingLevel, NoopEventSink, RuntimeEvent, TeeEventSink,
    TurnOutcome,
};
pub use evidence_ledger::{
    evidence_guard_mode, EvidenceGuardMode, NO_NEW_EVIDENCE_BLOCK_CALLS,
    NO_NEW_EVIDENCE_NUDGE_CALLS,
};
pub use execution_context::{
    active_project_execution_context,
    execution_current_dir, execution_env_var_os, with_project_execution_context,
    ProjectExecutionContext,
};
pub use file_ops::{
    abort_large_write, append_file, append_file_with_context, append_file_with_context_expected,
    append_write_chunk, begin_large_write, cleanup_stale_large_writes_at, commit_large_write,
    content_revision, decode_process_text, edit_file, edit_file_with_context,
    edit_file_with_context_expected, file_revision, glob_search,
    grep_search, multi_edit_file, multi_edit_file_with_context,
    multi_edit_file_with_context_expected, parse_image_tool_output, read_file,
    read_file_with_images, recover_pending_batch_writes_at, write_file, write_file_with_context,
    write_file_with_context_expected, write_files_with_context_expected, AppendFileOutput,
    BatchWriteOutput, BatchWriteRecoveryOutput, BatchWriteRequest, EditContextWindow,
    EditFileOutput, FileChange, FileRevisionConflictError, GlobSearchOutput, GrepSearchInput,
    GrepSearchOutput, LargeWriteAbortOutput, LargeWriteBeginOutput, LargeWriteChunkOutput,
    MultiEditOperation, MultiEditOutput, MultiEditValidationError, MultiEditValidationIssue,
    ReadFileOutput, ReadFileResult, ReadImageOutput, StagedWriteCleanupOutput, StructuredPatchHunk,
    TextFilePayload, WriteFileOutput, ABSENT_FILE_REVISION, DEFAULT_STAGED_WRITE_MAX_AGE,
    MAX_FILE_TOOL_PAYLOAD_BYTES,
};
pub use focus_trace::{
    FocusSignals, RABBIT_HOLE_ERROR_REPEATS, RABBIT_HOLE_FILE_REPEATS,
    RABBIT_HOLE_RENUDGE_TOOL_CALLS, RABBIT_HOLE_TOOL_CALLS,
};
pub use hooks::{HookEvent, HookRunResult, HookRunner};
pub use hot_memory::{
    add_hot_memory, approve_pending, hot_memory_dir, knowledge_memory_dir, list_pending,
    list_pending_for_scope, load_hot_memory, load_hot_memory_for_migration,
    memory_write_approval_enabled, new_pending_write, project_scope, reject_pending,
    remove_hot_memory, render_hot_memory_prompt, replace_hot_memory, stage_memory_write,
    HotMemoryEntry, HotMemorySnapshot, HotMemoryTarget, PendingMemoryWrite,
};
pub use knowledge_memory::{
    load_knowledge_memory_catalog, migrate_legacy_knowledge_memory, render_knowledge_memory_prompt,
    KnowledgeMemoryEntry,
};
pub use literature::{
    canonical_record_id, literature_root_for, normalized_record_title, open_literature_store_at,
    render_attachment_stem, search_run_id_for_saved_search, CanonicalRecord, CanonicalRecordUpsert,
    CitationLocator, DecisionActor, EvidenceCard, EvidenceStrength, LegacyImportReport,
    LibraryAnnotation, LibraryAttachment, LibraryCollection, LibraryCreator, LibraryFullTextStatus,
    LibraryItem, LibraryItemRelation, LibraryItemRelations, LibraryItemSnapshot,
    LibraryModelSnapshot, LibraryNote, LibraryPreferences, LibraryRelationSnapshot,
    LibrarySavedSearch, LibrarySearchCondition, LibrarySpecialCollection, LibraryTag,
    LiteratureStore, RankingSignals, RawArtifact, RecordFieldConflict, RecordIdentifiers,
    RecordObservation, RecordProvenance, ScreenDecision, ScreeningOutcome, SearchCoverage,
    SearchProtocol, SearchProtocolDraft, SearchQueryVariant, SearchRecordRank, SearchRun,
    SearchRunStatus, SourceAttempt, SourceAttemptStatus, DEFAULT_ATTACHMENT_NAME_TEMPLATE,
    LITERATURE_DIRECTORY, LITERATURE_SCHEMA_VERSION, SEARCH_RUN_SAVED_SEARCH_PREFIX,
};
pub use mcp::{
    mcp_server_signature, mcp_tool_name, mcp_tool_prefix, normalize_name_for_mcp,
    scoped_mcp_config_hash, unwrap_ccr_proxy_url,
};
pub use mcp_health::{mcp_server_health, record_mcp_server_health, McpServerHealth};
pub use mcp_client::{
    McpClaudeAiProxyTransport, McpClientAuth, McpClientBootstrap, McpClientTransport,
    McpRemoteTransport, McpSdkTransport, McpStdioTransport,
};
pub use mcp_stdio::{
    spawn_mcp_stdio_process, JsonRpcError, JsonRpcId, JsonRpcRequest, JsonRpcResponse,
    ManagedMcpTool, McpInitializeClientInfo, McpInitializeParams, McpInitializeResult,
    McpInitializeServerInfo, McpListResourcesParams, McpListResourcesResult, McpListToolsParams,
    McpListToolsResult, McpReadResourceParams, McpReadResourceResult, McpResource,
    McpResourceContents, McpServerManager, McpServerManagerError, McpStdioProcess, McpTool,
    McpToolCallContent, McpToolCallParams, McpToolCallResult, UnsupportedMcpServer,
};
pub use oauth::{
    clear_oauth_credentials, code_challenge_s256, credentials_path, generate_pkce_pair,
    generate_state, load_oauth_credentials, loopback_redirect_uri, parse_oauth_callback_query,
    parse_oauth_callback_request_target, save_oauth_credentials, OAuthAuthorizationRequest,
    OAuthCallbackParams, OAuthRefreshRequest, OAuthTokenExchangeRequest, OAuthTokenSet,
    PkceChallengeMethod, PkceCodePair,
};
pub use paths::{
    canonicalize, command_exists, migrate_legacy_project_runtime_dirs, plain_path,
    project_agent_store_dir_from_env, project_run_state_dir_from_env, project_runtime_dir_for,
    project_runtime_dir_from_env, project_sessions_dir_from_env, somniq_config_dir_from_env,
    workspace_root_from_env, AGENTS_DIR_NAME, ARIS_AGENT_STORE_DIR_ENV, ARIS_RUNTIME_ROOT_ENV,
    ARIS_RUN_STATE_DIR_ENV, ARIS_SESSIONS_DIR_ENV, ARIS_WORKSPACE_ROOT_ENV, CLAWD_AGENT_STORE_ENV,
    LEGACY_CLAUDE_DIR_NAME, LEGACY_CLAWD_AGENTS_DIR_NAME, RUN_STATE_DIR_NAME, SESSIONS_DIR_NAME,
    SOMNIQ_RUNTIME_DIR_NAME,
};
pub use permissions::{
    PermissionMode, PermissionOutcome, PermissionPolicy, PermissionPromptDecision,
    PermissionPrompter, PermissionRequest,
};
pub use process::{hidden_command, hidden_tokio_command, hide_window};
pub use process_registry::{
    background_service_key, configure_managed_tokio_command, managed_processes_snapshot,
    register_managed_process, register_owned_tokio_process, reusable_background_service,
    run_managed_command, run_managed_command_with_cancel,
    run_managed_command_with_cancel_and_progress, spawn_managed_background,
    spawn_managed_background_service, spawn_managed_background_with_rolling_log,
    terminate_all_managed_processes, terminate_managed_process_tree, unregister_managed_process,
    ManagedCommandOutput, ManagedCommandProgress, ManagedProcessGuard, ManagedProcessInfo,
    ManagedProcessKind,
};
pub use project_activity::{
    clear_project_activity, load_project_activity, project_activity_path, save_project_activity,
    update_project_activity_tracking, ProjectActivity, ProjectActivityContextCheckpoint,
    ProjectActivityDraft, ProjectActivityDrift, ProjectActivityDriftDraft,
};
pub use project_goal::{
    complete_project_goal, load_project_goal, pause_project_goal, project_brief, project_goal_path,
    render_project_goal_prompt, render_project_goal_report, replace_project_goal,
    resume_project_goal, start_project_goal, update_project_goal_progress,
    update_project_goal_verified_progress, ProjectBrief, ProjectGoal,
    ProjectGoalCriterionVerification, ProjectGoalDraft, ProjectGoalStatus,
};
pub use project_intent::{
    apply_project_intent_review, is_substantive_project_intent_text, load_project_intent,
    load_project_intent_state, project_intent_needs_review, project_intent_path,
    record_project_intent_observations, ProjectIntent, ProjectIntentDraft, ProjectIntentEvidence,
    ProjectIntentEvidenceRole, ProjectIntentObservation, ProjectIntentState, ProjectIntentStatus,
};
pub use prompt::{
    instruction_files_fingerprint, load_system_prompt, prepend_bullets, ContextFile,
    ProjectContext, PromptBuildError, SystemPromptBuilder, SYSTEM_PROMPT_DYNAMIC_BOUNDARY,
};
pub use remote::{
    inherited_upstream_proxy_env, no_proxy_list, read_token, upstream_proxy_ws_url,
    RemoteSessionContext, UpstreamProxyBootstrap, UpstreamProxyState, DEFAULT_REMOTE_BASE_URL,
    DEFAULT_SESSION_TOKEN_PATH, DEFAULT_SYSTEM_CA_BUNDLE, NO_PROXY_HOSTS, UPSTREAM_PROXY_ENV_KEYS,
};
pub use reports::{
    format_compact_report, format_cost_report, format_status_report, render_config_report,
    render_memory_report, StatusContext, StatusUsage,
};
pub use research_memory::{
    canonicalize_research_memory_text, is_research_memory_session_id, research_memory_db_path,
    ResearchMemoryAtom, ResearchMemoryCapture,
    ResearchMemoryCaptureDelivery, ResearchMemoryCard, ResearchMemoryDeadLetter,
    ResearchMemoryProfile, ResearchMemoryRebuild,
    ResearchMemoryRebuildSummary, ResearchMemoryRecall, ResearchMemorySnapshot,
    ResearchMemoryStats, ResearchMemoryStore, ResearchMemorySubject,
    RESEARCH_MEMORY_EXCLUDED_SESSION_PREFIXES, RESEARCH_MEMORY_EXTRACTOR_VERSION,
};
pub use research_memory_v2::{
    prefilter_v2, tool_episodes_for_turn, tool_trace_for_turn, ResearchMemoryV2Atom,
    ResearchMemoryV2Capture, ResearchMemoryV2Extraction, ResearchMemoryV2InlineWrite,
    ResearchMemoryV2Layer, ResearchMemoryV2Mode, ResearchMemoryV2OutboxItem,
    ResearchMemoryV2Prefilter, ResearchMemoryV2Promotion, ResearchMemoryV2Stats,
    ResearchMemoryV2Store, ToolEpisode, RESEARCH_MEMORY_V2_VERSION, TOOL_TRACE_FAILURE_MARKER,
};
pub use lesson_memory::{
    error_class, failure_is_informative, input_digest as lesson_input_digest,
    lesson_error_digest, fixed_failure_ids, last_turn_messages,
    lesson_request_body, lesson_turn_from_messages, parse_lesson_reply, render_recalled_lessons,
    LessonCall, LessonCleanup, LessonDraft, LessonGates, LessonJob, LessonStore, LessonTurn,
    LessonView, RecalledLesson,
    LESSON_SYSTEM_PROMPT,
};
pub use retrieval_guard::{performs_retrieval, RetrievalGuardCheckpoint};
pub use review_workflow::{
    acquire_run_lease, branch_for_review_count, create_review_workflow, delete_review_workflow,
    list_review_workflows, load_review_workflow, primary_library_ready, release_run_lease,
    rename_review_workflow, review_workflow_dir, save_review_workflow, workflow_session_id,
    ReviewCountBranch, ReviewSearchPlan, ReviewSearchQuery, ReviewWorkflowCreateInput,
    ReviewWorkflowRun, ReviewWorkflowSaveInput, ReviewWorkflowStage, ReviewWorkflowStageStatus,
    ReviewWorkflowStatus, ReviewWorkflowSummary, ReviewerGate, ReviewerGateStatus, RunLease,
    WorkflowActivityEntry, WorkflowActivityStatus, WorkflowArtifact, WorkflowBatchCheckpoint,
    WorkflowCoverage, WorkflowEvent, WorkflowSourceCoverage, REVIEW_WORKFLOW_PROTOCOL_VERSION,
    REVIEW_WORKFLOW_TEMPLATE_ID, REVIEW_WORKFLOW_TEMPLATE_VERSION, RUN_LEASE_TTL_SECS,
};
pub use review_workflow_driver::{
    apply_transition, branch_from_eligibility, enforce_scopus_review_document_type,
    has_enforced_scopus_review_document_type, next_step, review_search_plan_preflight_issues,
    scopus_review_query_issues, validate_scopus_query, ScopusSyntaxCheck, StageOutcome,
    StageOutput, StageTransition, WorkflowAction, WorkflowNext, WorkflowStep,
};
pub use session::{
    compact_session_event_log, compact_session_event_log_unlocked,
    session_manifest_logical_message_count, ContentBlock, ConversationMessage, EventLogCompaction,
    MessageRole, Session, SessionCompactionRecord, SessionError,
};
pub use session_index::{
    forget_indexed_session, index_session, pending_session_embedding_inputs, recent_session_messages, search_sessions,
    search_sessions_filtered, search_sessions_hybrid, session_index_reindex_state, session_recall_evidence,
    session_index_stats, session_search_date_millis, sessions_dir_from_env, sync_sessions_dir,
    upsert_session_message_embeddings, RecentSessionMessage, SessionBrowseEntry,
    SessionEmbeddingInput, SessionIndexReindexState, SessionIndexStats, SessionMessageEmbedding,
    SessionRecallEvidence, SessionSearchFilter, SessionSearchHit, SessionSearchMessage, SessionSearchResult,
};
pub use skill_registry::{
    activated_canonical_skill_name, registered_skill, RegisteredSkillResolution, SkillLifecycle,
    SkillRegistryEntry, SKILL_REGISTRY,
};
pub use tool_outcome::{
    classifies_failures, shell_output_reports_failure, tool_output_reports_failure,
};
pub use tool_output_artifact::{ToolOutputArtifact, TOOL_OUTPUT_ARTIFACT_THRESHOLD_CHARS};
pub use usage::{
    format_usd, pricing_for_model, ModelPricing, TokenUsage, UsageCostEstimate, UsageTracker,
};

/// Cross-platform home directory. Uses HOME on Unix, USERPROFILE on Windows.
#[must_use]
pub fn home_dir() -> String {
    std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .unwrap_or_else(|_| ".".into())
}

pub const ARIS_ENABLE_CLAUDE_SKILLS_ENV: &str = "ARIS_ENABLE_CLAUDE_SKILLS";
pub const SOMNIQ_PROJECT_DIR_NAME: &str = ".somniq";
/// Set by the host on a plugin's MCP server: its reviewed snapshot. Its
/// presence starts the server as a plugin process (cleared environment, its
/// data directory as working directory). Packages cannot set `SOMNIQ_*` keys.
pub const PLUGIN_ROOT_ENV: &str = "SOMNIQ_PLUGIN_ROOT";
/// The plugin's own writable directory, also set by the host.
pub const PLUGIN_DATA_ENV: &str = "SOMNIQ_PLUGIN_DATA";
/// Host instructions to the launcher, from the server's capability
/// declaration; the plugin process never sees them. Names of variables to
/// pass from this computer, comma-separated.
pub const PLUGIN_PASSTHROUGH_ENV: &str = "SOMNIQ_PLUGIN_PASSTHROUGH";
/// `required` when the server declared it needs the network: it then gets
/// the research proxy and certificate variables.
pub const PLUGIN_NETWORK_ENV: &str = "SOMNIQ_PLUGIN_NETWORK";
/// The registered project, when the server declared workspace access.
pub const PLUGIN_WORKSPACE_ENV: &str = "SOMNIQ_PLUGIN_WORKSPACE";
/// What the plugin process sees: the directory the run works in (the
/// project, or a work task's worktree), only when it declared workspace access.
pub const PLUGIN_WORKSPACE_ROOT_ENV: &str = "SOMNIQ_WORKSPACE_ROOT";
/// What the plugin process sees: the read-only copies of the workspace files
/// it declared, as approved.
pub const PLUGIN_FILES_ENV: &str = "SOMNIQ_PLUGIN_FILES";
/// What the plugin process sees when a panel of its package declares
/// `chat.events`: the outbox file it may append update lines to.
pub const PLUGIN_EVENTS_ENV: &str = "SOMNIQ_PLUGIN_EVENTS";
pub const SOMNIQ_PROJECT_TMP_DIR_NAME: &str = "tmp";

/// SomniQ user-level skills directory.
#[must_use]
pub fn aris_user_skills_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(home_dir())
        .join(".config")
        .join("SomniQ")
        .join("skills")
}

/// SomniQ project-level skills directory.
#[must_use]
pub fn aris_project_skills_dir(cwd: impl AsRef<std::path::Path>) -> std::path::PathBuf {
    somniq_project_dir(cwd).join("skills")
}

/// SomniQ project metadata and scratch directory.
#[must_use]
pub fn somniq_project_dir(cwd: impl AsRef<std::path::Path>) -> std::path::PathBuf {
    cwd.as_ref().join(SOMNIQ_PROJECT_DIR_NAME)
}

/// SomniQ-owned project-local temporary directory.
#[must_use]
pub fn somniq_project_tmp_dir(cwd: impl AsRef<std::path::Path>) -> std::path::PathBuf {
    somniq_project_dir(cwd).join(SOMNIQ_PROJECT_TMP_DIR_NAME)
}

/// HOME used by sandboxed commands when they need a writable project-local home.
#[must_use]
pub fn somniq_sandbox_home_dir(cwd: impl AsRef<std::path::Path>) -> std::path::PathBuf {
    somniq_project_tmp_dir(cwd).join("sandbox").join("home")
}

/// TMPDIR used by sandboxed commands.
#[must_use]
pub fn somniq_sandbox_tmp_dir(cwd: impl AsRef<std::path::Path>) -> std::path::PathBuf {
    somniq_project_tmp_dir(cwd).join("sandbox").join("tmp")
}

/// Legacy Claude Code user-level skills directory.
#[must_use]
pub fn claude_user_skills_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(home_dir())
        .join(".claude")
        .join("skills")
}

/// Legacy Claude Code project-level skills directory.
#[must_use]
pub fn claude_project_skills_dir(cwd: impl AsRef<std::path::Path>) -> std::path::PathBuf {
    cwd.as_ref().join(".claude").join("skills")
}

/// Whether ARIS should include legacy Claude Code skills in discovery.
///
/// ARIS keeps this as an explicit compatibility bridge so Claude Code skills do
/// not silently become part of the default ARIS skill namespace.
#[must_use]
pub fn legacy_claude_skills_enabled() -> bool {
    std::env::var(ARIS_ENABLE_CLAUDE_SKILLS_ENV)
        .ok()
        .map(|value| {
            matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(false)
}

/// Global interrupt flag set by SIGINT handler. Streaming loops check this
/// between chunks/iterations to allow Ctrl+C to interrupt long operations.
pub static INTERRUPTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[must_use]
pub fn is_interrupted() -> bool {
    INTERRUPTED.load(std::sync::atomic::Ordering::SeqCst)
}

pub fn clear_interrupt() {
    INTERRUPTED.store(false, std::sync::atomic::Ordering::SeqCst);
}

pub fn set_interrupt() {
    INTERRUPTED.store(true, std::sync::atomic::Ordering::SeqCst);
}

#[cfg(test)]
pub(crate) fn test_env_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
