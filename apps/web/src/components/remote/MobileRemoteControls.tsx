/**
 * 安卓/移动端横屏远控专属操作界面（参考 UU 远程横屏布局）。
 *
 * 职责：
 * - 右侧固定深色极简操作栏（操作 / 键盘 / 显示桌面 / 展示所有窗口）；
 * - 画面悬浮半透明人体工学鼠标键（左键蓝左、右键蓝右、中键蓝滚轮）与右侧竖向滚轮滑动条，
 *   支持与画面单指触控并发的多点拖拽（左手按住左键、右手滑屏框选/拖窗口）；
 * - 展开「操作」与「键盘」浮层抽屉，完整收纳画质预设、1:1 相对触控灵敏度、剪贴板、音视频与断开控制。
 */

import React, { useEffect, useRef, useState } from 'react';
import {
  ArrowLeft,
  Bot,
  Clipboard,
  Eye,
  EyeOff,
  FolderUp,
  Keyboard,
  PhoneOff,
  RefreshCw,
  Send,
  Sliders,
  Volume2,
  VolumeX,
  X,
} from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import type { HostSummary, MouseButtonKind, RemoteInputPreferences } from '../../protocol/messages';
import type { ConnectionStats } from '../../rtc/remoteSession';
import type { RemoteDrawer } from './RemoteDrawers';
import { QUALITY_PRESETS, type QualityPreset, type QualityPresetId } from './RemoteInputMath';
import type { TouchMode } from './RemoteTouchBar';

const DOCK_COPY = COPY.remote.mobileDock;

const PRESET_LABELS: Record<QualityPresetId, string> = {
  smooth: COPY.remote.presetSmooth,
  balanced: COPY.remote.presetBalanced,
  ultra: COPY.remote.presetUltra,
  nativeHighFps: COPY.remote.presetNativeHighFps,
};

const STICKY_MODIFIERS = [
  { label: 'Ctrl', code: 'ControlLeft' },
  { label: 'Alt', code: 'AltLeft' },
  { label: 'Shift', code: 'ShiftLeft' },
  { label: 'Win', code: 'MetaLeft' },
] as const;

const MOBILE_QUICK_KEYS = [
  { label: 'Esc', codes: ['Escape'] },
  { label: 'Tab', codes: ['Tab'] },
  { label: 'Enter', codes: ['Enter'] },
  { label: '⌫', codes: ['Backspace'] },
  { label: 'Del', codes: ['Delete'] },
  { label: '↑', codes: ['ArrowUp'] },
  { label: '↓', codes: ['ArrowDown'] },
  { label: '←', codes: ['ArrowLeft'] },
  { label: '→', codes: ['ArrowRight'] },
] as const;

const MOBILE_COMBOS = [
  { label: 'Ctrl+C', codes: ['ControlLeft', 'KeyC'] },
  { label: 'Ctrl+V', codes: ['ControlLeft', 'KeyV'] },
  { label: 'Ctrl+Z', codes: ['ControlLeft', 'KeyZ'] },
  { label: 'Ctrl+A', codes: ['ControlLeft', 'KeyA'] },
  { label: 'Alt+Tab', codes: ['AltLeft', 'Tab'] },
  { label: 'Alt+F4', codes: ['AltLeft', 'F4'] },
  { label: COPY.remote.shortcutTaskManager, codes: ['ControlLeft', 'ShiftLeft', 'Escape'] },
] as const;

/** 鼠标按键悬浮图（亮蓝高亮对应左/右/中键，风格对齐参考图）。 */
function MouseOverlayIcon({ active }: { active: 'left' | 'right' | 'middle' }) {
  const blue = '#2b7cff';
  const body = '#e2e6ed';
  const stroke = '#1f2430';
  return (
    <svg viewBox="0 0 36 44" width="28" height="34" aria-hidden="true">
      {/* 鼠标主体外轮廓 */}
      <rect x="6" y="4" width="24" height="36" rx="12" fill={body} stroke={stroke} strokeWidth="1.8" />
      {/* 左键高亮 */}
      {active === 'left' && (
        <path d="M18 4.9H17C11.1 4.9 6.9 9.1 6.9 15V19H18V4.9Z" fill={blue} />
      )}
      {/* 右键高亮 */}
      {active === 'right' && (
        <path d="M18 4.9H19C24.9 4.9 29.1 9.1 29.1 15V19H18V4.9Z" fill={blue} />
      )}
      {/* 键区中缝 */}
      <line x1="18" y1="4.8" x2="18" y2="19.5" stroke={stroke} strokeWidth="1.5" />
      <line x1="6.8" y1="19.5" x2="29.2" y2="19.5" stroke={stroke} strokeWidth="1.2" strokeOpacity="0.45" />
      {/* 中键滚轮 */}
      <rect
        x="16.1"
        y="9.2"
        width="3.8"
        height="7.4"
        rx="1.9"
        fill={active === 'middle' ? blue : '#ffffff'}
        stroke={stroke}
        strokeWidth="1.1"
      />
    </svg>
  );
}

/** 右侧栏「操作」双滑块图标。 */
function DockOpsIcon() {
  return (
    <svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" strokeWidth="1.8" aria-hidden="true">
      <rect x="3" y="5" width="18" height="5.5" rx="2.75" />
      <circle cx="8" cy="7.75" r="1.4" fill="currentColor" stroke="none" />
      <rect x="3" y="13.5" width="18" height="5.5" rx="2.75" />
      <circle cx="16" cy="16.25" r="1.4" fill="currentColor" stroke="none" />
    </svg>
  );
}

/** 右侧栏「显示桌面」图标。 */
function DockDesktopIcon() {
  return (
    <svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      <rect x="3" y="4" width="18" height="14" rx="2.5" />
      <line x1="8" y1="20.5" x2="16" y2="20.5" />
      <line x1="7" y1="14.5" x2="17" y2="14.5" />
    </svg>
  );
}

/** 右侧栏「展示所有窗口」四宫格图标。 */
function DockTaskViewIcon() {
  return (
    <svg viewBox="0 0 24 24" width="22" height="22" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinejoin="round" aria-hidden="true">
      <rect x="3.5" y="4.5" width="7.2" height="6.5" rx="1.4" />
      <rect x="13.3" y="4.5" width="7.2" height="6.5" rx="1.4" />
      <rect x="3.5" y="13" width="7.2" height="6.5" rx="1.4" />
      <rect x="13.3" y="13" width="7.2" height="6.5" rx="1.4" />
    </svg>
  );
}

export interface MobileMouseOverlayProps {
  visible: boolean;
  onMouseButtonChange: (button: MouseButtonKind, pressed: boolean) => void;
  onScrollWheel: (deltaY: number) => void;
}

/** 画面内悬浮的左/右/中鼠标圆钮与右侧竖向滚轮滑动条。 */
export const MobileMouseOverlay: React.FC<MobileMouseOverlayProps> = ({
  visible,
  onMouseButtonChange,
  onScrollWheel,
}) => {
  const [pressedButton, setPressedButton] = useState<MouseButtonKind | null>(null);
  const [thumbOffset, setThumbOffset] = useState(0);
  const scrollDragRef = useRef<{ lastY: number; startY: number; moved: boolean } | null>(null);

  useEffect(() => {
    if (!visible && pressedButton) {
      onMouseButtonChange(pressedButton, false);
      setPressedButton(null);
    }
  }, [visible, pressedButton, onMouseButtonChange]);

  if (!visible) return null;

  const startButton = (button: MouseButtonKind) => (e: React.TouchEvent | React.MouseEvent) => {
    e.stopPropagation();
    if ('touches' in e) {
      // 阻止触控穿透和系统长按菜单，保留另一根手指在舞台上的独立滑动拖拽。
      e.preventDefault();
    }
    setPressedButton(button);
    onMouseButtonChange(button, true);
  };

  const endButton = (button: MouseButtonKind) => (e: React.TouchEvent | React.MouseEvent) => {
    e.stopPropagation();
    if ('touches' in e) e.preventDefault();
    if (pressedButton === button) setPressedButton(null);
    onMouseButtonChange(button, false);
  };

  const clampThumb = (value: number) => Math.max(-40, Math.min(40, value));

  const beginScroll = (clientY: number) => {
    scrollDragRef.current = { lastY: clientY, startY: clientY, moved: false };
  };

  const moveScroll = (clientY: number) => {
    const drag = scrollDragRef.current;
    if (!drag) return;
    const dy = clientY - drag.lastY;
    if (Math.abs(clientY - drag.startY) > 3) drag.moved = true;
    setThumbOffset(clampThumb(clientY - drag.startY));
    if (Math.abs(dy) >= 0.5) {
      drag.lastY = clientY;
      onScrollWheel(dy * 3.2);
    }
  };

  const finishScroll = (rect?: DOMRect) => {
    const drag = scrollDragRef.current;
    scrollDragRef.current = null;
    if (drag && !drag.moved && rect) {
      const center = rect.top + rect.height / 2;
      onScrollWheel(drag.startY < center ? -96 : 96);
    }
    setThumbOffset(0);
  };

  return (
    <div className="mobile-mouse-overlay" data-testid="mobile-mouse-overlay">
      <div className="mobile-mouse-bottom-pair">
        <button
          type="button"
          className="mobile-mouse-btn"
          data-pressed={pressedButton === 'left' ? 'true' : 'false'}
          aria-label={DOCK_COPY.leftButtonAria}
          data-testid="mobile-mouse-left"
          onTouchStart={startButton('left')}
          onTouchEnd={endButton('left')}
          onTouchCancel={endButton('left')}
          onMouseDown={startButton('left')}
          onMouseUp={endButton('left')}
          onContextMenu={(e) => e.preventDefault()}
        >
          <MouseOverlayIcon active="left" />
        </button>

        <button
          type="button"
          className="mobile-mouse-btn"
          data-pressed={pressedButton === 'right' ? 'true' : 'false'}
          aria-label={DOCK_COPY.rightButtonAria}
          data-testid="mobile-mouse-right"
          onTouchStart={startButton('right')}
          onTouchEnd={endButton('right')}
          onTouchCancel={endButton('right')}
          onMouseDown={startButton('right')}
          onMouseUp={endButton('right')}
          onContextMenu={(e) => e.preventDefault()}
        >
          <MouseOverlayIcon active="right" />
        </button>
      </div>

      <div className="mobile-mouse-right-cluster">
        <button
          type="button"
          className="mobile-mouse-btn mobile-mouse-btn-middle"
          data-pressed={pressedButton === 'middle' ? 'true' : 'false'}
          aria-label={DOCK_COPY.middleButtonAria}
          data-testid="mobile-mouse-middle"
          onTouchStart={startButton('middle')}
          onTouchEnd={endButton('middle')}
          onTouchCancel={endButton('middle')}
          onMouseDown={startButton('middle')}
          onMouseUp={endButton('middle')}
          onContextMenu={(e) => e.preventDefault()}
        >
          <MouseOverlayIcon active="middle" />
        </button>

        <div
          className="mobile-scroll-track"
          role="slider"
          aria-orientation="vertical"
          aria-label={DOCK_COPY.scrollTrackAria}
          aria-valuemin={-40}
          aria-valuemax={40}
          aria-valuenow={Math.round(thumbOffset)}
          data-testid="mobile-scroll-track"
          onTouchStart={(e) => {
            e.stopPropagation();
            e.preventDefault();
            if (e.targetTouches[0]) beginScroll(e.targetTouches[0].clientY);
          }}
          onTouchMove={(e) => {
            e.stopPropagation();
            e.preventDefault();
            if (e.targetTouches[0]) moveScroll(e.targetTouches[0].clientY);
          }}
          onTouchEnd={(e) => {
            e.stopPropagation();
            e.preventDefault();
            finishScroll(e.currentTarget.getBoundingClientRect());
          }}
          onTouchCancel={(e) => {
            e.stopPropagation();
            finishScroll();
          }}
          onMouseDown={(e) => {
            e.stopPropagation();
            beginScroll(e.clientY);
          }}
          onMouseMove={(e) => {
            if (!scrollDragRef.current) return;
            e.stopPropagation();
            moveScroll(e.clientY);
          }}
          onMouseUp={(e) => {
            if (!scrollDragRef.current) return;
            e.stopPropagation();
            finishScroll(e.currentTarget.getBoundingClientRect());
          }}
          onMouseLeave={() => {
            if (scrollDragRef.current) finishScroll();
          }}
          onContextMenu={(e) => e.preventDefault()}
        >
          <div
            className="mobile-scroll-thumb"
            style={{ transform: `translateY(${thumbOffset}px)` }}
            aria-hidden="true"
          >
            <span className="mobile-scroll-arrow mobile-scroll-arrow-up" />
            <span className="mobile-scroll-dot" />
            <span className="mobile-scroll-arrow mobile-scroll-arrow-down" />
          </div>
        </div>
      </div>
    </div>
  );
};

export type MobilePanelTab = 'none' | 'ops' | 'keyboard';

export interface MobileRightDockProps {
  activePanel: MobilePanelTab;
  onTogglePanel: (panel: Exclude<MobilePanelTab, 'none'>) => void;
  onShowDesktop: () => void;
  onShowTaskView: () => void;
}

/** 安卓横屏右侧固定极简深色操作栏（操作 / 键盘 / 显示桌面 / 展示所有窗口）。 */
export const MobileRightDock: React.FC<MobileRightDockProps> = ({
  activePanel,
  onTogglePanel,
  onShowDesktop,
  onShowTaskView,
}) => (
  <aside className="mobile-right-dock" aria-label={DOCK_COPY.opsPanelTitle} data-testid="mobile-right-dock">
    <button
      type="button"
      className="mobile-dock-btn"
      data-active={activePanel === 'ops' ? 'true' : 'false'}
      onClick={() => onTogglePanel('ops')}
      data-testid="mobile-dock-ops"
    >
      <DockOpsIcon />
      <span>{DOCK_COPY.ops}</span>
    </button>

    <button
      type="button"
      className="mobile-dock-btn"
      data-active={activePanel === 'keyboard' ? 'true' : 'false'}
      onClick={() => onTogglePanel('keyboard')}
      data-testid="mobile-dock-keyboard"
    >
      <Keyboard size={22} />
      <span>{DOCK_COPY.keyboard}</span>
    </button>

    <button
      type="button"
      className="mobile-dock-btn"
      onClick={onShowDesktop}
      data-testid="mobile-dock-desktop"
    >
      <DockDesktopIcon />
      <span>{DOCK_COPY.showDesktop}</span>
    </button>

    <button
      type="button"
      className="mobile-dock-btn"
      onClick={onShowTaskView}
      data-testid="mobile-dock-taskview"
    >
      <DockTaskViewIcon />
      <span>{DOCK_COPY.taskView}</span>
    </button>
  </aside>
);

export interface MobileRemotePanelsProps {
  activePanel: MobilePanelTab;
  onClose: () => void;
  host: HostSummary | null;
  sessionState: keyof typeof COPY.sessionState;
  stats: ConnectionStats | null;
  monitorIndex: number;
  activePreset: QualityPresetId | undefined;
  touchMode: TouchMode;
  onTouchModeChange: (mode: TouchMode) => void;
  showFloatingMouse: boolean;
  onToggleFloatingMouse: (visible: boolean) => void;
  emulatedCursor?: boolean;
  onToggleEmulatedCursor?: (enabled: boolean) => void;
  audioMuted: boolean;
  onAudioToggle: () => void;
  privacyActive: boolean;
  onPrivacyToggle?: () => void;
  inputPrefs: RemoteInputPreferences;
  onInputPrefChange: <K extends keyof RemoteInputPreferences>(key: K, value: RemoteInputPreferences[K]) => void;
  onMonitorSelect: (index: number) => void;
  onPresetSelect: (preset: QualityPreset) => void;
  onRequestKeyframe: () => void;
  onOpenDrawer: (drawer: RemoteDrawer) => void;
  onGoDevices: () => void;
  onDisconnect: () => void;
  stickyModifiers: ReadonlySet<string>;
  onToggleStickyModifier: (code: string) => void;
  onSendShortcut: (codes: string[]) => void;
  onSendSas: () => void;
  onReleaseInputs: () => void;
  mobileTextDraft: string;
  onMobileTextDraftChange: (value: string) => void;
  onDirectTextSubmit: React.FormEventHandler<HTMLFormElement>;
  onMobilePasteText: () => void;
}

/** 移动端「操作」和「键盘」滑出浮层面板。 */
export const MobileRemotePanels: React.FC<MobileRemotePanelsProps> = ({
  activePanel,
  onClose,
  host,
  sessionState,
  stats,
  monitorIndex,
  activePreset,
  touchMode,
  onTouchModeChange,
  showFloatingMouse,
  onToggleFloatingMouse,
  emulatedCursor = false,
  onToggleEmulatedCursor,
  audioMuted,
  onAudioToggle,
  privacyActive,
  onPrivacyToggle,
  inputPrefs,
  onInputPrefChange,
  onMonitorSelect,
  onPresetSelect,
  onRequestKeyframe,
  onOpenDrawer,
  onGoDevices,
  onDisconnect,
  stickyModifiers,
  onToggleStickyModifier,
  onSendShortcut,
  onSendSas,
  onReleaseInputs,
  mobileTextDraft,
  onMobileTextDraftChange,
  onDirectTextSubmit,
  onMobilePasteText,
}) => {
  const textInputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    if (activePanel === 'keyboard') {
      const timer = window.setTimeout(() => textInputRef.current?.focus({ preventScroll: true }), 40);
      return () => window.clearTimeout(timer);
    }
    return undefined;
  }, [activePanel]);

  if (activePanel === 'none') return null;

  const icePath = stats?.icePath ?? 'unknown';

  return (
    <div
      className="mobile-panel-backdrop"
      onClick={onClose}
      onTouchStart={(e) => e.stopPropagation()}
      onTouchMove={(e) => e.stopPropagation()}
      onTouchEnd={(e) => e.stopPropagation()}
    >
      <section
        className="mobile-panel-sheet"
        role="dialog"
        aria-label={activePanel === 'ops' ? DOCK_COPY.opsPanelTitle : DOCK_COPY.keyboardPanelTitle}
        data-testid={`mobile-panel-${activePanel}`}
        onClick={(e) => e.stopPropagation()}
      >
        <header className="mobile-panel-header">
          <div style={{ minWidth: 0 }}>
            <h2 className="mobile-panel-title">
              {activePanel === 'ops' ? (host?.display_name ?? DOCK_COPY.opsPanelTitle) : DOCK_COPY.keyboardPanelTitle}
            </h2>
            {activePanel === 'ops' && (
              <div className="mobile-panel-subtitle mono">
                {COPY.sessionState[sessionState]} · {stats?.rttMs != null ? `${stats.rttMs}ms` : '--'} ·{' '}
                {stats?.videoFps ?? 0} FPS · {COPY.icePath[icePath]}
                {touchMode === 'trackpad' && <span className="mobile-cursor-badge">{COPY.remote.decoupledCursorBadge}</span>}
              </div>
            )}
          </div>
          <button
            type="button"
            className="btn btn-icon btn-ghost"
            onClick={onClose}
            aria-label={DOCK_COPY.closePanel}
          >
            <X size={18} />
          </button>
        </header>

        <div className="mobile-panel-body">
          {activePanel === 'ops' ? (
            <>
              <div className="mobile-panel-section">
                <div className="mobile-panel-label">{COPY.remote.touchModeGroupAria}</div>
                <div className="segmented" style={{ width: '100%' }}>
                  <button
                    type="button"
                    className="segmented-btn"
                    style={{ flex: 1 }}
                    data-selected={touchMode === 'trackpad' ? 'true' : 'false'}
                    onClick={() => onTouchModeChange('trackpad')}
                  >
                    {DOCK_COPY.touchModeRelative}
                  </button>
                  <button
                    type="button"
                    className="segmented-btn"
                    style={{ flex: 1 }}
                    data-selected={touchMode === 'direct' ? 'true' : 'false'}
                    onClick={() => onTouchModeChange('direct')}
                  >
                    {DOCK_COPY.touchModeDirect}
                  </button>
                </div>

                <label className="toggle-row mobile-panel-toggle">
                  <span>{DOCK_COPY.floatingMouseToggle}</span>
                  <input
                    type="checkbox"
                    checked={showFloatingMouse}
                    onChange={(e) => onToggleFloatingMouse(e.target.checked)}
                    data-testid="mobile-floating-mouse-toggle"
                  />
                </label>

                {onToggleEmulatedCursor && (
                  <label className="toggle-row mobile-panel-toggle">
                    <span>显示被控端原光标（仿真）</span>
                    <input
                      type="checkbox"
                      checked={emulatedCursor}
                      onChange={(e) => onToggleEmulatedCursor(e.target.checked)}
                      data-testid="mobile-emulated-cursor-toggle"
                    />
                  </label>
                )}

                <label className="input-prefs-slider">
                  <span className="field-label" style={{ marginBottom: 0 }}>
                    {COPY.remote.pointerSensitivityLabel}: {inputPrefs.pointerSensitivity.toFixed(1)}×
                  </span>
                  <input
                    type="range"
                    min={0.4}
                    max={3.0}
                    step={0.1}
                    value={inputPrefs.pointerSensitivity}
                    onChange={(e) => onInputPrefChange('pointerSensitivity', Number(e.target.value))}
                  />
                </label>
              </div>

              <div className="mobile-panel-section">
                <div className="mobile-panel-label">{COPY.remote.presetGroupAria}</div>
                <div className="mobile-panel-chips">
                  {QUALITY_PRESETS.map((preset) => (
                    <button
                      key={preset.id}
                      type="button"
                      className={`btn btn-sm${activePreset === preset.id ? ' btn-primary' : ''}`}
                      onClick={() => onPresetSelect(preset)}
                    >
                      {PRESET_LABELS[preset.id]}
                    </button>
                  ))}
                </div>
                {host && host.monitors.length > 1 && (
                  <div className="mobile-panel-chips" style={{ marginTop: 8 }}>
                    {host.monitors.map((monitor) => (
                      <button
                        key={monitor.index}
                        type="button"
                        className={`btn btn-sm${monitorIndex === monitor.index ? ' btn-primary' : ''}`}
                        onClick={() => onMonitorSelect(monitor.index)}
                      >
                        {COPY.remote.monitorQuickPrefix}{monitor.index + 1}
                      </button>
                    ))}
                  </div>
                )}
              </div>

              <div className="mobile-panel-section">
                <div className="mobile-panel-label">{DOCK_COPY.moreTools}</div>
                <div className="mobile-panel-chips">
                  <button type="button" className="btn btn-sm" onClick={onAudioToggle}>
                    {audioMuted ? <VolumeX size={14} /> : <Volume2 size={14} />}
                    <span>{audioMuted ? COPY.remote.audioOff : COPY.remote.audioOn}</span>
                  </button>
                  <button type="button" className="btn btn-sm" onClick={onRequestKeyframe}>
                    <RefreshCw size={14} />
                    <span>{COPY.remote.requestKeyframe}</span>
                  </button>
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => {
                      onClose();
                      onOpenDrawer('clipboard');
                    }}
                  >
                    <Clipboard size={14} />
                    <span>{COPY.remote.clipboardTitle}</span>
                  </button>
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => {
                      onClose();
                      onOpenDrawer('quality');
                    }}
                  >
                    <Sliders size={14} />
                    <span>{COPY.remote.qualityTitle}</span>
                  </button>
                  <button
                    type="button"
                    className="btn btn-sm"
                    data-testid="mobile-open-files-btn"
                    onClick={() => {
                      onClose();
                      onOpenDrawer('files');
                    }}
                  >
                    <FolderUp size={14} />
                    <span>{COPY.remote.fileTransferTitle}</span>
                  </button>
                  {onPrivacyToggle && (
                    <button
                      type="button"
                      className={`btn btn-sm${privacyActive ? ' btn-primary' : ''}`}
                      onClick={onPrivacyToggle}
                    >
                      {privacyActive ? <EyeOff size={14} /> : <Eye size={14} />}
                      <span>{privacyActive ? COPY.remote.privacyScreenOn : COPY.remote.privacyScreenOff}</span>
                    </button>
                  )}
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => {
                      onClose();
                      onOpenDrawer('agent');
                    }}
                  >
                    <Bot size={14} />
                    <span>{COPY.remote.agent.title}</span>
                  </button>
                </div>
              </div>

              <div className="mobile-panel-footer">
                <button
                  type="button"
                  className="btn btn-sm"
                  style={{ flex: 1 }}
                  onClick={() => {
                    onClose();
                    onGoDevices();
                  }}
                >
                  <ArrowLeft size={14} />
                  <span>{DOCK_COPY.backToDevices}</span>
                </button>
                <button
                  type="button"
                  className="btn btn-sm btn-danger"
                  style={{ flex: 1 }}
                  onClick={() => {
                    onClose();
                    onDisconnect();
                    onGoDevices();
                  }}
                  data-testid="mobile-disconnect-btn"
                >
                  <PhoneOff size={14} />
                  <span>{DOCK_COPY.disconnect}</span>
                </button>
              </div>
            </>
          ) : (
            <>
              <form className="mobile-keyboard-form" onSubmit={onDirectTextSubmit}>
                <input
                  ref={textInputRef}
                  type="text"
                  className="input"
                  value={mobileTextDraft}
                  onChange={(e) => onMobileTextDraftChange(e.target.value)}
                  placeholder={COPY.remote.sendTextPlaceholder}
                  data-testid="mobile-keyboard-input"
                />
                <div className="mobile-panel-chips">
                  <button type="submit" className="btn btn-sm btn-primary" disabled={!mobileTextDraft}>
                    <Send size={13} />
                    <span>{COPY.remote.sendDirectText}</span>
                  </button>
                  <button
                    type="button"
                    className="btn btn-sm"
                    disabled={!mobileTextDraft}
                    onClick={onMobilePasteText}
                  >
                    {COPY.remote.sendAndPaste}
                  </button>
                  <button type="button" className="btn btn-sm" onClick={onReleaseInputs}>
                    {COPY.remote.releaseKeys}
                  </button>
                </div>
              </form>

              <div className="mobile-panel-section">
                <div className="mobile-panel-label">{COPY.remote.stickyModifiersAria}</div>
                <div className="mobile-panel-chips">
                  {STICKY_MODIFIERS.map(({ label, code }) => {
                    const active = stickyModifiers.has(code);
                    return (
                      <button
                        key={code}
                        type="button"
                        className={`btn btn-sm${active ? ' btn-primary' : ''}`}
                        aria-pressed={active}
                        onClick={() => onToggleStickyModifier(code)}
                      >
                        {label}
                      </button>
                    );
                  })}
                  {MOBILE_QUICK_KEYS.map(({ label, codes }) => (
                    <button
                      key={label}
                      type="button"
                      className="btn btn-sm"
                      onClick={() => onSendShortcut([...codes])}
                    >
                      {label}
                    </button>
                  ))}
                </div>
              </div>

              <div className="mobile-panel-section">
                <div className="mobile-panel-label">{COPY.remote.shortcutsTitle}</div>
                <div className="mobile-panel-chips">
                  {MOBILE_COMBOS.map(({ label, codes }) => (
                    <button
                      key={label}
                      type="button"
                      className="btn btn-sm"
                      onClick={() => onSendShortcut([...codes])}
                    >
                      {label}
                    </button>
                  ))}
                  <button type="button" className="btn btn-sm" onClick={onSendSas}>
                    {COPY.remote.sendSas}
                  </button>
                </div>
              </div>
            </>
          )}
        </div>
      </section>
    </div>
  );
};
