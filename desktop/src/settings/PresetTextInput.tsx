import { useState } from "react";
import type { Language } from "../store";
import { SETTINGS_COPY } from "./i18n";
import { isManagedModelServerUrl, type PresetOption } from "./settingsProviderCatalog";

export default function PresetTextInput({
  language,
  label,
  value,
  placeholder,
  options,
  onChange,
  disabled = false,
  formatValue,
}: {
  language: Language;
  label: string;
  value: string;
  placeholder: string;
  options: PresetOption[];
  onChange: (value: string) => void;
  disabled?: boolean;
  formatValue?: (value: string) => string;
}) {
  const copy = SETTINGS_COPY[language].providers;
  // A partially typed model ID can match a preset. Keep editing until the user picks one.
  const [editingCustom, setEditingCustom] = useState(false);
  const custom = editingCustom || !options.some((option) => option.value === value);
  const inputValue = formatValue ? formatValue(value) : value;
  return (
    <>
      <select
        className="sp-settings-select"
        aria-label={label}
        value={custom ? "__custom" : value}
        disabled={disabled}
        onChange={(event) => {
          const next = event.target.value;
          setEditingCustom(next === "__custom");
          // Opening the editor must not auto-save a blank model.
          if (next !== "__custom") onChange(next);
        }}
      >
        {options.map((option) => {
          const optionLabel = isManagedModelServerUrl(option.value)
            ? copy.managedModelServerLabel
            : option.copyKey === "official"
              ? copy.presetOfficial
              : option.label;
          const optionHint = option.hint ?? (option.hintKey ? copy.presetHints[option.hintKey] : "");
          return (
            <option key={`${option.label}:${option.value || "blank"}`} value={option.value}>
              {optionLabel}{optionHint ? ` - ${optionHint}` : ""}
            </option>
          );
        })}
        <option value="__custom">{copy.presetCustom}</option>
      </select>
      {custom && <input
        autoFocus={editingCustom}
        aria-label={`${label} (${copy.presetCustom})`}
        value={inputValue}
        placeholder={placeholder}
        onChange={(event) => {
          setEditingCustom(true);
          onChange(event.target.value);
        }}
        spellCheck={false}
        disabled={disabled}
        readOnly={inputValue !== value}
      />}
    </>
  );
}
