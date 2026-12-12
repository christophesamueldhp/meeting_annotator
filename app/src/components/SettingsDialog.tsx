import { useEffect, useState } from "react";
import { api, errorText, type AsrLang, type AudioDeviceInfo, type AudioDevices, type MissingModel, type ProcessingInfo, type Retention, type Settings } from "../api";
import { apiKeyControls, audioDeviceChoices, settingsForSave } from "../lib/settings";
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
  const [devices, setDevices] = useState<AudioDevices>({ inputs: [], outputs: [] });
  const [deviceStatus, setDeviceStatus] = useState<"loading" | "ready" | "failed">("loading");
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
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
      confirmDisabled={busy}
      onConfirm={() => change(() => onSave(settingsForSave({ draft, glossary })))}
      onCancel={() => { if (!busy) onCancel(); }}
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
            disabled={busy || !keys.canEdit}
            onChange={(e) => setKey(e.target.value)}
            aria-describedby="api-key-status"
          />
        </label>
        <p id="api-key-status" className="hint" role="status">
          {keys.needsSave ? S.apiKeySaveEndpoint : processing ? S.apiKeyStatus[processing.api_key_source] : processingError ?? S.waiting}
        </p>
        <div className="actions-row">
          <button className="btn btn-secondary" disabled={busy || !keys.canEdit || key.trim() === ""} onClick={() => updateKey(key)}>
            {S.saveApiKey}
          </button>
          <button className="btn btn-secondary" disabled={busy || !keys.canClear} onClick={() => updateKey(null)}>
            {S.clearApiKey}
          </button>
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
        <button className="btn btn-secondary settings-logs" disabled={busy} onClick={() => change(onOpenLogs)}>{S.openLogs}</button>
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
