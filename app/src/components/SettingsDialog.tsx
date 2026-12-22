import { useEffect, useId, useState } from "react";
import {
  api,
  errorText,
  type AsrLang,
  type AudioDeviceInfo,
  type AudioDevices,
  type EnvProviderStatus,
  type MissingModel,
  type ProcessingInfo,
  type Retention,
  type Settings,
} from "../api";
import {
  ASR_MODEL_PRESETS,
  ASR_PROVIDERS,
  audioDeviceChoices,
  defaultAsrModelPlaceholder,
  defaultNotesModelPlaceholder,
  NOTES_MODEL_PRESETS,
  NOTES_PROVIDERS,
  settingsForSave,
  visibleCredentialFields,
} from "../lib/settings";
import { S } from "../strings";
import { Confirm } from "./Confirm";
import { SetupScreen } from "./SetupScreen";

export const RETENTIONS: Retention[] = ["days7", "days30", "days90", "never"];
const LANGUAGES: AsrLang[] = ["id", "en", "auto"];

interface Props {
  settings: Settings;
  processing: ProcessingInfo | null;
  processingError: string | null;
  missingModels: MissingModel[];
  onModelsDownloaded: () => void;
  onSave: (settings: Settings) => Promise<void>;
  onOpenLogs: () => Promise<void>;
  onCancel: () => void;
}

type DestinationState =
  | { kind: "loading" }
  | { kind: "ready"; value: string | null }
  | { kind: "failed"; error: string };

export function SettingsDialog({
  settings, processing, processingError, missingModels, onModelsDownloaded,
  onSave, onOpenLogs, onCancel,
}: Props) {
  const [draft, setDraft] = useState(settings);
  const [redactionTerms, setRedactionTerms] = useState(settings.redaction_terms.join("\n"));
  const [destination, setDestination] = useState<DestinationState>({ kind: "loading" });
  const [envStatus, setEnvStatus] = useState<EnvProviderStatus | null>(null);
  const [devices, setDevices] = useState<AudioDevices>({ inputs: [], outputs: [] });
  const [deviceStatus, setDeviceStatus] = useState<"loading" | "ready" | "failed">("loading");
  const [busy, setBusy] = useState(false);
  const [downloadingModels, setDownloadingModels] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const asrModelsListId = useId();
  const notesModelsListId = useId();
  const credentials = visibleCredentialFields(draft);

  async function change(action: () => Promise<void>) {
    setBusy(true);
    setError(null);
    try {
      await action();
    } catch (e) {
      setError(errorText(e));
    } finally {
      setBusy(false);
    }
  }

  useEffect(() => {
    let active = true;
    void api.notesDestination().then(
      (value) => { if (active) setDestination({ kind: "ready", value }); },
      (e) => { if (active) setDestination({ kind: "failed", error: errorText(e) }); },
    );
    void api.envProviderStatus().then(
      (status) => { if (active) setEnvStatus(status); },
      () => {},
    );
    api.listAudioDevices().then(
      (devices) => {
        if (!active) return;
        setDevices(devices);
        setDeviceStatus("ready");
      },
      () => {
        if (active) setDeviceStatus("failed");
      },
    );
    return () => {
      active = false;
    };
  }, []);

  return (
    <Confirm
      title={S.settings}
      wide
      confirmLabel={S.save}
      confirmDisabled={busy || downloadingModels}
      onConfirm={() => change(() => onSave(settingsForSave({ draft, redactionTerms })))}
      onCancel={() => {
        if (busy || downloadingModels) return;
        onCancel();
      }}
    >
      <section className="settings-section">
        <h3>Audio capture</h3>
        <div className="settings-devices">
          <DevicePicker
            label={S.microphoneDevice}
            devices={devices.inputs}
            value={draft.mic_device}
            loading={deviceStatus === "loading"}
            onChange={(mic_device) => setDraft((current) => ({ ...current, mic_device }))}
          />
          <DevicePicker
            label={S.systemAudioDevice}
            devices={devices.outputs}
            value={draft.system_device}
            loading={deviceStatus === "loading"}
            onChange={(system_device) => setDraft((current) => ({ ...current, system_device }))}
          />
          {deviceStatus === "failed" && <p className="hint" role="status">{S.audioDevicesUnavailable}</p>}
        </div>
        {(processing?.provider === "Local" || draft.asr_provider === "local") && (
          <>
            <label className="settings-toggle">
              <input
                type="checkbox"
                checked={draft.local_live_draft}
                onChange={(e) => setDraft((current) => ({ ...current, local_live_draft: e.target.checked }))}
                aria-describedby="local-live-draft-hint"
              />
              {S.localLiveDraft}
            </label>
            <p id="local-live-draft-hint" className="hint">{S.localLiveDraftHint}</p>
          </>
        )}
      </section>
      <section className="settings-section">
        <h3>Transcription</h3>
        {processingError && <p className="error-text" role="alert">{processingError}</p>}
        <div className="settings-grid">
          <label className="stacked-label">
            {S.transcriptionProvider}
            <select
              value={draft.asr_provider}
              disabled={busy}
              onChange={(e) => {
                const asr_provider = ASR_PROVIDERS.find((provider) => provider === e.target.value);
                if (asr_provider) setDraft((current) => ({ ...current, asr_provider }));
              }}
            >
              {ASR_PROVIDERS.map((provider) => (
                <option key={provider} value={provider}>{S.transcriptionProviders[provider]}</option>
              ))}
            </select>
          </label>
          <label className="stacked-label">
            {S.transcriptionLanguage}
            <select
              value={draft.asr_lang}
              disabled={busy}
              onChange={(e) => {
                const asr_lang = LANGUAGES.find((lang) => lang === e.target.value);
                if (asr_lang) setDraft((current) => ({ ...current, asr_lang }));
              }}
            >
              {LANGUAGES.map((lang) => <option key={lang} value={lang}>{S.transcriptionLanguages[lang]}</option>)}
            </select>
          </label>
        </div>
        {draft.asr_provider !== "local" && (
          <label className="stacked-label">
            {S.transcriptionModel}
            <input
              type="text"
              list={asrModelsListId}
              value={draft.asr_model ?? ""}
              disabled={busy}
              placeholder={defaultAsrModelPlaceholder(draft.asr_provider)}
              autoComplete="off"
              spellCheck={false}
              onChange={(e) => {
                const asr_model = e.target.value || null;
                setDraft((current) => ({ ...current, asr_model }));
              }}
            />
            <datalist id={asrModelsListId}>
              {ASR_MODEL_PRESETS.map((model) => <option key={model} value={model} />)}
            </datalist>
          </label>
        )}
        {missingModels.length > 0 && (
          <SetupScreen embedded missing={missingModels} onDone={onModelsDownloaded} onBusyChange={setDownloadingModels} />
        )}
      </section>
      <section className="settings-section">
        <h3>Unified Notes</h3>
        <label className="settings-toggle">
          <input type="checkbox" checked={draft.automatic_notes} disabled={busy} onChange={(event) => {
            const automatic_notes = event.currentTarget.checked;
            setDraft((current) => ({ ...current, automatic_notes }));
          }} />
          Generate automatically after transcription
        </label>
        <div className="settings-grid">
          <label className="stacked-label">
            {S.notesProvider}
            <select
              value={draft.notes_provider}
              disabled={busy}
              onChange={(e) => {
                const notes_provider = NOTES_PROVIDERS.find((provider) => provider === e.target.value);
                if (notes_provider) setDraft((current) => ({ ...current, notes_provider }));
              }}
            >
              {NOTES_PROVIDERS.map((provider) => (
                <option key={provider} value={provider}>{S.notesProviders[provider]}</option>
              ))}
            </select>
          </label>
          <label className="stacked-label">
            {S.notesModel}
            <input
              type="text"
              list={notesModelsListId}
              value={draft.notes_model ?? ""}
              disabled={busy}
              placeholder={defaultNotesModelPlaceholder(draft.notes_provider)}
              autoComplete="off"
              spellCheck={false}
              onChange={(e) => {
                const notes_model = e.target.value || null;
                setDraft((current) => ({ ...current, notes_model }));
              }}
            />
            <datalist id={notesModelsListId}>
              {NOTES_MODEL_PRESETS.map((model) => <option key={model} value={model} />)}
            </datalist>
          </label>
        </div>
        <p className="hint">{S.modelOverrideHint}</p>
        {destination.kind === "failed" ? (
          <p className="error-text" role="alert">{destination.error}</p>
        ) : destination.kind === "ready" && (
          <p className="hint">{destination.value
            ? `Currently configured destination: ${destination.value}. New recordings use it after you confirm consent.`
            : S.notesUnavailableHint}</p>
        )}
        <div className="settings-privacy" role="group" aria-labelledby="notes-privacy-title">
          <h3 id="notes-privacy-title">{S.notesPrivacy}</h3>
          <label className="settings-toggle">
            <input
              type="checkbox"
              checked={draft.redact_pii_for_cloud}
              disabled={busy}
              aria-describedby="notes-privacy-hint"
              onChange={(e) => {
                const redact_pii_for_cloud = e.currentTarget.checked;
                setDraft((current) => ({ ...current, redact_pii_for_cloud }));
              }}
            />
            {S.redactCloudNotes}
          </label>
          <p id="notes-privacy-hint" className="hint">{S.notesPrivacyHint}</p>
          <label className="stacked-label">
            {S.redactionTerms}
            <textarea
              rows={3}
              value={redactionTerms}
              disabled={busy}
              aria-describedby="redaction-terms-hint"
              onChange={(e) => setRedactionTerms(e.target.value)}
            />
          </label>
          <p id="redaction-terms-hint" className="hint">{S.redactionTermsHint}</p>
        </div>
      </section>
      {(credentials.showOpenAi || credentials.showOpenRouter || credentials.showCustom) && (
        <section className="settings-section">
          <h3>{S.apiCredentials}</h3>
          {credentials.showOpenAi && (
            <SecretField
              label={S.openaiApiKey}
              value={draft.openai_api_key ?? ""}
              disabled={busy}
              placeholder={!draft.openai_api_key && envStatus?.openai_key ? S.envKeyActivePlaceholder : S.apiKeyPlaceholder}
              onChange={(value) => setDraft((current) => ({ ...current, openai_api_key: value || null }))}
            />
          )}
          {credentials.showOpenRouter && (
            <SecretField
              label={S.openrouterApiKey}
              value={draft.openrouter_api_key ?? ""}
              disabled={busy}
              placeholder={!draft.openrouter_api_key && envStatus?.openrouter_key ? S.envKeyActivePlaceholder : S.apiKeyPlaceholder}
              onChange={(value) => setDraft((current) => ({ ...current, openrouter_api_key: value || null }))}
            />
          )}
          {credentials.showCustom && (
            <>
              <label className="stacked-label">
                {S.customBaseUrl}
                <input
                  type="url"
                  value={draft.custom_base_url ?? ""}
                  disabled={busy}
                  placeholder={S.customBaseUrlPlaceholder}
                  autoComplete="off"
                  spellCheck={false}
                  onChange={(e) => {
                    const custom_base_url = e.target.value || null;
                    setDraft((current) => ({ ...current, custom_base_url }));
                  }}
                />
              </label>
              {!draft.custom_base_url && envStatus?.custom_base_url && (
                <p className="hint">{S.customBaseUrlEnvHint(envStatus.custom_base_url)}</p>
              )}
              <SecretField
                label={S.customApiKey}
                value={draft.custom_api_key ?? ""}
                disabled={busy}
                placeholder={!draft.custom_api_key && envStatus?.custom_key ? S.envKeyActivePlaceholder : S.customApiKeyPlaceholder}
                onChange={(value) => setDraft((current) => ({ ...current, custom_api_key: value || null }))}
              />
            </>
          )}
          <p className="hint">{S.apiKeysPrivacyNote}</p>
        </section>
      )}
      <section className="settings-section">
        <h3>Storage &amp; logs</h3>
        <label className="stacked-label">
          {S.retentionLabel}
          <select value={draft.retention} onChange={(e) => {
            const retention = RETENTIONS.find((r) => r === e.target.value);
            if (retention) setDraft((current) => ({ ...current, retention }));
          }}>
            {RETENTIONS.map((r) => <option key={r} value={r}>{S.retentions[r]}</option>)}
          </select>
        </label>
        <p className="hint">{S.retentionBody}</p>
        <button className="btn btn-secondary settings-logs" disabled={busy} onClick={() => change(onOpenLogs)}>{S.openLogs}</button>
      </section>
      {error && <p className="error-text" role="alert">{error}</p>}
    </Confirm>
  );
}

interface SecretFieldProps {
  label: string;
  value: string;
  disabled: boolean;
  placeholder: string;
  onChange: (value: string) => void;
}

function SecretField({ label, value, disabled, placeholder, onChange }: SecretFieldProps) {
  const [revealed, setRevealed] = useState(false);
  const inputId = useId();
  return (
    <div className="stacked-label">
      <label htmlFor={inputId}>{label}</label>
      <div className="settings-secret">
        <input
          id={inputId}
          type={revealed ? "text" : "password"}
          value={value}
          disabled={disabled}
          placeholder={placeholder}
          autoComplete="off"
          spellCheck={false}
          onChange={(e) => onChange(e.target.value)}
        />
        <button
          type="button"
          className="btn btn-secondary"
          disabled={disabled}
          aria-pressed={revealed}
          aria-label={`${revealed ? S.hideSecret : S.showSecret} ${label}`}
          onClick={() => setRevealed((current) => !current)}
        >
          {revealed ? S.hideSecret : S.showSecret}
        </button>
      </div>
    </div>
  );
}

interface DevicePickerProps {
  label: string;
  devices: AudioDeviceInfo[];
  value: string | null;
  loading: boolean;
  onChange: (name: string | null) => void;
}

function DevicePicker({ label, devices, value, loading, onChange }: DevicePickerProps) {
  const choices = audioDeviceChoices(devices, value);
  return (
    <label className="stacked-label">
      {label}
      <select data-initial-focus={label === S.microphoneDevice || undefined}
        disabled={loading} value={value ?? ""} onChange={(e) => onChange(e.target.value || null)}>
        <option value="">{choices.defaultDevice ? S.namedDefaultDevice(choices.defaultDevice.name) : S.defaultDevice}</option>
        {value && !choices.selectedDevice && <option value={value}>{loading ? value : S.unavailableDevice(value)}</option>}
        {choices.devices.map((device) => (
          <option key={device.name} value={device.name}>
            {device.name}
          </option>
        ))}
      </select>
    </label>
  );
}
