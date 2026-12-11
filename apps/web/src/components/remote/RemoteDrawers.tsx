/** Presents the remote clipboard, stream settings, and shortcuts using viewport state and actions. */

import type { FormEventHandler } from 'react';
import { Copy, Send } from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import type {
  ChromaSubsampling, ColorDepth, FeatureActionResult, HostSummary, PrivilegeLevel,
  RemoteInputPreferences, VideoCodec, VirtualDisplayCommand,
} from '../../protocol/messages';

import { RemoteAgentDrawer, type RemoteAgentDrawerProps } from './RemoteAgentDrawer';

export type RemoteDrawer = 'clipboard' | 'quality' | 'shortcuts' | 'agent';

const DISPLAY_MODES = {
  '1920x1080@60': { width: 1920, height: 1080, refresh_hz: 60 },
  '1920x1080@120': { width: 1920, height: 1080, refresh_hz: 120 },
  '2560x1440@60': { width: 2560, height: 1440, refresh_hz: 60 },
  '2560x1440@120': { width: 2560, height: 1440, refresh_hz: 120 },
  '3840x2160@60': { width: 3840, height: 2160, refresh_hz: 60 },
} as const;
const INPUT_PREF_SLIDERS = [
  { key: 'pointerSensitivity', label: COPY.remote.pointerSensitivityLabel, testId: 'pref-pointer-sensitivity' },
  { key: 'wheelSpeed', label: COPY.remote.wheelSpeedLabel, testId: 'pref-wheel-speed' },
] as const;
const INPUT_PREF_TOGGLES = [
  { key: 'naturalScroll', label: COPY.remote.naturalScrollToggle, testId: 'pref-natural-scroll' },
  { key: 'hideLocalCursor', label: COPY.remote.hideLocalCursorToggle, testId: 'pref-hide-local-cursor' },
  { key: 'adaptiveQuality', label: COPY.remote.adaptiveQualityToggle, testId: 'pref-adaptive-quality' },
  { key: 'fullscreenEdgeReveal', label: COPY.remote.fullscreenEdgeRevealToggle, testId: 'pref-fullscreen-edge-reveal' },
] as const;

const QUICK_SHORTCUTS = [
  { label: 'Win', codes: ['MetaLeft'] },
  { label: 'Alt+Tab', codes: ['AltLeft', 'Tab'] },
  { label: 'Win+D', codes: ['MetaLeft', 'KeyD'] },
  { label: 'Ctrl+C', codes: ['ControlLeft', 'KeyC'] },
  { label: 'Ctrl+V', codes: ['ControlLeft', 'KeyV'] },
  { label: COPY.remote.shortcutTaskManager, codes: ['ControlLeft', 'ShiftLeft', 'Escape'] },
  { label: COPY.remote.shortcutLockScreen, codes: ['MetaLeft', 'KeyL'] },
  { label: COPY.remote.shortcutTaskView, codes: ['MetaLeft', 'Tab'] },
  { label: COPY.remote.shortcutCloseWindow, codes: ['AltLeft', 'F4'] },
  { label: COPY.remote.shortcutUndo, codes: ['ControlLeft', 'KeyZ'] },
  { label: COPY.remote.shortcutSelectAll, codes: ['ControlLeft', 'KeyA'] },
  { label: COPY.remote.shortcutRefresh, codes: ['F5'] },
  { label: 'Esc', codes: ['Escape'] },
];

const PRIVILEGE_LABELS: Record<PrivilegeLevel, string> = {
  system_service: COPY.remote.privilegeSystemBadge,
  elevated_admin: COPY.remote.privilegeAdminBadge,
  standard_user: COPY.remote.privilegeStandardBadge,
};

export type DisplayModePreset = keyof typeof DISPLAY_MODES;
type FeatureNotice = Pick<FeatureActionResult, 'ok' | 'message'>;

interface ClipboardDrawerProps {
  remoteClipboardNotice: string | null;
  clipboardStatus: string | null;
  clipboardDraft: string;
  setClipboardDraft: (value: string) => void;
  handlePushClipboard: () => void;
  handleCopyLocal: () => void;
  handleReadLocalAndPush: () => void;
}

interface QualityDrawerProps {
  host: HostSummary | null;
  fps: number;
  setFps: (fps: number) => void;
  bitrateKbps: number;
  setBitrateKbps: (bitrateKbps: number) => void;
  maxWidth: number;
  setMaxWidth: (maxWidth: number) => void;
  monitorIndex: number;
  setMonitorDraft: (index: number) => void;
  audioVolume: number;
  setAudioVolume: (volume: number) => void;
  useWebCodecsCanvas: boolean;
  codec: VideoCodec;
  setCodec: (codec: VideoCodec) => void;
  chroma: ChromaSubsampling;
  setChroma: (chroma: ChromaSubsampling) => void;
  colorDepth: ColorDepth;
  setColorDepth: (colorDepth: ColorDepth) => void;
  virtualDisplayDriver?: string | null;
  displayMode: DisplayModePreset;
  setDisplayMode: (preset: DisplayModePreset) => void;
  sendDisplayCommand: (command: VirtualDisplayCommand) => void;
  onMatchClientResolution: () => void;
  inputPrefs: RemoteInputPreferences;
  onInputPrefChange: <K extends keyof RemoteInputPreferences>(key: K, value: RemoteInputPreferences[K]) => void;
  handleApplyQuality: FormEventHandler<HTMLFormElement>;
}

interface ShortcutsDrawerProps {
  sendShortcut: (codes: string[]) => void;
  releaseInputs: () => void;
  handleSyncLockKeys: () => void;
  handleResetInput: () => void;
  privilegeLevel?: PrivilegeLevel;
  handleSendSas: () => void;
  privacyActive: boolean;
  togglePrivacy: () => void;
  featureNotice: FeatureNotice | null;
  mobileTextDraft: string;
  setMobileTextDraft: (value: string) => void;
  handleDirectText: FormEventHandler<HTMLFormElement>;
  handleMobilePasteText: () => void;
}

interface RemoteDrawersProps {
  activeDrawer: RemoteDrawer | 'none';
  clipboard: ClipboardDrawerProps;
  quality: QualityDrawerProps;
  shortcuts: ShortcutsDrawerProps;
  agent: RemoteAgentDrawerProps;
}

/** Renders host feature feedback in the shortcuts panel or the viewport status area. */
export function RemoteFeatureNotice({ notice }: { notice: FeatureNotice | null }) {
  if (!notice) return null;
  return (
    <div className="alert-banner" data-tone={notice.ok ? 'ok' : 'warn'} role="status" data-testid="feature-notice">
      <span>{notice.message}</span>
    </div>
  );
}

/** Shows the current drawer while its draft state stays in the viewport. */
export function RemoteDrawers({ activeDrawer, clipboard, quality, shortcuts, agent }: RemoteDrawersProps) {
  if (activeDrawer === 'none') return null;
  return (
    <aside className="remote-side-drawer" data-drawer={activeDrawer}>
      {activeDrawer === 'clipboard' && <ClipboardDrawer {...clipboard} />}
      {activeDrawer === 'quality' && <QualityDrawer {...quality} />}
      {activeDrawer === 'shortcuts' && <ShortcutsDrawer {...shortcuts} />}
      {activeDrawer === 'agent' && <RemoteAgentDrawer {...agent} />}
    </aside>
  );
}

/** Displays the shared clipboard draft and local clipboard actions. */
function ClipboardDrawer({
  remoteClipboardNotice, clipboardStatus, clipboardDraft, setClipboardDraft,
  handlePushClipboard, handleCopyLocal, handleReadLocalAndPush,
}: ClipboardDrawerProps) {
  return (
    <>
      <h2 className="card-title">{COPY.remote.clipboardTitle}</h2>
      {remoteClipboardNotice && (
        <div className="alert-banner" data-tone="ok">
          <span>{remoteClipboardNotice}</span>
        </div>
      )}
      {clipboardStatus && (
        <div className="field-hint" style={{ marginTop: 0 }}>
          {clipboardStatus}
        </div>
      )}
      <textarea
        className="textarea"
        value={clipboardDraft}
        onChange={(e) => setClipboardDraft(e.target.value)}
        placeholder={COPY.remote.clipboardPlaceholder}
        data-testid="clipboard-textarea"
      />
      <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8 }}>
        <button
          type="button"
          className="btn btn-sm btn-primary"
          onClick={handlePushClipboard}
          data-testid="clipboard-push-btn"
        >
          <Send size={14} />
          <span>{COPY.remote.clipboardSend}</span>
        </button>
        <button type="button" className="btn btn-sm" onClick={handleCopyLocal}>
          <Copy size={14} />
          <span>{COPY.remote.clipboardCopyLocal}</span>
        </button>
        <button type="button" className="btn btn-sm" onClick={handleReadLocalAndPush}>
          <span>{COPY.remote.clipboardReadLocal}</span>
        </button>
      </div>
    </>
  );
}

/** Renders stream and display controls together with immediately applied input preferences. */
function QualityDrawer({
  host, fps, setFps, bitrateKbps, setBitrateKbps, maxWidth, setMaxWidth, monitorIndex, setMonitorDraft,
  audioVolume, setAudioVolume, useWebCodecsCanvas, codec, setCodec, chroma, setChroma, colorDepth, setColorDepth,
  virtualDisplayDriver, displayMode, setDisplayMode, sendDisplayCommand, onMatchClientResolution,
  inputPrefs, onInputPrefChange, handleApplyQuality,
}: QualityDrawerProps) {
  return (
    <form className="form-stack" onSubmit={handleApplyQuality}>
      <h2 className="card-title">{COPY.remote.qualityTitle}</h2>
      <div>
        <label className="field-label" htmlFor="q-fps">
          {COPY.remote.fpsLabel}: {fps} FPS
        </label>
        <select
          id="q-fps"
          className="select"
          value={fps}
          onChange={(e) => setFps(Number(e.target.value))}
        >
          <option value={15}>{COPY.remote.fpsOption15}</option>
          <option value={30}>{COPY.remote.fpsOption30}</option>
          <option value={45}>{COPY.remote.fpsOption45}</option>
          <option value={60}>{COPY.remote.fpsOption60}</option>
          <option value={90}>{COPY.remote.fpsOption90}</option>
          <option value={120}>{COPY.remote.fpsOption120}</option>
        </select>
      </div>

      <div>
        <label className="field-label" htmlFor="q-bitrate">
          {COPY.remote.bitrateLabel}: {bitrateKbps} kbps
        </label>
        <input
          id="q-bitrate"
          type="range"
          min={800}
          max={50000}
          step={100}
          value={bitrateKbps}
          onChange={(e) => setBitrateKbps(Number(e.target.value))}
          style={{ width: '100%' }}
        />
      </div>

      <div>
        <label className="field-label" htmlFor="q-width">
          {COPY.remote.maxWidthLabel}
        </label>
        <select
          id="q-width"
          className="select"
          value={maxWidth}
          onChange={(e) => setMaxWidth(Number(e.target.value))}
        >
          <option value={1280}>{COPY.remote.resolution720p}</option>
          <option value={1920}>{COPY.remote.resolution1080p}</option>
          <option value={2560}>{COPY.remote.resolution2k}</option>
          <option value={3840}>{COPY.remote.resolution4k}</option>
          <option value={0}>{COPY.remote.resolutionNative}</option>
        </select>
      </div>

      {host && host.monitors.length > 0 && (
        <div>
          <label className="field-label" htmlFor="q-monitor">
            {COPY.remote.monitorLabel}
          </label>
          <select
            id="q-monitor"
            className="select"
            value={monitorIndex}
            onChange={(e) => setMonitorDraft(Number(e.target.value))}
          >
            {host.monitors.map((m) => (
              <option key={m.index} value={m.index}>
                #{m.index + 1} {m.name} ({m.width}×{m.height})
              </option>
            ))}
          </select>
        </div>
      )}

      <div>
        <label className="field-label" htmlFor="q-volume">
          {COPY.remote.volumeLabel}: {Math.round(audioVolume * 100)}%
        </label>
        <input
          id="q-volume"
          type="range"
          min={0}
          max={1}
          step={0.05}
          value={audioVolume}
          onChange={(e) => setAudioVolume(Number(e.target.value))}
          style={{ width: '100%' }}
        />
      </div>

      <section className="stage3-section">
        <h3 className="card-title">{COPY.remote.codecSectionTitle}</h3>
        <div className="stage3-badges-row">
          <span className="pill" data-tone={useWebCodecsCanvas ? 'accent' : undefined}>
            {useWebCodecsCanvas ? COPY.remote.transportWebCodecs : COPY.remote.transportWebRtc}
          </span>
        </div>
        <label>
          <span className="field-label">{COPY.remote.codecLabel}</span>
          <select className="select" data-testid="codec-select" value={codec}
            onChange={(e) => setCodec(e.currentTarget.value as VideoCodec)}>
            <option value="h264">{COPY.remote.codecH264}</option>
            <option value="h265">{COPY.remote.codecH265}</option>
            <option value="av1">{COPY.remote.codecAv1}</option>
          </select>
        </label>
        <label>
          <span className="field-label">{COPY.remote.chromaLabel}</span>
          <select className="select" data-testid="chroma-select" value={chroma}
            onChange={(e) => setChroma(e.currentTarget.value as ChromaSubsampling)}>
            <option value="yuv420">{COPY.remote.chroma420}</option>
            <option value="yuv444">{COPY.remote.chroma444}</option>
          </select>
        </label>
        <label>
          <span className="field-label">{COPY.remote.colorDepthLabel}</span>
          <select className="select" data-testid="color-depth-select" value={colorDepth}
            onChange={(e) => setColorDepth(e.currentTarget.value as ColorDepth)}>
            <option value="bit8">{COPY.remote.colorDepth8}</option>
            <option value="bit10_hdr10">{COPY.remote.colorDepth10Hdr}</option>
          </select>
        </label>
      </section>

      <button type="submit" className="btn btn-primary btn-sm">
        {COPY.remote.applyQuality}
      </button>

      <section className="stage3-section">
        <h3 className="card-title">{COPY.remote.virtualDisplayTitle}</h3>
        <div className="stage3-badges-row">
          {virtualDisplayDriver ? (
            <span className="pill" data-tone="ok">
              {COPY.remote.virtualDisplayDetectedPrefix}{virtualDisplayDriver}
            </span>
          ) : <span className="field-hint">{COPY.remote.virtualDisplayNoneHint}</span>}
        </div>
        <label>
          <span className="field-label">{COPY.remote.displayModePresetLabel}</span>
          <select className="select" data-testid="display-mode-select" value={displayMode}
            onChange={(e) => setDisplayMode(e.currentTarget.value as DisplayModePreset)}>
            {Object.keys(DISPLAY_MODES).map((mode) => <option key={mode} value={mode}>{mode}</option>)}
          </select>
        </label>
        <div className="remote-toolbar-group">
          <button type="button" className="btn btn-sm" data-testid="apply-display-mode-btn"
            onClick={() => sendDisplayCommand({ op: 'apply_mode', monitor_index: monitorIndex, ...DISPLAY_MODES[displayMode] })}>
            {COPY.remote.applyDisplayMode}
          </button>
          <button type="button" className="btn btn-sm" data-testid="match-resolution-btn"
            onClick={onMatchClientResolution}>
            {COPY.remote.matchClientResolution}
          </button>
          <button type="button" className="btn btn-sm" data-testid="restore-display-mode-btn"
            onClick={() => sendDisplayCommand({ op: 'restore_all' })}>
            {COPY.remote.restoreDisplayMode}
          </button>
          <button type="button" className="btn btn-sm" data-testid="refresh-display-btn"
            onClick={() => sendDisplayCommand({ op: 'refresh_topology' })}>
            {COPY.remote.refreshDisplayTopology}
          </button>
        </div>
      </section>

      <div className="input-prefs-card" data-testid="input-prefs-card">
        <h3 className="card-title">{COPY.remote.inputSettingsTitle}</h3>
        {INPUT_PREF_SLIDERS.map(({ key, label, testId }) => (
          <label key={key} className="input-prefs-slider">
            <span>{label} <span className="mono">{inputPrefs[key].toFixed(1)}×</span></span>
            <input
              type="range"
              min={0.4}
              max={3.0}
              step={0.1}
              value={inputPrefs[key]}
              data-testid={testId}
              onChange={(e) => onInputPrefChange(key, e.currentTarget.valueAsNumber)}
            />
          </label>
        ))}
        {INPUT_PREF_TOGGLES.map(({ key, label, testId }) => (
          <label key={key} className="input-prefs-toggle">
            <input
              type="checkbox"
              checked={inputPrefs[key]}
              data-testid={testId}
              onChange={(e) => onInputPrefChange(key, e.currentTarget.checked)}
            />
            <span>{label}</span>
          </label>
        ))}
      </div>
    </form>
  );
}

/** Presents quick keys, host privilege and privacy, and direct text entry. */
function ShortcutsDrawer({
  sendShortcut, releaseInputs, handleSyncLockKeys, handleResetInput, privilegeLevel, handleSendSas, privacyActive,
  togglePrivacy, featureNotice, mobileTextDraft, setMobileTextDraft, handleDirectText, handleMobilePasteText,
}: ShortcutsDrawerProps) {
  return (
    <>
      <h2 className="card-title">{COPY.remote.shortcutsTitle}</h2>
      <div className="shortcut-grid">
        {QUICK_SHORTCUTS.map((sc) => (
          <button
            key={sc.label}
            type="button"
            className="btn btn-sm"
            onClick={() => sendShortcut(sc.codes)}
          >
            {sc.label}
          </button>
        ))}
        <button
          type="button"
          className="btn btn-sm"
          onClick={releaseInputs}
        >
          {COPY.remote.releaseKeys}
        </button>
        <button type="button" className="btn btn-sm" onClick={handleSyncLockKeys} data-testid="sync-lock-keys-btn">
          {COPY.remote.syncLockKeys}
        </button>
        <button type="button" className="btn btn-sm" onClick={handleResetInput} data-testid="reset-input-btn">
          {COPY.remote.resetInput}
        </button>
      </div>

      <section className="stage3-section">
        <div className="stage3-badges-row">
          <span className="pill">
            {PRIVILEGE_LABELS[privilegeLevel ?? 'standard_user']}
          </span>
        </div>
        <div className="remote-toolbar-group">
          <button type="button" className="btn btn-sm" data-testid="send-sas-btn" onClick={handleSendSas}>
            {COPY.remote.sendSas}
          </button>
          <button type="button" className={`btn btn-sm${privacyActive ? ' btn-primary' : ''}`}
            aria-pressed={privacyActive} data-testid="privacy-screen-btn" onClick={togglePrivacy}>
            {privacyActive ? COPY.remote.privacyScreenOn : COPY.remote.privacyScreenOff}
          </button>
        </div>
        <RemoteFeatureNotice notice={featureNotice} />
      </section>

      <form className="form-stack" style={{ marginTop: 8 }} onSubmit={handleDirectText}>
        <input
          className="input"
          value={mobileTextDraft}
          onChange={(e) => setMobileTextDraft(e.target.value)}
          placeholder={COPY.remote.sendTextPlaceholder}
          aria-label={COPY.remote.sendTextPlaceholder}
        />
        <div className="remote-toolbar-group">
          <button type="submit" className="btn btn-sm btn-primary" data-testid="direct-text-send-btn">
            {COPY.remote.sendDirectText}
          </button>
          <button type="button" className="btn btn-sm" onClick={handleMobilePasteText}>
            {COPY.remote.sendAndPaste}
          </button>
        </div>
      </form>
    </>
  );
}
