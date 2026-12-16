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
  Gamepad2,
  Keyboard,
  Pencil,
  PhoneOff,
  RefreshCw,
  Send,
  Sliders,
  Volume2,
  VolumeX,
  X,
} from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import {
  QUALITY_FPS_SPEC,
  effectiveBitrateFor,
  getQualityTierSpec,
  type HostSummary,
  type MediaTransportMode,
  type MouseButtonKind,
  type QualityTier,
  type RemoteInputPreferences,
  type SecondScreenOrientation,
  type TouchMode,
} from '../../protocol/messages';
import type { ConnectionStats } from '../../rtc/remoteSession';
import type { KeyMappingProfile } from './MobileKeyMapping';
import { DEFAULT_NAMED_SHORTCUTS, type NamedRemoteShortcut } from './MobileMacros';
import { MobilePcKeyboard } from './MobilePcKeyboard';
import { NamedShortcutsSection } from './NamedShortcutsSection';
import type { RemoteDrawer } from './RemoteDrawers';
import {
  QUALITY_PRESETS,
  QUALITY_TIERS,
  formatBitrateMbps,
  resolveQualityTierId,
  type LegacyQualityPresetId,
  type QualityPreset,
} from './RemoteInputMath';

const DOCK_COPY = COPY.remote.mobileDock;

const TIER_LABELS: Record<QualityTier, string> = {
  smooth: COPY.remote.tierSmooth,
  hd: COPY.remote.tierHd,
  qhd: COPY.remote.tierQhd,
  native: COPY.remote.tierNative,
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

const MOBILE_TOUCH_MODES: ReadonlyArray<{ mode: TouchMode; label: string; desc: string }> = [
  { mode: 'immersive', label: DOCK_COPY.touchModeImmersive, desc: DOCK_COPY.touchModeImmersiveDesc },
  { mode: 'trackpad', label: DOCK_COPY.touchModeRelative, desc: DOCK_COPY.touchModeRelativeDesc },
];

function touchModeShortLabel(mode: TouchMode): string {
  return mode === 'immersive' ? DOCK_COPY.touchModeImmersive : DOCK_COPY.touchModeRelative;
}

export interface MobileModeConflictBannerState {
  message: string;
  resolutionLabel?: string;
  onResolve?: () => void;
}

export interface MobileTelemetryPillProps {
  visible: boolean;
  sessionState: keyof typeof COPY.sessionState;
  stats: ConnectionStats | null;
  touchMode: TouchMode;
  keyMappingEnabled: boolean;
  transportMode?: MediaTransportMode;
  webCodecsFps?: number;
  onOpenOps: () => void;
}

/** 移动端左上角半透明性能与模式监控胶囊（点击快速展开操作面板）。 */
export const MobileTelemetryPill: React.FC<MobileTelemetryPillProps> = ({
  visible,
  sessionState,
  stats,
  touchMode,
  keyMappingEnabled,
  transportMode,
  webCodecsFps,
  onOpenOps,
}) => {
  if (!visible) return null;
  const displayFps = transportMode === 'webcodecs_dc'
    ? webCodecsFps || Math.round(stats?.hostTelemetry?.encode_fps ?? 0)
    : stats?.videoFps ?? 0;
  const width = stats?.videoWidth ?? stats?.hostTelemetry?.width ?? 0;
  const height = stats?.videoHeight ?? stats?.hostTelemetry?.height ?? 0;
  const icePath = stats?.icePath ?? 'unknown';
  const iceShort = icePath === 'relay' ? 'TURN' : icePath === 'unknown' ? '...' : 'P2P';

  return (
    <button
      type="button"
      className="mobile-telemetry-pill mono"
      data-testid="mobile-telemetry-pill"
      onClick={(e) => {
        e.stopPropagation();
        onOpenOps();
      }}
      onTouchStart={(e) => e.stopPropagation()}
      onTouchEnd={(e) => e.stopPropagation()}
    >
      <span
        className="status-dot"
        data-tone={sessionState === 'connected' ? 'ok' : 'warn'}
        aria-hidden="true"
      />
      <span>{stats?.rttMs != null ? `${stats.rttMs}ms` : '--ms'}</span>
      <span>·</span>
      <span>{displayFps} FPS</span>
      {width > 0 && height > 0 && (
        <>
          <span>·</span>
          <span>{width}×{height}</span>
        </>
      )}
      <span>·</span>
      <span>{iceShort}</span>
      <span className="mobile-telemetry-mode-tag">
        {keyMappingEnabled ? DOCK_COPY.keyMapping : touchModeShortLabel(touchMode)}
      </span>
    </button>
  );
};

export type MobilePanelTab = 'none' | 'ops' | 'keyboard';

export interface MobileRightDockProps {
  activePanel: MobilePanelTab;
  onTogglePanel: (panel: Exclude<MobilePanelTab, 'none'>) => void;
  onShowDesktop: () => void;
  onShowTaskView: () => void;
  keyMappingEnabled?: boolean;
  onToggleKeyMapping?: () => void;
}

/** 安卓横屏右侧固定极简深色操作栏（操作 / 键盘 / 键位 / 显示桌面 / 展示所有窗口）。 */
export const MobileRightDock: React.FC<MobileRightDockProps> = ({
  activePanel,
  onTogglePanel,
  onShowDesktop,
  onShowTaskView,
  keyMappingEnabled = false,
  onToggleKeyMapping,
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

    {onToggleKeyMapping && (
      <button
        type="button"
        className="mobile-dock-btn"
        data-active={keyMappingEnabled ? 'true' : 'false'}
        onClick={onToggleKeyMapping}
        data-testid="mobile-dock-keymapping"
      >
        <Gamepad2 size={22} />
        <span>{DOCK_COPY.keyMapping}</span>
      </button>
    )}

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
  activePreset: QualityTier | LegacyQualityPresetId | undefined;
  activeTier?: QualityTier;
  fps?: number;
  bitrateKbps?: number;
  manualBitrateEnabled?: boolean;
  allowHighFps?: boolean;
  clampNotice?: string | null;
  migrationNotice?: string | null;
  onDismissMigrationNotice?: () => void;
  touchMode: TouchMode;
  onTouchModeChange: (mode: TouchMode) => void;
  showFloatingMouse: boolean;
  onToggleFloatingMouse: (visible: boolean) => void;
  showTelemetryPill?: boolean;
  onToggleTelemetryPill?: (visible: boolean) => void;
  adaptivePointerCurve?: boolean;
  onToggleAdaptivePointerCurve?: (enabled: boolean) => void;
  inertialScroll?: boolean;
  onToggleInertialScroll?: (enabled: boolean) => void;
  hapticFeedback?: boolean;
  onToggleHapticFeedback?: (enabled: boolean) => void;
  hostSupportsMultiTouch?: boolean;
  hostMaxTouchPoints?: number;
  modeConflictNotice?: MobileModeConflictBannerState | null;
  keyMappingEnabled?: boolean;
  onToggleKeyMapping?: (enabled: boolean) => void;
  keyMappingProfiles?: readonly KeyMappingProfile[];
  activeKeyMappingProfileId?: string;
  onSelectKeyMappingProfile?: (profileId: string) => void;
  keyMappingOpacity?: number;
  onKeyMappingOpacityChange?: (opacity: number) => void;
  onOpenKeyMappingEditor?: () => void;
  emulatedCursor?: boolean;
  onToggleEmulatedCursor?: (enabled: boolean) => void;
  audioMuted: boolean;
  onAudioToggle: () => void;
  privacyActive: boolean;
  onPrivacyToggle?: () => void;
  inputPrefs: RemoteInputPreferences;
  onInputPrefChange: <K extends keyof RemoteInputPreferences>(key: K, value: RemoteInputPreferences[K]) => void;
  onMonitorSelect: (index: number) => void;
  onTierSelect?: (tier: QualityTier) => void;
  onFpsChange?: (fps: number) => void;
  onRestoreAutoBitrate?: () => void;
  onPresetSelect: (preset: QualityPreset) => void;
  onRequestKeyframe: () => void;
  onOpenDrawer: (drawer: RemoteDrawer) => void;
  onGoDevices: () => void;
  onDisconnect: () => void;
  stickyModifiers: ReadonlySet<string>;
  onToggleStickyModifier: (code: string) => void;
  onKeyEvent?: (code: string, pressed: boolean) => void;
  onSendShortcut: (codes: string[]) => void;
  onSendSas: () => void;
  onReleaseInputs: () => void;
  mobileTextDraft: string;
  onMobileTextDraftChange: (value: string) => void;
  onDirectTextSubmit: React.FormEventHandler<HTMLFormElement>;
  onMobilePasteText: () => void;
  namedShortcuts?: readonly NamedRemoteShortcut[];
  runningMacroName?: string | null;
  onTriggerNamedShortcut?: (item: NamedRemoteShortcut) => void;
  onStopMacro?: () => void;
  onUpsertNamedShortcut?: (draft: NamedRemoteShortcut) => { ok: true } | { ok: false; error: string };
  onDeleteNamedShortcut?: (id: string) => void;
  onRestoreNamedShortcuts?: () => void;
  onOpenFloatingPcKeyboard?: () => void;
  secondScreenActive?: boolean;
  secondScreenOrientation?: SecondScreenOrientation;
  onSecondScreenOrientationChange?: (orientation: SecondScreenOrientation) => void;
  onToggleSecondScreen?: () => void;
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
  activeTier,
  fps,
  bitrateKbps,
  manualBitrateEnabled = false,
  allowHighFps,
  clampNotice = null,
  migrationNotice = null,
  onDismissMigrationNotice,
  touchMode,
  onTouchModeChange,
  showFloatingMouse,
  onToggleFloatingMouse,
  showTelemetryPill = true,
  onToggleTelemetryPill,
  adaptivePointerCurve = true,
  onToggleAdaptivePointerCurve,
  inertialScroll = true,
  onToggleInertialScroll,
  hapticFeedback = true,
  onToggleHapticFeedback,
  modeConflictNotice = null,
  keyMappingEnabled = false,
  onToggleKeyMapping,
  keyMappingProfiles = [],
  activeKeyMappingProfileId,
  onSelectKeyMappingProfile,
  keyMappingOpacity = 0.72,
  onKeyMappingOpacityChange,
  onOpenKeyMappingEditor,
  emulatedCursor = false,
  onToggleEmulatedCursor,
  audioMuted,
  onAudioToggle,
  privacyActive,
  onPrivacyToggle,
  inputPrefs,
  onInputPrefChange,
  onMonitorSelect,
  onTierSelect,
  onFpsChange,
  onRestoreAutoBitrate,
  onPresetSelect,
  onRequestKeyframe,
  onOpenDrawer,
  onGoDevices,
  onDisconnect,
  stickyModifiers,
  onToggleStickyModifier,
  onKeyEvent,
  onSendShortcut,
  onSendSas,
  onReleaseInputs,
  mobileTextDraft,
  onMobileTextDraftChange,
  onDirectTextSubmit,
  onMobilePasteText,
  namedShortcuts = DEFAULT_NAMED_SHORTCUTS,
  runningMacroName = null,
  onTriggerNamedShortcut,
  onStopMacro,
  onUpsertNamedShortcut,
  onDeleteNamedShortcut,
  onRestoreNamedShortcuts,
  onOpenFloatingPcKeyboard,
  secondScreenActive = false,
  secondScreenOrientation = 'landscape',
  onSecondScreenOrientationChange,
  onToggleSecondScreen,
}) => {
  const textInputRef = useRef<HTMLInputElement>(null);
  const [keyboardSubTab, setKeyboardSubTab] = useState<'shortcuts' | 'pc'>('shortcuts');

  useEffect(() => {
    if (activePanel === 'keyboard' && keyboardSubTab === 'shortcuts') {
      const timer = window.setTimeout(() => textInputRef.current?.focus({ preventScroll: true }), 40);
      return () => window.clearTimeout(timer);
    }
    return undefined;
  }, [activePanel, keyboardSubTab]);

  if (activePanel === 'none') return null;

  const icePath = stats?.icePath ?? 'unknown';
  const resolvedTier: QualityTier = resolveQualityTierId(activeTier ?? activePreset) ?? 'hd';
  const resolvedFps = fps ?? 60;
  const highFpsUnlocked = allowHighFps ?? resolvedFps > QUALITY_FPS_SPEC.max;
  const fpsMin = QUALITY_FPS_SPEC.min;
  const fpsMax = highFpsUnlocked ? QUALITY_FPS_SPEC.high_fps_max : QUALITY_FPS_SPEC.max;
  const resolvedBitrateKbps =
    bitrateKbps ?? effectiveBitrateFor(resolvedTier, resolvedFps);
  const resolvedBitrateMbps = formatBitrateMbps(resolvedBitrateKbps);
  const resolvedTierSpec = getQualityTierSpec(resolvedTier);
  const activeTouchModeMeta = MOBILE_TOUCH_MODES.find((item) => item.mode === touchMode) ?? MOBILE_TOUCH_MODES[1];
  const handleFallbackTriggerShortcut = (item: NamedRemoteShortcut) => {
    if (onTriggerNamedShortcut) {
      onTriggerNamedShortcut(item);
      return;
    }
    if (item.kind === 'shortcut' && item.codes?.length) {
      onSendShortcut(item.codes);
    }
  };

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
                <span className="mobile-cursor-badge">{COPY.remote.decoupledCursorBadge}</span>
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
                <div className="mobile-mode-grid" role="group" aria-label={COPY.remote.touchModeGroupAria}>
                  {MOBILE_TOUCH_MODES.map(({ mode, label }) => (
                    <button
                      key={mode}
                      type="button"
                      className="mobile-mode-card"
                      data-selected={touchMode === mode ? 'true' : 'false'}
                      aria-pressed={touchMode === mode}
                      data-testid={`mobile-touch-mode-${mode}`}
                      onClick={() => onTouchModeChange(mode)}
                    >
                      <span>{label}</span>
                    </button>
                  ))}
                </div>
                <div className="mobile-panel-hint">{activeTouchModeMeta.desc}</div>

                {modeConflictNotice && (
                  <div
                    className="alert-banner mobile-panel-alert"
                    data-tone="warn"
                    role="alert"
                    data-testid="mobile-mode-conflict-banner"
                  >
                    <span>{modeConflictNotice.message}</span>
                    {modeConflictNotice.onResolve && modeConflictNotice.resolutionLabel && (
                      <button
                        type="button"
                        className="btn btn-sm btn-primary"
                        data-testid="mobile-mode-conflict-resolve"
                        onClick={modeConflictNotice.onResolve}
                      >
                        {modeConflictNotice.resolutionLabel}
                      </button>
                    )}
                  </div>
                )}

                {onToggleKeyMapping && (
                  <div className="mobile-keymapping-card" data-testid="mobile-keymapping-card">
                    <div className="mobile-panel-label">{DOCK_COPY.keyMappingSectionTitle}</div>
                    <label className="toggle-row mobile-panel-toggle">
                      <span>{DOCK_COPY.keyMappingToggle}</span>
                      <input
                        type="checkbox"
                        checked={keyMappingEnabled}
                        onChange={(e) => onToggleKeyMapping(e.target.checked)}
                        data-testid="mobile-keymapping-toggle"
                      />
                    </label>
                    {keyMappingProfiles.length > 0 && onSelectKeyMappingProfile && (
                      <label className="mobile-panel-select-row">
                        <span>{DOCK_COPY.keyMappingProfileLabel}</span>
                        <select
                          className="select"
                          value={activeKeyMappingProfileId ?? keyMappingProfiles[0]?.id ?? ''}
                          onChange={(e) => onSelectKeyMappingProfile(e.target.value)}
                          data-testid="mobile-keymapping-profile-select"
                        >
                          {keyMappingProfiles.map((profile) => (
                            <option key={profile.id} value={profile.id}>
                              {profile.name}
                            </option>
                          ))}
                        </select>
                      </label>
                    )}
                    {onKeyMappingOpacityChange && (
                      <label className="input-prefs-slider">
                        <span className="field-label" style={{ marginBottom: 0 }}>
                          {DOCK_COPY.keyMappingOpacityLabel}: {Math.round(keyMappingOpacity * 100)}%
                        </span>
                        <input
                          type="range"
                          min={0.25}
                          max={0.95}
                          step={0.05}
                          value={keyMappingOpacity}
                          onChange={(e) => onKeyMappingOpacityChange(Number(e.target.value))}
                          data-testid="mobile-keymapping-opacity"
                        />
                      </label>
                    )}
                    {onOpenKeyMappingEditor && (
                      <button
                        type="button"
                        className="btn btn-sm"
                        data-testid="mobile-keymapping-edit-btn"
                        onClick={() => {
                          onClose();
                          onOpenKeyMappingEditor();
                        }}
                      >
                        <Pencil size={13} aria-hidden="true" />
                        <span>{DOCK_COPY.keyMappingEditLayout}</span>
                      </button>
                    )}
                  </div>
                )}

                <label className="toggle-row mobile-panel-toggle">
                  <span>{DOCK_COPY.floatingMouseToggle}</span>
                  <input
                    type="checkbox"
                    checked={showFloatingMouse}
                    onChange={(e) => onToggleFloatingMouse(e.target.checked)}
                    data-testid="mobile-floating-mouse-toggle"
                  />
                </label>

                {onToggleTelemetryPill && (
                  <label className="toggle-row mobile-panel-toggle">
                    <span>{DOCK_COPY.telemetryPillToggle}</span>
                    <input
                      type="checkbox"
                      checked={showTelemetryPill}
                      onChange={(e) => onToggleTelemetryPill(e.target.checked)}
                      data-testid="mobile-telemetry-pill-toggle"
                    />
                  </label>
                )}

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

                {onToggleAdaptivePointerCurve && (
                  <label className="toggle-row mobile-panel-toggle">
                    <span>{DOCK_COPY.adaptiveCurveToggle}</span>
                    <input
                      type="checkbox"
                      checked={adaptivePointerCurve}
                      onChange={(e) => onToggleAdaptivePointerCurve(e.target.checked)}
                      data-testid="mobile-adaptive-curve-toggle"
                    />
                  </label>
                )}

                {onToggleInertialScroll && (
                  <label className="toggle-row mobile-panel-toggle">
                    <span>{DOCK_COPY.inertialScrollToggle}</span>
                    <input
                      type="checkbox"
                      checked={inertialScroll}
                      onChange={(e) => onToggleInertialScroll(e.target.checked)}
                      data-testid="mobile-inertial-scroll-toggle"
                    />
                  </label>
                )}

                {onToggleHapticFeedback && (
                  <label className="toggle-row mobile-panel-toggle">
                    <span>{DOCK_COPY.hapticFeedbackToggle}</span>
                    <input
                      type="checkbox"
                      checked={hapticFeedback}
                      onChange={(e) => onToggleHapticFeedback(e.target.checked)}
                      data-testid="mobile-haptic-toggle"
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

              <div className="mobile-panel-section" data-testid="mobile-quality-section">
                {migrationNotice && (
                  <div className="alert-banner mobile-panel-alert" data-tone="accent" role="status" data-testid="mobile-migration-notice">
                    <span>{migrationNotice}</span>
                    {onDismissMigrationNotice && (
                      <button
                        type="button"
                        className="btn btn-sm"
                        data-testid="mobile-dismiss-migration-notice-btn"
                        onClick={onDismissMigrationNotice}
                      >
                        {COPY.remote.dismissNotice}
                      </button>
                    )}
                  </div>
                )}
                <div className="quality-slider-header" style={{ marginBottom: 6 }}>
                  <div className="mobile-panel-label" style={{ marginBottom: 0 }}>
                    {COPY.remote.qualityTierGroupAria}
                  </div>
                  <span className="pill mono" data-testid="mobile-quality-summary">
                    {resolvedTierSpec.label} · {resolvedFps}fps · {resolvedBitrateMbps} Mbps
                  </span>
                </div>
                <div className="mobile-panel-chips">
                  {QUALITY_TIERS.map((tier) => (
                    <button
                      key={tier.id}
                      type="button"
                      className={`btn btn-sm${resolvedTier === tier.id ? ' btn-primary' : ''}`}
                      aria-pressed={resolvedTier === tier.id}
                      data-testid={`preset-${tier.id}`}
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
                <div className="mobile-panel-hint">{resolvedTierSpec.description}</div>

                <label className="input-prefs-slider" style={{ marginTop: 8 }}>
                  <span className="field-label" style={{ marginBottom: 0 }}>
                    {COPY.remote.fpsSliderLabel}: <span className="mono">{resolvedFps} fps</span> ({COPY.remote.fpsRangeHint(fpsMin, fpsMax)})
                  </span>
                  <input
                    type="range"
                    min={fpsMin}
                    max={fpsMax}
                    step={QUALITY_FPS_SPEC.step}
                    value={Math.min(fpsMax, Math.max(fpsMin, resolvedFps))}
                    data-testid="mobile-fps-slider"
                    onChange={(e) => onFpsChange?.(Number(e.target.value))}
                  />
                </label>

                <div className="quality-bitrate-summary" style={{ marginTop: 8 }} data-testid="mobile-effective-bitrate-row">
                  <span className="mobile-panel-hint mono" style={{ marginTop: 0 }}>
                    {manualBitrateEnabled
                      ? COPY.remote.effectiveBitrateManual(resolvedBitrateMbps)
                      : COPY.remote.effectiveBitrateAuto(resolvedBitrateMbps)}
                  </span>
                  {manualBitrateEnabled && onRestoreAutoBitrate && (
                    <button
                      type="button"
                      className="btn btn-sm"
                      data-testid="mobile-restore-auto-bitrate-btn"
                      onClick={onRestoreAutoBitrate}
                    >
                      {COPY.remote.restoreAutoBitrate}
                    </button>
                  )}
                </div>

                {clampNotice && (
                  <div className="alert-banner mobile-panel-alert" data-tone="warn" role="status" data-testid="mobile-clamp-notice" style={{ marginTop: 8 }}>
                    <span>{clampNotice}</span>
                  </div>
                )}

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

              {onToggleSecondScreen && (
                <div className="mobile-panel-section" data-testid="mobile-second-screen-card">
                  <div className="mobile-panel-label">
                    {COPY.remote.secondScreenTitle}
                    {secondScreenActive && (
                      <span className="pill" data-tone="ok" style={{ marginLeft: 8 }}>
                        {COPY.remote.secondScreenActiveBadge}
                      </span>
                    )}
                  </div>
                  <div className="mobile-panel-hint">{COPY.remote.secondScreenDesc}</div>
                  <div className="mobile-panel-chips" style={{ marginTop: 6 }}>
                    <button
                      type="button"
                      className={`btn btn-sm${secondScreenOrientation === 'landscape' ? ' btn-primary' : ''}`}
                      data-testid="mobile-second-screen-landscape"
                      onClick={() => onSecondScreenOrientationChange?.('landscape')}
                    >
                      {COPY.remote.secondScreenLandscape}
                    </button>
                    <button
                      type="button"
                      className={`btn btn-sm${secondScreenOrientation === 'portrait' ? ' btn-primary' : ''}`}
                      data-testid="mobile-second-screen-portrait"
                      onClick={() => onSecondScreenOrientationChange?.('portrait')}
                    >
                      {COPY.remote.secondScreenPortrait}
                    </button>
                    <button
                      type="button"
                      className={`btn btn-sm${secondScreenActive ? ' btn-danger' : ' btn-primary'}`}
                      data-testid="mobile-second-screen-toggle"
                      onClick={onToggleSecondScreen}
                    >
                      {secondScreenActive ? COPY.remote.secondScreenExit : COPY.remote.secondScreenEnter}
                    </button>
                  </div>
                </div>
              )}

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
              <div className="mobile-kb-tab-bar">
                <div className="segmented" role="tablist" style={{ flex: 1 }}>
                  <button
                    type="button"
                    role="tab"
                    className="segmented-btn"
                    style={{ flex: 1 }}
                    aria-selected={keyboardSubTab === 'shortcuts'}
                    data-selected={keyboardSubTab === 'shortcuts' ? 'true' : 'false'}
                    data-testid="mobile-kb-tab-shortcuts"
                    onClick={() => setKeyboardSubTab('shortcuts')}
                  >
                    {DOCK_COPY.keyboardTabShortcuts}
                  </button>
                  <button
                    type="button"
                    role="tab"
                    className="segmented-btn"
                    style={{ flex: 1 }}
                    aria-selected={keyboardSubTab === 'pc'}
                    data-selected={keyboardSubTab === 'pc' ? 'true' : 'false'}
                    data-testid="mobile-kb-tab-pc"
                    onClick={() => setKeyboardSubTab('pc')}
                  >
                    {DOCK_COPY.keyboardTabPcFull}
                  </button>
                </div>
                {onOpenFloatingPcKeyboard && (
                  <button
                    type="button"
                    className="btn btn-sm"
                    data-testid="mobile-kb-dock-floating"
                    onClick={() => {
                      onClose();
                      onOpenFloatingPcKeyboard();
                    }}
                  >
                    {DOCK_COPY.keyboardDockPcFloating}
                  </button>
                )}
              </div>

              {keyboardSubTab === 'pc' ? (
                <MobilePcKeyboard
                  variant="panel"
                  stickyModifiers={stickyModifiers}
                  hapticEnabled={hapticFeedback}
                  onToggleStickyModifier={onToggleStickyModifier}
                  onKeyEvent={(code, pressed) => {
                    if (onKeyEvent) onKeyEvent(code, pressed);
                    else if (pressed) onSendShortcut([code]);
                  }}
                  onReleaseInputs={onReleaseInputs}
                />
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
                    <NamedShortcutsSection
                      shortcuts={namedShortcuts}
                      runningMacroName={runningMacroName}
                      onTriggerShortcut={handleFallbackTriggerShortcut}
                      onStopMacro={onStopMacro}
                      onUpsertShortcut={onUpsertNamedShortcut}
                      onDeleteShortcut={onDeleteNamedShortcut}
                      onRestoreDefaults={onRestoreNamedShortcuts}
                      compact
                    />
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
            </>
          )}
        </div>
      </section>
    </div>
  );
};
