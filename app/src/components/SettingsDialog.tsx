import { useEffect, useState } from "react";
import { api, errorText, type AsrLang, type AudioDeviceInfo, type AudioDevices, type MissingModel, type ProcessingInfo, type Retention, type Settings } from "../api";
import { audioDeviceChoices, settingsForSave } from "../lib/settings";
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
  const [devices, setDevices] = useState<AudioDevices>({ inputs: [], outputs: [] });
  const [deviceStatus, setDeviceStatus] = useState<"loading" | "ready" | "failed">("loading");
  const [busy, setBusy] = useState(false);
  const [downloadingModels, setDownloadingModels] = useState(false);
  const [error, setError] = useState<string | null>(null);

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
        {processing?.provider === "Local" && (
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
        <label className="stacked-label">
          {S.transcriptionLanguage}
          <select value={draft.asr_lang} onChange={(e) => {
            const asr_lang = LANGUAGES.find((lang) => lang === e.target.value);
            if (asr_lang) setDraft((current) => ({ ...current, asr_lang }));
          }}>
            {LANGUAGES.map((lang) => <option key={lang} value={lang}>{S.transcriptionLanguages[lang]}</option>)}
          </select>
        </label>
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
        {destination.kind === "failed" ? (
          <p className="error-text" role="alert">{destination.error}</p>
        ) : destination.kind === "ready" && (
          <>
            <p className="hint">{destination.value
              ? `New recordings use ${destination.value} after you confirm consent. Turn this off to generate notes manually.`
              : "Notes generation is unavailable. Configure a provider in .env and restart the app."}</p>
            {!destination.value && <div className="hint">
              <p>To keep transcription on this device, set <code>ANNOTATOR_PROVIDER=local</code> and add
                {" "}<code>OPENAI_API_KEY</code> or <code>OPENROUTER_API_KEY</code>. Generating notes sends the transcript and annotations to that provider.</p>
              <p>To use a local server for both transcription and notes, leave <code>ANNOTATOR_PROVIDER</code> unset
                and set <code>ANNOTATOR_API_BASE_URL</code> and <code>ANNOTATOR_NOTES_MODEL</code> for that server.</p>
            </div>}
          </>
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
              onChange={(e) => setRedactionTerms(e.currentTarget.value)}
            />
          </label>
          <p id="redaction-terms-hint" className="hint">{S.redactionTermsHint}</p>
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
