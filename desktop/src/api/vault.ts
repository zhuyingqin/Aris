import { invoke } from "@tauri-apps/api/core";
import type { MailAccount } from "../types";

export interface VaultSite { id: string; name: string; url: string }
export interface VaultScope { account: string; project: string; session: string; folder: string; body: boolean; browse?: boolean; status?: boolean; pdf?: boolean }
export interface VaultGrant extends VaultScope { id: string; expires: number }
export interface VaultEvent { at: number; action: string; target: string; project: string; session: string; result: string }
export interface VaultView {
  accounts: MailAccount[];
  readOnly: string[];
  sites: VaultSite[];
  grants: VaultGrant[];
  events: VaultEvent[];
  webSupported: boolean;
  gmailConfigured: boolean;
  outlookConfigured: boolean;
  outlookBundled: boolean;
}
export type VaultChange = { kind: "inspect" }
  | { kind: "oauthClient"; provider: "gmail" | "outlook"; client: string; secret: string }
  | { kind: "openSite" | "removeSite" | "revoke"; id: string }
  | { kind: "addSite"; name: string; url: string }
  | ({ kind: "grant"; hours: number } & VaultScope);
export const vaultManage = (change: VaultChange) => invoke<VaultView>("vault_manage", { change });
