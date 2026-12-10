/** Displays remote session telemetry and dispatches toolbar actions to the viewport. */

import { useEffect, useState } from 'react';
import { ChevronDown, ChevronUp, Clipboard, Crosshair, KeyRound, Maximize2, Minimize2,
  Minus, MousePointer2, PhoneOff, Plus, RefreshCw, Sliders, Volume2, VolumeX } from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import type { HostSummary } from '../../protocol/messages';
import type { ConnectionStats } from '../../rtc/remoteSession';
import { QUALITY_PRESETS, type QualityPreset, type QualityPresetId, type ViewScaleMode } from './RemoteInputMath';

export type RemoteDrawer = 'clipboard' | 'quality' | 'shortcuts';

const PRESET_LABELS: Record<QualityPresetId, string> = {
  smooth: COPY.remote.presetSmooth,
  balanced: COPY.remote.presetBalanced,
  ultra: COPY.remote.presetUltra,
  nativeHighFps: COPY.remote.presetNativeHighFps,
};

const SCALE_OPTIONS: ReadonlyArray<{ mode: ViewScaleMode; label: string }> = [
  { mode: 'fit', label: COPY.remote.viewScaleFit },
  { mode: 'fill', label: COPY.remote.viewScaleFill },
  { mode: 'native', label: COPY.remote.viewScaleNative },
];

const DRAWER_OPTIONS = [
  { drawer: 'clipboard', label: COPY.remote.clipboardTitle, Icon: Clipboard },
  { drawer: 'quality', label: COPY.remote.qualityTitle, Icon: Sliders },
  { drawer: 'shortcuts', label: COPY.remote.shortcutsTitle, Icon: KeyRound },
] as const;

interface RemoteFloatingHudProps {
  host: HostSummary | null;
  sessionState: keyof typeof COPY.sessionState;
  stats: ConnectionStats | null;
  monitorIndex: number;
  activePreset: QualityPresetId | undefined;
  viewScaleMode: ViewScaleMode;
  zoom: number;
  isFullscreen: boolean;
  isPointerLocked: boolean;
  audioMuted: boolean;
  drawerTab: RemoteDrawer | 'none';
  adaptiveDegraded?: boolean;
  fullscreenEdgeReveal?: boolean;
  onCollapsedChange?: (collapsed: boolean) => void;
  onMonitorSelect: (index: number) => void;
  onPresetSelect: (preset: QualityPreset) => void;
  onScaleModeChange: (mode: ViewScaleMode) => void;
  onZoomChange: (zoom: number) => void;
  onPointerLockToggle: () => void;
  onAudioToggle: () => void;
  onDrawerToggle: (drawer: RemoteDrawer) => void;
  onRequestKeyframe: () => void;
  onFullscreenToggle: () => void;
  onDisconnect: () => void;
}

/** Keeps the fullscreen toolbar reachable through a center capsule at the top of the workspace. */
export function RemoteFloatingHud({
  host, sessionState, stats, monitorIndex, activePreset, viewScaleMode, zoom, isFullscreen,
  isPointerLocked, audioMuted, drawerTab, onMonitorSelect, onPresetSelect, onScaleModeChange,
  onZoomChange, onPointerLockToggle, onAudioToggle, onDrawerToggle, onRequestKeyframe,
  onFullscreenToggle, onDisconnect, adaptiveDegraded, fullscreenEdgeReveal, onCollapsedChange,
}: RemoteFloatingHudProps) {
  const [collapsed, setCollapsed] = useState(false);
  useEffect(() => {
    if (!isFullscreen) setCollapsed(false);
  }, [isFullscreen]);
  useEffect(() => {
    onCollapsedChange?.(collapsed);
  }, [collapsed, onCollapsedChange]);

  const icePath = stats?.icePath ?? 'unknown';
  const iceTone = icePath === 'relay' ? 'warn' : icePath === 'unknown' ? 'accent' : 'ok';
  const isExpanded = !isFullscreen || !collapsed;
  const audioLabel = audioMuted ? COPY.remote.audioOff : COPY.remote.audioOn;
  const pointerLabel = isPointerLocked ? COPY.remote.pointerLockActive : COPY.remote.pointerLockEnter;

  return (
    <>
      {isFullscreen && collapsed && fullscreenEdgeReveal && (
        <div
          className="remote-edge-reveal-zone"
          data-testid="fullscreen-edge-reveal"
          onMouseEnter={() => { if (!isPointerLocked) setCollapsed(false); }}
        />
      )}
      <div
        className="remote-floating-hud"
        data-collapsed={collapsed}
      >
        {isFullscreen && (
          <button
            type="button"
            className="btn btn-sm"
            style={{ display: 'flex', margin: '0 auto 6px', borderRadius: 999 }}
            aria-expanded={isExpanded}
            onClick={() => {
              if (isPointerLocked) onPointerLockToggle();
              setCollapsed(!collapsed);
            }}
          >
            {collapsed ? <ChevronDown size={15} /> : <ChevronUp size={15} />}
            {collapsed ? COPY.remote.hudExpand : COPY.remote.hudCollapse}
          </button>
        )}
        {isExpanded && (
          <div className="remote-toolbar" style={{ maxHeight: isFullscreen ? '45dvh' : '32dvh', overflowY: 'auto' }}>
            <div className="remote-toolbar-group">
              <strong>{host?.display_name ?? host?.host_id ?? COPY.remote.pageTitle}</strong>
              <span className="pill" data-tone={sessionState === 'connected' ? 'ok' : 'warn'}>
                {COPY.sessionState[sessionState]}
              </span>
              <span className="pill" data-tone={iceTone} data-testid="ice-path-pill">{COPY.icePath[icePath]}</span>
              {adaptiveDegraded && (
                <span className="pill" data-tone="warn" data-testid="adaptive-quality-pill">
                  {COPY.remote.adaptiveQualityActive}
                </span>
              )}
              <span className="pill mono" data-testid="telemetry-pill" style={{ fontVariantNumeric: 'tabular-nums' }}>
                {stats?.rttMs != null ? `${stats.rttMs} ms` : '-- ms'} · {stats?.videoFps ?? 0} FPS ·{' '}
                {stats?.videoWidth ?? 0}×{stats?.videoHeight ?? 0} · {stats?.bitrateKbps ?? 0} kbps
                {stats?.hostTelemetry?.encoder && ` · ${stats.hostTelemetry.encoder}`}
              </span>
            </div>

            <div className="remote-toolbar-group">
              {host && host.monitors.length > 1 && (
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
              )}
              <div className="segmented" role="group" aria-label={COPY.remote.presetGroupAria} style={{ flexWrap: 'wrap' }}>
                {QUALITY_PRESETS.map((preset) => (
                  <button
                    key={preset.id}
                    type="button"
                    className="segmented-btn"
                    data-selected={activePreset === preset.id}
                    aria-pressed={activePreset === preset.id}
                    data-testid={`preset-${preset.id}`}
                    onClick={() => onPresetSelect(preset)}
                  >
                    {PRESET_LABELS[preset.id]}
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
                <button type="button" className="btn btn-sm" title={COPY.remote.zoomOut} aria-label={COPY.remote.zoomOut}
                  disabled={zoom <= 1} onClick={() => onZoomChange(zoom - 0.25)}>
                  <Minus size={15} />
                </button>
                <button type="button" className="btn btn-sm mono" title={COPY.remote.zoomReset} aria-label={COPY.remote.zoomReset}
                  data-testid="zoom-reset-btn" onClick={() => onZoomChange(1)}>
                  {Math.round(zoom * 100)}%
                </button>
                <button type="button" className="btn btn-sm" title={COPY.remote.zoomIn} aria-label={COPY.remote.zoomIn}
                  disabled={zoom >= 4} onClick={() => onZoomChange(zoom + 0.25)}>
                  <Plus size={15} />
                </button>
              </div>
            </div>

            <div className="remote-toolbar-group">
              <button type="button" className={`btn btn-sm${isPointerLocked ? ' btn-primary' : ''}`}
                aria-pressed={isPointerLocked} data-testid="pointer-lock-btn" onClick={onPointerLockToggle}>
                {isPointerLocked ? <Crosshair size={15} /> : <MousePointer2 size={15} />}
                {pointerLabel}
              </button>
              <button type="button" className="btn btn-sm" aria-pressed={!audioMuted} onClick={onAudioToggle}>
                {audioMuted ? <VolumeX size={15} /> : <Volume2 size={15} />}
                {audioLabel}
              </button>
              {DRAWER_OPTIONS.map(({ drawer, label, Icon }) => (
                <button key={drawer} type="button" className="btn btn-sm" aria-expanded={drawerTab === drawer}
                  onClick={() => onDrawerToggle(drawer)}>
                  <Icon size={15} />
                  {label}
                </button>
              ))}
              <button type="button" className="btn btn-sm" title={COPY.remote.requestKeyframe}
                aria-label={COPY.remote.requestKeyframe} onClick={onRequestKeyframe}>
                <RefreshCw size={15} />
              </button>
              <button type="button" className="btn btn-sm" onClick={onFullscreenToggle}>
                {isFullscreen ? <Minimize2 size={15} /> : <Maximize2 size={15} />}
                {isFullscreen ? COPY.remote.exitFullscreen : COPY.remote.fullscreen}
              </button>
              <button type="button" className="btn btn-sm btn-danger" onClick={onDisconnect}>
                <PhoneOff size={15} />
                {COPY.remote.disconnect}
              </button>
            </div>
          </div>
        )}
      </div>
    </>
  );
}
