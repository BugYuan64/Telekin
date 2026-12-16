/** Presents the remote clipboard, stream settings, file transfer, and shortcuts using viewport state and actions. */

import { useRef, useState, type ClipboardEvent, type FormEventHandler, type KeyboardEvent } from 'react';
import { ChevronLeft, ChevronRight, Copy, ImagePlus, RefreshCw, RotateCcw, Send } from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import { getUnsupportedProfileReason, type ClientMediaCapabilities } from '../../media/MediaCodecProbe';
import {
  MAX_GAMEPAD_SLOTS,
  MAX_VIRTUAL_MONITORS,
  QUALITY_BITRATE_SPEC,
  QUALITY_FPS_SPEC,
  effectiveBitrateFor,
  getQualityTierSpec,
  inferQualityTierFromMaxWidth,
  type AudioDeviceInfo,
  type AudioProcessingMode,
  type ChromaSubsampling,
  type ColorDepth,
  type FeatureActionResult,
  type HostSummary,
  type LocalShortcutAction,
  type LocalShortcutBinding,
  type MouseMode,
  type OsKeyMapMode,
  type PrivilegeLevel,
  type QualityTier,
  type RemoteInputPreferences,
  type SecondScreenOrientation,
  type VideoCodec,
  type VirtualDisplayCommand,
} from '../../protocol/messages';

import { FileTransferDrawer, type FileTransferDrawerProps } from './FileTransferDrawer';
import type { NamedRemoteShortcut } from './MobileMacros';
import { NamedShortcutsSection } from './NamedShortcutsSection';
import {
  mergeRecommendedQualityPatch,
  validateQualityProfileCompatibility,
} from './QualitySemantics';
import { RemoteAgentDrawer, type RemoteAgentDrawerProps } from './RemoteAgentDrawer';
import {
  QUALITY_TIERS,
  formatBitrateMbps,
  resolveClampedStreamDisplay,
  type ClampedStreamDisplay,
} from './RemoteInputMath';
import {
  DEFAULT_LOCAL_SHORTCUTS,
  formatComboForDisplay,
  formatKeyboardEventToCombo,
  updateShortcutBinding,
} from './RemoteShortcuts';

export type RemoteDrawer = 'clipboard' | 'quality' | 'shortcuts' | 'files' | 'agent';

const DISPLAY_MODES = {
  '1920x1080@60': { width: 1920, height: 1080, refresh_hz: 60 },
  '1920x1080@120': { width: 1920, height: 1080, refresh_hz: 120 },
  '2560x1440@60': { width: 2560, height: 1440, refresh_hz: 60 },
  '2560x1440@120': { width: 2560, height: 1440, refresh_hz: 120 },
  '3840x2160@60': { width: 3840, height: 2160, refresh_hz: 60 },
} as const;

const MOUSE_MODES: ReadonlyArray<{ mode: MouseMode; label: string; desc: string }> = [
  { mode: 'smart', label: COPY.remote.mouseModeSmart, desc: COPY.remote.mouseModeSmartDesc },
  { mode: 'game', label: COPY.remote.mouseModeGame, desc: COPY.remote.mouseModeGameDesc },
  { mode: 'emulated', label: COPY.remote.mouseModeEmulated, desc: COPY.remote.mouseModeEmulatedDesc },
];

const INPUT_PREF_SLIDERS = [
  { key: 'pointerSensitivity', label: COPY.remote.pointerSensitivityLabel, testId: 'pref-pointer-sensitivity' },
  { key: 'wheelSpeed', label: COPY.remote.wheelSpeedLabel, testId: 'pref-wheel-speed' },
] as const;

const INPUT_PREF_TOGGLES = [
  {
    key: 'naturalScroll',
    label: COPY.remote.naturalScrollToggle,
    desc: COPY.remote.naturalScrollDesc,
    testId: 'pref-natural-scroll',
  },
  {
    key: 'hideLocalCursor',
    label: COPY.remote.hideLocalCursorToggle,
    desc: COPY.remote.hideLocalCursorDesc,
    testId: 'pref-hide-local-cursor',
  },
  {
    key: 'adaptiveQuality',
    label: COPY.remote.adaptiveQualityToggle,
    desc: COPY.remote.adaptiveQualityDesc,
    testId: 'pref-adaptive-quality',
  },
  {
    key: 'fullscreenEdgeReveal',
    label: COPY.remote.fullscreenEdgeRevealToggle,
    desc: COPY.remote.fullscreenEdgeRevealDesc,
    testId: 'pref-fullscreen-edge-reveal',
  },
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

const MODIFIER_ONLY_CODES = new Set([
  'ControlLeft',
  'ControlRight',
  'AltLeft',
  'AltRight',
  'ShiftLeft',
  'ShiftRight',
  'MetaLeft',
  'MetaRight',
]);

export type DisplayModePreset = keyof typeof DISPLAY_MODES;
type FeatureNotice = Pick<FeatureActionResult, 'ok' | 'message'>;

function formatCapturePixelFormat(format: string): string {
  const normalized = format.toLowerCase();
  if (normalized === 'nv12_gpu') return COPY.remote.captureFormatNv12Gpu;
  if (normalized === 'bgra' || normalized === 'dxgi_bgra') return COPY.remote.captureFormatBgra;
  if (normalized === 'gdi') return COPY.remote.captureFormatGdi;
  return format;
}

function getCaptureFormatTone(format: string): 'ok' | 'warn' | undefined {
  const normalized = format.toLowerCase();
  if (normalized === 'nv12_gpu') return 'ok';
  if (normalized === 'gdi') return 'warn';
  return undefined;
}

function formatInputBackend(backend: string): string {
  const normalized = backend.toLowerCase();
  if (normalized === 'virtual_hid') return COPY.remote.inputBackendVhid;
  if (normalized === 'send_input' || normalized === 'win32_send_input') return COPY.remote.inputBackendSendInput;
  return backend;
}

export interface ClipboardDrawerProps {
  remoteClipboardNotice: string | null;
  clipboardStatus: string | null;
  clipboardDraft: string;
  setClipboardDraft: (value: string) => void;
  handlePushClipboard: () => void;
  handleCopyLocal: () => void;
  handleReadLocalAndPush: () => void;
  clipboardHtml?: string | null;
  clipboardImageDataUrl?: string | null;
  onPickClipboardImage?: (file: File) => void;
  onCopyImageLocal?: () => void;
  onPasteRichClipboard?: (event: ClipboardEvent<HTMLTextAreaElement>) => void;
}

export interface QualityDrawerProps {
  host: HostSummary | null;
  qualityTier?: QualityTier;
  onSelectQualityTier?: (tier: QualityTier) => void;
  fps: number;
  setFps: (fps: number) => void;
  onChangeFps?: (fps: number) => void;
  bitrateKbps: number;
  setBitrateKbps: (bitrateKbps: number) => void;
  manualBitrateEnabled?: boolean;
  onToggleManualBitrate?: (enabled: boolean) => void;
  onRestoreAutoBitrate?: () => void;
  allowHighFps?: boolean;
  onToggleAllowHighFps?: (enabled: boolean) => void;
  clampDisplay?: ClampedStreamDisplay | null;
  migrationNotice?: string | null;
  onDismissMigrationNotice?: () => void;
  maxWidth: number;
  setMaxWidth: (maxWidth: number) => void;
  monitorIndex: number;
  setMonitorDraft: (index: number) => void;
  onPrevMonitor?: () => void;
  onNextMonitor?: () => void;
  audioVolume: number;
  setAudioVolume: (volume: number) => void;
  useWebCodecsCanvas: boolean;
  codec: VideoCodec;
  setCodec: (codec: VideoCodec) => void;
  chroma: ChromaSubsampling;
  setChroma: (chroma: ChromaSubsampling) => void;
  colorDepth: ColorDepth;
  setColorDepth: (colorDepth: ColorDepth) => void;
  clientMediaCaps?: ClientMediaCapabilities | null;
  virtualDisplayDriver?: string | null;
  virtualMonitorCount?: number;
  maxVirtualMonitors?: number;
  privacyActive?: boolean;
  mouseMode?: MouseMode;
  onMouseModeChange?: (mode: MouseMode) => void;
  gameMouseSpeed?: number;
  onGameMouseSpeedChange?: (speed: number) => void;
  displayMode: DisplayModePreset;
  setDisplayMode: (preset: DisplayModePreset) => void;
  sendDisplayCommand: (command: VirtualDisplayCommand) => void;
  onMatchClientResolution: () => void;
  inputPrefs: RemoteInputPreferences;
  onInputPrefChange: <K extends keyof RemoteInputPreferences>(key: K, value: RemoteInputPreferences[K]) => void;
  handleApplyQuality: FormEventHandler<HTMLFormElement>;
  capturePixelFormat?: string | null;
  inputBackend?: string | null;
  gpuAdapter?: string | null;
  codecPolicyNotes?: readonly string[];
  audioDevices?: readonly AudioDeviceInfo[];
  activeAudioDeviceId?: string | null;
  onSelectAudioDevice?: (deviceId: string) => void;
  onRefreshAudioDevices?: () => void;
  audioProcessingMode?: AudioProcessingMode;
  onAudioProcessingModeChange?: (mode: AudioProcessingMode) => void;
  hostAudioMuted?: boolean;
  onHostAudioMuteChange?: (muted: boolean) => void;
  outputAudioDevices?: ReadonlyArray<{ deviceId: string; label: string }>;
  outputSinkId?: string;
  onOutputSinkChange?: (sinkId: string) => void;
  supportsGamepad?: boolean;
  maxGamepads?: number;
  gamepadDriver?: string | null;
  gamepadEnabled?: boolean;
  onGamepadEnabledChange?: (enabled: boolean) => void;
  gamepadDeadzone?: number;
  onGamepadDeadzoneChange?: (deadzone: number) => void;
  gamepadRumbleEnabled?: boolean;
  onGamepadRumbleChange?: (enabled: boolean) => void;
  connectedGamepadCount?: number;
  secondScreenActive?: boolean;
  secondScreenOrientation?: SecondScreenOrientation;
  onSecondScreenOrientationChange?: (orientation: SecondScreenOrientation) => void;
  onToggleSecondScreen?: () => void;
}

export interface ShortcutsDrawerProps {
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
  localShortcuts?: readonly LocalShortcutBinding[];
  onLocalShortcutsChange?: (bindings: LocalShortcutBinding[]) => void;
  onResetLocalShortcuts?: () => void;
  defaultTab?: 'remote' | 'local';
  namedShortcuts?: readonly NamedRemoteShortcut[];
  runningMacroName?: string | null;
  onTriggerNamedShortcut?: (item: NamedRemoteShortcut) => void;
  onStopMacro?: () => void;
  onUpsertNamedShortcut?: (draft: NamedRemoteShortcut) => { ok: true } | { ok: false; error: string };
  onDeleteNamedShortcut?: (id: string) => void;
  onRestoreNamedShortcuts?: () => void;
}

export interface RemoteDrawersProps {
  activeDrawer: RemoteDrawer | 'none';
  clipboard: ClipboardDrawerProps;
  quality: QualityDrawerProps;
  shortcuts: ShortcutsDrawerProps;
  files: FileTransferDrawerProps;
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
export function RemoteDrawers({ activeDrawer, clipboard, quality, shortcuts, files, agent }: RemoteDrawersProps) {
  if (activeDrawer === 'none') return null;
  return (
    <aside className="remote-side-drawer" data-drawer={activeDrawer}>
      {activeDrawer === 'clipboard' && <ClipboardDrawer {...clipboard} />}
      {activeDrawer === 'quality' && <QualityDrawer {...quality} />}
      {activeDrawer === 'shortcuts' && <ShortcutsDrawer {...shortcuts} />}
      {activeDrawer === 'files' && <FileTransferDrawer {...files} />}
      {activeDrawer === 'agent' && <RemoteAgentDrawer {...agent} />}
    </aside>
  );
}

/** Displays the shared clipboard draft, rich format badges, image preview, and local clipboard actions. */
function ClipboardDrawer({
  remoteClipboardNotice,
  clipboardStatus,
  clipboardDraft,
  setClipboardDraft,
  handlePushClipboard,
  handleCopyLocal,
  handleReadLocalAndPush,
  clipboardHtml = null,
  clipboardImageDataUrl = null,
  onPickClipboardImage,
  onCopyImageLocal,
  onPasteRichClipboard,
}: ClipboardDrawerProps) {
  const imageInputRef = useRef<HTMLInputElement | null>(null);

  return (
    <>
      <h2 className="card-title">{COPY.remote.clipboardTitle}</h2>
      {(clipboardHtml || clipboardImageDataUrl) && (
        <div className="stage3-badges-row" data-testid="clipboard-rich-badges">
          {clipboardHtml && (
            <span className="pill" data-tone="accent" data-testid="clipboard-html-badge">
              {COPY.remote.clipboardRichBadge}
            </span>
          )}
          {clipboardImageDataUrl && (
            <span className="pill" data-tone="ok" data-testid="clipboard-image-badge">
              {COPY.remote.clipboardImageBadge}
            </span>
          )}
        </div>
      )}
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
      {clipboardImageDataUrl && (
        <div className="clipboard-image-preview" data-testid="clipboard-image-preview">
          <img
            src={clipboardImageDataUrl}
            alt={COPY.remote.clipboardImageBadge}
            className="clipboard-image-thumb"
          />
          {onCopyImageLocal && (
            <div style={{ display: 'flex', justifyContent: 'flex-end' }}>
              <button
                type="button"
                className="btn btn-sm"
                onClick={onCopyImageLocal}
                data-testid="clipboard-copy-image-btn"
              >
                <Copy size={14} aria-hidden="true" />
                <span>{COPY.remote.clipboardCopyImage}</span>
              </button>
            </div>
          )}
        </div>
      )}
      <textarea
        className="textarea"
        value={clipboardDraft}
        onChange={(e) => setClipboardDraft(e.target.value)}
        onPaste={onPasteRichClipboard}
        placeholder={COPY.remote.clipboardPlaceholder}
        data-testid="clipboard-textarea"
      />
      <p className="field-hint" style={{ marginTop: 0 }}>
        {COPY.remote.clipboardRichHint}
      </p>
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
        {onPickClipboardImage && (
          <>
            <input
              ref={imageInputRef}
              type="file"
              accept="image/*"
              style={{ display: 'none' }}
              data-testid="clipboard-image-input"
              onChange={(e) => {
                const file = e.currentTarget.files?.[0];
                e.currentTarget.value = '';
                if (file) onPickClipboardImage(file);
              }}
            />
            <button
              type="button"
              className="btn btn-sm"
              onClick={() => imageInputRef.current?.click()}
              data-testid="clipboard-pick-image-btn"
            >
              <ImagePlus size={14} aria-hidden="true" />
              <span>{COPY.remote.clipboardPickImage}</span>
            </button>
          </>
        )}
      </div>
    </>
  );
}

/** Renders stream and display controls together with immediately applied input preferences. */
function QualityDrawer({
  host,
  qualityTier,
  onSelectQualityTier,
  fps,
  setFps,
  onChangeFps,
  bitrateKbps,
  setBitrateKbps,
  manualBitrateEnabled = false,
  onToggleManualBitrate,
  onRestoreAutoBitrate,
  allowHighFps,
  onToggleAllowHighFps,
  clampDisplay = null,
  migrationNotice = null,
  onDismissMigrationNotice,
  maxWidth,
  setMaxWidth,
  monitorIndex,
  setMonitorDraft,
  onPrevMonitor,
  onNextMonitor,
  audioVolume,
  setAudioVolume,
  useWebCodecsCanvas,
  codec,
  setCodec,
  chroma,
  setChroma,
  colorDepth,
  setColorDepth,
  clientMediaCaps = null,
  virtualDisplayDriver,
  virtualMonitorCount = 0,
  maxVirtualMonitors = MAX_VIRTUAL_MONITORS,
  privacyActive = false,
  mouseMode = 'smart',
  onMouseModeChange,
  gameMouseSpeed = 1.0,
  onGameMouseSpeedChange,
  displayMode,
  setDisplayMode,
  sendDisplayCommand,
  onMatchClientResolution,
  inputPrefs,
  onInputPrefChange,
  handleApplyQuality,
  capturePixelFormat = null,
  inputBackend = null,
  gpuAdapter = null,
  codecPolicyNotes,
  audioDevices = [],
  activeAudioDeviceId = null,
  onSelectAudioDevice,
  onRefreshAudioDevices,
  audioProcessingMode = 'raw_stereo',
  onAudioProcessingModeChange,
  hostAudioMuted = false,
  onHostAudioMuteChange,
  outputAudioDevices,
  outputSinkId = '',
  onOutputSinkChange,
  supportsGamepad = false,
  maxGamepads = MAX_GAMEPAD_SLOTS,
  gamepadDriver = null,
  gamepadEnabled = false,
  onGamepadEnabledChange,
  gamepadDeadzone = 0.08,
  onGamepadDeadzoneChange,
  gamepadRumbleEnabled = true,
  onGamepadRumbleChange,
  connectedGamepadCount = 0,
  secondScreenActive = false,
  secondScreenOrientation = 'landscape',
  onSecondScreenOrientationChange,
  onToggleSecondScreen,
}: QualityDrawerProps) {
  const [qualitySection, setQualitySection] = useState<'all' | 'video' | 'display' | 'audio' | 'input'>('all');
  const showVideo = qualitySection === 'all' || qualitySection === 'video';
  const showDisplay = qualitySection === 'all' || qualitySection === 'display';
  const showAudio = qualitySection === 'all' || qualitySection === 'audio';
  const showInput = qualitySection === 'all' || qualitySection === 'input';

  const monitorCount = host?.monitors.length ?? 1;
  const activeMonitor = host?.monitors.find((m) => m.index === monitorIndex) ?? host?.monitors[0];
  const activeTier: QualityTier = qualityTier ?? inferQualityTierFromMaxWidth(maxWidth);
  const activeTierSpec = getQualityTierSpec(activeTier);
  const highFpsUnlocked = allowHighFps ?? fps > QUALITY_FPS_SPEC.max;
  const fpsMin = QUALITY_FPS_SPEC.min;
  const fpsMax = highFpsUnlocked ? QUALITY_FPS_SPEC.high_fps_max : QUALITY_FPS_SPEC.max;
  const fpsStep = QUALITY_FPS_SPEC.step;
  const effectiveBitrate = manualBitrateEnabled ? bitrateKbps : effectiveBitrateFor(activeTier, fps);
  const effectiveBitrateMbps = formatBitrateMbps(effectiveBitrate);
  const effectiveClamp = clampDisplay ?? resolveClampedStreamDisplay(
    { qualityTier: activeTier, fps, maxWidth },
    {
      hostMaxFps: host?.capabilities?.max_fps,
      deviceMaxFps: clientMediaCaps?.recommendedMaxFps,
      sourceWidth: activeMonitor?.width,
    },
  );
  const supportsH265 = Boolean(clientMediaCaps?.h265_8bit || clientMediaCaps?.h265_hdr10);
  const supportsAv1 = Boolean(clientMediaCaps?.av1_8bit || clientMediaCaps?.av1_10bit);
  const supportsYuv444 = Boolean(clientMediaCaps?.h264_444);
  const supportsHdr10 = Boolean(clientMediaCaps?.h265_hdr10 || clientMediaCaps?.av1_10bit);
  const canSelectH265 = supportsH265 || codec === 'h265';
  const canSelectAv1 = supportsAv1 || codec === 'av1';
  const canSelectYuv444 = supportsYuv444 || chroma === 'yuv444';
  const canSelectHdr10 = supportsHdr10 || colorDepth === 'bit10_hdr10';
  const anyExperimentalCodecAvailable = canSelectH265 || canSelectAv1 || canSelectYuv444 || canSelectHdr10;

  const handleTierSelect = (nextTier: QualityTier) => {
    if (onSelectQualityTier) {
      onSelectQualityTier(nextTier);
      return;
    }
    const spec = getQualityTierSpec(nextTier);
    setMaxWidth(spec.maxWidth);
    if (!manualBitrateEnabled) {
      setBitrateKbps(effectiveBitrateFor(nextTier, fps));
    }
  };

  const handleFpsChange = (nextFps: number) => {
    const clampedFps = Math.min(fpsMax, Math.max(fpsMin, Math.round(nextFps)));
    if (onChangeFps) {
      onChangeFps(clampedFps);
      return;
    }
    setFps(clampedFps);
    if (!manualBitrateEnabled) {
      setBitrateKbps(effectiveBitrateFor(activeTier, clampedFps));
    }
  };

  const handleRestoreAuto = () => {
    if (onRestoreAutoBitrate) {
      onRestoreAutoBitrate();
      return;
    }
    onToggleManualBitrate?.(false);
    setBitrateKbps(effectiveBitrateFor(activeTier, fps));
  };

  const isSoleScreen = monitorCount <= 1;
  const virtualLimitReached = virtualMonitorCount >= maxVirtualMonitors;
  const createVirtualDisabled = !virtualDisplayDriver || virtualLimitReached;
  const removeVirtualDisabled = !virtualDisplayDriver || isSoleScreen;
  const unsupportedCodecReason = clientMediaCaps
    ? getUnsupportedProfileReason(clientMediaCaps, codec, chroma, colorDepth)
    : null;
  const qualityCompatIssues = validateQualityProfileCompatibility({
    codec,
    chroma,
    colorDepth,
    bitrateKbps,
    maxWidth,
    fps,
  });
  const handleApplyRecommendedCompat = () => {
    const fixed = mergeRecommendedQualityPatch(
      { codec, chroma, colorDepth, bitrateKbps, maxWidth, fps },
      qualityCompatIssues,
    );
    setCodec(fixed.codec);
    setChroma(fixed.chroma);
    setColorDepth(fixed.colorDepth);
    setBitrateKbps(fixed.bitrateKbps);
    setMaxWidth(fixed.maxWidth);
    setFps(fixed.fps);
  };
  const showHostPipeline = Boolean(
    gpuAdapter || capturePixelFormat || inputBackend || (codecPolicyNotes && codecPolicyNotes.length > 0),
  );
  const showOutputSink = Boolean(outputAudioDevices && outputAudioDevices.length > 0 && onOutputSinkChange);
  const showAudioSettings = Boolean(
    onSelectAudioDevice || onAudioProcessingModeChange || onHostAudioMuteChange || showOutputSink,
  );

  const stepMonitor = (delta: -1 | 1) => {
    if (delta < 0 && onPrevMonitor) {
      onPrevMonitor();
      return;
    }
    if (delta > 0 && onNextMonitor) {
      onNextMonitor();
      return;
    }
    const monitors = host?.monitors ?? [];
    if (monitors.length <= 1) return;
    const pos = Math.max(0, monitors.findIndex((m) => m.index === monitorIndex));
    setMonitorDraft(monitors[(pos + delta + monitors.length) % monitors.length].index);
  };

  return (
    <form className="form-stack" onSubmit={handleApplyQuality}>
      <h2 className="card-title">{COPY.remote.qualityTitle}</h2>
      <div className="segmented quality-section-nav" role="tablist" aria-label={COPY.remote.qualityTitle} data-testid="quality-section-nav">
        {(
          [
            ['all', COPY.remote.qualityNavAll],
            ['video', COPY.remote.qualityNavVideo],
            ['display', COPY.remote.qualityNavDisplay],
            ['audio', COPY.remote.qualityNavAudio],
            ['input', COPY.remote.qualityNavInput],
          ] as const
        ).map(([sectionId, label]) => (
          <button
            key={sectionId}
            type="button"
            role="tab"
            className="segmented-btn"
            aria-selected={qualitySection === sectionId}
            data-selected={qualitySection === sectionId}
            data-testid={`quality-nav-${sectionId}`}
            onClick={() => setQualitySection(sectionId)}
          >
            {label}
          </button>
        ))}
      </div>
      {showVideo && (
        <>
          {migrationNotice && (
            <div className="alert-banner" data-tone="accent" role="status" data-testid="stream-config-migration-notice">
              <span>{migrationNotice}</span>
              {onDismissMigrationNotice && (
                <button
                  type="button"
                  className="btn btn-sm"
                  data-testid="dismiss-migration-notice-btn"
                  onClick={onDismissMigrationNotice}
                >
                  {COPY.remote.dismissNotice}
                </button>
              )}
            </div>
          )}

          <div>
            <span className="field-label">{COPY.remote.qualityTierGroupAria}</span>
            <div
              className="segmented quality-tier-chips"
              role="group"
              aria-label={COPY.remote.qualityTierGroupAria}
              data-testid="quality-tier-group"
            >
              {QUALITY_TIERS.map((tier) => (
                <button
                  key={tier.id}
                  type="button"
                  className="segmented-btn"
                  data-selected={activeTier === tier.id}
                  aria-pressed={activeTier === tier.id}
                  data-testid={`preset-${tier.id}`}
                  onClick={() => handleTierSelect(tier.id)}
                >
                  {tier.label}
                </button>
              ))}
            </div>
            <p className="field-hint" style={{ marginTop: 6 }} data-testid="quality-tier-description">
              {activeTierSpec.description}
            </p>
          </div>

          <div>
            <div className="quality-slider-header">
              <label className="field-label" htmlFor="q-fps" style={{ marginBottom: 0 }}>
                {COPY.remote.fpsSliderLabel}: <span className="mono">{fps} fps</span>
              </label>
              <span className="field-hint mono" style={{ marginTop: 0 }}>
                {COPY.remote.fpsRangeHint(fpsMin, fpsMax)}
              </span>
            </div>
            <input
              id="q-fps"
              type="range"
              min={fpsMin}
              max={fpsMax}
              step={fpsStep}
              value={Math.min(fpsMax, Math.max(fpsMin, fps))}
              data-testid="quality-fps-slider"
              onChange={(e) => handleFpsChange(Number(e.target.value))}
              style={{ width: '100%' }}
            />
            {effectiveClamp.clampNotice && (
              <div className="alert-banner" data-tone="warn" role="status" data-testid="quality-clamp-notice" style={{ marginTop: 8 }}>
                <span>{effectiveClamp.clampNotice}</span>
              </div>
            )}
          </div>

          <div className="quality-bitrate-summary" data-testid="effective-bitrate-row">
            <div>
              <span className="field-label" style={{ marginBottom: 2 }}>{COPY.remote.effectiveBitrateLabel}</span>
              <div className="mono quality-bitrate-value" data-testid="effective-bitrate-text">
                {manualBitrateEnabled
                  ? COPY.remote.effectiveBitrateManual(effectiveBitrateMbps)
                  : COPY.remote.effectiveBitrateAuto(effectiveBitrateMbps)}
              </div>
            </div>
            {manualBitrateEnabled && (
              <button
                type="button"
                className="btn btn-sm"
                data-testid="restore-auto-bitrate-btn"
                onClick={handleRestoreAuto}
              >
                {COPY.remote.restoreAutoBitrate}
              </button>
            )}
          </div>
        </>
      )}

      {showDisplay && host && host.monitors.length > 0 && (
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
          {host.monitors.length > 1 && (
            <div className="remote-toolbar-group" style={{ marginTop: 6 }}>
              <button
                type="button"
                className="btn btn-sm"
                data-testid="drawer-prev-monitor-btn"
                onClick={() => stepMonitor(-1)}
              >
                <ChevronLeft size={14} aria-hidden="true" />
                {COPY.remote.prevMonitor}
              </button>
              <button
                type="button"
                className="btn btn-sm"
                data-testid="drawer-next-monitor-btn"
                onClick={() => stepMonitor(1)}
              >
                {COPY.remote.nextMonitor}
                <ChevronRight size={14} aria-hidden="true" />
              </button>
            </div>
          )}
        </div>
      )}

      {showAudio && (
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
      )}

      {showVideo && (
      <details className="quality-disclosure" data-testid="quality-advanced-disclosure">
        <summary className="quality-disclosure-summary">{COPY.remote.advancedQualitySummary}</summary>
        <div className="quality-disclosure-body">
          <label className="input-prefs-toggle">
            <input
              type="checkbox"
              checked={highFpsUnlocked}
              data-testid="unlock-high-fps-toggle"
              onChange={(e) => {
                const nextUnlocked = e.currentTarget.checked;
                onToggleAllowHighFps?.(nextUnlocked);
                if (!nextUnlocked && fps > QUALITY_FPS_SPEC.max) {
                  handleFpsChange(QUALITY_FPS_SPEC.max);
                }
              }}
            />
            <span className="input-prefs-toggle-body">
              <span>{COPY.remote.unlockHighFpsToggle}</span>
              <span className="input-prefs-desc">{COPY.remote.unlockHighFpsDesc}</span>
            </span>
          </label>

          <label className="input-prefs-toggle">
            <input
              type="checkbox"
              checked={manualBitrateEnabled}
              data-testid="manual-bitrate-toggle"
              onChange={(e) => {
                const nextManual = e.currentTarget.checked;
                if (onToggleManualBitrate) {
                  onToggleManualBitrate(nextManual);
                } else if (!nextManual) {
                  setBitrateKbps(effectiveBitrateFor(activeTier, fps));
                }
              }}
            />
            <span className="input-prefs-toggle-body">
              <span>{COPY.remote.manualBitrateToggle}</span>
              <span className="input-prefs-desc">{COPY.remote.manualBitrateDesc}</span>
            </span>
          </label>

          <div className="quality-manual-bitrate-controls" data-disabled={!manualBitrateEnabled}>
            <div className="quality-slider-header">
              <label className="field-label" htmlFor="q-bitrate" style={{ marginBottom: 0 }}>
                {COPY.remote.bitrateLabel}: <span className="mono">{effectiveBitrate} kbps</span>
              </label>
              <input
                type="number"
                className="input mono quality-bitrate-number"
                min={QUALITY_BITRATE_SPEC.min_kbps}
                max={QUALITY_BITRATE_SPEC.max_kbps}
                step={QUALITY_BITRATE_SPEC.round_step_kbps}
                disabled={!manualBitrateEnabled}
                value={effectiveBitrate}
                aria-label={COPY.remote.bitrateLabel}
                data-testid="manual-bitrate-input"
                onChange={(e) => {
                  const next = Number(e.target.value);
                  if (Number.isFinite(next)) setBitrateKbps(next);
                }}
              />
            </div>
            <input
              id="q-bitrate"
              type="range"
              min={QUALITY_BITRATE_SPEC.min_kbps}
              max={QUALITY_BITRATE_SPEC.max_kbps}
              step={QUALITY_BITRATE_SPEC.round_step_kbps}
              disabled={!manualBitrateEnabled}
              value={effectiveBitrate}
              data-testid="manual-bitrate-slider"
              onChange={(e) => setBitrateKbps(Number(e.target.value))}
              style={{ width: '100%' }}
            />
          </div>

          <div>
            <label className="field-label" htmlFor="q-width">
              {COPY.remote.customMaxWidthLabel}
            </label>
            <select
              id="q-width"
              className="select"
              data-testid="custom-max-width-select"
              value={maxWidth}
              onChange={(e) => setMaxWidth(Number(e.target.value))}
            >
              <option value={1280}>{COPY.remote.resolution720p}</option>
              <option value={1920}>{COPY.remote.resolution1080p}</option>
              <option value={2560}>{COPY.remote.resolution2k}</option>
              <option value={3840}>{COPY.remote.resolution4k}</option>
              <option value={0}>{COPY.remote.resolutionNative}</option>
            </select>
            <p className="field-hint" style={{ marginTop: 4 }}>
              {COPY.remote.customMaxWidthFollowTier}
            </p>
          </div>

          <details
            className="quality-disclosure quality-disclosure-nested"
            data-testid="quality-experimental-codec-disclosure"
          >
            <summary className="quality-disclosure-summary">
              <span>{COPY.remote.experimentalCodecSummary}</span>
              <span className="pill" data-tone="warn">{COPY.remote.experimentalCodecBadge}</span>
            </summary>
            <div className="quality-disclosure-body">
              <div className="stage3-badges-row">
                <span className="pill" data-tone={useWebCodecsCanvas ? 'accent' : undefined}>
                  {useWebCodecsCanvas ? COPY.remote.transportWebCodecs : COPY.remote.transportWebRtc}
                </span>
              </div>
              <p className="field-hint" style={{ marginTop: 0 }}>
                {COPY.remote.experimentalCodecDesc}
              </p>
              {!anyExperimentalCodecAvailable && (
                <p className="field-hint" style={{ marginTop: 0 }} data-testid="experimental-codec-unavailable-hint">
                  {COPY.remote.experimentalCodecNoneAvailable}
                </p>
              )}
              <label>
                <span className="field-label">{COPY.remote.codecLabel}</span>
                <select
                  className="select"
                  data-testid="codec-select"
                  value={codec}
                  onChange={(e) => setCodec(e.currentTarget.value as VideoCodec)}
                >
                  <option value="h264">{COPY.remote.codecH264}</option>
                  {canSelectH265 && <option value="h265">{COPY.remote.codecH265}</option>}
                  {canSelectAv1 && <option value="av1">{COPY.remote.codecAv1}</option>}
                </select>
              </label>
              <label>
                <span className="field-label">{COPY.remote.chromaLabel}</span>
                <select
                  className="select"
                  data-testid="chroma-select"
                  value={chroma}
                  onChange={(e) => setChroma(e.currentTarget.value as ChromaSubsampling)}
                >
                  <option value="yuv420">{COPY.remote.chroma420}</option>
                  {canSelectYuv444 && <option value="yuv444">{COPY.remote.chroma444}</option>}
                </select>
              </label>
              <label>
                <span className="field-label">{COPY.remote.colorDepthLabel}</span>
                <select
                  className="select"
                  data-testid="color-depth-select"
                  value={colorDepth}
                  onChange={(e) => setColorDepth(e.currentTarget.value as ColorDepth)}
                >
                  <option value="bit8">{COPY.remote.colorDepth8}</option>
                  {canSelectHdr10 && <option value="bit10_hdr10">{COPY.remote.colorDepth10Hdr}</option>}
                </select>
              </label>
              {unsupportedCodecReason && (
                <div className="alert-banner" data-tone="warn" role="status" data-testid="codec-capability-gate-notice">
                  <span>{unsupportedCodecReason}</span>
                </div>
              )}
              {qualityCompatIssues.length > 0 && (
                <div className="alert-banner quality-compat-notice" data-tone={qualityCompatIssues.some((i) => i.severity === 'warn') ? 'warn' : 'accent'} role="status" data-testid="quality-compat-notice">
                  <div className="quality-compat-list">
                    {qualityCompatIssues.map((issue) => (
                      <div key={issue.id}>{issue.message}</div>
                    ))}
                    <button
                      type="button"
                      className="btn btn-sm btn-primary"
                      data-testid="quality-compat-fix-btn"
                      onClick={handleApplyRecommendedCompat}
                    >
                      {COPY.remote.qualityCompatApplyRecommended}
                    </button>
                  </div>
                </div>
              )}
            </div>
          </details>
        </div>
      </details>
      )}

      {(showVideo || showDisplay) && (
      <button type="submit" className="btn btn-primary btn-sm">
        {COPY.remote.applyQuality}
      </button>
      )}

      {showVideo && showHostPipeline && (
        <section className="stage3-section" data-testid="host-pipeline-section">
          <h3 className="card-title">{COPY.remote.hostPipelineSectionTitle}</h3>
          <div className="stage3-badges-row">
            {gpuAdapter && (
              <span className="pill" data-testid="gpu-adapter-pill">
                {COPY.remote.gpuAdapterPrefix}{gpuAdapter}
              </span>
            )}
            {capturePixelFormat && (
              <span
                className="pill"
                data-tone={getCaptureFormatTone(capturePixelFormat)}
                data-testid="capture-format-pill"
              >
                {COPY.remote.captureFormatPrefix}{formatCapturePixelFormat(capturePixelFormat)}
              </span>
            )}
            {inputBackend && (
              <span
                className="pill"
                data-tone={inputBackend.toLowerCase() === 'virtual_hid' ? 'ok' : undefined}
                data-testid="input-backend-pill"
              >
                {COPY.remote.inputBackendPrefix}{formatInputBackend(inputBackend)}
              </span>
            )}
          </div>
          {codecPolicyNotes && codecPolicyNotes.length > 0 && (
            <ul className="gpu-policy-note-list" data-testid="gpu-codec-policy-notes">
              {codecPolicyNotes.map((note, idx) => (
                <li key={`${idx}-${note}`}>{note}</li>
              ))}
            </ul>
          )}
        </section>
      )}

      {showAudio && showAudioSettings && (
        <section className="stage3-section" data-testid="audio-settings-section">
          <h3 className="card-title">{COPY.remote.audioSectionTitle}</h3>
          {onSelectAudioDevice && (
            <div>
              <label className="field-label" htmlFor="q-audio-device">
                {COPY.remote.audioDeviceLabel}
              </label>
              <div className="audio-device-row">
                <select
                  id="q-audio-device"
                  className="select"
                  data-testid="audio-device-select"
                  value={activeAudioDeviceId ?? ''}
                  onChange={(e) => onSelectAudioDevice(e.currentTarget.value)}
                >
                  <option value="">{COPY.remote.audioDeviceDefault}</option>
                  {audioDevices.map((device) => (
                    <option key={device.id} value={device.id}>
                      {device.name}
                      {device.is_virtual ? ` ${COPY.remote.audioDeviceVirtualTag}` : ''}
                    </option>
                  ))}
                </select>
                <button
                  type="button"
                  className="btn btn-sm btn-icon"
                  data-testid="audio-device-refresh-btn"
                  title={COPY.remote.audioDeviceRefresh}
                  aria-label={COPY.remote.audioDeviceRefresh}
                  disabled={!onRefreshAudioDevices}
                  onClick={() => onRefreshAudioDevices?.()}
                >
                  <RefreshCw size={14} aria-hidden="true" />
                </button>
              </div>
            </div>
          )}
          {onAudioProcessingModeChange && (
            <label>
              <span className="field-label">{COPY.remote.audioProcessingLabel}</span>
              <select
                className="select"
                data-testid="audio-processing-select"
                value={audioProcessingMode}
                onChange={(e) => onAudioProcessingModeChange(e.currentTarget.value as AudioProcessingMode)}
              >
                <option value="raw_stereo">{COPY.remote.audioModeRawStereo}</option>
                <option value="voice_aec">{COPY.remote.audioModeVoiceAec}</option>
                <option value="night_normalize">{COPY.remote.audioModeNightNormalize}</option>
              </select>
            </label>
          )}
          {onHostAudioMuteChange && (
            <label className="input-prefs-toggle">
              <input
                type="checkbox"
                checked={hostAudioMuted}
                data-testid="host-audio-mute-toggle"
                onChange={(e) => onHostAudioMuteChange(e.currentTarget.checked)}
              />
              <span className="input-prefs-toggle-body">
                <span>{COPY.remote.audioHostMuteToggle}</span>
                <span className="input-prefs-desc">{COPY.remote.audioHostMuteHint}</span>
              </span>
            </label>
          )}
          {showOutputSink && outputAudioDevices && onOutputSinkChange && (
            <label>
              <span className="field-label">{COPY.remote.audioOutputSinkLabel}</span>
              <select
                className="select"
                data-testid="audio-output-sink-select"
                value={outputSinkId}
                onChange={(e) => onOutputSinkChange(e.currentTarget.value)}
              >
                <option value="">{COPY.remote.audioOutputSinkDefault}</option>
                {outputAudioDevices.map((device) => (
                  <option key={device.deviceId} value={device.deviceId}>
                    {device.label || device.deviceId}
                  </option>
                ))}
              </select>
            </label>
          )}
        </section>
      )}

      {showDisplay && (
      <section className="stage3-section">
        <h3 className="card-title">{COPY.remote.virtualDisplayTitle}</h3>
        <div className="stage3-badges-row">
          {virtualDisplayDriver ? (
            <>
              <span className="pill" data-tone="ok">
                {COPY.remote.virtualDisplayDetectedPrefix}{virtualDisplayDriver}
              </span>
              <span className="pill" data-testid="virtual-display-quota">
                {COPY.remote.virtualDisplayQuota(virtualMonitorCount, maxVirtualMonitors)}
              </span>
            </>
          ) : (
            <span className="field-hint">{COPY.remote.virtualDisplayNoneHint}</span>
          )}
        </div>
        <p className="field-hint" style={{ marginTop: 0 }} data-testid="virtual-display-auto-restore-hint">
          {COPY.remote.virtualDisplayAutoRestoreHint}
        </p>
        <label>
          <span className="field-label">{COPY.remote.displayModePresetLabel}</span>
          <select
            className="select"
            data-testid="display-mode-select"
            value={displayMode}
            onChange={(e) => setDisplayMode(e.currentTarget.value as DisplayModePreset)}
          >
            {Object.keys(DISPLAY_MODES).map((mode) => (
              <option key={mode} value={mode}>{mode}</option>
            ))}
          </select>
        </label>
        <div className="remote-toolbar-group">
          <button
            type="button"
            className="btn btn-sm btn-primary"
            data-testid="create-virtual-display-btn"
            disabled={createVirtualDisabled}
            title={
              !virtualDisplayDriver
                ? COPY.remote.virtualDisplayNoneHint
                : virtualLimitReached
                  ? COPY.remote.virtualDisplayLimitReached
                  : COPY.remote.createVirtualDisplay
            }
            onClick={() => sendDisplayCommand({ op: 'create_virtual_display', ...DISPLAY_MODES[displayMode] })}
          >
            {COPY.remote.createVirtualDisplay}
          </button>
          <button
            type="button"
            className="btn btn-sm btn-danger"
            data-testid="remove-virtual-display-btn"
            disabled={removeVirtualDisabled}
            title={
              isSoleScreen
                ? COPY.remote.virtualDisplaySoleGuard
                : !virtualDisplayDriver
                  ? COPY.remote.virtualDisplayNoneHint
                  : COPY.remote.removeVirtualDisplay
            }
            onClick={() => sendDisplayCommand({ op: 'remove_virtual_display', monitor_index: monitorIndex })}
          >
            {COPY.remote.removeVirtualDisplay}
          </button>
          <button
            type="button"
            className="btn btn-sm"
            data-testid="apply-display-mode-btn"
            onClick={() => sendDisplayCommand({ op: 'apply_mode', monitor_index: monitorIndex, ...DISPLAY_MODES[displayMode] })}
          >
            {COPY.remote.applyDisplayMode}
          </button>
          <button
            type="button"
            className="btn btn-sm"
            data-testid="match-resolution-btn"
            onClick={onMatchClientResolution}
          >
            {COPY.remote.matchClientResolution}
          </button>
          <button
            type="button"
            className="btn btn-sm"
            data-testid="restore-display-mode-btn"
            onClick={() => sendDisplayCommand({ op: 'restore_all' })}
          >
            {COPY.remote.restoreDisplayMode}
          </button>
          <button
            type="button"
            className="btn btn-sm"
            data-testid="refresh-display-btn"
            onClick={() => sendDisplayCommand({ op: 'refresh_topology' })}
          >
            {COPY.remote.refreshDisplayTopology}
          </button>
        </div>
        {virtualDisplayDriver && virtualLimitReached && (
          <p className="field-hint" style={{ marginTop: 0 }} data-testid="virtual-display-limit-hint">
            {COPY.remote.virtualDisplayLimitReached}
          </p>
        )}
        {isSoleScreen && (
          <p className="field-hint" style={{ marginTop: 0 }} data-testid="virtual-display-sole-guard">
            {COPY.remote.virtualDisplaySoleGuard}
          </p>
        )}
      </section>
      )}

      {showDisplay && onToggleSecondScreen && (
        <section className="stage3-section" data-testid="second-screen-section">
          <h3 className="card-title">{COPY.remote.secondScreenTitle}</h3>
          {secondScreenActive && (
            <div className="stage3-badges-row">
              <span className="pill" data-tone="ok" data-testid="second-screen-active-badge">
                {COPY.remote.secondScreenActiveBadge}
              </span>
            </div>
          )}
          <p className="field-hint" style={{ marginTop: 0 }}>
            {COPY.remote.secondScreenDesc}
          </p>
          <label>
            <span className="field-label">{COPY.remote.secondScreenOrientationLabel}</span>
            <select
              className="select"
              data-testid="second-screen-orientation-select"
              value={secondScreenOrientation}
              onChange={(e) => onSecondScreenOrientationChange?.(e.currentTarget.value as SecondScreenOrientation)}
            >
              <option value="landscape">{COPY.remote.secondScreenLandscape}</option>
              <option value="portrait">{COPY.remote.secondScreenPortrait}</option>
            </select>
          </label>
          <div className="remote-toolbar-group">
            <button
              type="button"
              className={`btn btn-sm${secondScreenActive ? ' btn-danger' : ' btn-primary'}`}
              aria-pressed={secondScreenActive}
              data-testid="second-screen-toggle-btn"
              onClick={onToggleSecondScreen}
            >
              {secondScreenActive ? COPY.remote.secondScreenExit : COPY.remote.secondScreenEnter}
            </button>
          </div>
        </section>
      )}

      {showInput && onGamepadEnabledChange && (
        <section className="stage3-section" data-testid="gamepad-settings-section">
          <h3 className="card-title">{COPY.remote.gamepadSectionTitle}</h3>
          <div className="stage3-badges-row">
            <span
              className="pill"
              data-tone={supportsGamepad ? 'ok' : 'warn'}
              data-testid="gamepad-driver-status"
            >
              {supportsGamepad
                ? COPY.remote.gamepadDriverReady(gamepadDriver || 'ViGEmBus', maxGamepads)
                : COPY.remote.gamepadDriverMissing}
            </span>
            <span className="pill" data-testid="gamepad-connected-count">
              {COPY.remote.gamepadConnectedCount(connectedGamepadCount)}
            </span>
          </div>
          <label className="input-prefs-toggle">
            <input
              type="checkbox"
              checked={gamepadEnabled}
              data-testid="gamepad-enabled-toggle"
              onChange={(e) => onGamepadEnabledChange(e.currentTarget.checked)}
            />
            <span className="input-prefs-toggle-body">
              <span>{COPY.remote.gamepadEnableToggle}</span>
            </span>
          </label>
          <label className="input-prefs-toggle">
            <input
              type="checkbox"
              checked={gamepadRumbleEnabled}
              data-testid="gamepad-rumble-toggle"
              onChange={(e) => onGamepadRumbleChange?.(e.currentTarget.checked)}
            />
            <span className="input-prefs-toggle-body">
              <span>{COPY.remote.gamepadRumbleToggle}</span>
            </span>
          </label>
          <label className="input-prefs-slider">
            <span>
              {COPY.remote.gamepadDeadzoneLabel}{' '}
              <span className="mono">{Math.round(gamepadDeadzone * 100)}%</span>
            </span>
            <input
              type="range"
              min={0}
              max={0.45}
              step={0.01}
              value={gamepadDeadzone}
              data-testid="gamepad-deadzone-slider"
              onChange={(e) => onGamepadDeadzoneChange?.(e.currentTarget.valueAsNumber)}
            />
          </label>
        </section>
      )}

      {showInput && (
      <div className="input-prefs-card" data-testid="input-prefs-card">
        <h3 className="card-title">{COPY.remote.inputSettingsTitle}</h3>

        <div className="mouse-mode-options" role="group" aria-label={COPY.remote.mouseModeTitle}>
          <span className="field-label" style={{ marginBottom: 2 }}>{COPY.remote.mouseModeTitle}</span>
          {MOUSE_MODES.map(({ mode, label, desc }) => {
            const selected = mouseMode === mode;
            return (
              <button
                key={mode}
                type="button"
                className="mouse-mode-option"
                data-selected={selected ? 'true' : 'false'}
                aria-pressed={selected}
                data-testid={`drawer-mouse-mode-${mode}`}
                onClick={() => onMouseModeChange?.(mode)}
              >
                <span className="mouse-mode-option-title">{label}</span>
                <span className="input-prefs-desc">{desc}</span>
              </button>
            );
          })}
          {mouseMode === 'emulated' && privacyActive && (
            <div className="alert-banner" data-tone="warn" role="status" data-testid="drawer-emulated-privacy-caveat">
              <span>{COPY.remote.emulatedPrivacyCaveat}</span>
            </div>
          )}
        </div>

        <label className="input-prefs-slider">
          <span>
            {COPY.remote.gameMouseSpeedLabel} <span className="mono">{gameMouseSpeed.toFixed(1)}×</span>
          </span>
          <input
            type="range"
            min={0.2}
            max={3.0}
            step={0.1}
            value={gameMouseSpeed}
            data-testid="pref-game-mouse-speed"
            onChange={(e) => onGameMouseSpeedChange?.(e.currentTarget.valueAsNumber)}
          />
        </label>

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

        {INPUT_PREF_TOGGLES.map(({ key, label, desc, testId }) => (
          <label key={key} className="input-prefs-toggle">
            <input
              type="checkbox"
              checked={inputPrefs[key]}
              data-testid={testId}
              onChange={(e) => onInputPrefChange(key, e.currentTarget.checked)}
            />
            <span className="input-prefs-toggle-body">
              <span>{label}</span>
              <span className="input-prefs-desc">{desc}</span>
            </span>
          </label>
        ))}

        <label style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
          <span className="field-label" style={{ marginBottom: 0 }}>{COPY.remote.osKeyMapLabel}</span>
          <select
            className="select"
            data-testid="pref-os-key-map"
            value={inputPrefs.osKeyMapMode ?? 'off'}
            onChange={(e) => onInputPrefChange('osKeyMapMode', e.currentTarget.value as OsKeyMapMode)}
          >
            <option value="off">{COPY.remote.osKeyMapOff}</option>
            <option value="mac_to_win">{COPY.remote.osKeyMapMacToWin}</option>
          </select>
          <span className="input-prefs-desc">{COPY.remote.osKeyMapDesc}</span>
        </label>
      </div>
      )}
    </form>
  );
}

/** Presents quick keys sent to host, plus customizable local shortcut bindings with live conflict detection. */
function ShortcutsDrawer({
  sendShortcut,
  releaseInputs,
  handleSyncLockKeys,
  handleResetInput,
  privilegeLevel,
  handleSendSas,
  privacyActive,
  togglePrivacy,
  featureNotice,
  mobileTextDraft,
  setMobileTextDraft,
  handleDirectText,
  handleMobilePasteText,
  localShortcuts = DEFAULT_LOCAL_SHORTCUTS,
  onLocalShortcutsChange,
  onResetLocalShortcuts,
  defaultTab = 'remote',
  namedShortcuts,
  runningMacroName = null,
  onTriggerNamedShortcut,
  onStopMacro,
  onUpsertNamedShortcut,
  onDeleteNamedShortcut,
  onRestoreNamedShortcuts,
}: ShortcutsDrawerProps) {
  const [activeTab, setActiveTab] = useState<'remote' | 'local'>(defaultTab);
  const [recordingAction, setRecordingAction] = useState<LocalShortcutAction | null>(null);
  const [shortcutError, setShortcutError] = useState<string | null>(null);

  const handleToggleShortcutEnabled = (action: LocalShortcutAction, enabled: boolean) => {
    setShortcutError(null);
    const next = localShortcuts.map((item) => (
      item.action === action ? { ...item, enabled } : item
    ));
    onLocalShortcutsChange?.(next);
  };

  const handleRecordKeyDown = (action: LocalShortcutAction, e: KeyboardEvent<HTMLButtonElement>) => {
    if (recordingAction !== action) return;
    e.preventDefault();
    e.stopPropagation();

    if (MODIFIER_ONLY_CODES.has(e.code)) {
      return;
    }

    const combo = formatKeyboardEventToCombo(e);
    if (!combo) {
      setShortcutError(COPY.remote.shortcutInvalidKeyError);
      return;
    }

    const { result, bindings } = updateShortcutBinding(localShortcuts, action, combo);
    if (!result.ok) {
      if (result.error === 'conflict') {
        const conflictLabel = result.conflictAction ? COPY.remote.localShortcutLabels[result.conflictAction] : '';
        setShortcutError(
          conflictLabel
            ? `${COPY.remote.shortcutConflictError}（冲突功能：${conflictLabel}）`
            : COPY.remote.shortcutConflictError,
        );
      } else {
        setShortcutError(COPY.remote.shortcutInvalidKeyError);
      }
      return;
    }

    setShortcutError(null);
    setRecordingAction(null);
    onLocalShortcutsChange?.(bindings);
  };

  const handleResetDefaults = () => {
    setShortcutError(null);
    setRecordingAction(null);
    if (onResetLocalShortcuts) {
      onResetLocalShortcuts();
    } else {
      onLocalShortcutsChange?.(DEFAULT_LOCAL_SHORTCUTS.map((binding) => ({ ...binding })));
    }
  };

  return (
    <>
      <h2 className="card-title">{COPY.remote.shortcutsTitle}</h2>

      <div className="segmented" role="tablist" aria-label={COPY.remote.shortcutsTitle} style={{ width: '100%' }}>
        <button
          type="button"
          role="tab"
          className="segmented-btn"
          style={{ flex: 1 }}
          aria-selected={activeTab === 'remote'}
          data-selected={activeTab === 'remote'}
          data-testid="shortcuts-tab-remote"
          onClick={() => {
            setActiveTab('remote');
            setRecordingAction(null);
          }}
        >
          {COPY.remote.shortcutsTabRemote}
        </button>
        <button
          type="button"
          role="tab"
          className="segmented-btn"
          style={{ flex: 1 }}
          aria-selected={activeTab === 'local'}
          data-selected={activeTab === 'local'}
          data-testid="shortcuts-tab-local"
          onClick={() => setActiveTab('local')}
        >
          {COPY.remote.shortcutsTabLocal}
        </button>
      </div>

      {activeTab === 'remote' ? (
        <>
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

          {namedShortcuts && onTriggerNamedShortcut && (
            <section className="stage3-section">
              <NamedShortcutsSection
                shortcuts={namedShortcuts}
                runningMacroName={runningMacroName}
                onTriggerShortcut={onTriggerNamedShortcut}
                onStopMacro={onStopMacro}
                onUpsertShortcut={onUpsertNamedShortcut}
                onDeleteShortcut={onDeleteNamedShortcut}
                onRestoreDefaults={onRestoreNamedShortcuts}
              />
            </section>
          )}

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
              <button
                type="button"
                className={`btn btn-sm${privacyActive ? ' btn-primary' : ''}`}
                aria-pressed={privacyActive}
                data-testid="privacy-screen-btn"
                onClick={togglePrivacy}
              >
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
      ) : (
        <div className="form-stack" data-testid="local-shortcuts-panel">
          <div className="alert-banner" role="note" data-testid="local-shortcuts-policy-notice">
            <span>{COPY.remote.localShortcutsPolicyNotice}</span>
          </div>

          {shortcutError && (
            <div className="alert-banner" data-tone="danger" role="alert" data-testid="shortcut-conflict-alert">
              <span>{shortcutError}</span>
            </div>
          )}

          {recordingAction && (
            <p className="field-hint" style={{ marginTop: 0 }} data-testid="shortcut-recording-hint">
              {COPY.remote.shortcutRecordingHint}
            </p>
          )}

          <div className="shortcut-editor-list">
            {localShortcuts.map((binding) => {
              const isRecording = recordingAction === binding.action;
              return (
                <div
                  key={binding.action}
                  className="shortcut-editor-row"
                  data-recording={isRecording ? 'true' : 'false'}
                  data-testid={`shortcut-row-${binding.action}`}
                >
                  <label className="shortcut-editor-meta">
                    <input
                      type="checkbox"
                      checked={binding.enabled}
                      data-testid={`shortcut-toggle-${binding.action}`}
                      onChange={(e) => handleToggleShortcutEnabled(binding.action, e.currentTarget.checked)}
                    />
                    <span>{COPY.remote.localShortcutLabels[binding.action]}</span>
                  </label>
                  <div className="shortcut-editor-controls">
                    <button
                      type="button"
                      className={`btn btn-sm mono shortcut-combo-pill${isRecording ? ' btn-primary' : ''}`}
                      data-testid={`shortcut-edit-${binding.action}`}
                      aria-pressed={isRecording}
                      onClick={() => {
                        setShortcutError(null);
                        setRecordingAction((current) => (current === binding.action ? null : binding.action));
                      }}
                      onKeyDown={(e) => handleRecordKeyDown(binding.action, e)}
                      onBlur={() => {
                        if (isRecording) setRecordingAction(null);
                      }}
                    >
                      {isRecording ? '按键录制中…' : formatComboForDisplay(binding.combo)}
                    </button>
                  </div>
                </div>
              );
            })}
          </div>

          <div className="remote-toolbar-group">
            <button
              type="button"
              className="btn btn-sm"
              data-testid="shortcut-reset-defaults"
              onClick={handleResetDefaults}
            >
              <RotateCcw size={13} aria-hidden="true" />
              <span>{COPY.remote.shortcutResetDefaults}</span>
            </button>
          </div>
        </div>
      )}
    </>
  );
}
