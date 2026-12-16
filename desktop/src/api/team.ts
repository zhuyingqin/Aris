// The research team (official plugin `team`): role bindings, which only the
// user sets here, and the project's ledger. Backend: desktop team.rs,
// runtime::team, runtime::plugins::TeamRole. Design:
// docs/development-logic/research-team.md.
import { invoke } from "./transport";

export const TEAM_CHANGED_EVENT = "team-changed";

export interface TeamRoleView {
  role: string;
  model: string;
  scope?: string;
  /** The role's resident conversation, created on its first assignment. */
  session?: string;
  /** The work task currently working for this role, if any. */
  busyTask?: string;
  busyWait?: string;
  /** Preset research roles only: lifecycle stage, duty and the skills the
   * assignment brief points the member at. */
  stage?: string;
  duty?: string;
  skills?: string[];
}

export type TeamWaitState = "waiting" | "new-evidence" | "blocked" | "closed";

export interface TeamReport {
  id: string;
  outcome: "completed" | "failed" | "blocked" | "reply";
  message: string;
  by?: string | null;
  time?: string;
  file?: string;
}

export interface TeamWait {
  id: string;
  active: boolean;
  title?: string | null;
  owner_role?: string | null;
  worker_role?: string | null;
  wait_for?: string | null;
  next?: string | null;
  record?: string | null;
  deliverables: string[];
  task_id?: string | null;
  role_session?: string | null;
  created?: string | null;
  closed?: string | null;
  evidence?: string | null;
  new_reports: string[];
  changed_files: string[];
  last_report?: TeamReport | null;
  state: TeamWaitState;
}

export interface TeamLedgerStatus {
  project: string;
  waits: TeamWait[];
  reports: TeamReport[];
  counts: { waiting: number; new_evidence: number; blocked: number; closed: number };
}

export interface TeamSnapshot {
  enabled: boolean;
  roles: TeamRoleView[];
  ledger: TeamLedgerStatus;
}

export interface TeamRoleBinding {
  model: string;
  scope?: string | null;
}

export const teamSnapshot = () => invoke<TeamSnapshot>("team_snapshot");

/** Bind `role` to a model, or remove it with `binding: null`. */
export const teamRoleSet = (role: string, binding: TeamRoleBinding | null) =>
  invoke<TeamSnapshot>("team_role_set", { role, binding });

export const ROLE_NAME_PATTERN = /^[a-z][a-z0-9_-]{0,31}$/;
