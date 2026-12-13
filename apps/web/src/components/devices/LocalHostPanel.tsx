/** Displays the local Windows host environment, runtime status, and startup preferences. */

import React, { useEffect, useId, useState } from 'react';
import { AlertTriangle, ChevronDown, ChevronUp, Cpu, Monitor, Power, RefreshCw, Square } from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import {
  manageWindowsService, probeStage3Capabilities,
  type HostEncoderPreference, type LocalHostEnvInfo, type LocalHostLifecycle, type LocalHostStatusSnapshot,
  type Stage3CapabilitiesSnapshot,
} from '../../desktop/tauriBridge';
import type { HostSecurityPrefs, LocalHostSettings, PrivilegeLevel } from '../../protocol/messages';

interface LocalHostPanelProps {
  embedded?: boolean;
  env?: LocalHostEnvInfo | null;
  status?: LocalHostStatusSnapshot | null;
  busy?: 'starting' | 'stopping' | 'probing' | null;
  errorMessage?: string | null;
  settings: LocalHostSettings;
  securityPrefs?: HostSecurityPrefs;
  onChangeSettings?: (settings: LocalHostSettings) => void;
  onChangeSecurityPrefs?: (prefs: HostSecurityPrefs) => void;
  onToggleMinimizeToTray?: (checked: boolean) => void;
  onStart?: () => void;
  onStop?: () => void;
  onReprobe?: () => void;
}

const copy = COPY.localHost;
const statusLabels: Record<LocalHostLifecycle, { label: string; tone?: string }> = {
  stopped: { label: copy.statusStopped },
  connecting: { label: copy.statusConnecting, tone: 'warn' },
  online: { label: copy.statusOnline, tone: 'ok' },
  controlling: { label: copy.statusControlling, tone: 'accent' },
  error: { label: copy.statusError, tone: 'danger' },
};
const encoderLabels: Record<HostEncoderPreference, string> = {
  auto: copy.encoderAuto,
  amf: copy.encoderAmf,
  nvenc: copy.encoderNvenc,
  qsv: copy.encoderQsv,
  mf: copy.encoderMf,
  x264: copy.encoderX264,
};
const privilegeLabels: Record<PrivilegeLevel, string> = {
  standard_user: copy.privilegeStandard,
  elevated_admin: copy.privilegeAdmin,
  system_service: copy.privilegeSystem,
};
const qualityFields = [
  { key: 'fps', label: copy.fpsLabel, min: 5, max: 120 },
  { key: 'bitrateKbps', label: copy.bitrateLabel, min: 300, max: 50_000 },
  { key: 'maxWidth', label: copy.maxWidthLabel, min: 0, max: 0xffffffff },
] as const;

/** Locks startup settings while the host is running and keeps tray preferences editable. */
export const LocalHostPanel: React.FC<LocalHostPanelProps> = ({
  embedded = false,
  env,
  status,
  busy,
  errorMessage,
  settings,
  securityPrefs,
  onChangeSettings,
  onChangeSecurityPrefs,
  onToggleMinimizeToTray,
  onStart,
  onStop,
  onReprobe,
}) => {
  const [expanded, setExpanded] = useState(embedded);
  const [stage3Caps, setStage3Caps] = useState<Stage3CapabilitiesSnapshot | null>(null);
  const [serviceBusy, setServiceBusy] = useState(false);
  const [serviceNotice, setServiceNotice] = useState<{ ok: boolean; message: string } | null>(null);
  const configId = useId();
  const lifecycle = status?.lifecycle ?? 'stopped';
  const { label, tone } = statusLabels[lifecycle];
  const running = lifecycle !== 'stopped' && lifecycle !== 'error';
  const live = lifecycle === 'online' || lifecycle === 'controlling';
  const actionLabel = busy === 'starting' ? copy.startingAction
    : busy === 'stopping' ? copy.stoppingAction
      : running ? copy.stopAction : copy.startAction;
  const error = errorMessage || status?.last_error;
  const encoder = running ? status?.encoder_label || env?.detected_encoder : env?.detected_encoder;
  const monitorCount = running && status?.monitor_count ? status.monitor_count : env?.monitors.length;
  const serviceStatus = stage3Caps?.service_installed ? copy.serviceInstalled : copy.serviceNotInstalled;

  // Refresh after service actions and ignore older probes when the environment changes.
  useEffect(() => {
    if (serviceBusy) return;
    let cancelled = false;
    void probeStage3Capabilities(settings.ffmpegPath).then((snapshot) => {
      if (!cancelled) setStage3Caps(snapshot);
    });
    return () => { cancelled = true; };
  }, [env, settings.ffmpegPath, serviceBusy]);

  /** Reports the native service result while the capability probe refreshes. */
  const handleServiceAction = async (action: 'install' | 'uninstall') => {
    if (serviceBusy) return;
    setServiceBusy(true);
    setServiceNotice(null);
    try {
      const result = await manageWindowsService(action);
      if (!result) return;
      const { ok, message, snapshot } = result;
      setServiceNotice({ ok, message });
      // The action probes the default FFmpeg path. Keep the configured path's codec results.
      setStage3Caps((current) => current && {
        ...snapshot,
        supported_codecs: current.supported_codecs,
        supports_yuv444: current.supports_yuv444,
        supports_hdr10: current.supports_hdr10,
      });
    } catch (error) {
      setServiceNotice({ ok: false, message: error instanceof Error ? error.message : String(error) });
    } finally {
      setServiceBusy(false);
    }
  };

  /** Merges a field edit into the settings persisted by the parent. */
  const update = <K extends keyof LocalHostSettings>(key: K, value: LocalHostSettings[K]) => {
    onChangeSettings?.({ ...settings, [key]: value });
  };

  const effectiveSecurity: HostSecurityPrefs = securityPrefs ?? {
    requireConsent: Boolean(settings.requireConsent),
    trustedClients: settings.trustedClients ?? [],
    fileReceiveDir: settings.fileReceiveDir ?? '',
  };
  const canEditSecurity = Boolean(onChangeSecurityPrefs || onChangeSettings);

  /** 同步更新本机安全确认、信任列表与文件接收目录偏好。 */
  const updateSecurity = (patch: Partial<HostSecurityPrefs>) => {
    const next: HostSecurityPrefs = { ...effectiveSecurity, ...patch };
    onChangeSecurityPrefs?.(next);
    if (onChangeSettings) {
      onChangeSettings({
        ...settings,
        requireConsent: next.requireConsent,
        trustedClients: next.trustedClients,
        fileReceiveDir: next.fileReceiveDir,
      });
    }
  };

  return (
    <section className={embedded ? 'local-host-panel local-host-panel-embedded' : 'surface-card local-host-panel'}>
      <header className="local-host-header">
        <div className="local-host-heading">
          <div className="host-device-badge" aria-hidden="true"><Monitor size={20} /></div>
          <div>
            <h2 className="card-title">{copy.sectionTitle}</h2>
            <p className="card-subtitle">{copy.sectionDesc}</p>
          </div>
        </div>
        <div className="local-host-actions">
          <span className="pill local-host-status" data-tone={tone} role="status">
            <span className="status-dot" data-tone={tone} data-pulse={live || undefined} aria-hidden="true" />
            {label}
            {lifecycle === 'controlling' && status?.active_client_name && (
              <span>· {copy.controlledByPrefix}{status.active_client_name}</span>
            )}
          </span>
          <button
            type="button"
            className="btn btn-primary"
            disabled={Boolean(busy) || (running ? !onStop : !onStart)}
            onClick={running ? onStop : onStart}
            data-testid="local-host-toggle-btn"
          >
            {running ? <Square size={15} /> : <Power size={15} />}
            {actionLabel}
          </button>
          <button
            type="button"
            className="btn"
            aria-expanded={expanded}
            aria-controls={configId}
            onClick={() => setExpanded((value) => !value)}
            data-testid="local-host-config-toggle"
          >
            {expanded ? <ChevronUp size={15} /> : <ChevronDown size={15} />}
            {expanded ? copy.advancedClose : copy.advancedToggle}
          </button>
        </div>
      </header>

      {(env?.ffmpeg_available || (running && encoder)) && (
        <div className="local-host-badges">
          <span className="pill" data-tone="ok"><Cpu size={13} />{copy.ffmpegReadyPrefix}{encoder}</span>
          {monitorCount !== undefined && (
            <span className="pill"><Monitor size={13} />{monitorCount}{copy.monitorsCountSuffix}</span>
          )}
        </div>
      )}
      {stage3Caps && (
        <div className="stage3-badges-row">
          <span className="pill">{copy.privilegeLabel} · {privilegeLabels[stage3Caps.privilege_level]}</span>
          <span className="pill">{copy.vddDriverPrefix}{stage3Caps.virtual_display_driver ?? copy.vddNotDetected}</span>
          <span className="pill">
            {copy.codecsPrefix}{stage3Caps.supported_codecs.map((codec) => codec.toUpperCase()).join(', ')}
            {stage3Caps.supports_yuv444 && ' + 4:4:4'}{stage3Caps.supports_hdr10 && ' + HDR10'}
          </span>
        </div>
      )}
      {env && !env.ffmpeg_available && (
        <div className="alert-banner" data-tone="warn">
          <AlertTriangle size={16} aria-hidden="true" />
          <div><strong>{copy.ffmpegMissingTitle}</strong><p>{copy.ffmpegMissingHint}</p></div>
        </div>
      )}
      {error && (
        <div className="alert-banner" data-tone="danger" role="alert" data-testid="local-host-error">
          <AlertTriangle size={16} aria-hidden="true" />
          <span>{error}</span>
        </div>
      )}

      <div id={configId} className="local-host-config" hidden={!expanded}>
        {expanded && (
          <>
            <fieldset className="local-host-fields" disabled={running || Boolean(busy) || !onChangeSettings}>
              <label>
                <span className="field-label">{copy.displayNameLabel}</span>
                <input className="input" value={settings.displayName} onChange={(event) => update('displayName', event.target.value)} />
              </label>
              <label>
                <span className="field-label">{copy.hostIdLabel}</span>
                <input className="input mono" value={settings.hostId} onChange={(event) => update('hostId', event.target.value)} />
              </label>
              <label>
                <span className="field-label">{copy.encoderLabel}</span>
                <select className="input" value={settings.encoder} onChange={(event) => update('encoder', event.target.value as HostEncoderPreference)}>
                  {Object.entries(encoderLabels).map(([value, text]) => <option key={value} value={value}>{text}</option>)}
                </select>
              </label>
              {qualityFields.map(({ key, label: fieldLabel, min, max }) => (
                <label key={key}>
                  <span className="field-label">{fieldLabel}</span>
                  <input
                    className="input mono"
                    type="number"
                    min={min}
                    max={max}
                    defaultValue={settings[key]}
                    onChange={(event) => {
                      const value = event.currentTarget.valueAsNumber;
                      if (Number.isInteger(value) && value >= min && value <= max) update(key, value);
                    }}
                    onBlur={(event) => { event.currentTarget.value = String(settings[key]); }}
                  />
                </label>
              ))}
              <div className="local-host-ffmpeg">
                <label>
                  <span className="field-label">{copy.ffmpegPathLabel}</span>
                  <input
                    className="input mono"
                    value={settings.ffmpegPath}
                    placeholder={copy.ffmpegPathPlaceholder}
                    onChange={(event) => update('ffmpegPath', event.target.value)}
                  />
                </label>
                <button type="button" className="btn" disabled={!onReprobe} onClick={onReprobe}>
                  <RefreshCw size={15} />{copy.reprobeAction}
                </button>
              </div>
            </fieldset>
            <div className="toggle-list">
              <label className="toggle-row">
                <span>{copy.autoHostToggle}</span>
                <input
                  type="checkbox"
                  checked={settings.autoHostOnLogin}
                  disabled={!onChangeSettings}
                  onChange={(event) => update('autoHostOnLogin', event.target.checked)}
                />
              </label>
              <label className="toggle-row">
                <span>{copy.audioToggle}</span>
                <input type="checkbox" checked={settings.audioEnabled} disabled={running || Boolean(busy) || !onChangeSettings} onChange={(event) => update('audioEnabled', event.target.checked)} />
              </label>
              <label className="toggle-row">
                <span>{copy.clipboardToggle}</span>
                <input type="checkbox" checked={settings.clipboardEnabled} disabled={running || Boolean(busy) || !onChangeSettings} onChange={(event) => update('clipboardEnabled', event.target.checked)} />
              </label>
              <label className="toggle-row">
                <span>{copy.trayToggle}</span>
                <input
                  type="checkbox"
                  checked={settings.minimizeToTray}
                  disabled={!onChangeSettings && !onToggleMinimizeToTray}
                  onChange={(event) => {
                    const { checked } = event.target;
                    update('minimizeToTray', checked);
                    onToggleMinimizeToTray?.(checked);
                  }}
                />
              </label>
              <label className="toggle-row toggle-row-stacked">
                <span className="toggle-row-text">
                  <span>{copy.requireConsentToggle}</span>
                  <span className="field-hint" style={{ marginTop: 2 }}>{copy.requireConsentDesc}</span>
                </span>
                <input
                  type="checkbox"
                  checked={effectiveSecurity.requireConsent}
                  disabled={running || Boolean(busy) || !canEditSecurity}
                  data-testid="local-host-require-consent-toggle"
                  onChange={(event) => updateSecurity({ requireConsent: event.target.checked })}
                />
              </label>
            </div>
            <div className="local-host-security-extra">
              <label>
                <span className="field-label">{copy.fileReceiveDirLabel}</span>
                <input
                  className="input mono"
                  value={effectiveSecurity.fileReceiveDir}
                  placeholder={copy.fileReceiveDirPlaceholder}
                  disabled={running || Boolean(busy) || !canEditSecurity}
                  data-testid="local-host-file-receive-dir"
                  onChange={(event) => updateSecurity({ fileReceiveDir: event.target.value })}
                />
              </label>
              <div className="local-host-trusted-row" data-testid="local-host-trusted-clients">
                <span className="pill">
                  {copy.trustedClientsLabel}：{effectiveSecurity.trustedClients.length}
                </span>
                {effectiveSecurity.trustedClients.map((client) => (
                  <span key={client} className="pill" data-tone="ok">{client}</span>
                ))}
                {effectiveSecurity.trustedClients.length > 0 && (
                  <button
                    type="button"
                    className="btn btn-sm"
                    disabled={!canEditSecurity}
                    data-testid="clear-trusted-clients-btn"
                    onClick={() => updateSecurity({ trustedClients: [] })}
                  >
                    {copy.clearTrustedClients}
                  </button>
                )}
              </div>
            </div>
            {stage3Caps?.native_platform === 'windows' && (
              <section className="stage3-section">
                <div>
                  <strong>{copy.serviceStatusPrefix}{serviceStatus}{stage3Caps.service_running && ` · ${copy.serviceRunning}`}</strong>
                  {stage3Caps.service_detail && <p className="field-hint">{stage3Caps.service_detail}</p>}
                </div>
                <div className="stage3-badges-row">
                  <button type="button" className="btn btn-sm" disabled={serviceBusy || stage3Caps.service_installed}
                    onClick={() => void handleServiceAction('install')}>
                    {copy.serviceInstallAction}
                  </button>
                  <button type="button" className="btn btn-sm" disabled={serviceBusy || !stage3Caps.service_installed}
                    onClick={() => void handleServiceAction('uninstall')}>
                    {copy.serviceUninstallAction}
                  </button>
                </div>
                {serviceNotice && (
                  <div className="alert-banner" role="status" data-tone={serviceNotice.ok ? 'ok' : 'danger'}>
                    <span>{serviceNotice.message}</span>
                  </div>
                )}
              </section>
            )}
          </>
        )}
      </div>
    </section>
  );
};
