/** Displays remote session telemetry and dispatches toolbar actions to the viewport. */

import { useEffect, useRef, useState } from 'react';
import {
  Bot,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  ChevronUp,
  Clipboard,
  Crosshair,
  Eye,
  EyeOff,
  FolderUp,
  Keyboard,
  KeyRound,
  Maximize2,
  Minimize2,
  Minus,
  Monitor,
  MousePointer2,
  PhoneOff,
  PictureInPicture2,
  Pin,
  PinOff,
  Plus,
  RefreshCw,
  Sliders,
  Volume2,
  VolumeX,
} from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import {
  effectiveBitrateFor,
  getQualityTierSpec,
  type HostFeatureState,
  type HostSummary,
  type MediaTransportMode,
  type MouseMode,
  type QualityTier,
} from '../../protocol/messages';
import type { ConnectionStats } from '../../rtc/remoteSession';
import type { RemoteDrawer } from './RemoteDrawers';
import {
  QUALITY_PRESETS,
  QUALITY_TIERS,
  formatBitrateMbps,
  resolveQualityTierId,
  type LegacyQualityPresetId,
  type QualityPreset,
  type ViewScaleMode,
} from './RemoteInputMath';
import { TelemetryDiagnosticsPopover } from './TelemetryDiagnosticsPopover';

export type { RemoteDrawer } from './RemoteDrawers';

const TIER_LABELS: Record<QualityTier, string> = {
  smooth: COPY.remote.tierSmooth,
  hd: COPY.remote.tierHd,
  qhd: COPY.remote.tierQhd,
  native: COPY.remote.tierNative,
};

const SCALE_OPTIONS: ReadonlyArray<{ mode: ViewScaleMode; label: string }> = [
  { mode: 'fit', label: COPY.remote.viewScaleFit },
  { mode: 'fill', label: COPY.remote.viewScaleFill },
  { mode: 'native', label: COPY.remote.viewScaleNative },
];

const MOUSE_MODE_OPTIONS: ReadonlyArray<{
  mode: MouseMode;
  shortLabel: string;
  label: string;
  desc: string;
  Icon: typeof MousePointer2;
}> = [
  { mode: 'smart', shortLabel: '智能', label: COPY.remote.mouseModeSmart, desc: COPY.remote.mouseModeSmartDesc, Icon: MousePointer2 },
  { mode: 'game', shortLabel: '游戏', label: COPY.remote.mouseModeGame, desc: COPY.remote.mouseModeGameDesc, Icon: Crosshair },
  { mode: 'emulated', shortLabel: '仿真', label: COPY.remote.mouseModeEmulated, desc: COPY.remote.mouseModeEmulatedDesc, Icon: Monitor },
];

const DRAWER_OPTIONS = [
  { drawer: 'clipboard', label: COPY.remote.clipboardTitle, Icon: Clipboard },
  { drawer: 'quality', label: COPY.remote.qualityTitle, Icon: Sliders },
  { drawer: 'shortcuts', label: COPY.remote.shortcutsTitle, Icon: KeyRound },
  { drawer: 'files', label: COPY.remote.fileTransferTitle, Icon: FolderUp },
  { drawer: 'agent', label: COPY.remote.agent.title, Icon: Bot },
] as const;

export interface RemoteFloatingHudProps {
  host: HostSummary | null;
  hostFeatureState?: HostFeatureState | null;
  sessionState: keyof typeof COPY.sessionState;
  stats: ConnectionStats | null;
  monitorIndex: number;
  activePreset: QualityTier | LegacyQualityPresetId | undefined;
  activeTier?: QualityTier;
  targetFps?: number;
  targetBitrateKbps?: number;
  manualBitrateEnabled?: boolean;
  clampNotice?: string | null;
  viewScaleMode: ViewScaleMode;
  zoom: number;
  isFullscreen: boolean;
  compactCollapsible?: boolean;
  defaultCollapsed?: boolean;
  collapsed?: boolean;
  isPointerLocked: boolean;
  mouseMode?: MouseMode;
  onMouseModeChange?: (mode: MouseMode) => void;
  audioMuted: boolean;
  privacyScreenActive?: boolean;
  transportMode?: MediaTransportMode;
  webCodecsFps?: number;
  imeActive?: boolean;
  onImeToggle?: () => void;
  drawerTab: RemoteDrawer | 'none';
  activeFileTransferCount?: number;
  adaptiveDegraded?: boolean;
  fullscreenEdgeReveal?: boolean;
  miniWindowActive?: boolean;
  onMiniWindowToggle?: () => void;
  onCollapsedChange?: (collapsed: boolean) => void;
  onMonitorSelect: (index: number) => void;
  onPrevMonitor?: () => void;
  onNextMonitor?: () => void;
  onTierSelect?: (tier: QualityTier) => void;
  onPresetSelect: (preset: QualityPreset) => void;
  onScaleModeChange: (mode: ViewScaleMode) => void;
  onZoomChange: (zoom: number) => void;
  onZoomStep?: (delta: number) => void;
  onPointerLockToggle?: () => void;
  onAudioToggle: () => void;
  onPrivacyToggle?: () => void;
  onDrawerToggle: (drawer: RemoteDrawer) => void;
  onRequestKeyframe: () => void;
  onFullscreenToggle: () => void;
  onDisconnect: () => void;
}

/** Keeps the toolbar accessible through a sleek 32px translucent capsule when collapsed. */
export function RemoteFloatingHud({
  host,
  hostFeatureState = null,
  sessionState,
  stats,
  monitorIndex,
  activePreset,
  activeTier,
  targetFps,
  targetBitrateKbps,
  manualBitrateEnabled = false,
  clampNotice = null,
  viewScaleMode,
  zoom,
  isFullscreen,
  isPointerLocked,
  mouseMode,
  onMouseModeChange,
  audioMuted,
  drawerTab,
  activeFileTransferCount = 0,
  onMonitorSelect,
  onPrevMonitor,
  onNextMonitor,
  onTierSelect,
  onPresetSelect,
  onScaleModeChange,
  onZoomChange,
  onPointerLockToggle,
  onAudioToggle,
  onDrawerToggle,
  onRequestKeyframe,
  onFullscreenToggle,
  onDisconnect,
  adaptiveDegraded,
  fullscreenEdgeReveal = true,
  miniWindowActive = false,
  onMiniWindowToggle,
  collapsed: controlledCollapsed,
  onCollapsedChange,
  privacyScreenActive = false,
  transportMode,
  onPrivacyToggle,
  webCodecsFps,
  imeActive = false,
  onImeToggle,
  compactCollapsible = false,
  defaultCollapsed = false,
  onZoomStep,
}: RemoteFloatingHudProps) {
  const isControlled = controlledCollapsed !== undefined;
  const [internalCollapsed, setInternalCollapsed] = useState(Boolean(defaultCollapsed));
  const [hudPinned, setHudPinned] = useState(false);
  const [diagnosticsOpen, setDiagnosticsOpen] = useState(false);
  const autoCollapseTimerRef = useRef<number | null>(null);
  const isCollapsed = isControlled ? controlledCollapsed : internalCollapsed;

  const clearAutoCollapseTimer = () => {
    if (autoCollapseTimerRef.current !== null) {
      window.clearTimeout(autoCollapseTimerRef.current);
      autoCollapseTimerRef.current = null;
    }
  };

  useEffect(() => () => clearAutoCollapseTimer(), []);

  useEffect(() => {
    if (isCollapsed) setDiagnosticsOpen(false);
  }, [isCollapsed]);

  useEffect(() => {
    if (!isFullscreen) {
      clearAutoCollapseTimer();
      setHudPinned(false);
    }
  }, [isFullscreen]);

  useEffect(() => {
    if (!isControlled && defaultCollapsed) {
      setInternalCollapsed(true);
    }
  }, [defaultCollapsed, isControlled]);

  const setCollapsed = (next: boolean) => {
    clearAutoCollapseTimer();
    if (!isControlled) setInternalCollapsed(next);
    onCollapsedChange?.(next);
  };

  const scheduleFullscreenAutoCollapse = () => {
    clearAutoCollapseTimer();
    if (
      !isFullscreen ||
      hudPinned ||
      isCollapsed ||
      drawerTab !== 'none' ||
      diagnosticsOpen ||
      isPointerLocked
    ) {
      return;
    }
    autoCollapseTimerRef.current = window.setTimeout(() => {
      autoCollapseTimerRef.current = null;
      setCollapsed(true);
    }, 1800);
  };

  const activeMouseMode: MouseMode = mouseMode ?? (isPointerLocked ? 'game' : 'smart');
  const activeMouseOption = MOUSE_MODE_OPTIONS.find((item) => item.mode === activeMouseMode) ?? MOUSE_MODE_OPTIONS[0];
  const ActiveMouseIcon = activeMouseOption.Icon;

  const icePath = stats?.icePath ?? 'unknown';
  const iceTone = icePath === 'relay' ? 'warn' : icePath === 'unknown' ? 'accent' : 'ok';
  const displayFps = transportMode === 'webcodecs_dc'
    ? webCodecsFps || Math.round(stats?.hostTelemetry?.encode_fps ?? 0)
    : stats?.videoFps ?? 0;
  const resolvedTier = resolveQualityTierId(activeTier ?? activePreset);
  const summaryFps = targetFps ?? displayFps;
  const summaryBitrateKbps =
    targetBitrateKbps ??
    (resolvedTier && targetFps != null
      ? effectiveBitrateFor(resolvedTier, targetFps)
      : transportMode === 'webcodecs_dc' && (stats?.bitrateKbps ?? 0) === 0
        ? (stats?.hostTelemetry?.bitrate_kbps ?? 0)
        : (stats?.bitrateKbps ?? 0));
  const summaryTierLabel = resolvedTier ? getQualityTierSpec(resolvedTier).label : COPY.remote.tierHd;
  const summaryBitrateLabel =
    summaryBitrateKbps >= 1000
      ? `${formatBitrateMbps(summaryBitrateKbps)} Mbps`
      : `${summaryBitrateKbps} kbps`;
  const audioLabel = audioMuted ? COPY.remote.audioOff : COPY.remote.audioOn;
  const privacyLabel = privacyScreenActive ? COPY.remote.privacyScreenOn : COPY.remote.privacyScreenOff;
  const canCollapse = isFullscreen || compactCollapsible || isControlled || true;

  const stepZoom = (delta: number) => {
    if (onZoomStep) onZoomStep(delta);
    else onZoomChange(zoom + delta);
  };

  const selectMouseMode = (mode: MouseMode) => {
    if (onMouseModeChange) {
      onMouseModeChange(mode);
      return;
    }
    if (mode === 'game' || isPointerLocked) {
      onPointerLockToggle?.();
    }
  };

  const cycleMonitor = (delta: -1 | 1) => {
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
    const currentPos = Math.max(0, monitors.findIndex((m) => m.index === monitorIndex));
    const nextPos = (currentPos + delta + monitors.length) % monitors.length;
    onMonitorSelect(monitors[nextPos].index);
  };

  return (
    <>
      {isFullscreen && isCollapsed && fullscreenEdgeReveal && (
        <div
          className="remote-edge-reveal-zone"
          data-testid="fullscreen-edge-reveal"
          onMouseEnter={() => { if (!isPointerLocked) setCollapsed(false); }}
        />
      )}
      <div
        className="remote-floating-hud"
        data-collapsed={isCollapsed}
        style={!isFullscreen && isCollapsed ? { alignSelf: 'center', padding: 0, borderRadius: 999 } : undefined}
        onMouseEnter={clearAutoCollapseTimer}
        onMouseLeave={scheduleFullscreenAutoCollapse}
      >
        {isCollapsed ? (
          <button
            type="button"
            className="hud-collapsed-capsule"
            data-testid="hud-collapsed-capsule"
            aria-expanded={false}
            aria-label={COPY.remote.hudExpand}
            title={COPY.remote.hudExpand}
            onMouseEnter={() => { if (!isPointerLocked) setCollapsed(false); }}
            onClick={() => {
              if (isPointerLocked) selectMouseMode('smart');
              setCollapsed(false);
            }}
          >
            <span className="status-dot" data-tone={sessionState === 'connected' ? 'ok' : 'warn'} aria-hidden="true" />
            <span className="mono">
              {stats?.rttMs != null ? `${stats.rttMs}ms` : '--ms'} · {displayFps} FPS
            </span>
            <ActiveMouseIcon size={13} aria-hidden="true" />
            <ChevronDown size={14} aria-hidden="true" />
          </button>
        ) : (
          <div className="remote-toolbar" style={{ maxHeight: isFullscreen ? '45dvh' : '32dvh', overflowY: 'auto' }}>
            <div className="remote-toolbar-group">
              <strong>{host?.display_name ?? host?.host_id ?? COPY.remote.pageTitle}</strong>
              <span className="pill" data-tone={sessionState === 'connected' ? 'ok' : 'warn'}>
                {COPY.sessionState[sessionState]}
              </span>
              <span className="pill" data-tone={iceTone} data-testid="ice-path-pill">{COPY.icePath[icePath]}</span>
              {privacyScreenActive && (
                <span className="pill privacy-active-pill" data-tone="warn" data-testid="privacy-active-pill">
                  {COPY.remote.privacyScreenBadge}
                </span>
              )}
              {transportMode === 'webcodecs_dc' && (
                <span className="pill" data-tone="accent" data-testid="transport-mode-pill">
                  {COPY.remote.transportWebCodecs}
                </span>
              )}
              {adaptiveDegraded && (
                <span className="pill" data-tone="warn" data-testid="adaptive-quality-pill">
                  {COPY.remote.adaptiveQualityActive}
                </span>
              )}
              <span className="pill mono" data-testid="hud-quality-summary" style={{ fontVariantNumeric: 'tabular-nums' }}>
                {summaryTierLabel} · {summaryFps}fps · {summaryBitrateLabel}
                {manualBitrateEnabled ? ' (固定)' : ''}
              </span>
              {clampNotice && (
                <span className="pill" data-tone="warn" data-testid="hud-clamp-pill" title={clampNotice}>
                  {clampNotice}
                </span>
              )}
              <button
                type="button"
                className="pill mono telemetry-pill-btn"
                data-testid="telemetry-pill"
                aria-expanded={diagnosticsOpen}
                aria-label={COPY.remote.diagnosticsTriggerAria}
                title={COPY.remote.diagnosticsTriggerAria}
                style={{ fontVariantNumeric: 'tabular-nums' }}
                onClick={() => setDiagnosticsOpen((open) => !open)}
              >
                {stats?.rttMs != null ? `${stats.rttMs} ms` : '-- ms'} ·{' '}
                {displayFps} FPS · {stats?.videoWidth ?? 0}×{stats?.videoHeight ?? 0} ·{' '}
                {transportMode === 'webcodecs_dc' && (stats?.bitrateKbps ?? 0) === 0
                  ? (stats?.hostTelemetry?.bitrate_kbps ?? 0)
                  : (stats?.bitrateKbps ?? 0)}{' '}
                kbps
                {stats?.hostTelemetry?.encoder && ` · ${stats.hostTelemetry.encoder}`}
              </button>
            </div>

            <div className="remote-toolbar-group">
              {host && host.monitors.length > 1 && (
                <div className="remote-toolbar-group">
                  <button
                    type="button"
                    className="btn btn-sm"
                    title={COPY.remote.prevMonitor}
                    aria-label={COPY.remote.prevMonitor}
                    data-testid="hud-prev-monitor-btn"
                    onClick={() => cycleMonitor(-1)}
                  >
                    <ChevronLeft size={14} aria-hidden="true" />
                  </button>
                  <div className="segmented" role="group" aria-label={COPY.remote.monitorLabel} style={{ flexWrap: 'wrap' }}>
                    {host.monitors.map((monitor) => (
                      <button
                        key={monitor.index}
                        type="button"
                        className="segmented-btn"
                        data-selected={monitorIndex === monitor.index}
                        aria-pressed={monitorIndex === monitor.index}
                        title={`${monitor.name} (${monitor.width}×${monitor.height})`}
                        onClick={() => onMonitorSelect(monitor.index)}
                      >
                        {COPY.remote.monitorQuickPrefix}{monitor.index + 1}
                      </button>
                    ))}
                  </div>
                  <button
                    type="button"
                    className="btn btn-sm"
                    title={COPY.remote.nextMonitor}
                    aria-label={COPY.remote.nextMonitor}
                    data-testid="hud-next-monitor-btn"
                    onClick={() => cycleMonitor(1)}
                  >
                    <ChevronRight size={14} aria-hidden="true" />
                  </button>
                </div>
              )}
              <div className="segmented" role="group" aria-label={COPY.remote.qualityTierGroupAria} style={{ flexWrap: 'wrap' }}>
                {QUALITY_TIERS.map((tier) => (
                  <button
                    key={tier.id}
                    type="button"
                    className="segmented-btn"
                    data-selected={resolvedTier === tier.id}
                    aria-pressed={resolvedTier === tier.id}
                    data-testid={`preset-${tier.id}`}
                    title={tier.description}
                    onClick={() => {
                      if (onTierSelect) {
                        onTierSelect(tier.id);
                      } else {
                        const preset = QUALITY_PRESETS.find((p) => p.id === tier.id) ?? QUALITY_PRESETS[1];
                        onPresetSelect(preset);
                      }
                    }}
                  >
                    {TIER_LABELS[tier.id]}
                  </button>
                ))}
              </div>
              <div className="segmented" role="group" aria-label={COPY.remote.viewScaleGroupAria} style={{ flexWrap: 'wrap' }}>
                {SCALE_OPTIONS.map(({ mode, label }) => (
                  <button
                    key={mode}
                    type="button"
                    className="segmented-btn"
                    data-selected={viewScaleMode === mode}
                    aria-pressed={viewScaleMode === mode}
                    data-testid={`scale-${mode}`}
                    onClick={() => onScaleModeChange(mode)}
                  >
                    {label}
                  </button>
                ))}
              </div>
              <div className="remote-toolbar-group">
                <button
                  type="button"
                  className="btn btn-sm"
                  title={COPY.remote.zoomOut}
                  aria-label={COPY.remote.zoomOut}
                  disabled={zoom <= 1}
                  onClick={() => stepZoom(-0.25)}
                >
                  <Minus size={15} />
                </button>
                <button
                  type="button"
                  className="btn btn-sm mono"
                  title={COPY.remote.zoomReset}
                  aria-label={COPY.remote.zoomReset}
                  data-testid="zoom-reset-btn"
                  onClick={() => onZoomChange(1)}
                >
                  {Math.round(zoom * 100)}%
                </button>
                <button
                  type="button"
                  className="btn btn-sm"
                  title={COPY.remote.zoomIn}
                  aria-label={COPY.remote.zoomIn}
                  disabled={zoom >= 4}
                  onClick={() => stepZoom(0.25)}
                >
                  <Plus size={15} />
                </button>
              </div>
            </div>

            <div className="remote-toolbar-group">
              <div className="segmented" role="group" aria-label={COPY.remote.mouseModeTitle}>
                {MOUSE_MODE_OPTIONS.map(({ mode, shortLabel, label, desc, Icon }) => (
                  <button
                    key={mode}
                    type="button"
                    className="segmented-btn hud-mouse-mode-btn"
                    data-selected={activeMouseMode === mode}
                    aria-pressed={activeMouseMode === mode}
                    aria-label={label}
                    title={`${label}：${desc}`}
                    data-testid={`mouse-mode-${mode}`}
                    onClick={() => selectMouseMode(mode)}
                  >
                    <Icon size={13} aria-hidden="true" />
                    <span>{shortLabel}</span>
                  </button>
                ))}
              </div>

              <button type="button" className="btn btn-sm" aria-pressed={!audioMuted} onClick={onAudioToggle}>
                {audioMuted ? <VolumeX size={15} /> : <Volume2 size={15} />}
                {audioLabel}
              </button>
              {onImeToggle && (
                <button
                  type="button"
                  className={`btn btn-sm${imeActive ? ' btn-primary' : ''}`}
                  aria-pressed={imeActive}
                  data-testid="ime-capture-btn"
                  onClick={onImeToggle}
                >
                  <Keyboard size={15} aria-hidden="true" />
                  {COPY.remote.imeCaptureToggle}
                </button>
              )}
              {onPrivacyToggle && (
                <button
                  type="button"
                  className={`btn btn-sm${privacyScreenActive ? ' btn-primary' : ''}`}
                  aria-pressed={privacyScreenActive}
                  aria-label={privacyLabel}
                  title={privacyLabel}
                  data-testid="hud-privacy-btn"
                  onClick={onPrivacyToggle}
                >
                  {privacyScreenActive ? <EyeOff size={15} aria-hidden="true" /> : <Eye size={15} aria-hidden="true" />}
                </button>
              )}
              {DRAWER_OPTIONS.map(({ drawer, label, Icon }) => (
                <button
                  key={drawer}
                  type="button"
                  className={`btn btn-sm${drawerTab === drawer ? ' btn-primary' : ''}`}
                  aria-expanded={drawerTab === drawer}
                  data-testid={`hud-drawer-${drawer}`}
                  onClick={() => onDrawerToggle(drawer)}
                >
                  <Icon size={15} />
                  {label}
                  {drawer === 'files' && activeFileTransferCount > 0 && (
                    <span className="pill" data-tone="accent">{activeFileTransferCount}</span>
                  )}
                </button>
              ))}
              {onMiniWindowToggle && (
                <button
                  type="button"
                  className={`btn btn-sm${miniWindowActive ? ' btn-primary' : ''}`}
                  aria-pressed={miniWindowActive}
                  data-testid="mini-window-btn"
                  onClick={onMiniWindowToggle}
                >
                  <PictureInPicture2 size={15} aria-hidden="true" />
                  {miniWindowActive ? COPY.remote.miniWindowExit : COPY.remote.miniWindowEnter}
                </button>
              )}
              <button
                type="button"
                className="btn btn-sm"
                title={COPY.remote.requestKeyframe}
                aria-label={COPY.remote.requestKeyframe}
                onClick={onRequestKeyframe}
              >
                <RefreshCw size={15} />
              </button>
              <button type="button" className="btn btn-sm" onClick={onFullscreenToggle}>
                {isFullscreen ? <Minimize2 size={15} /> : <Maximize2 size={15} />}
                {isFullscreen ? COPY.remote.exitFullscreen : COPY.remote.fullscreen}
              </button>
              {isFullscreen && (
                <button
                  type="button"
                  className={`btn btn-sm${hudPinned ? ' btn-primary' : ''}`}
                  aria-pressed={hudPinned}
                  title={hudPinned ? COPY.remote.hudUnpinToolbar : COPY.remote.hudPinToolbar}
                  aria-label={hudPinned ? COPY.remote.hudUnpinToolbar : COPY.remote.hudPinToolbar}
                  data-testid="hud-pin-btn"
                  onClick={() => {
                    clearAutoCollapseTimer();
                    setHudPinned((pinned) => !pinned);
                  }}
                >
                  {hudPinned ? <Pin size={14} aria-hidden="true" /> : <PinOff size={14} aria-hidden="true" />}
                </button>
              )}
              {canCollapse && (
                <button
                  type="button"
                  className="btn btn-sm"
                  aria-expanded={true}
                  title={COPY.remote.hudCollapse}
                  aria-label={COPY.remote.hudCollapse}
                  data-testid="hud-collapse-btn"
                  onClick={() => setCollapsed(true)}
                >
                  <ChevronUp size={15} aria-hidden="true" />
                </button>
              )}
              <button type="button" className="btn btn-sm btn-danger" onClick={onDisconnect}>
                <PhoneOff size={15} />
                {COPY.remote.disconnect}
              </button>
            </div>
          </div>
        )}
        {!isCollapsed && (
          <TelemetryDiagnosticsPopover
            open={diagnosticsOpen}
            stats={stats}
            hostFeatureState={hostFeatureState}
            transportMode={transportMode}
            webCodecsFps={webCodecsFps}
            onClose={() => setDiagnosticsOpen(false)}
          />
        )}
      </div>
    </>
  );
}
