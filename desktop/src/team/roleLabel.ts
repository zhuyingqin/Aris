import { tr } from "../language";
import type { Language } from "../store";

const ROLE_LABELS: Record<string, [string, string, string]> = {
  engineer: ["工程", "Engineer", "Ingeniería"],
  writer: ["研究与写作", "Research & Writing", "Investigación y redacción"],
};

/** A team role's display name: the familiar ones translated, others as named. */
export const roleLabel = (role: string, language: Language): string => {
  const label = ROLE_LABELS[role];
  return label ? tr(language, ...label) : role;
};
