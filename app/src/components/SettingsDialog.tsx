import { useEffect, useState } from "react";
import { api, errorText, type AsrLang, type AudioDeviceInfo, type AudioDevices, type MissingModel, type ProcessingInfo, type Retention, type Settings } from "../api";
import { apiKeyControls, audioDeviceChoices, NOTES_SERVERS, settingsForSave } from "../lib/settings";
import { S } from "../strings";
import { Confirm } from "./Confirm";
import { SetupScreen } from "./SetupScreen";

export const RETENTIONS: Retention[] = ["days7", "days30", "days90", "never"];
const LANGUAGES: AsrLang[] = ["id", "en", "auto"];
const NOTES_PRESETS = [
  { label: "Ollama", url: NOTES_SERVERS.ollama },
  { label: "LM Studio", url: NOTES_SERVERS.lmStudio },
  { label: "Default", url: null },
];

type ModelDiscovery = { kind: "idle" | "loading" }
  | { kind: "ready"; models: string[] }
  | { kind: "error"; message: string };

interface Props {
  settings: Settings;
  processing: ProcessingInfo | null;
  processingError: string | null;
  missingModels: MissingModel[];
  onModelsDownloaded: () => void;
  onSave: (settings: Settings) => Promise<void>;
  onKeyChange: (key: string | null) => Promise<void>;
  onOpenLogs: () => Promise<void>;
  onCancel: () => void;
}

export function SettingsDialog({
  settings, processing, processingError, missingModels, onModelsDownloaded,
  onSave, onKeyChange, onOpenLogs, onCancel,
}: Props) {
  const [draft, setDraft] = useState(settings);
  const [glossary, setGlossary] = useState(settings.glossary.join("\n"));
  const [redactionTerms, setRedactionTerms] = useState(settings.redaction_terms.join("\n"));
  const [devices, setDevices] = useState<AudioDevices>({ inputs: [], outputs: [] });
  const [deviceStatus, setDeviceStatus] = useState<"loading" | "ready" | "failed">("loading");
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [discovery, setDiscovery] = useState<ModelDiscovery>({ kind: "idle" });
  const blocked = busy || discovery.kind === "loading";
  const notesUrl = draft.notes_api_base_url?.trim() || null;
  const keys = apiKeyControls({ info: processing, savedUrl: settings.api_base_url, draftUrl: draft.api_base_url });
  const target = processing?.provider === "Self-hosted" ? processing.host : "OpenRouter";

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

  function updateKey(value: string | null) {
    setKey("");
    return change(() => onKeyChange(value));
  }

  function selectNotesServer(url: string | null) {
    setDiscovery({ kind: "idle" });
    setDraft((current) => ({
      ...current,
      notes_api_base_url: url,
      notes_model: url !== null && url === notesUrl ? current.notes_model : null,
    }));
  }

  async function detectModels() {
    if (!notesUrl || blocked) return;
    setDiscovery({ kind: "loading" });
    try {
      setDiscovery({ kind: "ready", models: await api.listNotesModels(notesUrl) });
    } catch (e) {
      setDiscovery({ kind: "error", message: errorText(e) });
    }
  }

  useEffect(() => {
    let active = true;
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
    return () => { active = false; };
  }, []);

  return (
    <Confirm
      title={S.settings}
      wide
      confirmLabel={S.save}
      confirmDisabled={blocked}
      onConfirm={() => change(() => onSave(settingsForSave({ draft, glossary, redactionTerms })))}
      onCancel={() => { if (!blocked) onCancel(); }}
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
      </section>
      <section className="settings-section">
        <h3>Transcription &amp; glossary</h3>
        <label className="stacked-label">
          {S.transcriptionLanguage}
          <select value={draft.asr_lang} onChange={(e) => {
            const asr_lang = LANGUAGES.find((lang) => lang === e.target.value);
            if (asr_lang) setDraft((current) => ({ ...current, asr_lang }));
          }}>
            {LANGUAGES.map((lang) => <option key={lang} value={lang}>{S.transcriptionLanguages[lang]}</option>)}
          </select>
        </label>
        <label className="stacked-label">
          {S.glossary}
          <textarea rows={3} value={glossary} placeholder={S.glossaryHint} onChange={(e) => setGlossary(e.target.value)} />
        </label>
        {missingModels.length > 0 && <SetupScreen embedded missing={missingModels} onDone={onModelsDownloaded} />}
      </section>
      <section className="settings-section">
        <div className="section-head">
          <h3>Processing &amp; credentials</h3>
          {processing && <span className="settings-provider">{processing.provider}</span>}
        </div>
        <label className="stacked-label">
          {S.apiBaseUrl}
          <input
            type="url"
            value={draft.api_base_url ?? ""}
            onChange={(e) => {
              setKey("");
              setDraft((current) => ({ ...current, api_base_url: e.target.value }));
            }}
            aria-describedby="api-base-url-hint"
          />
        </label>
        <p id="api-base-url-hint" className="hint">{S.apiBaseUrlHint}</p>
        <label className="stacked-label">
          {processing ? S.apiKey(target) : S.apiKeyLabel}
          <input
            type="password"
            autoComplete="new-password"
            value={key}
            disabled={blocked || !keys.canEdit}
            onChange={(e) => setKey(e.target.value)}
            aria-describedby="api-key-status"
          />
        </label>
        <p id="api-key-status" className="hint" role="status">
          {keys.needsSave ? S.apiKeySaveEndpoint : processing ? S.apiKeyStatus[processing.api_key_source] : processingError ?? S.waiting}
        </p>
        <div className="actions-row">
          <button className="btn btn-secondary" disabled={blocked || !keys.canEdit || key.trim() === ""} onClick={() => updateKey(key)}>
            {S.saveApiKey}
          </button>
          <button className="btn btn-secondary" disabled={blocked || !keys.canClear} onClick={() => updateKey(null)}>
            {S.clearApiKey}
          </button>
        </div>
        <div className="settings-privacy" role="group" aria-labelledby="notes-privacy-title">
          <h4 id="notes-privacy-title">{S.notesPrivacy}</h4>
          <label className="settings-toggle">
            <input
              type="checkbox"
              checked={draft.redact_pii_for_cloud}
              disabled={blocked}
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
              disabled={blocked}
              aria-describedby="redaction-terms-hint"
              onChange={(e) => setRedactionTerms(e.currentTarget.value)}
            />
          </label>
          <p id="redaction-terms-hint" className="hint">{S.redactionTermsHint}</p>
        </div>
        <div className="notes-server" role="group" aria-labelledby="notes-server-title">
          <h4 id="notes-server-title">{S.notesServer}</h4>
          <p id="notes-server-hint" className="hint">{S.notesServerHint}</p>
          <div className="actions-row notes-presets">
            {NOTES_PRESETS.map(({ label, url }) => (
              <button className="btn btn-secondary compact" key={label} disabled={blocked}
                aria-pressed={notesUrl === url && (url !== null || !draft.notes_model?.trim())}
                onClick={() => selectNotesServer(url)}>{label}</button>
            ))}
          </div>
          <div className="notes-server-url">
            <label className="stacked-label">
              {S.notesApiBaseUrl}
              <input type="url" value={draft.notes_api_base_url ?? ""} disabled={blocked}
                aria-describedby="notes-server-hint" onChange={(e) => {
                  const notes_api_base_url = e.currentTarget.value;
                  setDiscovery({ kind: "idle" });
                  setDraft((current) => ({ ...current, notes_api_base_url }));
                }} />
            </label>
            <button className="btn btn-secondary" disabled={blocked || notesUrl === null} onClick={detectModels}>
              {discovery.kind === "loading" ? S.detectingModels : S.detectModels}
            </button>
          </div>
          {discovery.kind === "error" && <p className="error-text" role="alert">{discovery.message}</p>}
          {discovery.kind === "ready" && (
            <p className="hint" role="status">
              {discovery.models.length === 0 ? S.noDetectedModels : S.detectedModelsCount(discovery.models.length)}
            </p>
          )}
          <div className="notes-model-fields">
            <label className="stacked-label">
              {S.notesModel}
              <input value={draft.notes_model ?? ""} disabled={blocked}
                aria-describedby="notes-model-hint" onChange={(e) => {
                  const notes_model = e.currentTarget.value;
                  setDraft((current) => ({ ...current, notes_model }));
                }} />
            </label>
            {discovery.kind === "ready" && discovery.models.length > 0 && (
              <label className="stacked-label">
                {S.detectedNotesModel}
                <select disabled={blocked} value={discovery.models.find((id) => id === draft.notes_model) ?? ""}
                  onChange={(e) => {
                    const notes_model = e.currentTarget.value;
                    setDraft((current) => ({ ...current, notes_model }));
                  }}>
                  <option value="" disabled>{S.chooseDetectedModel}</option>
                  {discovery.models.map((model) => <option key={model} value={model}>{model}</option>)}
                </select>
              </label>
            )}
          </div>
          <p className="hint" id="notes-model-hint">{S.notesModelHint}</p>
        </div>
      </section>
      <section className="settings-section">
        <h3>Storage &amp; logs</h3>
        <label className="stacked-label">
          {S.retentionLabel}
          <select value={draft.retention} onChange={(e) => {
            const retention = RETENTIONS.find((r) => r === e.currentTarget.value);
            if (retention) setDraft((current) => ({ ...current, retention }));
          }}>
            {RETENTIONS.map((r) => <option key={r} value={r}>{S.retentions[r]}</option>)}
          </select>
        </label>
        <p className="hint">{S.retentionBody}</p>
        <button className="btn btn-secondary settings-logs" disabled={blocked} onClick={() => change(onOpenLogs)}>{S.openLogs}</button>
      </section>
      {error && <p className="error-text" role="alert">{error}</p>}
    </Confirm>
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
