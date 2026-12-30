import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ChangeEvent, type ReactNode } from "react";
import type { NewApiAccount } from "../api/tauri";
import { hasNativeBackend } from "../api/transport";
import type { ProfileStats } from "../types";
import { languageLocale, type Language } from "../language";
import {
  prepareProfileAvatar,
  ProfileAvatarError,
  useProfileAvatar,
  writeProfileAvatar,
} from "../profileAvatar";
import { SETTINGS_COPY, type SettingsProfileCopy } from "./i18n";
import { buildProfileActivitySeries, buildProfileHeatmap, recentUsage, usageWindow, type HeatmapMode } from "./profileHeatmap";
import ProfileActivityChart, { formatRate } from "./ProfileActivityChart";
import { readCachedProfileStats, refreshProfileStats, PROFILE_STATS_REFRESH_MS } from "./profileStatsCache";
import "./Profile.css";

function formatTokens(value: number, language: Language, copy: SettingsProfileCopy): string {
  if (!Number.isFinite(value) || value <= 0) return "0";
  if (language === "cn") {
    if (value >= 1e8) return copy.compactHundredMillions((value / 1e8).toFixed(value >= 1e9 ? 0 : 1));
    if (value >= 1e4) return copy.compactTenThousands((value / 1e4).toFixed(value >= 1e6 ? 0 : 1));
    return Math.round(value).toLocaleString(languageLocale(language));
  }
  if (value >= 1e9) return copy.compactBillions((value / 1e9).toFixed(1));
  if (value >= 1e6) return copy.compactMillions((value / 1e6).toFixed(1));
  if (value >= 1e3) return copy.compactThousands((value / 1e3).toFixed(1));
  return Math.round(value).toLocaleString(languageLocale(language));
}

function avatarInitial(account: NewApiAccount | null): string {
  const source = account?.displayName || account?.username || "";
  const first = source.trim().charAt(0);
  return first ? first.toUpperCase() : "S";
}

export default function Profile({
  account,
  language,
  active = true,
  accountError = "",
  children,
  renderContent,
}: {
  account: NewApiAccount | null;
  language: Language;
  active?: boolean;
  accountError?: string;
  children?: ReactNode;
  renderContent?: (renderHeader: (actions?: ReactNode) => ReactNode, activity: ReactNode) => ReactNode;
}) {
  const copy = SETTINGS_COPY[language].profile;
  const backendAvailable = hasNativeBackend();
  const verifiedAccount = backendAvailable ? account : null;
  const avatar = useProfileAvatar();
  const avatarInputRef = useRef<HTMLInputElement | null>(null);
  const heatmapScrollRef = useRef<HTMLDivElement | null>(null);
  const [avatarBusy, setAvatarBusy] = useState(false);
  const [avatarError, setAvatarError] = useState("");
  const [stats, setStats] = useState<ProfileStats | null>(() => backendAvailable ? readCachedProfileStats()?.stats ?? null : null);
  const [statsUnavailable, setStatsUnavailable] = useState(!backendAvailable);
  const [mode, setMode] = useState<HeatmapMode>("daily");

  useEffect(() => {
    if (!backendAvailable) {
      setStats(null);
      setStatsUnavailable(true);
      return;
    }
    if (!active) return;
    let alive = true;
    let inFlight = false;
    const refresh = async () => {
      if (!alive || inFlight) return;
      inFlight = true;
      try {
        const next = await refreshProfileStats();
        if (alive) {
          setStats(next);
          setStatsUnavailable(false);
        }
      } catch {
        if (alive) setStatsUnavailable(true);
      } finally {
        inFlight = false;
      }
    };
    const refreshVisible = () => { if (!document.hidden) void refresh(); };
    refreshVisible();
    const timer = window.setInterval(refreshVisible, PROFILE_STATS_REFRESH_MS);
    window.addEventListener("focus", refreshVisible);
    document.addEventListener("visibilitychange", refreshVisible);
    return () => {
      alive = false;
      window.clearInterval(timer);
      window.removeEventListener("focus", refreshVisible);
      document.removeEventListener("visibilitychange", refreshVisible);
    };
  }, [backendAvailable, active]);

  const chooseAvatar = () => {
    setAvatarError("");
    avatarInputRef.current?.click();
  };

  const onAvatarSelected = async (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.currentTarget.files?.[0];
    event.currentTarget.value = "";
    if (!file) return;
    setAvatarBusy(true);
    setAvatarError("");
    try {
      const prepared = await prepareProfileAvatar(file);
      if (!writeProfileAvatar(prepared)) setAvatarError(copy.avatarSaveFailed);
    } catch (error) {
      if (error instanceof ProfileAvatarError && error.reason === "too-large") {
        setAvatarError(copy.avatarTooLarge);
      } else {
        setAvatarError(copy.avatarUnsupported);
      }
    } finally {
      setAvatarBusy(false);
    }
  };

  const removeAvatar = () => {
    setAvatarError("");
    if (!writeProfileAvatar(null)) setAvatarError(copy.avatarSaveFailed);
  };

  const heatmap = useMemo(() => (stats && mode === "daily" ? buildProfileHeatmap(stats.daily, "daily", stats.cumulativeTokens) : null), [stats, mode]);
  const activitySeries = useMemo(() => (stats && mode !== "daily" ? buildProfileActivitySeries(stats.daily, mode, stats.cumulativeTokens) : null), [stats, mode]);
  const hasActivity = Boolean(stats && (mode === "cumulative" ? stats.cumulativeTokens > 0 : stats.daily.some((bucket) => bucket.tokens > 0)));
  const heatmapStart = heatmap?.[0]?.[0]?.date;

  useLayoutEffect(() => {
    const element = heatmapScrollRef.current;
    if (!element) return;
    const showLatest = () => { element.scrollLeft = Math.max(0, element.scrollWidth - element.clientWidth); };
    showLatest();
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(showLatest);
    observer?.observe(element);
    window.addEventListener("resize", showLatest);
    return () => { observer?.disconnect(); window.removeEventListener("resize", showLatest); };
  }, [hasActivity, heatmapStart]);

  const displayName = verifiedAccount?.displayName || verifiedAccount?.username || copy.signedOut;
  const handle = verifiedAccount?.username ? `@${verifiedAccount.username}` : "";
  const plan = verifiedAccount?.subscriptionName || verifiedAccount?.group || "";
  const group = verifiedAccount?.group && verifiedAccount.group !== plan ? verifiedAccount.group : "";

  const renderHeader = (actions?: ReactNode) => (
    <>
      <div className="sp-profile-hero">
        <div className="sp-profile-identity">
          <button
            className="sp-profile-avatar-button"
            type="button"
            onClick={chooseAvatar}
            aria-label={copy.avatarChoose}
            disabled={avatarBusy}
          >
            <span className="sp-profile-avatar" aria-hidden="true">
              {avatar ? <img src={avatar} alt="" /> : avatarInitial(verifiedAccount)}
            </span>
            <span className="sp-profile-avatar-edit" aria-hidden="true">+</span>
          </button>
          <input
            ref={avatarInputRef}
            className="sp-profile-avatar-input"
            type="file"
            accept="image/png,image/jpeg,image/webp"
            aria-label={copy.avatarChoose}
            onChange={(event) => void onAvatarSelected(event)}
          />
          <div className="sp-profile-name-block">
            <div className="sp-profile-name">{displayName}</div>
            <div className="sp-profile-meta">
              {handle && <span>{handle}</span>}
              {handle && plan && <span className="sp-profile-dot">·</span>}
              {plan && <span className="sp-profile-plan">{plan}</span>}
              {group && <span className="sp-profile-plan">{SETTINGS_COPY[language].general.authGroupTag(group)}</span>}
            </div>
            <div className="sp-profile-avatar-actions">
              <button type="button" onClick={chooseAvatar} disabled={avatarBusy}>
                {avatarBusy ? copy.avatarProcessing : avatar ? copy.avatarChange : copy.avatarChoose}
              </button>
              {avatar && <button type="button" onClick={removeAvatar}>{copy.avatarRemove}</button>}
            </div>
            {avatarError && <div className="sp-profile-avatar-error" role="alert">{avatarError}</div>}
          </div>
        </div>
        {actions}
      </div>
      {accountError && <div className="sp-profile-unavailable" role="alert">{copy.accountRefreshFailed} {accountError}</div>}
      {children}
    </>
  );

  const activity = (
    <>
      {statsUnavailable && <div className="sp-profile-unavailable" role="status">{stats ? copy.statsRefreshFailed : copy.statsUnavailable}</div>}
      {!stats && !statsUnavailable ? (
        <div className="sp-profile-loading">{copy.loading}</div>
      ) : stats ? (
        <>
          <UsageChart daily={stats.daily} language={language} copy={copy} />

          <section className="sp-profile-activity">
            <div className="sp-profile-section-head">
              <div className="sp-profile-section-title">{copy.activityTitle}</div>
              <div className="sp-profile-mode-toggle" role="tablist" aria-label={copy.activityTitle}>
                {([
                  { id: "daily" as const, label: copy.modeDaily },
                  { id: "weekly" as const, label: copy.modeWeekly },
                  { id: "cumulative" as const, label: copy.modeCumulative },
                ]).map((option) => (
                  <button
                    key={option.id}
                    type="button"
                    role="tab"
                    aria-selected={mode === option.id}
                    className={`sp-profile-mode${mode === option.id ? " active" : ""}`}
                    onClick={() => setMode(option.id)}
                  >
                    {option.label}
                  </button>
                ))}
              </div>
            </div>
            {hasActivity && mode !== "daily" && activitySeries ? (
              <ProfileActivityChart key={mode} points={activitySeries} mode={mode} language={language} copy={copy} formatValue={(value) => formatTokens(value, language, copy)} />
            ) : hasActivity && heatmap ? (
                <div className="sp-profile-heatmap-scroll" ref={heatmapScrollRef} tabIndex={0} role="region" aria-label={copy.activityTitle}>
                  <div className="sp-profile-heatmap" role="img" aria-label={`${copy.activityTitle} · ${copy.utcDays}`}>
                    {heatmap.map((week, weekIndex) => (
                      <div className="sp-profile-heatmap-week" key={weekIndex}>
                        {week.map((cell) => (
                          <span
                            key={cell.date}
                            className="sp-profile-heatmap-cell"
                            data-level={cell.level}
                            data-future={cell.future || undefined}
                            title={cell.future ? undefined : `${cell.date} · ${cell.tokens.toLocaleString(languageLocale(language))} ${copy.tokenUnit}`}
                          />
                        ))}
                      </div>
                    ))}
                  </div>
                </div>
            ) : (
              <div className="sp-profile-empty">{copy.activityEmpty}</div>
            )}
            <div className="sp-profile-activity-foot sp-profile-activity-summary">
              <span>{copy.utcDays}{stats.since !== null && ` · ${copy.activitySince(new Date(stats.since * 1000).toISOString().slice(0, 10))}`}</span>
              {mode === "daily" && <span className="sp-profile-legend">{copy.less}{[0, 1, 2, 3, 4].map((level) => <i key={level} className="sp-profile-heatmap-cell" data-level={level} />)}{copy.more}</span>}
            </div>
          </section>

          <div className="sp-profile-columns">
            <section className="sp-profile-insights">
              <div className="sp-profile-section-title">{copy.insightsTitle}</div>
              <div className="sp-profile-insight-row">
                <span>{copy.insightTurns}</span><strong>{stats.totalTurns.toLocaleString()}</strong>
              </div>
              <div className="sp-profile-insight-row">
                <span>{copy.insightDays}</span><strong>{copy.days(stats.activeDays)}</strong>
              </div>
              <div className="sp-profile-insight-row">
                <span>{copy.insightReasoning}</span>
                <strong>{stats.topReasoningEffort ?? copy.unavailable}</strong>
              </div>
              <div className="sp-profile-insight-row">
                <span>{copy.insightSkills}</span>
                <strong>{stats.metaLoggingEnabled ? stats.skillsExplored.toLocaleString() : copy.unavailable}</strong>
              </div>
              <div className="sp-profile-insight-row">
                <span>{copy.insightTools}</span>
                <strong>{stats.metaLoggingEnabled ? stats.toolCalls.toLocaleString() : copy.unavailable}</strong>
              </div>
              {!stats.metaLoggingEnabled && <div className="sp-profile-meta-hint">{copy.metaHint}</div>}
            </section>

            <TopSkills skills={stats.topSkills} language={language} copy={copy} />
          </div>
          <section className="sp-profile-models">
            <div className="sp-profile-section-title">{copy.modelsTitle}</div>
            <div className="sp-profile-meta-hint">{copy.modelsHint}</div>
            {stats.byModel.length > 0 ? <div className="sp-profile-model-list">
              {stats.byModel.map((model) => <div className="sp-profile-model-row" key={`${model.provider}:${model.model}`}>
                <div><strong>{model.model}</strong><span>{model.provider} · {copy.modelTurns(model.turns)}</span></div>
                <div className="sp-profile-model-meter"><span style={{ width: `${Math.min(100, model.tokens / Math.max(1, stats.cumulativeTokens) * 100)}%` }} /></div>
                <span title={model.tokens.toLocaleString()}>{formatTokens(model.tokens, language, copy)} {copy.tokenUnit}</span>
              </div>)}
            </div> : <div className="sp-profile-empty">{copy.modelsEmpty}</div>}
          </section>
        </>
      ) : null}
    </>
  );

  return (
    <div className="sp-profile">
      {renderContent ? renderContent(renderHeader, activity) : <>{renderHeader()}{activity}</>}
    </div>
  );
}

function TopSkills({ skills, language, copy }: {
  skills: ProfileStats["topSkills"];
  language: Language;
  copy: SettingsProfileCopy;
}) {
  const maxRuns = skills.reduce((max, skill) => Math.max(max, skill.runs), 1);
  return (
    <section className="sp-profile-skills">
      {skills.length ? (
        <table className="sp-profile-skill-list" aria-label={copy.topSkillsTitle}>
          <thead>
            <tr>
              <th scope="col" className="sp-profile-section-title">{copy.topSkillsTitle}</th>
              <th scope="col">{copy.skillRunsTitle}</th>
            </tr>
          </thead>
          <tbody>
            {skills.map((skill, index) => (
              <tr key={skill.name}>
                <th scope="row">
                  <div className="sp-profile-skill-row">
                    <span className="sp-profile-skill-rank" aria-hidden="true">{String(index + 1).padStart(2, "0")}</span>
                    <span className="sp-profile-skill-name" title={`/${skill.name}`}>/{skill.name}</span>
                    <span className="sp-profile-skill-meter" aria-hidden="true">
                      <span style={{ width: `${skill.runs / maxRuns * 100}%` }} />
                    </span>
                  </div>
                </th>
                <td>{skill.runs.toLocaleString(languageLocale(language))}</td>
              </tr>
            ))}
          </tbody>
        </table>
      ) : (
        <>
          <div className="sp-profile-section-title">{copy.topSkillsTitle}</div>
          <div className="sp-profile-empty">{copy.topSkillsEmpty}</div>
        </>
      )}
    </section>
  );
}

function UsageChart({ daily, language, copy }: {
  daily: ProfileStats["daily"];
  language: Language;
  copy: SettingsProfileCopy;
}) {
  const [metric, setMetric] = useState<"tokens" | "cache">("tokens");
  const [period, setPeriod] = useState("30");
  const [custom, setCustom] = useState(() => usageWindow(30));
  const isCustom = period === "custom";
  const preset = usageWindow(isCustom ? 30 : Number(period));
  const { start, end } = isCustom ? custom : preset;
  const label = isCustom ? `${start} – ${end}` : copy.recentUsage(Number(period));
  const usage = useMemo(() => start >= preset.earliest && end <= preset.end
    ? recentUsage(daily, start, end) : null, [daily, start, end, preset.earliest, preset.end]);

  return (
    <section className="sp-profile-activity" aria-label={label}>
      <div className="sp-profile-section-head sp-profile-period">
        <div className="sp-profile-section-title">{copy.activityTitle} · UTC</div>
        <select aria-label={copy.usagePeriod} value={period} onChange={(event) => {
          if (event.target.value === "custom") setCustom(preset);
          setPeriod(event.target.value);
        }}>
          {[7, 30, 90].map((days) => <option value={days} key={days}>{copy.recentUsage(days)}</option>)}
          <option value="custom">{copy.customPeriod}</option>
        </select>
      </div>
      {isCustom && <div className="sp-profile-period sp-profile-dates">
        <label>{copy.startDate}<input type="date" min={preset.earliest} max={preset.end} value={start}
          onChange={(event) => setCustom({ ...custom, start: event.target.value })} /></label>
        <label>{copy.endDate}<input type="date" min={preset.earliest} max={preset.end} value={end}
          onChange={(event) => setCustom({ ...custom, end: event.target.value })} /></label>
      </div>}
      {!usage ? <div className="sp-profile-empty" role="alert">{copy.invalidPeriod}</div> : <>
        <div className="sp-profile-metrics">
          <button type="button" aria-pressed={metric === "tokens"} onClick={() => setMetric("tokens")}>
            Tokens<strong title={usage.tokens.toLocaleString(languageLocale(language))}>{formatTokens(usage.tokens, language, copy)}</strong>
          </button>
          <button type="button" aria-pressed={metric === "cache"} onClick={() => setMetric("cache")} title={copy.cacheHint}>
            {copy.cacheRate}<strong>{formatRate(usage.cacheRate, language)}</strong>
          </button>
        </div>
        {usage.tokens > 0 ? <ProfileActivityChart key={label} rangeLabel={label} points={usage.points} mode={metric}
          language={language} copy={copy} formatValue={(value) => formatTokens(value, language, copy)} />
          : <div className="sp-profile-empty">{copy.emptyPeriod}</div>}
        {metric === "cache" && <div className="sp-profile-chart-hint">{copy.cacheHint}</div>}
      </>}
    </section>
  );
}
