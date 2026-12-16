/** Orchestrates the remote media stage, session input, and viewport controls. */

import React, { useCallback, useEffect, useRef, useState } from 'react';
import { Crosshair, FolderUp, Maximize2, Pin, PinOff, PictureInPicture2, X } from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import {
  enterRemoteLandscapeMode,
  exitRemoteLandscapeMode,
  setAndroidAudioCommunicationMode,
  setMiniWindowMode,
  setRemoteScreenOrientation,
  triggerMobileHaptic,
} from '../../desktop/tauriBridge';
import { probeClientMediaCapabilities, isProfileSupportedByClient, type ClientMediaCapabilities } from '../../media/MediaCodecProbe';
import { WebCodecsRenderer } from '../../media/WebCodecsRenderer';
import {
  MAX_CLIPBOARD_IMAGE_BASE64_BYTES,
  MAX_VIRTUAL_MONITORS,
  QUALITY_FPS_SPEC,
  effectiveBitrateFor,
  getQualityTierSpec,
  getRememberedMonitorIndex,
  inferQualityTierFromMaxWidth,
  isAgentOwnershipMode,
  loadAudioClientPrefs,
  loadGamepadPrefs,
  loadMobileControlPrefs,
  loadRemoteControlPrefs,
  loadRemoteInputPreferences,
  parseQualityTier,
  saveAudioClientPrefs,
  saveGamepadPrefs,
  saveMobileControlPrefs,
  saveRememberedMonitorIndex,
  saveRemoteControlPrefs,
  saveRemoteInputPreferences,
  type AgentTaskReport,
  type AudioClientPrefs,
  type AudioProcessingMode,
  type ChromaSubsampling,
  type ClipboardSyncPayload,
  type ColorDepth,
  type ControlOwnershipState,
  type CursorShapeKind,
  type FeatureActionResult,
  type GamepadPrefs,
  type HostFeatureState,
  type HostSummary,
  type LocalShortcutBinding,
  type MediaTransportMode,
  type MobileControlPrefs,
  type MouseButtonKind,
  type MouseMode,
  type PrivacyScreenMode,
  type QualityTier,
  type RemoteControlPrefs,
  type RemoteInputPreferences,
  type SecondScreenOrientation,
  type SessionConsentState,
  type StreamConfig,
  type VideoCodec,
  type VirtualDisplayCommand,
} from '../../protocol/messages';
import type { ConnectionStats, FileTransferItem, RemoteSessionController } from '../../rtc/remoteSession';
import { StatePanel, type StatePanelStep } from '../common/StatePanel';
import { WebGamepadPoller } from './GamepadController';
import { remapKeyCodeForOs } from './OsKeyMap';
import { evaluateAdvancedProfileStepDown, evaluateVirtualDisplayMismatch } from './QualitySemantics';
import { computeSecondScreenDisplayPlan, findNewlyCreatedVirtualMonitor } from './SecondScreenMode';
import {
  loadKeyMappingProfiles,
  restoreDefaultKeyMappingProfiles,
  saveKeyMappingProfiles,
  type KeyMappingProfile,
} from './MobileKeyMapping';
import { MobileKeyMappingOverlay } from './MobileKeyMappingOverlay';
import {
  deleteNamedShortcut,
  executeNamedShortcut,
  loadNamedShortcuts,
  restoreDefaultNamedShortcuts,
  saveNamedShortcuts,
  upsertNamedShortcut,
  type NamedRemoteShortcut,
} from './MobileMacros';
import { MobilePcKeyboard } from './MobilePcKeyboard';
import {
  MobileMouseOverlay,
  MobileRemotePanels,
  MobileRightDock,
  MobileTelemetryPill,
  type MobileModeConflictBannerState,
  type MobilePanelTab,
} from './MobileRemoteControls';
import {
  InertialScrollController,
  computeAdaptivePointerDelta,
  shouldStartTapDrag,
  type TapDragMemory,
} from './MobileTouchGestures';
import { RemoteAgentTakeoverBanner } from './RemoteAgentDrawer';
import { RemoteDraggableBall } from './RemoteDraggableBall';
import { RemoteDrawers, RemoteFeatureNotice, type DisplayModePreset, type RemoteDrawer } from './RemoteDrawers';
import { RemoteFloatingHud } from './RemoteFloatingHud';
import { DEFAULT_LOCAL_SHORTCUTS, matchLocalShortcut } from './RemoteShortcuts';
import { RemoteTouchBar, type TouchMode } from './RemoteTouchBar';
import {
  applyFpsSelection,
  applyManualBitrateOverride,
  applyQualityTierSelection,
  clampPanOffset,
  computeMatchedDisplayMode,
  computeScaledVideoRect,
  computeTrackpadCursorStep,
  computeTransformedPointToNormalized,
  createAdaptiveQualityState,
  cursorShapeToCss,
  evaluateAdaptiveQuality,
  normalizeWheelDelta,
  resolveClampedStreamDisplay,
  type AdaptiveQualityTarget,
  type QualityPreset,
  type VideoBox,
  type ViewScaleMode,
} from './RemoteInputMath';

export { clientPointToNormalized, computeContainedVideoRect } from './RemoteInputMath';
export type { TouchMode } from './RemoteTouchBar';

type Point = { x: number; y: number };
type LockKeyStates = [capsLock: boolean, numLock: boolean, scrollLock: boolean];
type ViewTransform = { zoom: number; pan: Point };
type TouchTrack = {
  start: Point;
  last: Point;
  lastAtMs: number;
  moved: boolean;
  fingerCount: number;
  twoFingerScrolled?: boolean;
  longPressTimer?: number;
  pinch?: { initialDistance: number; distance: number; active: boolean };
};

const OBJECT_FIT = { fit: 'contain', fill: 'cover', native: 'none' } as const;
const INITIAL_TRANSFORM: ViewTransform = { zoom: 1, pan: { x: 0, y: 0 } };
const EMPTY_VIDEO_SIZE = { width: 0, height: 0 };
const WEBRTC_PROFILE = { codec: 'h264', chroma: 'yuv420', color_depth: 'bit8', transport_mode: 'webrtc_rtp' } as const;
const LOCK_KEYS = ['CapsLock', 'NumLock', 'ScrollLock'] as const;
const FULLSCREEN_KEYS = ['Escape', 'AltLeft', 'AltRight', 'Tab', 'MetaLeft', 'MetaRight'];
const MOUSE_BUTTONS: readonly MouseButtonKind[] = ['left', 'middle', 'right', 'back', 'forward'];

/** Reads browser dimensions independently of toolbar height or drawer visibility. */
function readViewportSize() {
  return typeof window === 'undefined'
    ? { width: 0, height: 0 }
    : { width: window.innerWidth, height: window.innerHeight };
}

/** Returns either the first point or the midpoint and distance of the first two touches. */
function measureTouches(touches: React.TouchList) {
  const first = touches[0];
  const second = touches[1];
  if (!second) return { point: { x: first.clientX, y: first.clientY }, distance: 0 };
  return {
    point: { x: (first.clientX + second.clientX) / 2, y: (first.clientY + second.clientY) / 2 },
    distance: Math.hypot(first.clientX - second.clientX, first.clientY - second.clientY),
  };
}

/** Shares wheel speed and direction between native wheel and two-finger scroll. */
function applyWheelPreferences(deltaX: number, deltaY: number, deltaMode: number, prefs: RemoteInputPreferences) {
  const scale = prefs.wheelSpeed * (prefs.naturalScroll ? -1 : 1);
  return normalizeWheelDelta(deltaX * scale, deltaY * scale, deltaMode);
}

/** Measures the stage padding box used by the absolutely positioned video frame. */
function measureStage(stage: HTMLDivElement): VideoBox {
  const rect = stage.getBoundingClientRect();
  return {
    left: rect.left + stage.clientLeft,
    top: rect.top + stage.clientTop,
    width: stage.clientWidth,
    height: stage.clientHeight,
  };
}

/** 按当前视频画面高度计算移动端虚拟光标的等比像素尺寸，避免在 360–412px 矮横屏手机上显得过于巨大。 */
export function computeMobileVirtualCursorMetrics(videoBoxHeight: number): { width: number; height: number } {
  const height = videoBoxHeight > 0 && Number.isFinite(videoBoxHeight)
    ? Math.max(12, Math.min(18, Math.round(videoBoxHeight * 0.036)))
    : 14;
  const width = Math.max(10, Math.round((height * 22) / 26));
  return { width, height };
}

/** 计算纯 GPU 合成的虚拟光标 transform（含形态锚点偏移），避免高频修改 left/top 触发布局回流。 */
export function computeCursorTransformStyle(
  cursor: Point,
  stage: { width: number; height: number },
  videoBox: VideoBox,
  pan: Point,
  zoom: number,
  shape: CursorShapeKind,
  isMobile: boolean,
): string {
  const safeZoom = Number.isFinite(zoom) && zoom > 0 ? zoom : 1;
  const safePanX = Number.isFinite(pan.x) ? pan.x : 0;
  const safePanY = Number.isFinite(pan.y) ? pan.y : 0;
  const px = stage.width / 2 + safePanX + (videoBox.left + cursor.x * videoBox.width - stage.width / 2) * safeZoom;
  const py = stage.height / 2 + safePanY + (videoBox.top + cursor.y * videoBox.height - stage.height / 2) * safeZoom;
  const rx = Math.round((Number.isFinite(px) ? px : 0) * 100) / 100;
  const ry = Math.round((Number.isFinite(py) ? py : 0) * 100) / 100;

  let hotX = '-50%';
  let hotY = '-50%';
  if (isMobile) {
    if (shape === 'pointer') {
      hotX = '-31.8%';
      hotY = '-9.6%';
    } else if (
      shape === 'text' ||
      shape === 'crosshair' ||
      shape === 'move' ||
      shape === 'ew_resize' ||
      shape === 'ns_resize' ||
      shape === 'nwse_resize' ||
      shape === 'nesw_resize'
    ) {
      hotX = '-50%';
      hotY = '-50%';
    } else {
      hotX = '-11.4%';
      hotY = '-9.6%';
    }
  }
  return `translate3d(${rx}px, ${ry}px, 0) translate(${hotX}, ${hotY})`;
}

/** SVG viewBox 22 x 26 scales cleanly inside the computed mobile virtual cursor box. */
function MobileVirtualCursorSvg({ shape }: { shape: CursorShapeKind }) {
  let glyph: React.ReactNode;
  switch (shape) {
    case 'text':
      glyph = <path d="M5 2H17V5H12.5V21H17V24H5V21H9.5V5H5Z" />;
      break;
    case 'pointer':
      glyph = <path d="M5 14V4a2 2 0 0 1 4 0v7V9a2 2 0 0 1 4 0v3v-2a2 2 0 0 1 4 0v3v-1a2 2 0 0 1 4 0v5l-3 7H8L1.5 16Q0 12 5 14Z" />;
      break;
    case 'crosshair':
      glyph = <path d="M9.5 3h3v7h-3zM9.5 16h3v7h-3zM1 11.5h7v3H1zM14 11.5h7v3h-7z" />;
      break;
    case 'move':
      glyph = <path d="M11 3l4 5h-2.5v3.5H16V9l5 4-5 4v-2.5h-3.5V18H15l-4 5-4-5h2.5v-3.5H6V17l-5-4 5-4v2.5h3.5V8H7Z" />;
      break;
    case 'ew_resize':
    case 'ns_resize':
    case 'nwse_resize':
    case 'nesw_resize': {
      const angle = { ew_resize: 0, ns_resize: 90, nwse_resize: 45, nesw_resize: -45 }[shape];
      glyph = <path transform={`rotate(${angle} 11 13)`} d="M1 13l6-5v3.5h8V8l6 5-6 5v-3.5H7V18Z" />;
      break;
    }
    default:
      glyph = <path d="M2.5 2.5L2.5 22.8L7.6 17.8L11.2 25.2L14.4 23.6L10.8 16.3L17.9 16.3L2.5 2.5Z" />;
  }
  return (
    <svg viewBox="0 0 22 26" width="100%" height="100%" fill="#d8ff2e" stroke="#111827" strokeWidth="1.4" strokeLinejoin="round">
      {glyph}
    </svg>
  );
}

interface RemoteViewportProps {
  host: HostSummary | null;
  sessionState: keyof typeof COPY.sessionState;
  sessionController: RemoteSessionController | null;
  mediaStream: MediaStream | null;
  stats: ConnectionStats | null;
  remoteClipboardText: string;
  remoteClipboardPayload?: ClipboardSyncPayload | null;
  remoteClipboardNotice: string | null;
  defaultStreamConfig: StreamConfig;
  allowHighFps?: boolean;
  customBitrateKbps?: number | null;
  migrationNotice?: string | null;
  onDismissMigrationNotice?: () => void;
  onPersistStreamConfig?: (patch: {
    qualityTier: QualityTier;
    fps: number;
    maxWidth: number;
    bitrateKbps: number;
    customBitrateKbps: number | null;
    allowHighFps: boolean;
  }) => void;
  errorMessage: string | null;
  consentState?: SessionConsentState | null;
  autoLandscape?: boolean;
  mobileController?: boolean;
  slowNegotiationNotice?: string | null;
  onGoDevices: () => void;
  onDisconnect: () => void;
  onRetryConnect?: () => void;
  onCancelConnect?: () => void;
}

/** 根据会话生命周期构造四步连接进度条。 */
function buildConnectionSteps(sessionState: keyof typeof COPY.sessionState): StatePanelStep[] {
  const labels = [
    COPY.remote.stepRequesting,
    COPY.remote.stepWaitingConsent,
    COPY.remote.stepNegotiating,
    COPY.remote.stepConnected,
  ] as const;
  let activeIndex = 0;
  if (sessionState === 'pending_consent') activeIndex = 1;
  else if (sessionState === 'negotiating') activeIndex = 2;
  else if (sessionState === 'connected') activeIndex = 3;
  return labels.map((label, index) => ({
    label,
    state: index < activeIndex ? 'done' : index === activeIndex ? 'active' : 'pending',
  }));
}

/** 检查拖拽事件是否包含本地文件负载。 */
function dragEventHasFiles(event: React.DragEvent): boolean {
  const types = event.dataTransfer?.types;
  if (!types) return false;
  return Array.from(types).includes('Files');
}

/** 将字节数组安全编码为 Base64 字符串（分块避免参数栈溢出）。 */
function bytesToBase64(bytes: Uint8Array): string {
  let binary = '';
  const chunk = 0x8000;
  for (let i = 0; i < bytes.length; i += chunk) {
    binary += String.fromCharCode(...bytes.subarray(i, i + chunk));
  }
  return btoa(binary);
}

/** 将 Base64 PNG 字符串还原为 PNG Blob，用于写入本机系统剪贴板。 */
function base64ToPngBlob(base64: string): Blob {
  const binary = atob(base64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i);
  }
  return new Blob([bytes], { type: 'image/png' });
}

/** 将任意图片 Blob 转换为 Base64 PNG 字符串，超出协议上限时返回 `'too_large'`。 */
async function blobToPngBase64(blob: Blob): Promise<string | 'too_large' | null> {
  try {
    if (blob.type === 'image/png') {
      const base64 = bytesToBase64(new Uint8Array(await blob.arrayBuffer()));
      return base64.length <= MAX_CLIPBOARD_IMAGE_BASE64_BYTES ? base64 : 'too_large';
    }
    if (typeof document === 'undefined' || typeof URL === 'undefined') return null;
    const objectUrl = URL.createObjectURL(blob);
    try {
      const img = await new Promise<HTMLImageElement>((resolve, reject) => {
        const el = new Image();
        el.onload = () => resolve(el);
        el.onerror = reject;
        el.src = objectUrl;
      });
      const canvas = document.createElement('canvas');
      canvas.width = img.naturalWidth || img.width;
      canvas.height = img.naturalHeight || img.height;
      const ctx = canvas.getContext('2d');
      if (!ctx || canvas.width === 0 || canvas.height === 0) return null;
      ctx.drawImage(img, 0, 0);
      const dataUrl = canvas.toDataURL('image/png');
      const prefix = 'data:image/png;base64,';
      if (!dataUrl.startsWith(prefix)) return null;
      const base64 = dataUrl.slice(prefix.length);
      return base64.length <= MAX_CLIPBOARD_IMAGE_BASE64_BYTES ? base64 : 'too_large';
    } finally {
      URL.revokeObjectURL(objectUrl);
    }
  } catch {
    return null;
  }
}

/** Renders the stream and forwards stage input through the active session controller. */
export const RemoteViewport: React.FC<RemoteViewportProps> = ({
  host,
  sessionState,
  sessionController,
  mediaStream,
  stats,
  remoteClipboardText,
  remoteClipboardPayload = null,
  remoteClipboardNotice,
  defaultStreamConfig,
  allowHighFps,
  customBitrateKbps = null,
  migrationNotice = null,
  onDismissMigrationNotice,
  onPersistStreamConfig,
  errorMessage,
  consentState = null,
  autoLandscape,
  mobileController,
  slowNegotiationNotice,
  onGoDevices,
  onDisconnect,
  onRetryConnect,
  onCancelConnect,
}) => {
  const isMobileRemote = mobileController ?? Boolean(autoLandscape);
  const workspaceRef = useRef<HTMLDivElement>(null);
  const stageRef = useRef<HTMLDivElement>(null);
  const cursorElRef = useRef<HTMLDivElement | null>(null);
  const videoRef = useRef<HTMLVideoElement>(null);
  const landscapeActiveRef = useRef(false);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const imeInputRef = useRef<HTMLInputElement>(null);
  const imeCompositionRef = useRef({ composing: false, committedText: '' });
  const fullscreenRequestRef = useRef(false);
  const webCodecsRendererRef = useRef<WebCodecsRenderer | null>(null);
  const webCodecsFailedRef = useRef(false);
  const clientMediaProbeRef = useRef<Promise<ClientMediaCapabilities> | null>(null);
  const touchTrackRef = useRef<TouchTrack | null>(null);
  const transformRef = useRef(INITIAL_TRANSFORM);
  const virtualCursorRef = useRef<Point>({ x: 0.5, y: 0.5 });
  const stageSizeRef = useRef({ width: 0, height: 0 });
  const videoBoxRef = useRef<VideoBox>({ left: 0, top: 0, width: 1, height: 1 });
  const videoDimsRef = useRef<{ videoWidth: number; videoHeight: number; viewScaleMode: ViewScaleMode }>({
    videoWidth: 1920,
    videoHeight: 1080,
    viewScaleMode: 'fit',
  });
  const remoteCursorShapeRef = useRef<CursorShapeKind>('default');
  const pendingMoveRef = useRef<Point | null>(null);
  const moveRafRef = useRef<number | null>(null);
  const suppressedKeysRef = useRef(new Set<string>());
  const pressedKeysRef = useRef(new Set<string>());
  const pressedMouseButtonsRef = useRef(new Set<MouseButtonKind>());
  const stickyModifiersRef = useRef<ReadonlySet<string>>(new Set());
  const dragLockedRef = useRef(false);
  const lastMoveSentAtRef = useRef(-Infinity);
  const lockKeysRef = useRef<LockKeyStates>([false, false, false]);
  const lastSyncedLockKeysRef = useRef<LockKeyStates | null>(null);
  const lockKeysSyncedForFocusRef = useRef(false);

  const [audioMuted, setAudioMuted] = useState(false);
  const [audioVolume, setAudioVolume] = useState(0.85);
  const [audioBlocked, setAudioBlocked] = useState(false);
  const [nativeFullscreen, setNativeFullscreen] = useState(false);
  const [cssImmersive, setCssImmersive] = useState(false);
  const isFullscreen = nativeFullscreen || cssImmersive;
  const [viewportSize, setViewportSize] = useState(readViewportSize);
  const [imeActive, setImeActive] = useState(false);
  const [isPointerLocked, setIsPointerLocked] = useState(false);
  const [pointerLockUnsupported, setPointerLockUnsupported] = useState(false);
  const [hudCollapsed, setHudCollapsed] = useState(false);
  const [inputPrefs, setInputPrefs] = useState(loadRemoteInputPreferences);
  const [controlPrefs, setControlPrefs] = useState<RemoteControlPrefs>(() => {
    const loaded = loadRemoteControlPrefs();
    return loaded.mouseMode === 'game' ? { ...loaded, mouseMode: 'smart' } : loaded;
  });
  const [remoteCursorShape, setRemoteCursorShape] = useState<CursorShapeKind>('default');
  const [adaptiveDegraded, setAdaptiveDegraded] = useState(false);
  const [degradedTarget, setDegradedTarget] = useState<AdaptiveQualityTarget | null>(null);
  const [degradationDismissed, setDegradationDismissed] = useState(false);
  const [highRttDismissed, setHighRttDismissed] = useState(false);
  const [sessionNotice, setSessionNotice] = useState<{ message: string; tone?: 'warn' } | null>(null);
  const [drawerTab, setDrawerTab] = useState<RemoteDrawer | 'none'>('none');
  const [fileTransfers, setFileTransfers] = useState<FileTransferItem[]>([]);
  const [isDraggingFiles, setIsDraggingFiles] = useState(false);
  const dragDepthRef = useRef(0);
  const [miniWindowActive, setMiniWindowActive] = useState(false);
  const [miniAlwaysOnTop, setMiniAlwaysOnTop] = useState(true);
  const [miniOneToOne, setMiniOneToOne] = useState(false);
  const [miniOpacity, setMiniOpacity] = useState(1);
  const [miniWindowNative, setMiniWindowNative] = useState(false);
  const [miniWindowOffset, setMiniWindowOffset] = useState<Point>({ x: 0, y: 0 });
  const miniWindowActiveRef = useRef(false);
  miniWindowActiveRef.current = miniWindowActive;
  const miniDragRef = useRef<{ startX: number; startY: number; originX: number; originY: number } | null>(null);
  const [mobilePanel, setMobilePanel] = useState<MobilePanelTab>('none');
  const [mobilePrefs, setMobilePrefs] = useState<MobileControlPrefs>(loadMobileControlPrefs);
  const showFloatingMouse = mobilePrefs.showFloatingMouse;
  const setShowFloatingMouse = useCallback((visible: boolean) => {
    setMobilePrefs((current) => ({ ...current, showFloatingMouse: visible }));
  }, []);
  const [keyMappingProfiles, setKeyMappingProfiles] = useState<KeyMappingProfile[]>(loadKeyMappingProfiles);
  const [keyMappingEditMode, setKeyMappingEditMode] = useState(false);
  const [floatingPcKeyboardOpen, setFloatingPcKeyboardOpen] = useState(false);
  const [modeConflictNotice, setModeConflictNotice] = useState<MobileModeConflictBannerState | null>(null);
  const [namedShortcuts, setNamedShortcuts] = useState<NamedRemoteShortcut[]>(loadNamedShortcuts);
  const [runningMacroName, setRunningMacroName] = useState<string | null>(null);
  const macroAbortRef = useRef<AbortController | null>(null);
  const tapDragMemoryRef = useRef<TapDragMemory | null>(null);
  const tapDragActiveRef = useRef(false);
  const wheelDispatchRef = useRef<(dx: number, dy: number) => void>(() => undefined);
  const inertialScrollRef = useRef<InertialScrollController | null>(null);
  const touchModeUserSetRef = useRef(false);
  const [desktopVirtualCursorEnabled, setDesktopVirtualCursorEnabled] = useState(false);
  const [touchMode, setTouchModeState] = useState<TouchMode>(isMobileRemote ? mobilePrefs.touchMode : 'trackpad');
  const setTouchMode = useCallback((next: TouchMode | ((current: TouchMode) => TouchMode)) => {
    touchModeUserSetRef.current = true;
    if (!isMobileRemote) {
      setDesktopVirtualCursorEnabled(true);
    }
    setTouchModeState(next);
  }, [isMobileRemote]);
  const [rightClickMode, setRightClickMode] = useState(false);
  const [dragLocked, setDragLocked] = useState(false);
  const [stickyModifiers, setStickyModifiers] = useState<ReadonlySet<string>>(stickyModifiersRef.current);
  const [viewScaleMode, setViewScaleMode] = useState<ViewScaleMode>('fit');
  const [{ zoom, pan }, setTransform] = useState(INITIAL_TRANSFORM);
  const [virtualCursor, setVirtualCursor] = useState(virtualCursorRef.current);
  const [stageSize, setStageSize] = useState({ width: 0, height: 0 });
  const [videoSize, setVideoSize] = useState(EMPTY_VIDEO_SIZE);
  const [rtcVideoSize, setRtcVideoSize] = useState(EMPTY_VIDEO_SIZE);
  const [hasRawVideoFrame, setHasRawVideoFrame] = useState(false);
  const [webCodecsFailed, setWebCodecsFailed] = useState(false);
  const [webCodecsFps, setWebCodecsFps] = useState(0);
  const [clientMediaCaps, setClientMediaCaps] = useState<ClientMediaCapabilities | null>(null);
  const [hostFeatureState, setHostFeatureState] = useState<HostFeatureState | null>(null);
  const [featureNotice, setFeatureNotice] = useState<Pick<FeatureActionResult, 'ok' | 'message'> | null>(null);
  const [ownershipState, setOwnershipState] = useState<ControlOwnershipState | null>(null);
  const [agentTask, setAgentTask] = useState<AgentTaskReport | null>(null);
  const [recentAgentTasks, setRecentAgentTasks] = useState<AgentTaskReport[]>([]);
  const [displayMode, setDisplayMode] = useState<DisplayModePreset>('1920x1080@60');

  const [clipboardDraft, setClipboardDraft] = useState('');
  const [clipboardHtml, setClipboardHtml] = useState<string | null>(null);
  const [clipboardImageBase64, setClipboardImageBase64] = useState<string | null>(null);
  const [clipboardStatus, setClipboardStatus] = useState<string | null>(null);
  const [mobileTextDraft, setMobileTextDraft] = useState('');
  const [audioPrefs, setAudioPrefs] = useState<AudioClientPrefs>(loadAudioClientPrefs);
  const [outputAudioDevices, setOutputAudioDevices] = useState<Array<{ deviceId: string; label: string }>>([]);
  const [gamepadPrefs, setGamepadPrefs] = useState<GamepadPrefs>(loadGamepadPrefs);
  const [connectedGamepadCount, setConnectedGamepadCount] = useState(0);
  const [secondScreenActive, setSecondScreenActive] = useState(false);
  const [secondScreenOrientation, setSecondScreenOrientation] = useState<SecondScreenOrientation>('landscape');
  const [advancedDegradedNotice, setAdvancedDegradedNotice] = useState<string | null>(null);
  const [mismatchDismissed, setMismatchDismissed] = useState(false);
  const degradedProfileBackupRef = useRef<{
    codec: VideoCodec;
    chroma: ChromaSubsampling;
    colorDepth: ColorDepth;
    transportMode: MediaTransportMode;
  } | null>(null);
  const secondScreenPrevMonitorRef = useRef<number | null>(null);
  const secondScreenCreatedMonitorRef = useRef<number | null>(null);
  const secondScreenMonitorsBeforeRef = useRef<HostSummary['monitors']>([]);
  const secondScreenAwaitingVirtualRef = useRef(false);
  const gamepadPollerRef = useRef<WebGamepadPoller | null>(null);

  const initialTier: QualityTier =
    parseQualityTier(defaultStreamConfig.quality_tier) ??
    inferQualityTierFromMaxWidth(defaultStreamConfig.max_width ?? 1920);
  const [qualityTier, setQualityTier] = useState<QualityTier>(initialTier);
  const [fps, setFps] = useState(defaultStreamConfig.fps);
  const [bitrateKbps, setBitrateKbps] = useState(defaultStreamConfig.bitrate_kbps);
  const [maxWidth, setMaxWidth] = useState(
    defaultStreamConfig.max_width ?? getQualityTierSpec(initialTier).maxWidth,
  );
  const [manualBitrateEnabled, setManualBitrateEnabled] = useState(customBitrateKbps != null);
  const [allowHighFpsState, setAllowHighFpsState] = useState(
    Boolean(allowHighFps || defaultStreamConfig.fps > QUALITY_FPS_SPEC.max),
  );
  const [monitorDraft, setMonitorDraft] = useState<number>();
  const [codec, setCodec] = useState<VideoCodec>(defaultStreamConfig.codec ?? WEBRTC_PROFILE.codec);
  const [chroma, setChroma] = useState<ChromaSubsampling>(defaultStreamConfig.chroma ?? WEBRTC_PROFILE.chroma);
  const [colorDepth, setColorDepth] = useState<ColorDepth>(defaultStreamConfig.color_depth ?? WEBRTC_PROFILE.color_depth);
  const reportedMonitor = stats?.hostTelemetry?.monitor_index
    ?? defaultStreamConfig.monitor_index ?? host?.monitors[0]?.index ?? 0;
  const monitorIndex = monitorDraft ?? reportedMonitor;
  const isGameMouse = isPointerLocked || controlPrefs.mouseMode === 'game';
  const hideLocalCursor = isGameMouse || controlPrefs.mouseMode === 'emulated' || inputPrefs.hideLocalCursor;
  const desiredEmbedCursor = isMobileRemote
    ? controlPrefs.mouseMode === 'emulated'
    : hideLocalCursor;
  const streamConfigRef = useRef<StreamConfig>({
    quality_tier: qualityTier, fps, bitrate_kbps: bitrateKbps, max_width: maxWidth, embed_cursor: desiredEmbedCursor,
  });

  const fallbackConfigRef = useRef<StreamConfig>(streamConfigRef.current);
  const userTargetRef = useRef<AdaptiveQualityTarget>({ fps, bitrateKbps, maxWidth });
  const adaptiveStateRef = useRef(createAdaptiveQualityState());
  const adaptiveSampleRef = useRef<ConnectionStats | null>(null);

  const hasStage = Boolean(host) || sessionState !== 'idle';
  const sessionEnded = sessionState === 'idle' || sessionState === 'closed' || sessionState === 'failed';
  const shouldUseLandscape = autoLandscape && (sessionState === 'negotiating' || sessionState === 'connected');
  const privacyMode: PrivacyScreenMode = hostFeatureState?.privacy_screen ?? 'off';
  const privacyActive = privacyMode !== 'off';
  const activeTransport = webCodecsFailed ? 'webrtc_rtp' : hostFeatureState?.active_transport;
  const useWebCodecsCanvas = activeTransport === 'webcodecs_dc' || hasRawVideoFrame;
  const transportMode = useWebCodecsCanvas ? 'webcodecs_dc' : 'webrtc_rtp';
  const isCompactViewport = viewportSize.width <= 960 || viewportSize.height <= 520;
  const isShortLandscape = viewportSize.height > 0 && viewportSize.height <= 520
    && viewportSize.width > viewportSize.height;

  /** 退出横屏锁定与沉浸模式，避免多次重复调用原生接口。 */
  const exitLandscape = useCallback(() => {
    if (!landscapeActiveRef.current) return;
    landscapeActiveRef.current = false;
    void exitRemoteLandscapeMode();
  }, []);

  useEffect(() => {
    if (!shouldUseLandscape) return;
    landscapeActiveRef.current = true;
    void enterRemoteLandscapeMode();
    return exitLandscape;
  }, [shouldUseLandscape, exitLandscape]);

  useEffect(() => {
    if (isMobileRemote && !touchModeUserSetRef.current) {
      setTouchModeState(mobilePrefs.touchMode);
    }
  }, [isMobileRemote, mobilePrefs.touchMode]);

  // 移动端相对触控 / 沉浸鼠标连接就绪时，主动将远端鼠标对齐到当前常驻虚拟光标位置。
  useEffect(() => {
    if (!isMobileRemote || sessionState !== 'connected' || !sessionController) return;
    const pos = virtualCursorRef.current;
    sessionController.sendMouseMove(pos.x, pos.y);
  }, [isMobileRemote, sessionController, sessionState, touchMode]);

  useEffect(() => {
    saveRemoteInputPreferences(inputPrefs);
  }, [inputPrefs]);

  useEffect(() => {
    saveRemoteControlPrefs(controlPrefs);
  }, [controlPrefs]);

  useEffect(() => {
    saveMobileControlPrefs(mobilePrefs);
  }, [mobilePrefs]);

  useEffect(() => {
    saveKeyMappingProfiles(keyMappingProfiles);
  }, [keyMappingProfiles]);

  useEffect(() => {
    saveNamedShortcuts(namedShortcuts);
  }, [namedShortcuts]);

  useEffect(() => {
    saveAudioClientPrefs(audioPrefs);
    setAndroidAudioCommunicationMode(audioPrefs.processingMode === 'voice_aec');
  }, [audioPrefs]);

  useEffect(() => {
    saveGamepadPrefs(gamepadPrefs);
    gamepadPollerRef.current?.setOptions({
      deadzone: gamepadPrefs.deadzone,
      rumbleEnabled: gamepadPrefs.rumbleEnabled,
    });
  }, [gamepadPrefs]);

  useEffect(() => {
    if (typeof navigator === 'undefined' || !navigator.mediaDevices?.enumerateDevices) return;
    let active = true;
    const refreshOutputs = () => {
      void navigator.mediaDevices.enumerateDevices().then((devices) => {
        if (!active) return;
        const outputs = devices
          .filter((d) => d.kind === 'audiooutput' && d.deviceId)
          .map((d, idx) => ({
            deviceId: d.deviceId,
            label: d.label || `音频输出 ${idx + 1}`,
          }));
        setOutputAudioDevices(outputs);
      }).catch(() => undefined);
    };
    refreshOutputs();
    navigator.mediaDevices.addEventListener?.('devicechange', refreshOutputs);
    return () => {
      active = false;
      navigator.mediaDevices.removeEventListener?.('devicechange', refreshOutputs);
    };
  }, []);

  useEffect(() => {
    if (sessionState !== 'connected' || !sessionController || !gamepadPrefs.enabled) {
      gamepadPollerRef.current?.stop();
      gamepadPollerRef.current = null;
      setConnectedGamepadCount(0);
      return;
    }
    const poller = new WebGamepadPoller(
      {
        onConnectChange: (slot, connected) => {
          sessionController.sendGamepadConnect(slot, connected);
        },
        onState: (state) => {
          sessionController.sendGamepadState(state);
        },
        onSlotsChanged: (slots) => {
          setConnectedGamepadCount(slots.length);
        },
      },
      {
        deadzone: gamepadPrefs.deadzone,
        rumbleEnabled: gamepadPrefs.rumbleEnabled,
      },
    );
    gamepadPollerRef.current = poller;
    sessionController.setGamepadRumbleListener((rumble) => {
      poller.applyRumble(rumble.slot, rumble.large_motor, rumble.small_motor);
    });
    poller.start();
    return () => {
      sessionController.setGamepadRumbleListener(null);
      poller.stop();
      if (gamepadPollerRef.current === poller) {
        gamepadPollerRef.current = null;
      }
    };
  }, [gamepadPrefs.enabled, sessionController, sessionState]);

  wheelDispatchRef.current = (deltaX: number, deltaY: number) => {
    if (!sessionController) return;
    const { deltaX: scaledX, deltaY: scaledY } = applyWheelPreferences(deltaX, deltaY, 0, inputPrefs);
    sessionController.sendMouseWheel(scaledX, scaledY);
  };

  useEffect(() => {
    const controller = new InertialScrollController((dx, dy) => {
      wheelDispatchRef.current(dx, dy);
    });
    inertialScrollRef.current = controller;
    return () => {
      controller.stop();
      inertialScrollRef.current = null;
    };
  }, []);

  const onInputPrefChange = <K extends keyof RemoteInputPreferences>(key: K, value: RemoteInputPreferences[K]) => {
    setInputPrefs((current) => ({ ...current, [key]: value }));
  };

  useEffect(() => {
    const onResize = () => setViewportSize(readViewportSize());
    window.addEventListener('resize', onResize);
    onResize();
    return () => window.removeEventListener('resize', onResize);
  }, []);

  useEffect(() => {
    if (isShortLandscape) setHudCollapsed(true);
  }, [isShortLandscape]);

  useEffect(() => {
    if (imeActive) imeInputRef.current?.focus({ preventScroll: true });
  }, [imeActive]);

  useEffect(() => {
    remoteCursorShapeRef.current = 'default';
    setRemoteCursorShape('default');
    lastSyncedLockKeysRef.current = null;
    lockKeysSyncedForFocusRef.current = false;
    sessionController?.setCursorShapeListener((shape) => {
      remoteCursorShapeRef.current = shape;
      setRemoteCursorShape(shape);
    });
    return () => sessionController?.setCursorShapeListener(null);
  }, [sessionController]);

  useEffect(() => {
    if (!sessionController) return;
    const followAgent = isMobileRemote && isAgentOwnershipMode(ownershipState?.mode);
    sessionController.setCursorStateListener((state) => {
      remoteCursorShapeRef.current = state.shape;
      setRemoteCursorShape(state.shape);
      // A delayed host position must never override a local gesture or drag.
      if (!followAgent || touchTrackRef.current || dragLockedRef.current || pressedMouseButtonsRef.current.size) return;
      const point = { x: state.x, y: state.y };
      virtualCursorRef.current = point;
      const stage = stageSizeRef.current;
      if (cursorElRef.current && stage.width > 0 && stage.height > 0) {
        cursorElRef.current.style.transform = computeCursorTransformStyle(
          point,
          stage,
          videoBoxRef.current,
          transformRef.current.pan,
          transformRef.current.zoom,
          state.shape,
          isMobileRemote,
        );
      }
      setVirtualCursor(point);
    });
    return () => sessionController.setCursorStateListener(null);
  }, [isMobileRemote, ownershipState?.mode, sessionController]);

  useEffect(() => {
    if (!sessionNotice) return;
    const timer = window.setTimeout(() => setSessionNotice(null), 3000);
    return () => window.clearTimeout(timer);
  }, [sessionNotice]);

  useEffect(() => {
    let cancelled = false;
    clientMediaProbeRef.current ??= probeClientMediaCapabilities();
    void clientMediaProbeRef.current.then((caps) => {
      if (!cancelled) setClientMediaCaps(caps);
    });
    return () => { cancelled = true; };
  }, []);

  useEffect(() => {
    if (!featureNotice) return;
    const timer = window.setTimeout(() => setFeatureNotice(null), 6000);
    return () => window.clearTimeout(timer);
  }, [featureNotice]);

  const resetAdaptiveQuality = useCallback(() => {
    adaptiveStateRef.current = createAdaptiveQualityState();
    setAdaptiveDegraded(false);
    setDegradedTarget(null);
  }, []);

  /** Resets the profile drafts and reports a switch to the baseline RTP profile. */
  const showWebCodecsFallback = useCallback(() => {
    setCodec(WEBRTC_PROFILE.codec);
    setChroma(WEBRTC_PROFILE.chroma);
    setColorDepth(WEBRTC_PROFILE.color_depth);
    setFeatureNotice({ ok: false, message: COPY.remote.webCodecsFallbackNotice });
  }, []);

  useEffect(() => {
    fallbackConfigRef.current = {
      quality_tier: qualityTier, fps, bitrate_kbps: bitrateKbps, max_width: maxWidth, monitor_index: monitorIndex,
      audio_enabled: !audioMuted, embed_cursor: desiredEmbedCursor,
      ...WEBRTC_PROFILE,
    };
  }, [qualityTier, fps, bitrateKbps, maxWidth, monitorIndex, audioMuted, desiredEmbedCursor]);

  // Bind decoding and feature listeners to the session lifetime, including negotiation.
  useEffect(() => {
    const clearRawVideo = () => {
      // Changing the width clears the previous image before the next decoded frame.
      if (canvasRef.current) canvasRef.current.width = 0;
      setHasRawVideoFrame(false);
      setVideoSize(EMPTY_VIDEO_SIZE);
      setWebCodecsFps(0);
    };
    setHostFeatureState(null);
    setFeatureNotice(null);
    setDisplayMode('1920x1080@60');
    clearRawVideo();
    setWebCodecsFailed(false);
    webCodecsFailedRef.current = false;
    if (!sessionController || sessionEnded) return;

    let hostTransport: MediaTransportMode | undefined;
    const renderer = new WebCodecsRenderer({
      onDimensions: (width, height) => setVideoSize({ width, height }),
      onDecodedFrame: () => setHasRawVideoFrame(true),
      onNeedKeyframe: () => sessionController.requestKeyframe(),
      onError: () => {
        if (webCodecsFailedRef.current) return;
        webCodecsFailedRef.current = true;
        renderer.reset();
        setWebCodecsFailed(true);
        setDegradationDismissed(false);
        clearRawVideo();
        showWebCodecsFallback();
        const config = fallbackConfigRef.current;
        if (sessionController.updateStreamConfig(config)) streamConfigRef.current = config;
      },
    });
    webCodecsRendererRef.current = renderer;
    renderer.attachCanvas(canvasRef.current);
    sessionController.setFeatureStateListener((state) => {
      if (state.active_transport === 'webrtc_rtp' && hostTransport !== 'webrtc_rtp') {
        renderer.reset();
        clearRawVideo();
      }
      hostTransport = state.active_transport;
      setHostFeatureState(state);
    });
    sessionController.setFeatureResultListener(({ ok, message }) => setFeatureNotice({ ok, message }));
    sessionController.setRawMediaFrameListener((frame) => {
      // The media channel may deliver frames before the transport update on the control channel.
      if (!webCodecsFailedRef.current && (hostTransport !== 'webrtc_rtp'
        || streamConfigRef.current.transport_mode === 'webcodecs_dc')) {
        webCodecsRendererRef.current?.pushFrame(frame);
      }
    });
    return () => {
      sessionController.setFeatureStateListener(null);
      sessionController.setFeatureResultListener(null);
      sessionController.setRawMediaFrameListener(null);
      renderer.dispose();
      webCodecsRendererRef.current = null;
    };
  }, [sessionController, sessionEnded, showWebCodecsFallback]);

  useEffect(() => {
    setOwnershipState(null);
    setAgentTask(null);
    setRecentAgentTasks([]);
    setDrawerTab((current) => current === 'agent' ? 'none' : current);
    if (!sessionController || sessionEnded) return;

    sessionController.setOwnershipListener(setOwnershipState);
    sessionController.setAgentTaskListener(setAgentTask);
    sessionController.setAgentSnapshotListener(({ active_task, recent_tasks }) => {
      setAgentTask(active_task ?? recent_tasks[0] ?? null);
      setRecentAgentTasks(recent_tasks);
    });
    return () => {
      sessionController.setOwnershipListener(null);
      sessionController.setAgentTaskListener(null);
      sessionController.setAgentSnapshotListener(null);
    };
  }, [sessionController, sessionEnded]);

  useEffect(() => {
    setFileTransfers([]);
    dragDepthRef.current = 0;
    setIsDraggingFiles(false);
    if (!sessionController || sessionEnded) return;
    sessionController.setFileTransferListener(setFileTransfers);
    return () => sessionController.setFileTransferListener(null);
  }, [sessionController, sessionEnded]);

  useEffect(() => {
    webCodecsRendererRef.current?.attachCanvas(canvasRef.current);
  }, [hasStage, useWebCodecsCanvas]);

  useEffect(() => {
    const initialMonitor = defaultStreamConfig.monitor_index
      ?? getRememberedMonitorIndex(host?.host_id, host?.monitors);
    const nextTier: QualityTier =
      parseQualityTier(defaultStreamConfig.quality_tier) ??
      inferQualityTierFromMaxWidth(defaultStreamConfig.max_width ?? 1920);
    const nextMaxWidth = defaultStreamConfig.max_width ?? getQualityTierSpec(nextTier).maxWidth;
    const config: StreamConfig = {
      quality_tier: nextTier,
      fps: defaultStreamConfig.fps,
      bitrate_kbps: defaultStreamConfig.bitrate_kbps,
      max_width: nextMaxWidth,
      monitor_index: initialMonitor,
      codec: defaultStreamConfig.codec,
      chroma: defaultStreamConfig.chroma,
      color_depth: defaultStreamConfig.color_depth,
      transport_mode: defaultStreamConfig.transport_mode,
    };
    streamConfigRef.current = config;
    userTargetRef.current = { fps: config.fps, bitrateKbps: config.bitrate_kbps, maxWidth: nextMaxWidth };
    adaptiveSampleRef.current = null;
    resetAdaptiveQuality();
    setDegradationDismissed(false);
    setHighRttDismissed(false);
    setSessionNotice(null);
    setQualityTier(nextTier);
    setFps(config.fps);
    setBitrateKbps(config.bitrate_kbps);
    setMaxWidth(nextMaxWidth);
    setManualBitrateEnabled(customBitrateKbps != null);
    setAllowHighFpsState(Boolean(allowHighFps || config.fps > QUALITY_FPS_SPEC.max));
    setMonitorDraft(config.monitor_index);
    setCodec(config.codec ?? WEBRTC_PROFILE.codec);
    setChroma(config.chroma ?? WEBRTC_PROFILE.chroma);
    setColorDepth(config.color_depth ?? WEBRTC_PROFILE.color_depth);
  }, [sessionController, sessionEnded, host?.host_id, host?.monitors, defaultStreamConfig.quality_tier,
    defaultStreamConfig.fps, defaultStreamConfig.bitrate_kbps, defaultStreamConfig.max_width,
    defaultStreamConfig.monitor_index, defaultStreamConfig.codec, defaultStreamConfig.chroma,
    defaultStreamConfig.color_depth, defaultStreamConfig.transport_mode, allowHighFps,
    customBitrateKbps, resetAdaptiveQuality]);
  const surfaceSize = useWebCodecsCanvas ? videoSize : rtcVideoSize;
  const videoWidth = surfaceSize.width || stats?.videoWidth || 1920;
  const videoHeight = surfaceSize.height || stats?.videoHeight || 1080;
  const videoBox = computeScaledVideoRect(stageSize.width, stageSize.height, videoWidth, videoHeight, viewScaleMode);
  stageSizeRef.current = stageSize;
  videoBoxRef.current = videoBox;
  videoDimsRef.current = { videoWidth, videoHeight, viewScaleMode };
  remoteCursorShapeRef.current = remoteCursorShape;
  const activePreset = qualityTier;

  useEffect(() => {
    if (remoteClipboardPayload) {
      setClipboardDraft(remoteClipboardPayload.text);
      setClipboardHtml(remoteClipboardPayload.html ?? null);
      setClipboardImageBase64(remoteClipboardPayload.image_png_base64 ?? null);
      return;
    }
    if (remoteClipboardText) setClipboardDraft(remoteClipboardText);
  }, [remoteClipboardPayload, remoteClipboardText]);

  /** 在媒体源仍有效时重试播放，自动播放受限则先静音显示画面。 */
  const retryVideoPlayback = useCallback(async (video: HTMLVideoElement, stream: MediaStream) => {
    if (video.srcObject !== stream) return;
    try {
      await video.play();
    } catch {
      if (videoRef.current !== video || video.srcObject !== stream || !video.paused) return;
      video.muted = true;
      setAudioMuted(true);
      setAudioBlocked(true);
      try {
        await video.play();
      } catch {
        // 等待媒体就绪事件或用户操作再次触发播放。
      }
    }
  }, []);

  useEffect(() => {
    const video = videoRef.current;
    if (!video) return;
    setRtcVideoSize(EMPTY_VIDEO_SIZE);
    video.srcObject = mediaStream;
    if (!mediaStream) return;
    if (video.videoWidth > 0) setRtcVideoSize({ width: video.videoWidth, height: video.videoHeight });
    void retryVideoPlayback(video, mediaStream);
    return () => { video.srcObject = null; };
  }, [mediaStream, hasStage, retryVideoPlayback]);

  const handleVideoReady = (event: React.SyntheticEvent<HTMLVideoElement>) => {
    const video = event.currentTarget;
    if (video.videoWidth > 0) setRtcVideoSize({ width: video.videoWidth, height: video.videoHeight });
    if (mediaStream && video.paused) void retryVideoPlayback(video, mediaStream);
  };

  useEffect(() => {
    const video = videoRef.current as (HTMLVideoElement & { setSinkId?: (id: string) => Promise<void> }) | null;
    if (!video) return;
    video.muted = audioMuted;
    video.volume = audioVolume;
    if (typeof video.setSinkId === 'function' && audioPrefs.outputSinkId) {
      void video.setSinkId(audioPrefs.outputSinkId).catch(() => undefined);
    }
  }, [audioMuted, audioPrefs.outputSinkId, audioVolume, hasStage]);

  /** Updates zoom and pan together so pointer math sees the latest gesture sample. */
  const updateTransform = useCallback((nextZoom: number, nextPan: Point) => {
    const stage = stageRef.current;
    if (!stage) return;
    const scale = Math.max(1, Math.min(4, nextZoom));
    const width = stageSizeRef.current.width || stage.clientWidth;
    const height = stageSizeRef.current.height || stage.clientHeight;
    const clamped = clampPanOffset(nextPan.x, nextPan.y, width, height, scale);
    transformRef.current = { zoom: scale, pan: clamped };
    setTransform(transformRef.current);
  }, []);

  /** Reads the last applied transform so batched clicks accumulate before React renders. */
  const stepZoom = (delta: number) => updateTransform(transformRef.current.zoom + delta, transformRef.current.pan);

  useEffect(() => {
    const stage = stageRef.current;
    if (!stage) return;
    const syncStageSize = () => {
      const nextStage = { width: stage.clientWidth, height: stage.clientHeight };
      stageSizeRef.current = nextStage;
      const dims = videoDimsRef.current;
      videoBoxRef.current = computeScaledVideoRect(
        nextStage.width,
        nextStage.height,
        dims.videoWidth,
        dims.videoHeight,
        dims.viewScaleMode,
      );
      setStageSize(nextStage);
      const current = transformRef.current;
      updateTransform(current.zoom, current.pan);
    };
    syncStageSize();
    const observer = new ResizeObserver(syncStageSize);
    observer.observe(stage);
    window.addEventListener('orientationchange', syncStageSize);
    return () => {
      observer.disconnect();
      window.removeEventListener('orientationchange', syncStageSize);
    };
  }, [hasStage, isMobileRemote, updateTransform]);

  /** 取消尚未发送的 rAF 合并光标帧。 */
  const cancelPendingPointerMove = useCallback(() => {
    if (moveRafRef.current !== null && typeof cancelAnimationFrame === 'function') {
      cancelAnimationFrame(moveRafRef.current);
    }
    moveRafRef.current = null;
    pendingMoveRef.current = null;
  }, []);

  /** 在按键、点击或抬手前立即冲刷最新光标坐标，保证点击精准落在最新位置。 */
  const flushPendingPointerMove = useCallback(() => {
    if (moveRafRef.current !== null && typeof cancelAnimationFrame === 'function') {
      cancelAnimationFrame(moveRafRef.current);
      moveRafRef.current = null;
    }
    const pending = pendingMoveRef.current;
    if (!pending) return;
    pendingMoveRef.current = null;
    sessionController?.sendMouseMove(pending.x, pending.y);
  }, [sessionController]);

  /** 按屏幕刷新率合并高频 touchmove 光标移动帧，减少无谓的网络发包。 */
  const schedulePointerMove = useCallback((point: Point) => {
    pendingMoveRef.current = point;
    if (typeof requestAnimationFrame !== 'function') {
      flushPendingPointerMove();
      return;
    }
    if (moveRafRef.current !== null) return;
    moveRafRef.current = requestAnimationFrame(() => {
      moveRafRef.current = null;
      const latest = pendingMoveRef.current;
      if (!latest) return;
      pendingMoveRef.current = null;
      sessionController?.sendMouseMove(latest.x, latest.y);
    });
  }, [flushPendingPointerMove, sessionController]);

  useEffect(() => {
    if (sessionEnded || !sessionController) {
      cancelPendingPointerMove();
    }
    return cancelPendingPointerMove;
  }, [cancelPendingPointerMove, sessionController, sessionEnded]);

  /** Releases physical keys when focus leaves the stage while preserving intentional sticky holds. */
  const releasePhysicalKeys = () => {
    for (const code of pressedKeysRef.current) {
      if (!stickyModifiersRef.current.has(code)) sessionController?.sendKeyEvent(code, false);
    }
    pressedKeysRef.current.clear();
    suppressedKeysRef.current.clear();
    lockKeysSyncedForFocusRef.current = false;
  };

  /** Releases physical mouse buttons even when their mouseup lands outside the stage. */
  const releaseMouseButtons = useCallback(() => {
    for (const button of pressedMouseButtonsRef.current) sessionController?.sendMouseButton(button, false);
    pressedMouseButtonsRef.current.clear();
  }, [sessionController]);

  /** 中止正在执行的宏并释放可能残留的按键。 */
  const stopRunningMacro = useCallback(() => {
    if (macroAbortRef.current) {
      macroAbortRef.current.abort();
      macroAbortRef.current = null;
    }
    setRunningMacroName(null);
  }, []);

  /** Clears local sticky/drag state and releases all remotely held inputs. */
  const releaseInputs = useCallback(() => {
    cancelPendingPointerMove();
    inertialScrollRef.current?.cancel();
    stopRunningMacro();
    if (tapDragActiveRef.current) {
      tapDragActiveRef.current = false;
      const pos = virtualCursorRef.current;
      sessionController?.sendMouseButton('left', false, pos.x, pos.y);
    }
    if (dragLockedRef.current && !pressedMouseButtonsRef.current.has('left')) {
      sessionController?.sendMouseButton('left', false);
    }
    releaseMouseButtons();
    sessionController?.releaseAllKeys();
    stickyModifiersRef.current = new Set();
    setStickyModifiers(stickyModifiersRef.current);
    pressedKeysRef.current.clear();
    dragLockedRef.current = false;
    setDragLocked(false);
    suppressedKeysRef.current.clear();
    window.clearTimeout(touchTrackRef.current?.longPressTimer);
    touchTrackRef.current = null;
    tapDragMemoryRef.current = null;
    lockKeysSyncedForFocusRef.current = false;
  }, [cancelPendingPointerMove, releaseMouseButtons, sessionController, stopRunningMacro]);

  /** Exits pointer lock only when the current workspace owns it. */
  const exitPointerLock = useCallback(() => {
    if (stageRef.current && document.pointerLockElement === stageRef.current) {
      document.exitPointerLock?.();
    }
  }, []);

  useEffect(() => {
    const workspace = workspaceRef.current;
    const stage = stageRef.current;
    if (!workspace || !stage) return;
    const { keyboard } = navigator as Navigator & {
      keyboard?: { lock?: (keys: string[]) => Promise<void>; unlock?: () => void };
    };
    let ownsFullscreen = document.fullscreenElement === workspace;
    let ownsPointerLock = document.pointerLockElement === stage;
    const onFullscreenChange = () => {
      const fullscreen = document.fullscreenElement === workspace;
      setNativeFullscreen(fullscreen);
      if (fullscreen) {
        keyboard?.lock?.(FULLSCREEN_KEYS).catch(() => undefined);
      } else if (ownsFullscreen) {
        keyboard?.unlock?.();
        exitPointerLock();
      }
      ownsFullscreen = fullscreen;
    };
    const onPointerLockChange = () => {
      const locked = document.pointerLockElement === stage;
      setIsPointerLocked(locked);
      if (locked) {
        setControlPrefs((current) => (current.mouseMode === 'game' ? current : { ...current, mouseMode: 'game' }));
      } else if (ownsPointerLock) {
        releaseInputs();
        setControlPrefs((current) => (current.mouseMode === 'game' ? { ...current, mouseMode: 'smart' } : current));
      }
      ownsPointerLock = locked;
    };
    const onPointerLockError = () => {
      if (document.activeElement === stage || document.activeElement === imeInputRef.current) {
        setPointerLockUnsupported(true);
        setControlPrefs((current) => (current.mouseMode === 'game' ? { ...current, mouseMode: 'smart' } : current));
      }
    };
    document.addEventListener('fullscreenchange', onFullscreenChange);
    document.addEventListener('pointerlockchange', onPointerLockChange);
    document.addEventListener('pointerlockerror', onPointerLockError);
    window.addEventListener('mouseup', releaseMouseButtons);
    window.addEventListener('blur', releaseInputs);
    onFullscreenChange();
    setIsPointerLocked(ownsPointerLock);
    return () => {
      document.removeEventListener('fullscreenchange', onFullscreenChange);
      document.removeEventListener('pointerlockchange', onPointerLockChange);
      document.removeEventListener('pointerlockerror', onPointerLockError);
      window.removeEventListener('mouseup', releaseMouseButtons);
      window.removeEventListener('blur', releaseInputs);
      if (document.pointerLockElement === stage) document.exitPointerLock?.();
      if (ownsFullscreen) keyboard?.unlock?.();
      releaseInputs();
    };
  }, [exitPointerLock, hasStage, releaseInputs, releaseMouseButtons]);

  /** 退出原生或网页悬浮小窗，并尝试退出浏览器画中画。 */
  const exitMiniWindow = useCallback(async () => {
    setMiniWindowActive(false);
    setMiniWindowNative(false);
    setMiniWindowOffset({ x: 0, y: 0 });
    miniDragRef.current = null;
    if (typeof document !== 'undefined' && document.pictureInPictureElement === videoRef.current) {
      await document.exitPictureInPicture?.().catch(() => undefined);
    }
    await setMiniWindowMode({ enabled: false, alwaysOnTop: false });
  }, []);

  useEffect(() => {
    if (sessionEnded) {
      releaseInputs();
      exitPointerLock();
      setIsPointerLocked(false);
      setControlPrefs((current) => (current.mouseMode === 'game' ? { ...current, mouseMode: 'smart' } : current));
      if (miniWindowActiveRef.current) {
        void exitMiniWindow();
      }
      setCssImmersive(false);
      setImeActive(false);
      setDesktopVirtualCursorEnabled(false);
      setKeyMappingEditMode(false);
      setFloatingPcKeyboardOpen(false);
      setModeConflictNotice(null);
      setSecondScreenActive(false);
      secondScreenAwaitingVirtualRef.current = false;
      secondScreenCreatedMonitorRef.current = null;
      secondScreenPrevMonitorRef.current = null;
    }
  }, [exitMiniWindow, exitPointerLock, releaseInputs, sessionEnded]);

  const lastMiniHostIdRef = useRef<string | null>(host?.host_id ?? null);
  useEffect(() => {
    const nextHostId = host?.host_id ?? null;
    if (lastMiniHostIdRef.current !== nextHostId) {
      lastMiniHostIdRef.current = nextHostId;
      if (miniWindowActiveRef.current) {
        void exitMiniWindow();
      }
    }
  }, [exitMiniWindow, host?.host_id]);

  useEffect(() => () => {
    if (miniWindowActiveRef.current) {
      void setMiniWindowMode({ enabled: false, alwaysOnTop: false });
    }
  }, []);

  // A non-passive listener lets Ctrl+Wheel reach Windows without zooming the local page.
  useEffect(() => {
    const stage = stageRef.current;
    if (!stage || !sessionController) return;
    const onTouchStart = (e: TouchEvent) => {
      // Stop compatibility mouse events after a touch has already sent its own click.
      e.preventDefault();
    };
    stage.addEventListener('touchstart', onTouchStart, { passive: false });
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      const { deltaX, deltaY } = applyWheelPreferences(e.deltaX, e.deltaY, e.deltaMode, inputPrefs);
      sessionController.sendMouseWheel(deltaX, deltaY);
    };
    stage.addEventListener('wheel', onWheel, { passive: false });
    return () => {
      stage.removeEventListener('wheel', onWheel);
      stage.removeEventListener('touchstart', onTouchStart);
    };
  }, [hasStage, inputPrefs, sessionController]);

  /** Converts a browser point to stream coordinates using the stage transform. */
  const computeCoords = (clientX: number, clientY: number) => {
    const stage = stageRef.current;
    if (!stage) return { x: 0.5, y: 0.5 };
    const current = transformRef.current;
    const video = videoRef.current;
    return computeTransformedPointToNormalized(
      clientX, clientY, measureStage(stage),
      useWebCodecsCanvas ? videoWidth : video?.videoWidth || videoWidth,
      useWebCodecsCanvas ? videoHeight : video?.videoHeight || videoHeight,
      viewScaleMode, current.zoom, current.pan.x, current.pan.y,
    );
  };

  /** Keeps keyboard focus with the IME input while mouse and touch still target the stage. */
  const focusRemoteInput = useCallback(() => {
    const input = imeActive ? imeInputRef.current : stageRef.current;
    input?.focus({ preventScroll: true });
  }, [imeActive]);

  /** 切换三态鼠标模式：智能（本地独立光标）/ 游戏（指针锁定相对位移）/ 仿真（被控端绘制光标）。 */
  const handleMouseModeChange = useCallback(async (nextMode: MouseMode) => {
    if (nextMode === 'game') {
      const stage = stageRef.current;
      if (!stage || !stage.requestPointerLock) {
        setPointerLockUnsupported(true);
        return;
      }
      setPointerLockUnsupported(false);
      setControlPrefs((current) => ({ ...current, mouseMode: 'game' }));
      focusRemoteInput();
      try {
        await stage.requestPointerLock();
      } catch {
        setPointerLockUnsupported(true);
        setControlPrefs((current) => (current.mouseMode === 'game' ? { ...current, mouseMode: 'smart' } : current));
      }
      return;
    }
    exitPointerLock();
    setIsPointerLocked(false);
    if (!isMobileRemote) {
      setDesktopVirtualCursorEnabled(false);
    }
    setControlPrefs((current) => ({ ...current, mouseMode: nextMode }));
    if (nextMode === 'smart') {
      setInputPrefs((current) => (current.hideLocalCursor ? { ...current, hideLocalCursor: false } : current));
    }
  }, [exitPointerLock, focusRemoteInput, isMobileRemote]);

  /** Requests relative mouse input and surfaces browser rejection. */
  const togglePointerLock = async () => {
    await handleMouseModeChange(isGameMouse ? 'smart' : 'game');
  };

  // 兜底监听全局 Esc：即使焦点不在画布元素上，也能一键退出游戏鼠标锁定并恢复智能鼠标。
  useEffect(() => {
    if (!isGameMouse) return;
    const onWindowKeyDown = (e: KeyboardEvent) => {
      if (e.code === 'Escape') {
        e.preventDefault();
        void handleMouseModeChange('smart');
      }
    };
    window.addEventListener('keydown', onWindowKeyDown);
    return () => window.removeEventListener('keydown', onWindowKeyDown);
  }, [handleMouseModeChange, isGameMouse]);

  /** 计算小窗尺寸（1:1 模式按视频宽高比安全裁剪）。 */
  const computeMiniWindowDimensions = useCallback((oneToOne: boolean) => {
    const aspect = videoWidth > 0 && videoHeight > 0 ? videoWidth / videoHeight : 16 / 9;
    if (oneToOne) {
      const availW = typeof window !== 'undefined' && window.screen?.availWidth
        ? Math.floor(window.screen.availWidth * 0.72)
        : 960;
      const width = Math.max(360, Math.min(videoWidth || 960, Math.min(960, availW)));
      const height = Math.max(220, Math.min(720, Math.round(width / aspect)));
      return { width, height };
    }
    const width = 480;
    const height = Math.max(220, Math.min(420, Math.round(width / aspect)));
    return { width, height };
  }, [videoHeight, videoWidth]);

  /** 同步悬浮小窗状态到 Tauri 原生窗口或网页 CSS 浮层。 */
  const syncMiniWindow = useCallback(async (options: {
    alwaysOnTop: boolean;
    oneToOne: boolean;
    opacity: number;
  }) => {
    const { width, height } = computeMiniWindowDimensions(options.oneToOne);
    const result = await setMiniWindowMode({
      enabled: true,
      alwaysOnTop: options.alwaysOnTop,
      width,
      height,
      opacity: options.opacity,
    });
    setMiniWindowNative(result.supported);
    return result;
  }, [computeMiniWindowDimensions]);

  /** Samples absolute motion at up to 120 Hz and forwards every relative delta to the controller. */
  const handleMouseMove = (e: React.MouseEvent<HTMLDivElement>) => {
    if (!sessionController) return;
    if (isPointerLocked) {
      const sensitivity = controlPrefs.gameMouseSpeed;
      sessionController.sendMouseMoveRelative(e.movementX * sensitivity, e.movementY * sensitivity);
      return;
    }
    const now = performance.now();
    if (now - lastMoveSentAtRef.current < 1000 / 120) return;
    lastMoveSentAtRef.current = now;
    const point = computeCoords(e.clientX, e.clientY);
    sessionController.sendMouseMove(point.x, point.y);
  };

  /** Sends mouse buttons with absolute coordinates only outside pointer lock. */
  const handleMouseButton = (e: React.MouseEvent<HTMLDivElement>, pressed: boolean) => {
    const button = MOUSE_BUTTONS[e.button];
    if (!sessionController || !button) return;
    e.preventDefault();
    if (pressed) {
      focusRemoteInput();
      pressedMouseButtonsRef.current.add(button);
    } else if (!pressedMouseButtonsRef.current.delete(button)) {
      return;
    }
    flushPendingPointerMove();
    if (isPointerLocked) {
      sessionController.sendMouseButton(button, pressed);
      return;
    }
    const point = computeCoords(e.clientX, e.clientY);
    sessionController.sendMouseButton(button, pressed, point.x, point.y);
  };

  /** Sends the absolute lock states and keeps a snapshot for deduplication. */
  const syncLockKeys = () => {
    const latest = lockKeysRef.current;
    if (!sessionController?.sendLockKeysSync(...latest)) return false;
    lastSyncedLockKeysRef.current = latest;
    return true;
  };

  const handleSyncLockKeys = () => {
    if (syncLockKeys()) setSessionNotice({ message: COPY.remote.syncLockKeysDone });
  };

  /** Releases remote input and returns the local stage to its default gesture state. */
  const handleResetInput = () => {
    releaseInputs();
    setRightClickMode(false);
    setDesktopVirtualCursorEnabled(false);
    exitPointerLock();
    setIsPointerLocked(false);
    setControlPrefs((current) => (current.mouseMode === 'game' ? { ...current, mouseMode: 'smart' } : current));
    updateTransform(INITIAL_TRANSFORM.zoom, INITIAL_TRANSFORM.pan);
  };

  const resetImeComposition = () => {
    imeCompositionRef.current = { composing: false, committedText: '' };
    if (imeInputRef.current) imeInputRef.current.value = '';
  };

  /** Clears the hidden input after forwarding text and restores stage focus when disabled. */
  const toggleIme = () => {
    resetImeComposition();
    if (imeActive) stageRef.current?.focus({ preventScroll: true });
    setImeActive(!imeActive);
  };

  const sendImeText = (input: HTMLInputElement, text: string) => {
    if (imeActive && text) sessionController?.sendTextInput(text);
    input.value = '';
  };

  /** Commits the composition once and remembers it for a browser's trailing input event. */
  const handleImeCompositionEnd = (e: React.CompositionEvent<HTMLInputElement>) => {
    imeCompositionRef.current.composing = false;
    const text = e.data;
    imeCompositionRef.current.committedText = text;
    sendImeText(e.currentTarget, text);
  };

  /** Forwards regular input and ignores the final input event when it repeats an IME commit. */
  const handleImeInput = (e: React.FormEvent<HTMLInputElement>) => {
    const event = e.nativeEvent as InputEvent;
    const composition = imeCompositionRef.current;
    if (composition.composing || event.isComposing) return;
    const input = e.currentTarget;
    const text = input.value;
    const isTrailingCommit = composition.committedText !== ''
      && (event.inputType === 'insertCompositionText' || event.inputType === 'insertFromComposition'
        || (event.inputType !== 'insertFromPaste' && text === composition.committedText));
    composition.committedText = '';
    if (isTrailingCommit) input.value = '';
    else sendImeText(input, text);
  };

  /** Intercepts pointer-lock Esc and local shortcuts before forwarding physical keys to the host. */
  const handleKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (!sessionController || e.target !== e.currentTarget || e.nativeEvent.isComposing
      || imeCompositionRef.current.composing) return;
    e.preventDefault();
    const lockKeyPressed = LOCK_KEYS.some((key) => key === e.code);
    const latest: LockKeyStates = [
      e.getModifierState('CapsLock'), e.getModifierState('NumLock'), e.getModifierState('ScrollLock'),
    ];
    lockKeysRef.current = latest;
    if (!lockKeysSyncedForFocusRef.current || lockKeyPressed) {
      const last = lastSyncedLockKeysRef.current;
      lockKeysSyncedForFocusRef.current = Boolean(last && latest.every((value, index) => value === last[index]))
        || syncLockKeys();
      // A forwarded lock-key press would toggle the state we just synchronized.
      if (lockKeyPressed && lockKeysSyncedForFocusRef.current) return;
    }
    if (isGameMouse && e.code === 'Escape') {
      suppressedKeysRef.current.add(e.code);
      void handleMouseModeChange('smart');
      return;
    }
    const localAction = matchLocalShortcut(controlPrefs.localShortcuts, e);
    if (localAction) {
      suppressedKeysRef.current.add(e.code);
      if (!e.repeat || localAction === 'zoom_in' || localAction === 'zoom_out') {
        switch (localAction) {
          case 'toggle_fullscreen':
            void toggleFullscreen();
            break;
          case 'toggle_hud':
            setHudCollapsed((current) => !current);
            break;
          case 'toggle_game_mouse':
            void handleMouseModeChange(isGameMouse ? 'smart' : 'game');
            break;
          case 'prev_monitor':
            cycleMonitor(-1);
            break;
          case 'next_monitor':
            cycleMonitor(1);
            break;
          case 'zoom_reset':
            updateTransform(1, { x: 0, y: 0 });
            break;
          case 'zoom_in':
            stepZoom(0.25);
            break;
          case 'zoom_out':
            stepZoom(-0.25);
            break;
          case 'toggle_mini_window':
            void toggleMiniWindow();
            break;
          case 'send_sas':
            handleSendSas();
            break;
        }
      }
      return;
    }
    if (!suppressedKeysRef.current.has(e.code)) {
      const mappedCode = remapKeyCodeForOs(e.code, inputPrefs.osKeyMapMode ?? 'off');
      pressedKeysRef.current.add(mappedCode);
      sessionController.sendKeyEvent(mappedCode, true);
    }
  };

  /** Releases a physical key unless a local shortcut or a sticky modifier still owns it. */
  const handleKeyUp = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (!sessionController || e.target !== e.currentTarget) return;
    e.preventDefault();
    const mappedCode = remapKeyCodeForOs(e.code, inputPrefs.osKeyMapMode ?? 'off');
    if (pressedKeysRef.current.delete(mappedCode) && !stickyModifiersRef.current.has(mappedCode)) {
      sessionController.sendKeyEvent(mappedCode, false);
    } else if (mappedCode !== e.code && pressedKeysRef.current.delete(e.code) && !stickyModifiersRef.current.has(e.code)) {
      sessionController.sendKeyEvent(e.code, false);
    }
    suppressedKeysRef.current.delete(e.code);
  };

  /** Applies a sticky modifier until toggled again or input is released. */
  const toggleStickyModifier = (code: string) => {
    if (!sessionController) return;
    const next = new Set(stickyModifiersRef.current);
    const pressed = !next.delete(code);
    if (pressed) next.add(code);
    if (pressed || !pressedKeysRef.current.has(code)) sessionController.sendKeyEvent(code, pressed);
    stickyModifiersRef.current = next;
    setStickyModifiers(next);
  };

  /** Skips already-held modifiers so a shortcut does not release a sticky modifier remotely. */
  const sendShortcut = (codes: string[]) => {
    const unheldCodes = codes.filter((code) => !stickyModifiersRef.current.has(code) && !pressedKeysRef.current.has(code));
    sessionController?.sendShortcut(unheldCodes);
  };

  /** Emits a paired button press and release at a normalized touch or cursor position. */
  const sendClick = (button: MouseButtonKind, point: Point) => {
    flushPendingPointerMove();
    sessionController?.sendMouseButton(button, true, point.x, point.y);
    sessionController?.sendMouseButton(button, false, point.x, point.y);
  };

  /** 切换移动端触控模式（沉浸鼠标 / 相对触控）。 */
  const handleMobileTouchModeChange = useCallback((nextMode: TouchMode) => {
    setModeConflictNotice(null);
    setTouchMode(nextMode);
    setMobilePrefs((current) => ({ ...current, touchMode: nextMode }));
  }, [setTouchMode]);

  /** 切换按键映射浮层开关，并在处于无线副屏模式时弹出显式互斥提示与一键切换方案。 */
  const handleToggleKeyMapping = useCallback((nextEnabled: boolean) => {
    if (nextEnabled && secondScreenActive) {
      triggerMobileHaptic('heavy', mobilePrefs.hapticFeedback);
      setModeConflictNotice({
        message: COPY.remote.secondScreenModeConflictKeyMap,
        resolutionLabel: COPY.remote.secondScreenExitAndEnableKeyMap,
        onResolve: () => {
          setModeConflictNotice(null);
          setSecondScreenActive(false);
          secondScreenAwaitingVirtualRef.current = false;
          const createdIdx = secondScreenCreatedMonitorRef.current;
          secondScreenCreatedMonitorRef.current = null;
          if (createdIdx !== null) {
            sessionController?.sendVirtualDisplayCommand({ op: 'remove_virtual_display', monitor_index: createdIdx });
          }
          if (isMobileRemote) void setRemoteScreenOrientation('landscape');
          setMobilePrefs((current) => ({ ...current, keyMappingEnabled: true }));
        },
      });
      return;
    }
    setModeConflictNotice(null);
    if (!nextEnabled) setKeyMappingEditMode(false);
    setMobilePrefs((current) => ({ ...current, keyMappingEnabled: nextEnabled }));
  }, [isMobileRemote, mobilePrefs.hapticFeedback, secondScreenActive, sessionController]);

  /** 打开按键映射可视化拖拽编辑器。 */
  const handleOpenKeyMappingEditor = useCallback(() => {
    if (secondScreenActive) {
      handleToggleKeyMapping(true);
      return;
    }
    setModeConflictNotice(null);
    setFloatingPcKeyboardOpen(false);
    setMobilePrefs((current) => ({ ...current, keyMappingEnabled: true }));
    setKeyMappingEditMode(true);
  }, [handleToggleKeyMapping, secondScreenActive]);

  /** 触发命名快捷键或可中断多步宏（移动端与桌面端共用）。 */
  const handleTriggerNamedShortcut = useCallback((item: NamedRemoteShortcut) => {
    if (!sessionController) return;
    if (item.kind === 'shortcut') {
      if (item.codes?.length) {
        triggerMobileHaptic('tick', mobilePrefs.hapticFeedback);
        sendShortcut(item.codes);
      }
      return;
    }
    stopRunningMacro();
    const abortController = new AbortController();
    macroAbortRef.current = abortController;
    setRunningMacroName(item.name);
    triggerMobileHaptic('click', mobilePrefs.hapticFeedback);
    void executeNamedShortcut(
      item,
      {
        sendKeyEvent: (code, pressed) => sessionController.sendKeyEvent(code, pressed),
        sendShortcut: (codes) => sendShortcut(codes),
        sendTextInput: (text) => {
          sessionController.sendTextInput(text);
        },
        releaseAllKeys: () => sessionController.releaseAllKeys(),
      },
      abortController.signal,
    ).finally(() => {
      if (macroAbortRef.current === abortController) {
        macroAbortRef.current = null;
        setRunningMacroName(null);
      }
    });
  }, [mobilePrefs.hapticFeedback, sessionController, stopRunningMacro]);

  const handleRunMacroById = useCallback((macroId: string) => {
    const target = namedShortcuts.find((item) => item.id === macroId);
    if (target) handleTriggerNamedShortcut(target);
  }, [handleTriggerNamedShortcut, namedShortcuts]);

  const handleUpsertNamedShortcut = useCallback((draft: NamedRemoteShortcut) => {
    const result = upsertNamedShortcut(namedShortcuts, draft);
    if (!result.ok) return result;
    setNamedShortcuts(result.items);
    return { ok: true as const };
  }, [namedShortcuts]);

  const handleDeleteNamedShortcut = useCallback((id: string) => {
    setNamedShortcuts((current) => deleteNamedShortcut(current, id));
  }, []);

  const handleRestoreNamedShortcuts = useCallback(() => {
    setNamedShortcuts(restoreDefaultNamedShortcuts());
  }, []);

  /** Begins a touch sequence or upgrades it to a two-finger gesture (scoped to stage touches). */
  const handleTouchStart = (e: React.TouchEvent<HTMLDivElement>) => {
    const touches = e.targetTouches.length > 0 ? e.targetTouches : e.touches;
    if (!sessionController || touches.length === 0) return;
    inertialScrollRef.current?.cancel();

    const now = performance.now();
    const previous = touchTrackRef.current;
    window.clearTimeout(previous?.longPressTimer);
    const { point, distance } = measureTouches(touches);
    const track: TouchTrack = {
      start: point,
      last: point,
      lastAtMs: now,
      moved: previous?.moved ?? false,
      fingerCount: touches.length,
      twoFingerScrolled: false,
      pinch: touches.length >= 2 ? { initialDistance: distance, distance, active: false } : undefined,
    };
    touchTrackRef.current = track;

    if (track.fingerCount === 1) {
      if (!dragLockedRef.current && shouldStartTapDrag(tapDragMemoryRef.current, point, now)) {
        tapDragMemoryRef.current = null;
        tapDragActiveRef.current = true;
        track.moved = true;
        flushPendingPointerMove();
        const pos = virtualCursorRef.current;
        sessionController.sendMouseButton('left', true, pos.x, pos.y);
        triggerMobileHaptic('tick', mobilePrefs.hapticFeedback);
        return;
      }
      if (!dragLockedRef.current) {
        const longPressDelay = touchMode === 'immersive' ? 380 : 450;
        track.longPressTimer = window.setTimeout(() => {
          if (touchTrackRef.current !== track || track.moved || dragLockedRef.current || tapDragActiveRef.current) return;
          sendClick('right', virtualCursorRef.current);
          triggerMobileHaptic('heavy', mobilePrefs.hapticFeedback);
          track.moved = true;
        }, longPressDelay);
      }
    }
  };

  /** Anchors pinch zoom to the previous midpoint and uses parallel motion for pan or inertial wheel. */
  const moveTwoFingers = (track: TouchTrack, point: Point, distance: number, now: number) => {
    const stage = stageRef.current;
    const pinch = track.pinch;
    if (!stage || !pinch) return;
    const current = transformRef.current;
    const dx = point.x - track.last.x;
    const dy = point.y - track.last.y;
    const pinchStarted = !pinch.active && Math.abs(distance - pinch.initialDistance) > 10;
    if (pinch.active || pinchStarted) {
      const reference = pinchStarted ? pinch.initialDistance : pinch.distance;
      const nextZoom = Math.max(1, Math.min(4, current.zoom * distance / Math.max(1, reference)));
      const ratio = nextZoom / current.zoom;
      const rect = measureStage(stage);
      const anchorX = track.last.x - rect.left - rect.width / 2;
      const anchorY = track.last.y - rect.top - rect.height / 2;
      updateTransform(nextZoom, {
        x: dx + anchorX - (anchorX - current.pan.x) * ratio,
        y: dy + anchorY - (anchorY - current.pan.y) * ratio,
      });
      pinch.active = true;
      track.twoFingerScrolled = false;
      track.moved = true;
    } else if (track.moved || Math.hypot(point.x - track.start.x, point.y - track.start.y) > 8) {
      track.moved = true;
      if (current.zoom > 1.05) {
        track.twoFingerScrolled = false;
        updateTransform(current.zoom, { x: current.pan.x + dx, y: current.pan.y + dy });
      } else {
        const rawDeltaX = -dx * 2.5;
        const rawDeltaY = -dy * 2.5;
        track.twoFingerScrolled = true;
        inertialScrollRef.current?.feed(rawDeltaX, rawDeltaY, now);
        const { deltaX, deltaY } = applyWheelPreferences(rawDeltaX, rawDeltaY, 0, inputPrefs);
        sessionController?.sendMouseWheel(deltaX, deltaY);
      }
    }
    pinch.distance = distance;
  };

  /** Forwards one-finger motion (with optional adaptive precision curve) without React re-renders or layout reflow. */
  const handleTouchMove = (e: React.TouchEvent<HTMLDivElement>) => {
    const touches = e.targetTouches.length > 0 ? e.targetTouches : e.touches;
    if (!sessionController || !touches.length) return;

    const track = touchTrackRef.current;
    if (!track || touches.length !== track.fingerCount) return;
    const now = performance.now();
    const dtMs = Math.max(4, now - track.lastAtMs);
    const { point, distance } = measureTouches(touches);
    if (track.pinch) {
      moveTwoFingers(track, point, distance, now);
    } else {
      if (Math.hypot(point.x - track.start.x, point.y - track.start.y) > 4) {
        track.moved = true;
        window.clearTimeout(track.longPressTimer);
      }
      const rawDx = point.x - track.last.x;
      const rawDy = point.y - track.last.y;
      const adjusted = computeAdaptivePointerDelta(rawDx, rawDy, dtMs, mobilePrefs.adaptivePointerCurve);
      const currentTransform = transformRef.current;
      const next = computeTrackpadCursorStep(
        virtualCursorRef.current,
        adjusted.dx,
        adjusted.dy,
        videoBoxRef.current,
        currentTransform.zoom,
        inputPrefs.pointerSensitivity,
      );
      virtualCursorRef.current = next;
      const stage = stageSizeRef.current;
      if (cursorElRef.current && stage.width > 0 && stage.height > 0) {
        cursorElRef.current.style.transform = computeCursorTransformStyle(
          next,
          stage,
          videoBoxRef.current,
          currentTransform.pan,
          currentTransform.zoom,
          remoteCursorShapeRef.current,
          isMobileRemote,
        );
      }
      schedulePointerMove(next);
    }
    track.last = point;
    track.lastAtMs = now;
  };

  /** Completes a tap, tap-drag, or inertial scroll cleanly. */
  const finishTouch = (remainingFingers: number, cancelled: boolean) => {
    const track = touchTrackRef.current;
    if (!track) return;
    window.clearTimeout(track.longPressTimer);
    if (remainingFingers && !cancelled) return;
    touchTrackRef.current = null;
    if (cancelled) {
      cancelPendingPointerMove();
      inertialScrollRef.current?.cancel();
      if (tapDragActiveRef.current) {
        tapDragActiveRef.current = false;
        const pos = virtualCursorRef.current;
        sessionController?.sendMouseButton('left', false, pos.x, pos.y);
      }
      if (dragLockedRef.current) releaseInputs();
      return;
    }
    flushPendingPointerMove();
    if (tapDragActiveRef.current) {
      tapDragActiveRef.current = false;
      const pos = virtualCursorRef.current;
      sessionController?.sendMouseButton('left', false, pos.x, pos.y);
      return;
    }
    if (track.twoFingerScrolled) {
      inertialScrollRef.current?.release(mobilePrefs.inertialScroll);
      return;
    }
    if (track.moved || dragLockedRef.current) return;
    const point = virtualCursorRef.current;
    if (track.fingerCount >= 3) {
      sendClick('middle', point);
      triggerMobileHaptic('click', mobilePrefs.hapticFeedback);
      return;
    }
    const button: MouseButtonKind = track.fingerCount >= 2 || rightClickMode ? 'right' : 'left';
    sendClick(button, point);
    if (button === 'left') {
      tapDragMemoryRef.current = { lastTapAtMs: performance.now(), lastTapPoint: track.start };
      triggerMobileHaptic('tick', mobilePrefs.hapticFeedback);
    } else if (button === 'right') {
      triggerMobileHaptic('click', mobilePrefs.hapticFeedback);
    }
  };

  /** Keeps the workspace controls available when the browser lacks native fullscreen. */
  const toggleFullscreen = async () => {
    const workspace = workspaceRef.current;
    if (!workspace || fullscreenRequestRef.current) return;
    if (cssImmersive) {
      setCssImmersive(false);
      setSessionNotice((notice) => notice?.message === COPY.remote.fullscreenFallbackNotice ? null : notice);
      exitPointerLock();
      return;
    }
    if (document.fullscreenElement === workspace) {
      await document.exitFullscreen?.().catch(() => undefined);
      return;
    }
    fullscreenRequestRef.current = true;
    try {
      if (workspace.requestFullscreen) {
        await workspace.requestFullscreen();
        return;
      }
    } catch {
      // WebViews can expose requestFullscreen but reject entering it.
    } finally {
      fullscreenRequestRef.current = false;
    }
    if (workspaceRef.current === workspace) {
      setCssImmersive(true);
      setSessionNotice({ message: COPY.remote.fullscreenFallbackNotice, tone: 'warn' });
    }
  };

  /** Retries audio playback after user interaction. */
  const unlockAudio = () => {
    const video = videoRef.current;
    setAudioMuted(false);
    setAudioBlocked(false);
    if (video) {
      video.muted = false;
      video.volume = audioVolume;
      video.play().catch(() => undefined);
    }
  };

  /** Confirms when the control channel accepts a nonempty text/HTML/image clipboard draft. */
  const handlePushClipboard = () => {
    if (!sessionController || (!clipboardDraft && !clipboardHtml && !clipboardImageBase64)) return;
    if (
      sessionController.sendClipboardPayload({
        text: clipboardDraft,
        ...(clipboardHtml ? { html: clipboardHtml } : {}),
        ...(clipboardImageBase64 ? { image_png_base64: clipboardImageBase64 } : {}),
      })
    ) {
      setClipboardStatus(COPY.remote.clipboardSyncedToHost);
    }
  };

  /** Copies the draft (preserving HTML when present) to the local clipboard. */
  const handleCopyLocal = async () => {
    if (!clipboardDraft && !clipboardHtml) return;
    try {
      if (clipboardHtml && typeof ClipboardItem !== 'undefined' && navigator.clipboard?.write) {
        const items: Record<string, Blob> = {
          'text/html': new Blob([clipboardHtml], { type: 'text/html' }),
          'text/plain': new Blob([clipboardDraft || clipboardHtml], { type: 'text/plain' }),
        };
        await navigator.clipboard.write([new ClipboardItem(items)]);
      } else {
        await navigator.clipboard.writeText(clipboardDraft);
      }
      setClipboardStatus(COPY.remote.clipboardCopiedHint);
    } catch {
      try {
        await navigator.clipboard.writeText(clipboardDraft);
        setClipboardStatus(COPY.remote.clipboardCopiedHint);
      } catch {
        setClipboardStatus(COPY.remote.clipboardReadError);
      }
    }
  };

  /** Copies the synced PNG image preview to the local clipboard. */
  const handleCopyImageLocal = async () => {
    if (!clipboardImageBase64) return;
    try {
      if (typeof ClipboardItem !== 'undefined' && navigator.clipboard?.write) {
        const blob = base64ToPngBlob(clipboardImageBase64);
        await navigator.clipboard.write([new ClipboardItem({ 'image/png': blob })]);
        setClipboardStatus(COPY.remote.clipboardCopiedHint);
      } else {
        setClipboardStatus(COPY.remote.clipboardReadError);
      }
    } catch {
      setClipboardStatus(COPY.remote.clipboardReadError);
    }
  };

  /** Converts a picked image file to PNG base64 and pushes it to the remote host clipboard. */
  const handlePickClipboardImage = async (file: File) => {
    if (!sessionController) return;
    const encoded = await blobToPngBase64(file);
    if (encoded === 'too_large') {
      setClipboardStatus(COPY.remote.clipboardImageTooLarge);
      return;
    }
    if (!encoded) {
      setClipboardStatus(COPY.remote.clipboardReadError);
      return;
    }
    setClipboardImageBase64(encoded);
    if (sessionController.sendClipboardPayload({ text: clipboardDraft, image_png_base64: encoded })) {
      setClipboardStatus(COPY.remote.clipboardSyncedToHost);
    }
  };

  /** Captures pasted HTML or screenshot images inside the clipboard textarea and syncs them immediately. */
  const handlePasteRichClipboard = async (event: React.ClipboardEvent<HTMLTextAreaElement>) => {
    const dt = event.clipboardData;
    if (!dt) return;
    const html = dt.getData('text/html');
    if (html) {
      setClipboardHtml(html);
    }
    const imageItem = Array.from(dt.items ?? []).find((item) => item.type.startsWith('image/'));
    const imageFile = imageItem?.getAsFile();
    if (imageFile) {
      event.preventDefault();
      await handlePickClipboardImage(imageFile);
    }
  };

  /** Reads rich content (image/HTML/text) from the local clipboard before pushing it to the host. */
  const handleReadLocalAndPush = async () => {
    if (!sessionController) return;
    try {
      if (typeof navigator.clipboard?.read === 'function') {
        const items = await navigator.clipboard.read();
        let text = '';
        let html: string | undefined;
        let imagePngBase64: string | undefined;
        for (const item of items) {
          if (!imagePngBase64 && item.types.some((t) => t.startsWith('image/'))) {
            const imgType = item.types.find((t) => t === 'image/png') ?? item.types.find((t) => t.startsWith('image/'));
            if (imgType) {
              const encoded = await blobToPngBase64(await item.getType(imgType));
              if (encoded === 'too_large') {
                setClipboardStatus(COPY.remote.clipboardImageTooLarge);
                return;
              }
              if (encoded) imagePngBase64 = encoded;
            }
          }
          if (!html && item.types.includes('text/html')) {
            html = await (await item.getType('text/html')).text();
          }
          if (!text && item.types.includes('text/plain')) {
            text = await (await item.getType('text/plain')).text();
          }
        }
        if (text || html || imagePngBase64) {
          setClipboardDraft(text);
          setClipboardHtml(html ?? null);
          setClipboardImageBase64(imagePngBase64 ?? null);
          sessionController.sendClipboardPayload({
            text,
            ...(html ? { html } : {}),
            ...(imagePngBase64 ? { image_png_base64: imagePngBase64 } : {}),
          });
          setClipboardStatus(COPY.remote.clipboardSyncedToHost);
          return;
        }
      }
      const text = await navigator.clipboard.readText();
      setClipboardDraft(text);
      setClipboardHtml(null);
      sessionController.sendClipboard(text);
      setClipboardStatus(COPY.remote.clipboardSyncedToHost);
    } catch {
      setClipboardStatus(COPY.remote.clipboardReadError);
    }
  };

  /** Sends the draft as Unicode through the reliable control channel. */
  const handleDirectText = (e: React.FormEvent) => {
    e.preventDefault();
    if (sessionController?.sendTextInput(mobileTextDraft)) setMobileTextDraft('');
  };

  /** Uses the ordered control channel to update the clipboard before pasting. */
  const handleMobilePasteText = () => {
    if (!mobileTextDraft || !sessionController?.sendClipboard(mobileTextDraft)) return;
    sendShortcut(['ControlLeft', 'KeyV']);
    setMobileTextDraft('');
  };

  /** Sends the selected values and carries forward the last accepted stream configuration. */
  const applyStreamConfig = useCallback((config: StreamConfig) => {
    const next = { ...config, audio_enabled: !audioMuted, embed_cursor: desiredEmbedCursor };
    if (!sessionController?.updateStreamConfig(next)) return false;
    streamConfigRef.current = next;
    return true;
  }, [audioMuted, desiredEmbedCursor, sessionController]);

  // The initial channel config omits embed_cursor. Retry on stats ticks until the channel accepts it.
  useEffect(() => {
    if (sessionState === 'connected' && sessionController && streamConfigRef.current.embed_cursor !== desiredEmbedCursor) {
      applyStreamConfig(streamConfigRef.current);
    }
  }, [applyStreamConfig, desiredEmbedCursor, sessionController, sessionState, stats]);

  /** Samples delivered canvas FPS and evaluates each stats tick against the actual transport. */
  useEffect(() => {
    if (sessionState !== 'connected' || !sessionController) return;
    const renderedFps = transportMode === 'webcodecs_dc'
      ? webCodecsRendererRef.current?.getRenderedFps() ?? 0 : 0;
    setWebCodecsFps(renderedFps);
    const applyTarget = (target: AdaptiveQualityTarget) => applyStreamConfig({
      ...streamConfigRef.current,
      fps: target.fps, bitrate_kbps: target.bitrateKbps, max_width: target.maxWidth, monitor_index: monitorIndex,
    });
    const current = adaptiveStateRef.current;
    if (!inputPrefs.adaptiveQuality) {
      adaptiveSampleRef.current = stats;
      if (current.level === 0 || applyTarget(userTargetRef.current)) resetAdaptiveQuality();
      return;
    }
    if (!stats || adaptiveSampleRef.current === stats) return;
    adaptiveSampleRef.current = stats;
    const sample = transportMode === 'webcodecs_dc' ? { ...stats, videoFps: renderedFps } : stats;
    const advStep = evaluateAdvancedProfileStepDown(chroma, colorDepth, sample, userTargetRef.current.fps);
    if (advStep.shouldStepDown && advStep.notice) {
      degradedProfileBackupRef.current = { codec, chroma, colorDepth, transportMode };
      const nextTransport: MediaTransportMode = codec === 'h264' ? 'webrtc_rtp' : 'webcodecs_dc';
      setChroma(advStep.nextChroma);
      setColorDepth(advStep.nextColorDepth);
      setAdvancedDegradedNotice(advStep.notice);
      setDegradationDismissed(false);
      applyStreamConfig({
        ...streamConfigRef.current,
        codec,
        chroma: advStep.nextChroma,
        color_depth: advStep.nextColorDepth,
        transport_mode: nextTransport,
      });
      return;
    }
    const decision = evaluateAdaptiveQuality(current, sample, userTargetRef.current, Date.now());
    if (decision.changed && !applyTarget(decision.target)) return;
    adaptiveStateRef.current = decision.nextState;
    if (decision.changed) {
      setAdaptiveDegraded(decision.isDegraded);
      setDegradedTarget(decision.isDegraded ? decision.target : null);
      if (decision.direction === 'up' && !decision.isDegraded) {
        setSessionNotice({ message: COPY.remote.adaptiveQualityRecovered });
      } else if (decision.direction === 'down') {
        setDegradationDismissed(false);
        setSessionNotice((current) => current?.message === COPY.remote.adaptiveQualityRecovered ? null : current);
      }
    }
  }, [applyStreamConfig, inputPrefs.adaptiveQuality, monitorIndex, resetAdaptiveQuality,
    sessionController, sessionState, stats, transportMode]);

  /** Keeps manual quality selections as the baseline for later adaptive changes. */
  const applyManualQuality = (target: AdaptiveQualityTarget, monitor: number, profile?:
    Pick<StreamConfig, 'quality_tier' | 'codec' | 'chroma' | 'color_depth' | 'transport_mode'>) => {
    userTargetRef.current = target;
    adaptiveSampleRef.current = stats;
    resetAdaptiveQuality();
    setSessionNotice((current) => current?.message === COPY.remote.adaptiveQualityRecovered ? null : current);
    return applyStreamConfig({
      ...streamConfigRef.current,
      quality_tier: profile?.quality_tier ?? qualityTier,
      ...profile,
      fps: target.fps, bitrate_kbps: target.bitrateKbps, max_width: target.maxWidth, monitor_index: monitor,
    });
  };

  /** Applies the drawer form, including edits made since the last quick selection. */
  const handleApplyQuality = (e: React.FormEvent) => {
    e.preventDefault();
    saveRememberedMonitorIndex(host?.host_id, monitorIndex);
    const desiredTransport: MediaTransportMode = codec !== 'h264' || chroma === 'yuv444' || colorDepth === 'bit10_hdr10'
      ? 'webcodecs_dc' : 'webrtc_rtp';
    const appliedBitrate = manualBitrateEnabled ? bitrateKbps : effectiveBitrateFor(qualityTier, fps);
    const target = { fps, bitrateKbps: appliedBitrate, maxWidth };
    onPersistStreamConfig?.({
      qualityTier,
      fps,
      maxWidth,
      bitrateKbps: appliedBitrate,
      customBitrateKbps: manualBitrateEnabled ? appliedBitrate : null,
      allowHighFps: allowHighFpsState,
    });
    if (desiredTransport === 'webcodecs_dc' && clientMediaCaps
      && !isProfileSupportedByClient(clientMediaCaps, codec, chroma, colorDepth)) {
      setWebCodecsFailed(true);
      setDegradationDismissed(false);
      showWebCodecsFallback();
      applyManualQuality(target, monitorIndex, { quality_tier: qualityTier, ...WEBRTC_PROFILE });
      return;
    }
    if (applyManualQuality(target, monitorIndex, {
      quality_tier: qualityTier, codec, chroma, color_depth: colorDepth, transport_mode: desiredTransport,
    }) && desiredTransport === 'webcodecs_dc') {
      webCodecsFailedRef.current = false;
      setWebCodecsFailed(false);
      setFeatureNotice((notice) => notice?.message === COPY.remote.webCodecsFallbackNotice ? null : notice);
    }
  };

  /** 切换画质档位：只更新分辨率上限与自动码率，绝不改动当前帧率。 */
  const selectQualityTier = (nextTier: QualityTier) => {
    const next = applyQualityTierSelection(
      {
        qualityTier,
        fps,
        maxWidth,
        bitrateKbps,
        customBitrateKbps: manualBitrateEnabled ? bitrateKbps : null,
        allowHighFps: allowHighFpsState,
      },
      nextTier,
    );
    setQualityTier(next.qualityTier);
    setMaxWidth(next.maxWidth);
    setBitrateKbps(next.bitrateKbps);
    applyManualQuality(
      { fps: next.fps, bitrateKbps: next.bitrateKbps, maxWidth: next.maxWidth },
      streamConfigRef.current.monitor_index ?? reportedMonitor,
      { quality_tier: next.qualityTier },
    );
    onPersistStreamConfig?.(next);
  };

  /** 拖动独立帧率滑块：只更新帧率与自动码率，绝不改动画质档位与分辨率上限。 */
  const handleFpsChange = (nextFps: number) => {
    const next = applyFpsSelection(
      {
        qualityTier,
        fps,
        maxWidth,
        bitrateKbps,
        customBitrateKbps: manualBitrateEnabled ? bitrateKbps : null,
        allowHighFps: allowHighFpsState,
      },
      nextFps,
    );
    setFps(next.fps);
    setBitrateKbps(next.bitrateKbps);
    applyManualQuality(
      { fps: next.fps, bitrateKbps: next.bitrateKbps, maxWidth: next.maxWidth },
      streamConfigRef.current.monitor_index ?? reportedMonitor,
      { quality_tier: next.qualityTier },
    );
    onPersistStreamConfig?.(next);
  };

  /** 切换手动码率覆盖；关闭时立即恢复自动公式并下发。 */
  const handleToggleManualBitrate = (enabled: boolean) => {
    setManualBitrateEnabled(enabled);
    const next = applyManualBitrateOverride(
      {
        qualityTier,
        fps,
        maxWidth,
        bitrateKbps,
        customBitrateKbps: enabled ? bitrateKbps : null,
        allowHighFps: allowHighFpsState,
      },
      enabled ? bitrateKbps : null,
    );
    setBitrateKbps(next.bitrateKbps);
    applyManualQuality(
      { fps: next.fps, bitrateKbps: next.bitrateKbps, maxWidth: next.maxWidth },
      streamConfigRef.current.monitor_index ?? reportedMonitor,
      { quality_tier: next.qualityTier },
    );
    onPersistStreamConfig?.(next);
  };

  const handleRestoreAutoBitrate = () => handleToggleManualBitrate(false);

  /** 切换 120fps 解锁开关；关闭且当前帧率超过 60fps 时自动回落至 60fps。 */
  const handleToggleAllowHighFps = (enabled: boolean) => {
    setAllowHighFpsState(enabled);
    const nextFps = !enabled && fps > QUALITY_FPS_SPEC.max ? QUALITY_FPS_SPEC.max : fps;
    const nextBitrate = effectiveBitrateFor(qualityTier, nextFps, manualBitrateEnabled ? bitrateKbps : null);
    setFps(nextFps);
    setBitrateKbps(nextBitrate);
    if (nextFps !== fps) {
      applyManualQuality(
        { fps: nextFps, bitrateKbps: nextBitrate, maxWidth },
        streamConfigRef.current.monitor_index ?? reportedMonitor,
        { quality_tier: qualityTier },
      );
    }
    onPersistStreamConfig?.({
      qualityTier,
      fps: nextFps,
      maxWidth,
      bitrateKbps: nextBitrate,
      customBitrateKbps: manualBitrateEnabled ? nextBitrate : null,
      allowHighFps: enabled,
    });
  };

  /** 兼容旧回调签名：点击档位仅切换档位而不修改帧率。 */
  const selectPreset = (preset: QualityPreset) => {
    selectQualityTier(preset.id);
  };

  /** Switches the monitor without implicitly submitting unrelated quality edits. */
  const selectMonitor = (index: number) => {
    setMonitorDraft(index);
    saveRememberedMonitorIndex(host?.host_id, index);
    applyStreamConfig({ ...streamConfigRef.current, monitor_index: index });
  };

  const handleSelectAudioDevice = (deviceId: string) => {
    applyStreamConfig({ ...streamConfigRef.current, audio_device_id: deviceId });
  };

  const handleAudioProcessingModeChange = (mode: AudioProcessingMode) => {
    setAudioPrefs((current) => ({ ...current, processingMode: mode }));
    applyStreamConfig({ ...streamConfigRef.current, audio_processing_mode: mode });
  };

  const handleHostAudioMuteChange = (muted: boolean) => {
    setAudioPrefs((current) => ({ ...current, muteHostAudio: muted }));
    applyStreamConfig({ ...streamConfigRef.current, mute_host_audio: muted });
  };

  // Switch automatically to a newly created virtual display when entering Second Screen Mode.
  useEffect(() => {
    if (!secondScreenActive || !secondScreenAwaitingVirtualRef.current || !host?.monitors?.length) return;
    const created = findNewlyCreatedVirtualMonitor(secondScreenMonitorsBeforeRef.current, host.monitors);
    if (!created) return;
    secondScreenAwaitingVirtualRef.current = false;
    secondScreenCreatedMonitorRef.current = created.index;
    selectMonitor(created.index);
  }, [host?.monitors, secondScreenActive]);

  /** 切换平板/设备副屏扩展模式：有虚拟屏时自动创建并切至匹配方向的副屏，退出时清理还原。 */
  const handleToggleSecondScreen = () => {
    if (!sessionController || sessionState !== 'connected') return;
    if (secondScreenActive) {
      setSecondScreenActive(false);
      secondScreenAwaitingVirtualRef.current = false;
      const createdIdx = secondScreenCreatedMonitorRef.current;
      secondScreenCreatedMonitorRef.current = null;
      const prevIdx = secondScreenPrevMonitorRef.current;
      secondScreenPrevMonitorRef.current = null;
      if (createdIdx !== null) {
        sendDisplayCommand({ op: 'remove_virtual_display', monitor_index: createdIdx });
      }
      if (prevIdx !== null) {
        selectMonitor(prevIdx);
      }
      if (isMobileRemote) {
        void setRemoteScreenOrientation('landscape');
      } else {
        void setRemoteScreenOrientation('unspecified');
      }
      return;
    }

    const screenW = typeof window !== 'undefined' ? (window.screen?.width || window.innerWidth || 1280) : 1280;
    const screenH = typeof window !== 'undefined' ? (window.screen?.height || window.innerHeight || 800) : 800;
    const dpr = typeof window !== 'undefined' ? (window.devicePixelRatio || 1) : 1;
    const plan = computeSecondScreenDisplayPlan({
      screenWidth: screenW,
      screenHeight: screenH,
      dpr,
      orientation: secondScreenOrientation,
      preferredRefreshHz: fps,
      virtualDisplayAvailable: Boolean(hostFeatureState?.virtual_display_driver),
      monitors: host?.monitors ?? [],
      currentMonitorIndex: monitorIndex,
    });
    secondScreenPrevMonitorRef.current = monitorIndex;
    secondScreenMonitorsBeforeRef.current = host?.monitors ?? [];
    setViewScaleMode('fit');
    setDrawerTab('none');
    if (mobilePrefs.keyMappingEnabled) {
      setKeyMappingEditMode(false);
      setMobilePrefs((current) => ({ ...current, keyMappingEnabled: false }));
      setSessionNotice({ message: COPY.remote.secondScreenPausedKeyMapNotice, tone: 'warn' });
    }
    setSecondScreenActive(true);
    void setRemoteScreenOrientation(plan.orientation);
    if (plan.useVirtualDisplay) {
      secondScreenAwaitingVirtualRef.current = true;
      sendDisplayCommand({
        op: 'create_virtual_display',
        width: plan.width,
        height: plan.height,
        refresh_hz: plan.refreshHz,
      });
    } else if (plan.targetMonitorIndex !== undefined && plan.targetMonitorIndex !== monitorIndex) {
      selectMonitor(plan.targetMonitorIndex);
    }
  };

  /** 在多显示器间按顺序循环切换上一屏/下一屏。 */
  const cycleMonitor = (delta: -1 | 1) => {
    const monitors = host?.monitors ?? [];
    if (monitors.length <= 1) return;
    const currentPos = Math.max(0, monitors.findIndex((m) => m.index === monitorIndex));
    const nextPos = (currentPos + delta + monitors.length) % monitors.length;
    selectMonitor(monitors[nextPos].index);
  };

  /** 一键撤销自动降级并恢复用户目标画质（含先前开启的真彩/HDR 配置）。 */
  const handleUndoDegradation = () => {
    const target = userTargetRef.current;
    const restoredProfile = degradedProfileBackupRef.current;
    degradedProfileBackupRef.current = null;
    setFps(target.fps);
    setBitrateKbps(target.bitrateKbps);
    setMaxWidth(target.maxWidth);
    setDegradedTarget(null);
    setAdvancedDegradedNotice(null);
    setDegradationDismissed(false);
    if (webCodecsFailed) {
      webCodecsFailedRef.current = false;
      setWebCodecsFailed(false);
    }
    if (restoredProfile) {
      setCodec(restoredProfile.codec);
      setChroma(restoredProfile.chroma);
      setColorDepth(restoredProfile.colorDepth);
      applyManualQuality(target, monitorIndex, {
        codec: restoredProfile.codec,
        chroma: restoredProfile.chroma,
        color_depth: restoredProfile.colorDepth,
        transport_mode: restoredProfile.transportMode,
      });
    } else {
      applyManualQuality(target, monitorIndex, WEBRTC_PROFILE);
    }
  };

  const activeHostMonitor = host?.monitors.find((m) => m.index === monitorIndex) ?? host?.monitors[0];
  const clampDisplay = resolveClampedStreamDisplay(
    { qualityTier, fps, maxWidth },
    {
      hostMaxFps: host?.capabilities?.max_fps,
      deviceMaxFps: clientMediaCaps?.recommendedMaxFps,
      sourceWidth: activeHostMonitor?.width ?? (videoSize.width > 0 ? videoSize.width : undefined),
    },
  );
  const virtualDisplayMismatch = evaluateVirtualDisplayMismatch({
    hostWidth: activeHostMonitor?.width ?? videoSize.width,
    hostHeight: activeHostMonitor?.height ?? videoSize.height,
    viewportWidth: stageSize.width || (typeof window !== 'undefined' ? window.innerWidth : 0),
    viewportHeight: stageSize.height || (typeof window !== 'undefined' ? window.innerHeight : 0),
    dpr: typeof window !== 'undefined' ? window.devicePixelRatio || 1 : 1,
    hasVirtualDisplayDriver: Boolean(hostFeatureState?.virtual_display_driver),
    preferredHz: fps,
  });
  const showVirtualDisplayMismatch =
    !miniWindowActive &&
    !isMobileRemote &&
    sessionState === 'connected' &&
    !secondScreenActive &&
    !mismatchDismissed &&
    virtualDisplayMismatch.suggest &&
    (hostFeatureState?.virtual_monitor_count ?? 0) < (hostFeatureState?.max_virtual_monitors ?? MAX_VIRTUAL_MONITORS);

  /** 批量发起端到端文件发送。 */
  const handleSendFiles = useCallback((files: FileList | File[]) => {
    if (!sessionController || sessionState !== 'connected') return;
    for (const file of Array.from(files)) {
      void sessionController.sendFile(file, controlPrefs.fileConflictPolicy);
    }
  }, [controlPrefs.fileConflictPolicy, sessionController, sessionState]);

  /** 切换桌面端悬浮小窗（Tauri 原生置顶/透明或纯网页浮层+可选 PiP）。 */
  const toggleMiniWindow = async () => {
    if (isMobileRemote) return;
    if (miniWindowActive) {
      await exitMiniWindow();
      return;
    }
    if (isFullscreen) {
      await toggleFullscreen();
    }
    if (isGameMouse) {
      await handleMouseModeChange('smart');
    }
    setDrawerTab('none');
    setMiniWindowActive(true);
    const result = await syncMiniWindow({
      alwaysOnTop: miniAlwaysOnTop,
      oneToOne: miniOneToOne,
      opacity: miniOpacity,
    });
    if (!result.supported) {
      setSessionNotice({ message: COPY.remote.miniWindowWebFallback, tone: 'warn' });
    }
  };

  const handleMiniPinToggle = () => {
    const nextPin = !miniAlwaysOnTop;
    setMiniAlwaysOnTop(nextPin);
    if (miniWindowActive) {
      void syncMiniWindow({ alwaysOnTop: nextPin, oneToOne: miniOneToOne, opacity: miniOpacity });
    }
  };

  const handleMiniOneToOneToggle = () => {
    const nextOneToOne = !miniOneToOne;
    setMiniOneToOne(nextOneToOne);
    setViewScaleMode(nextOneToOne ? 'native' : 'fit');
    if (miniWindowActive) {
      void syncMiniWindow({ alwaysOnTop: miniAlwaysOnTop, oneToOne: nextOneToOne, opacity: miniOpacity });
    }
  };

  const handleMiniOpacityChange = (nextOpacity: number) => {
    const clamped = Math.min(1, Math.max(0.35, nextOpacity));
    setMiniOpacity(clamped);
    if (miniWindowActive) {
      void syncMiniWindow({ alwaysOnTop: miniAlwaysOnTop, oneToOne: miniOneToOne, opacity: clamped });
    }
  };

  const handleRequestBrowserPiP = () => {
    const video = videoRef.current as (HTMLVideoElement & { requestPictureInPicture?: () => Promise<unknown> }) | null;
    if (video?.requestPictureInPicture) {
      void video.requestPictureInPicture().catch(() => undefined);
    }
  };

  /** Sends SAS through the control channel so the host can report its actual privileges. */
  const handleSendSas = () => {
    if (sessionState !== 'connected' || !sessionController?.sendSas()) {
      setFeatureNotice({ ok: false, message: COPY.remote.sendSasNeedService });
    }
  };

  const togglePrivacy = () => sessionController?.setPrivacyScreen(!privacyActive);

  const sendDisplayCommand = (command: VirtualDisplayCommand) => {
    sessionController?.sendVirtualDisplayCommand(command);
  };

  /** Matches the selected monitor to the active local viewing area and selected frame rate. */
  const matchClientResolution = () => {
    const stage = stageRef.current;
    if (!stage) return;
    const width = isFullscreen ? window.screen.availWidth : stage.clientWidth;
    const height = isFullscreen ? window.screen.availHeight : stage.clientHeight;
    const mode = computeMatchedDisplayMode(width, height, window.devicePixelRatio, fps);
    sendDisplayCommand({
      op: 'apply_mode', monitor_index: monitorIndex, width: mode.width, height: mode.height, refresh_hz: mode.refreshHz,
    });
  };

  /** Sends takeover before cleanup so the host can process the releases as human input. */
  const handleHumanTakeover = () => {
    if (!sessionController?.requestHumanTakeover()) return;
    releaseInputs();
    resetImeComposition();
    setImeActive(false);
    setRightClickMode(false);
    exitPointerLock();
    stageRef.current?.focus({ preventScroll: true });
    setSessionNotice({ message: COPY.remote.humanTakeoverDone });
  };

  /** Holds the left button across touch events and releases it at the last remote position. */
  const toggleDragLock = () => {
    if (!sessionController) return;
    flushPendingPointerMove();
    const next = !dragLockedRef.current;
    const point = virtualCursorRef.current;
    dragLockedRef.current = next;
    setDragLocked(next);
    sessionController.sendMouseButton('left', next, point.x, point.y);
  };

  /** Releases input before closing the session. */
  const disconnect = () => {
    releaseInputs();
    exitPointerLock();
    setIsPointerLocked(false);
    setControlPrefs((current) => (current.mouseMode === 'game' ? { ...current, mouseMode: 'smart' } : current));
    if (miniWindowActiveRef.current) {
      void exitMiniWindow();
    }
    exitLandscape();
    onDisconnect();
  };

  const goDevices = () => {
    if (miniWindowActiveRef.current) {
      void exitMiniWindow();
    }
    exitLandscape();
    onGoDevices();
  };

  const handleMobileMouseButtonChange = useCallback((button: MouseButtonKind, pressed: boolean) => {
    if (!sessionController) return;
    flushPendingPointerMove();
    const point = virtualCursorRef.current;
    if (pressed) {
      pressedMouseButtonsRef.current.add(button);
    } else {
      pressedMouseButtonsRef.current.delete(button);
    }
    sessionController.sendMouseButton(button, pressed, point.x, point.y);
  }, [flushPendingPointerMove, sessionController]);

  const handleMobileScrollWheel = useCallback((deltaY: number) => {
    if (!sessionController) return;
    const { deltaX, deltaY: scaledY } = applyWheelPreferences(0, deltaY, 0, inputPrefs);
    sessionController.sendMouseWheel(deltaX, scaledY);
  }, [inputPrefs, sessionController]);

  const handleLocalShortcutsChange = useCallback((bindings: LocalShortcutBinding[]) => {
    setControlPrefs((current) => ({ ...current, localShortcuts: bindings }));
  }, []);

  const handleResetLocalShortcuts = useCallback(() => {
    setControlPrefs((current) => ({
      ...current,
      localShortcuts: DEFAULT_LOCAL_SHORTCUTS.map((binding) => ({ ...binding })),
    }));
  }, []);

  if (!host && sessionState === 'idle') {
    return (
      <div className="remote-empty-wrap view-enter">
        <StatePanel
          kind="empty"
          title={COPY.remote.emptyTitle}
          description={COPY.remote.emptyDesc}
          testId="remote-empty-state"
          actions={
            <button type="button" className="btn btn-primary" onClick={goDevices}>
              {COPY.remote.goDevices}
            </button>
          }
        />
      </div>
    );
  }

  // Host telemetry can report dimensions before the active surface has received a frame.
  const hasVideoFrame = !useWebCodecsCanvas && rtcVideoSize.width > 0;
  const clickPoint = () => virtualCursorRef.current;
  const activeFileTransferCount = fileTransfers.filter(
    (item) => item.status === 'offering' || item.status === 'transferring' || item.status === 'paused',
  ).length;
  const consentHostName = consentState?.host_name || host?.display_name || host?.host_id || COPY.devices.currentDeviceFallback;
  const showErrorOverlay = sessionState === 'failed' || sessionState === 'closed';
  const showLoadingOverlay = !showErrorOverlay && (
    sessionState === 'pending_consent' || !((mediaStream && hasVideoFrame) || hasRawVideoFrame)
  );
  const canRequestBrowserPiP = !miniWindowNative && hasVideoFrame
    && typeof document !== 'undefined' && Boolean((document as Document & { pictureInPictureEnabled?: boolean }).pictureInPictureEnabled);

  const showAlwaysVisibleCursor = !isPointerLocked
    && !sessionEnded
    && (isMobileRemote ? controlPrefs.mouseMode !== 'emulated' : desktopVirtualCursorEnabled);
  const activeKeyMappingProfile =
    keyMappingProfiles.find((item) => item.id === mobilePrefs.activeKeyMappingProfileId) ?? keyMappingProfiles[0];
  const mobileCursorSize = computeMobileVirtualCursorMetrics(stageSize.height > 0 ? videoBox.height : 0);
  const renderCursor = stageSize.width > 0 && stageSize.height > 0 ? virtualCursorRef.current : virtualCursor;
  const cursorStyle: React.CSSProperties = stageSize.width > 0 && stageSize.height > 0
    ? {
        left: 0,
        top: 0,
        transform: computeCursorTransformStyle(
          renderCursor,
          stageSize,
          videoBox,
          pan,
          zoom,
          remoteCursorShape,
          isMobileRemote,
        ),
        ...(isMobileRemote ? { width: `${mobileCursorSize.width}px`, height: `${mobileCursorSize.height}px` } : {}),
      }
    : {
        left: `${renderCursor.x * 100}%`,
        top: `${renderCursor.y * 100}%`,
        ...(isMobileRemote ? { width: `${mobileCursorSize.width}px`, height: `${mobileCursorSize.height}px` } : {}),
      };

  const sharedDrawersProps = {
    agent: {
      connected: sessionState === 'connected' && Boolean(sessionController),
      ownershipState,
      agentTask,
      recentTasks: recentAgentTasks,
      monitorIndex,
      onHumanTakeover: handleHumanTakeover,
      onStart: (request: Parameters<RemoteSessionController['startBuiltinAgent']>[0]) =>
        sessionController?.startBuiltinAgent(request) ?? false,
      onCancel: (taskId?: string) => sessionController?.cancelBuiltinAgent(taskId) ?? false,
      onSetExternalAllowed: (allowed: boolean) => sessionController?.setExternalAgentAllowed(allowed) ?? false,
    },
    clipboard: {
      remoteClipboardNotice,
      clipboardStatus,
      clipboardDraft,
      setClipboardDraft,
      handlePushClipboard,
      handleCopyLocal,
      handleReadLocalAndPush,
      clipboardHtml,
      clipboardImageDataUrl: clipboardImageBase64 ? `data:image/png;base64,${clipboardImageBase64}` : null,
      onPickClipboardImage: (file: File) => { void handlePickClipboardImage(file); },
      onCopyImageLocal: () => { void handleCopyImageLocal(); },
      onPasteRichClipboard: (e: React.ClipboardEvent<HTMLTextAreaElement>) => { void handlePasteRichClipboard(e); },
    },
    quality: {
      host,
      qualityTier,
      onSelectQualityTier: selectQualityTier,
      fps,
      setFps,
      onChangeFps: handleFpsChange,
      bitrateKbps,
      setBitrateKbps,
      manualBitrateEnabled,
      onToggleManualBitrate: handleToggleManualBitrate,
      onRestoreAutoBitrate: handleRestoreAutoBitrate,
      allowHighFps: allowHighFpsState,
      onToggleAllowHighFps: handleToggleAllowHighFps,
      clampDisplay,
      migrationNotice,
      onDismissMigrationNotice,
      maxWidth,
      setMaxWidth,
      monitorIndex,
      setMonitorDraft,
      onPrevMonitor: () => cycleMonitor(-1),
      onNextMonitor: () => cycleMonitor(1),
      audioVolume,
      setAudioVolume,
      useWebCodecsCanvas,
      codec,
      setCodec,
      chroma,
      setChroma,
      colorDepth,
      setColorDepth,
      clientMediaCaps,
      virtualDisplayDriver: hostFeatureState?.virtual_display_driver,
      virtualMonitorCount: hostFeatureState?.virtual_monitor_count ?? 0,
      maxVirtualMonitors: hostFeatureState?.max_virtual_monitors ?? MAX_VIRTUAL_MONITORS,
      privacyActive,
      mouseMode: controlPrefs.mouseMode,
      onMouseModeChange: (mode: MouseMode) => { void handleMouseModeChange(mode); },
      gameMouseSpeed: controlPrefs.gameMouseSpeed,
      onGameMouseSpeedChange: (speed: number) => setControlPrefs((current) => ({ ...current, gameMouseSpeed: speed })),
      displayMode,
      setDisplayMode,
      sendDisplayCommand,
      onMatchClientResolution: matchClientResolution,
      inputPrefs,
      onInputPrefChange,
      handleApplyQuality,
      capturePixelFormat: hostFeatureState?.capture_pixel_format,
      inputBackend: hostFeatureState?.input_backend,
      gpuAdapter: hostFeatureState?.gpu_adapter,
      codecPolicyNotes: hostFeatureState?.codec_policy_notes,
      audioDevices: hostFeatureState?.audio_devices,
      activeAudioDeviceId: hostFeatureState?.active_audio_device_id,
      onSelectAudioDevice: handleSelectAudioDevice,
      onRefreshAudioDevices: () => { sessionController?.refreshAudioDevices(); },
      audioProcessingMode: hostFeatureState?.audio_processing_mode ?? audioPrefs.processingMode,
      onAudioProcessingModeChange: handleAudioProcessingModeChange,
      hostAudioMuted: hostFeatureState?.host_audio_muted ?? audioPrefs.muteHostAudio,
      onHostAudioMuteChange: handleHostAudioMuteChange,
      outputAudioDevices,
      outputSinkId: audioPrefs.outputSinkId,
      onOutputSinkChange: (sinkId: string) => setAudioPrefs((current) => ({ ...current, outputSinkId: sinkId })),
      supportsGamepad: hostFeatureState?.supports_gamepad,
      maxGamepads: hostFeatureState?.max_gamepads,
      gamepadDriver: hostFeatureState?.gamepad_driver,
      gamepadEnabled: gamepadPrefs.enabled,
      onGamepadEnabledChange: (enabled: boolean) => setGamepadPrefs((current) => ({ ...current, enabled })),
      gamepadDeadzone: gamepadPrefs.deadzone,
      onGamepadDeadzoneChange: (deadzone: number) => setGamepadPrefs((current) => ({ ...current, deadzone })),
      gamepadRumbleEnabled: gamepadPrefs.rumbleEnabled,
      onGamepadRumbleChange: (rumbleEnabled: boolean) => setGamepadPrefs((current) => ({ ...current, rumbleEnabled })),
      connectedGamepadCount,
      secondScreenActive,
      secondScreenOrientation,
      onSecondScreenOrientationChange: (orientation: SecondScreenOrientation) => {
        setSecondScreenOrientation(orientation);
        if (secondScreenActive) {
          void setRemoteScreenOrientation(orientation);
        }
      },
      onToggleSecondScreen: handleToggleSecondScreen,
    },
    shortcuts: {
      sendShortcut,
      releaseInputs,
      handleSyncLockKeys,
      handleResetInput,
      privilegeLevel: hostFeatureState?.privilege_level,
      handleSendSas,
      privacyActive,
      togglePrivacy,
      featureNotice,
      mobileTextDraft,
      setMobileTextDraft,
      handleDirectText,
      handleMobilePasteText,
      localShortcuts: controlPrefs.localShortcuts,
      onLocalShortcutsChange: handleLocalShortcutsChange,
      onResetLocalShortcuts: handleResetLocalShortcuts,
      namedShortcuts,
      runningMacroName,
      onTriggerNamedShortcut: handleTriggerNamedShortcut,
      onStopMacro: stopRunningMacro,
      onUpsertNamedShortcut: handleUpsertNamedShortcut,
      onDeleteNamedShortcut: handleDeleteNamedShortcut,
      onRestoreNamedShortcuts: handleRestoreNamedShortcuts,
    },
    files: {
      connected: sessionState === 'connected' && Boolean(sessionController),
      items: fileTransfers,
      conflictPolicy: controlPrefs.fileConflictPolicy,
      onConflictPolicyChange: (policy: RemoteControlPrefs['fileConflictPolicy']) =>
        setControlPrefs((current) => ({ ...current, fileConflictPolicy: policy })),
      onSendFiles: handleSendFiles,
      onPauseTransfer: (id: string) => { sessionController?.pauseFileTransfer(id); },
      onResumeTransfer: (id: string) => { sessionController?.resumeFileTransfer(id); },
      onCancelTransfer: (id: string) => sessionController?.cancelFileTransfer(id),
      onClearFinished: () => sessionController?.clearFinishedFileTransfers(),
    },
  };

  const handleStageDragEnter = (e: React.DragEvent<HTMLDivElement>) => {
    if (isMobileRemote || sessionState !== 'connected' || !dragEventHasFiles(e)) return;
    e.preventDefault();
    dragDepthRef.current += 1;
    setIsDraggingFiles(true);
  };

  const handleStageDragOver = (e: React.DragEvent<HTMLDivElement>) => {
    if (isMobileRemote || sessionState !== 'connected' || !dragEventHasFiles(e)) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = 'copy';
  };

  const handleStageDragLeave = (e: React.DragEvent<HTMLDivElement>) => {
    if (isMobileRemote || dragDepthRef.current <= 0) return;
    e.preventDefault();
    dragDepthRef.current = Math.max(0, dragDepthRef.current - 1);
    if (dragDepthRef.current === 0) setIsDraggingFiles(false);
  };

  const handleStageDrop = (e: React.DragEvent<HTMLDivElement>) => {
    if (isMobileRemote) return;
    e.preventDefault();
    dragDepthRef.current = 0;
    setIsDraggingFiles(false);
    if (sessionState !== 'connected' || !sessionController) return;
    const files = e.dataTransfer?.files;
    if (files && files.length > 0) {
      setDrawerTab('files');
      handleSendFiles(files);
    }
  };

  const renderStageMedia = (touchEndUsesTargetTouches: boolean) => (
    <div
      ref={stageRef}
      className={isMobileRemote ? 'viewport-stage viewport-stage-mobile' : 'viewport-stage'}
      tabIndex={0}
      data-hide-local-cursor={hideLocalCursor ? 'true' : 'false'}
      style={{ cursor: hideLocalCursor ? 'none' : cursorShapeToCss(remoteCursorShape) }}
      onMouseMove={handleMouseMove}
      onMouseDown={(e) => handleMouseButton(e, true)}
      onMouseUp={(e) => handleMouseButton(e, false)}
      onContextMenu={(e) => e.preventDefault()}
      onKeyDown={handleKeyDown}
      onKeyUp={handleKeyUp}
      onBlur={releasePhysicalKeys}
      onTouchStart={handleTouchStart}
      onTouchMove={handleTouchMove}
      onTouchEnd={(e) => finishTouch(touchEndUsesTargetTouches ? e.targetTouches.length : e.touches.length, false)}
      onTouchCancel={() => finishTouch(0, true)}
      onDragEnter={handleStageDragEnter}
      onDragOver={handleStageDragOver}
      onDragLeave={handleStageDragLeave}
      onDrop={handleStageDrop}
      data-pointer-locked={isPointerLocked}
      data-testid="remote-viewport"
    >
      <div
        className="viewport-video-frame"
        style={{
          position: 'absolute', inset: 0, transformOrigin: 'center', pointerEvents: 'none',
          transform: `translate(${pan.x}px, ${pan.y}px) scale(${zoom})`,
        }}
      >
        <video
          ref={videoRef}
          className="viewport-video"
          autoPlay
          playsInline
          hidden={useWebCodecsCanvas}
          style={{ objectFit: OBJECT_FIT[viewScaleMode] }}
          onLoadedMetadata={handleVideoReady}
          onCanPlay={handleVideoReady}
          onResize={(e) => {
            const { videoWidth: width, videoHeight: height } = e.currentTarget;
            setRtcVideoSize({ width, height });
          }}
          data-scale-mode={viewScaleMode}
          data-testid="remote-video"
        />
        <canvas
          ref={canvasRef}
          className="viewport-canvas"
          hidden={!useWebCodecsCanvas}
          style={{ objectFit: OBJECT_FIT[viewScaleMode] }}
          data-scale-mode={viewScaleMode}
          data-testid="remote-canvas"
        />
      </div>

      {showAlwaysVisibleCursor && (
        isMobileRemote ? (
          <div
            ref={cursorElRef}
            className="mobile-virtual-cursor"
            style={cursorStyle}
            aria-hidden="true"
            data-cursor-shape={remoteCursorShape}
            data-testid="mobile-virtual-cursor"
          >
            <MobileVirtualCursorSvg shape={remoteCursorShape} />
          </div>
        ) : sessionState === 'connected' ? (
          <div ref={cursorElRef} className="virtual-cursor" style={cursorStyle} />
        ) : null
      )}

      {!isMobileRemote && isDraggingFiles && (
        <div className="file-drop-overlay" data-testid="file-drop-overlay">
          <FolderUp size={32} aria-hidden="true" />
          <strong>松开即可发送文件至远程主机</strong>
        </div>
      )}

      {showErrorOverlay && (
        <div className="viewport-overlay-center">
          <StatePanel
            kind="error"
            title={COPY.sessionState[sessionState]}
            description={errorMessage ?? COPY.sessionState[sessionState]}
            testId="remote-error-state"
            actions={
              <>
                {onRetryConnect && (
                  <button
                    type="button"
                    className="btn btn-sm btn-primary"
                    data-testid="retry-connect-btn"
                    onClick={onRetryConnect}
                  >
                    {COPY.remote.retryConnect}
                  </button>
                )}
                <button
                  type="button"
                  className="btn btn-sm"
                  data-testid="error-go-devices-btn"
                  onClick={goDevices}
                >
                  {COPY.remote.goDevices}
                </button>
              </>
            }
          />
        </div>
      )}

      {showLoadingOverlay && (
        <div className="viewport-overlay-center">
          <StatePanel
            kind="loading"
            title={sessionState === 'pending_consent' ? COPY.remote.waitingConsentTitle : COPY.sessionState[sessionState]}
            description={
              sessionState === 'pending_consent'
                ? COPY.remote.waitingConsentDesc(consentHostName)
                : COPY.remote.waitingVideo
            }
            steps={buildConnectionSteps(sessionState)}
            testId={sessionState === 'pending_consent' ? 'pending-consent-panel' : 'connecting-state-panel'}
            actions={
              <button
                type="button"
                className="btn btn-sm"
                data-testid="cancel-connect-btn"
                onClick={() => (onCancelConnect ? onCancelConnect() : disconnect())}
              >
                {COPY.remote.cancelConnect}
              </button>
            }
          />
        </div>
      )}
    </div>
  );

  if (isMobileRemote) {
    return (
      <div
        ref={workspaceRef}
        className="mobile-remote-shell"
        data-testid="mobile-remote-shell"
        onBlur={(e) => {
          if (e.relatedTarget && !e.currentTarget.contains(e.relatedTarget)) releaseInputs();
        }}
      >
        <div className="mobile-remote-stage-wrap">
          {renderStageMedia(true)}

          <MobileTelemetryPill
            visible={mobilePrefs.showTelemetryPill && !sessionEnded && !keyMappingEditMode}
            sessionState={sessionState}
            stats={stats}
            touchMode={touchMode}
            keyMappingEnabled={mobilePrefs.keyMappingEnabled}
            transportMode={transportMode}
            webCodecsFps={webCodecsFps}
            onOpenOps={() => {
              setDrawerTab('none');
              setMobilePanel('ops');
            }}
          />

          <MobileMouseOverlay
            visible={showFloatingMouse && !sessionEnded && !keyMappingEditMode && !floatingPcKeyboardOpen}
            onMouseButtonChange={handleMobileMouseButtonChange}
            onScrollWheel={handleMobileScrollWheel}
          />

          {activeKeyMappingProfile && (
            <MobileKeyMappingOverlay
              enabled={mobilePrefs.keyMappingEnabled && !sessionEnded}
              editMode={keyMappingEditMode && !sessionEnded}
              profile={activeKeyMappingProfile}
              opacity={mobilePrefs.keyMappingOpacity}
              hapticEnabled={mobilePrefs.hapticFeedback}
              onKeyEvent={(code, pressed) => sessionController?.sendKeyEvent(code, pressed)}
              onShortcut={sendShortcut}
              onMouseButtonChange={handleMobileMouseButtonChange}
              onRunMacro={handleRunMacroById}
              onUpdateProfile={(nextProfile) => {
                setKeyMappingProfiles((current) =>
                  current.map((item) => (item.id === nextProfile.id ? nextProfile : item)),
                );
              }}
              onOpacityChange={(nextOpacity) =>
                setMobilePrefs((current) => ({ ...current, keyMappingOpacity: nextOpacity }))
              }
              onExitEditMode={() => setKeyMappingEditMode(false)}
              onRestoreDefaults={() => {
                const restored = restoreDefaultKeyMappingProfiles();
                setKeyMappingProfiles(restored);
                setMobilePrefs((current) => ({
                  ...current,
                  activeKeyMappingProfileId: restored[0]?.id ?? 'preset-fps-action',
                }));
              }}
              onImportProfile={(imported) => {
                setKeyMappingProfiles((current) => {
                  const exists = current.some((item) => item.id === imported.id);
                  return exists
                    ? current.map((item) => (item.id === imported.id ? imported : item))
                    : [...current, imported];
                });
                setMobilePrefs((current) => ({
                  ...current,
                  activeKeyMappingProfileId: imported.id,
                  keyMappingOpacity: imported.opacity,
                }));
              }}
            />
          )}

          {floatingPcKeyboardOpen && !sessionEnded && !keyMappingEditMode && (
            <MobilePcKeyboard
              variant="floating"
              stickyModifiers={stickyModifiers}
              hapticEnabled={mobilePrefs.hapticFeedback}
              onToggleStickyModifier={toggleStickyModifier}
              onKeyEvent={(code, pressed) => sessionController?.sendKeyEvent(code, pressed)}
              onReleaseInputs={releaseInputs}
              onClose={() => setFloatingPcKeyboardOpen(false)}
            />
          )}

          <div className="mobile-remote-banners">
            <RemoteAgentTakeoverBanner
              ownershipState={ownershipState}
              agentTask={agentTask}
              isFullscreen={false}
              onHumanTakeover={handleHumanTakeover}
            />
            {modeConflictNotice && mobilePanel === 'none' && (
              <div className="alert-banner" data-tone="warn" role="alert" data-testid="mobile-stage-conflict-banner">
                <span>{modeConflictNotice.message}</span>
                <div className="remote-toolbar-group">
                  {modeConflictNotice.onResolve && modeConflictNotice.resolutionLabel && (
                    <button
                      type="button"
                      className="btn btn-sm btn-primary"
                      data-testid="mobile-stage-conflict-resolve"
                      onClick={modeConflictNotice.onResolve}
                    >
                      {modeConflictNotice.resolutionLabel}
                    </button>
                  )}
                  <button
                    type="button"
                    className="btn btn-sm btn-ghost"
                    aria-label={COPY.remote.mobileDock.closePanel}
                    onClick={() => setModeConflictNotice(null)}
                  >
                    <X size={14} aria-hidden="true" />
                  </button>
                </div>
              </div>
            )}
            {runningMacroName && mobilePanel === 'none' && (
              <div className="alert-banner" data-tone="ok" role="status" data-testid="mobile-stage-macro-banner">
                <span>{COPY.remote.mobileDock.namedShortcutRunning(runningMacroName)}</span>
                <button type="button" className="btn btn-sm btn-danger" onClick={stopRunningMacro}>
                  {COPY.remote.mobileDock.namedShortcutStopMacro}
                </button>
              </div>
            )}
            {errorMessage && (
              <div className="alert-banner" data-tone="danger">
                <span>{errorMessage}</span>
              </div>
            )}
            {slowNegotiationNotice && !hasVideoFrame && !useWebCodecsCanvas && (
              <div className="alert-banner" data-tone="warn" role="status">
                <span>{slowNegotiationNotice}</span>
              </div>
            )}
            {audioBlocked && (
              <div className="alert-banner" data-tone="warn">
                <span>{COPY.remote.unlockAudioPrompt}</span>
                <button type="button" className="btn btn-sm btn-primary" onClick={unlockAudio}>
                  {COPY.remote.audioOn}
                </button>
              </div>
            )}
          </div>

          <MobileRemotePanels
            activePanel={mobilePanel}
            onClose={() => setMobilePanel('none')}
            host={host}
            sessionState={sessionState}
            stats={stats}
            monitorIndex={streamConfigRef.current.monitor_index ?? reportedMonitor}
            activePreset={activePreset}
            activeTier={qualityTier}
            fps={fps}
            bitrateKbps={bitrateKbps}
            manualBitrateEnabled={manualBitrateEnabled}
            allowHighFps={allowHighFpsState}
            clampNotice={clampDisplay.clampNotice}
            migrationNotice={migrationNotice}
            onDismissMigrationNotice={onDismissMigrationNotice}
            touchMode={touchMode}
            onTouchModeChange={handleMobileTouchModeChange}
            showFloatingMouse={showFloatingMouse}
            onToggleFloatingMouse={setShowFloatingMouse}
            showTelemetryPill={mobilePrefs.showTelemetryPill}
            onToggleTelemetryPill={(visible) =>
              setMobilePrefs((current) => ({ ...current, showTelemetryPill: visible }))
            }
            adaptivePointerCurve={mobilePrefs.adaptivePointerCurve}
            onToggleAdaptivePointerCurve={(enabled) =>
              setMobilePrefs((current) => ({ ...current, adaptivePointerCurve: enabled }))
            }
            inertialScroll={mobilePrefs.inertialScroll}
            onToggleInertialScroll={(enabled) =>
              setMobilePrefs((current) => ({ ...current, inertialScroll: enabled }))
            }
            hapticFeedback={mobilePrefs.hapticFeedback}
            onToggleHapticFeedback={(enabled) =>
              setMobilePrefs((current) => ({ ...current, hapticFeedback: enabled }))
            }
            modeConflictNotice={modeConflictNotice}
            keyMappingEnabled={mobilePrefs.keyMappingEnabled}
            onToggleKeyMapping={handleToggleKeyMapping}
            keyMappingProfiles={keyMappingProfiles}
            activeKeyMappingProfileId={activeKeyMappingProfile?.id}
            onSelectKeyMappingProfile={(profileId) =>
              setMobilePrefs((current) => ({ ...current, activeKeyMappingProfileId: profileId }))
            }
            keyMappingOpacity={mobilePrefs.keyMappingOpacity}
            onKeyMappingOpacityChange={(nextOpacity) =>
              setMobilePrefs((current) => ({ ...current, keyMappingOpacity: nextOpacity }))
            }
            onOpenKeyMappingEditor={handleOpenKeyMappingEditor}
            emulatedCursor={controlPrefs.mouseMode === 'emulated'}
            onToggleEmulatedCursor={(enabled) =>
              setControlPrefs((current) => ({ ...current, mouseMode: enabled ? 'emulated' : 'smart' }))
            }
            audioMuted={audioMuted}
            onAudioToggle={() => (audioMuted ? unlockAudio() : setAudioMuted(true))}
            privacyActive={privacyActive}
            onPrivacyToggle={sessionState === 'connected' ? togglePrivacy : undefined}
            inputPrefs={inputPrefs}
            onInputPrefChange={onInputPrefChange}
            onMonitorSelect={selectMonitor}
            onTierSelect={selectQualityTier}
            onFpsChange={handleFpsChange}
            onRestoreAutoBitrate={handleRestoreAutoBitrate}
            onPresetSelect={selectPreset}
            onRequestKeyframe={() => sessionController?.requestKeyframe()}
            onOpenDrawer={(drawer) => setDrawerTab(drawer)}
            onGoDevices={goDevices}
            onDisconnect={disconnect}
            stickyModifiers={stickyModifiers}
            onToggleStickyModifier={toggleStickyModifier}
            onKeyEvent={(code, pressed) => sessionController?.sendKeyEvent(code, pressed)}
            onSendShortcut={sendShortcut}
            onSendSas={handleSendSas}
            onReleaseInputs={releaseInputs}
            mobileTextDraft={mobileTextDraft}
            onMobileTextDraftChange={setMobileTextDraft}
            onDirectTextSubmit={handleDirectText}
            onMobilePasteText={handleMobilePasteText}
            namedShortcuts={namedShortcuts}
            runningMacroName={runningMacroName}
            onTriggerNamedShortcut={handleTriggerNamedShortcut}
            onStopMacro={stopRunningMacro}
            onUpsertNamedShortcut={handleUpsertNamedShortcut}
            onDeleteNamedShortcut={handleDeleteNamedShortcut}
            onRestoreNamedShortcuts={handleRestoreNamedShortcuts}
            onOpenFloatingPcKeyboard={() => {
              setKeyMappingEditMode(false);
              setFloatingPcKeyboardOpen(true);
            }}
            secondScreenActive={secondScreenActive}
            secondScreenOrientation={secondScreenOrientation}
            onSecondScreenOrientationChange={(orientation) => {
              setSecondScreenOrientation(orientation);
              if (secondScreenActive) void setRemoteScreenOrientation(orientation);
            }}
            onToggleSecondScreen={handleToggleSecondScreen}
          />

          {drawerTab !== 'none' && (
            <div
              className="mobile-panel-backdrop"
              onClick={() => setDrawerTab('none')}
              onTouchStart={(e) => e.stopPropagation()}
              onTouchMove={(e) => e.stopPropagation()}
              onTouchEnd={(e) => e.stopPropagation()}
            >
              <div className="mobile-secondary-drawer" onClick={(e) => e.stopPropagation()}>
                <div className="mobile-secondary-drawer-top">
                  <button
                    type="button"
                    className="btn btn-sm btn-ghost"
                    onClick={() => setDrawerTab('none')}
                    aria-label={COPY.remote.mobileDock.closePanel}
                  >
                    <X size={16} />
                    <span>{COPY.remote.mobileDock.closePanel}</span>
                  </button>
                </div>
                <RemoteDrawers activeDrawer={drawerTab} {...sharedDrawersProps} />
              </div>
            </div>
          )}
        </div>

        <MobileRightDock
          activePanel={mobilePanel}
          onTogglePanel={(panel) => {
            setDrawerTab('none');
            setMobilePanel((current) => (current === panel ? 'none' : panel));
          }}
          keyMappingEnabled={mobilePrefs.keyMappingEnabled}
          onToggleKeyMapping={() => handleToggleKeyMapping(!mobilePrefs.keyMappingEnabled)}
          onShowDesktop={() => sendShortcut(['MetaLeft', 'KeyD'])}
          onShowTaskView={() => sendShortcut(['MetaLeft', 'Tab'])}
        />
      </div>
    );
  }

  const miniWindowSize = computeMiniWindowDimensions(miniOneToOne);
  const workspaceStyle: React.CSSProperties | undefined = miniWindowActive && !miniWindowNative
    ? {
        width: `${miniWindowSize.width}px`,
        height: `${miniWindowSize.height + 38}px`,
        opacity: miniOpacity,
        transform: `translate(${miniWindowOffset.x}px, ${miniWindowOffset.y}px)`,
      }
    : isFullscreen
      ? {
          boxSizing: 'border-box',
          ...(cssImmersive
            ? { paddingBlockStart: 'calc(max(4px, env(safe-area-inset-top)) + 40px)' }
            : { backgroundColor: 'var(--bg-canvas)', overflow: 'auto', padding: '44px 8px 8px' }),
        }
      : undefined;

  return (
    <div
      ref={workspaceRef}
      className="remote-workspace"
      data-fullscreen={isFullscreen}
      data-immersive={cssImmersive ? 'true' : 'false'}
      data-mini-window={miniWindowActive ? 'true' : 'false'}
      style={workspaceStyle}
      onBlur={(e) => {
        if (e.relatedTarget && !e.currentTarget.contains(e.relatedTarget)) releaseInputs();
      }}
    >
      {miniWindowActive ? (
        <div
          className="mini-window-bar"
          data-testid="mini-window-bar"
          onPointerDown={(e) => {
            if (miniWindowNative || (e.target as HTMLElement).closest('button, input')) return;
            e.currentTarget.setPointerCapture?.(e.pointerId);
            miniDragRef.current = {
              startX: e.clientX,
              startY: e.clientY,
              originX: miniWindowOffset.x,
              originY: miniWindowOffset.y,
            };
          }}
          onPointerMove={(e) => {
            const drag = miniDragRef.current;
            if (!drag) return;
            setMiniWindowOffset({
              x: drag.originX + (e.clientX - drag.startX),
              y: drag.originY + (e.clientY - drag.startY),
            });
          }}
          onPointerUp={() => { miniDragRef.current = null; }}
          onPointerCancel={() => { miniDragRef.current = null; }}
        >
          <span className="mini-window-title">
            {host?.display_name ?? host?.host_id ?? COPY.remote.pageTitle}
          </span>
          <div className="mini-window-controls">
            <button
              type="button"
              className={`btn btn-sm${miniAlwaysOnTop ? ' btn-primary' : ''}`}
              aria-pressed={miniAlwaysOnTop}
              data-testid="mini-window-pin-btn"
              onClick={handleMiniPinToggle}
            >
              {miniAlwaysOnTop ? <Pin size={13} aria-hidden="true" /> : <PinOff size={13} aria-hidden="true" />}
              <span>{miniAlwaysOnTop ? COPY.remote.miniWindowUnpin : COPY.remote.miniWindowPin}</span>
            </button>
            <button
              type="button"
              className={`btn btn-sm${miniOneToOne ? ' btn-primary' : ''}`}
              aria-pressed={miniOneToOne}
              data-testid="mini-window-scale-btn"
              onClick={handleMiniOneToOneToggle}
            >
              <span>{COPY.remote.miniWindowOneToOne}</span>
            </button>
            <label className="mini-window-opacity-control">
              <span>{COPY.remote.miniWindowOpacity}</span>
              <input
                type="range"
                min={0.35}
                max={1}
                step={0.05}
                value={miniOpacity}
                aria-label={COPY.remote.miniWindowOpacity}
                data-testid="mini-window-opacity"
                onChange={(e) => handleMiniOpacityChange(e.currentTarget.valueAsNumber)}
              />
            </label>
            {canRequestBrowserPiP && (
              <button
                type="button"
                className="btn btn-sm"
                data-testid="mini-window-pip-btn"
                onClick={handleRequestBrowserPiP}
              >
                <PictureInPicture2 size={13} aria-hidden="true" />
              </button>
            )}
            <button
              type="button"
              className="btn btn-sm btn-primary"
              data-testid="mini-window-exit-btn"
              onClick={() => void exitMiniWindow()}
            >
              <Maximize2 size={13} aria-hidden="true" />
              <span>{COPY.remote.miniWindowExit}</span>
            </button>
          </div>
        </div>
      ) : (
        <RemoteFloatingHud
          host={host}
          hostFeatureState={hostFeatureState}
          sessionState={sessionState}
          stats={stats}
          monitorIndex={streamConfigRef.current.monitor_index ?? reportedMonitor}
          activePreset={activePreset}
          activeTier={qualityTier}
          targetFps={fps}
          targetBitrateKbps={bitrateKbps}
          manualBitrateEnabled={manualBitrateEnabled}
          clampNotice={clampDisplay.clampNotice}
          viewScaleMode={viewScaleMode}
          zoom={zoom}
          isFullscreen={isFullscreen}
          compactCollapsible={isCompactViewport}
          defaultCollapsed={isShortLandscape}
          collapsed={hudCollapsed}
          isPointerLocked={isPointerLocked}
          mouseMode={controlPrefs.mouseMode}
          onMouseModeChange={(mode) => { void handleMouseModeChange(mode); }}
          adaptiveDegraded={adaptiveDegraded}
          fullscreenEdgeReveal={inputPrefs.fullscreenEdgeReveal}
          miniWindowActive={miniWindowActive}
          onMiniWindowToggle={() => { void toggleMiniWindow(); }}
          onCollapsedChange={setHudCollapsed}
          audioMuted={audioMuted}
          privacyScreenActive={privacyActive}
          transportMode={transportMode}
          webCodecsFps={webCodecsFps}
          imeActive={imeActive}
          onImeToggle={sessionState === 'connected' ? toggleIme : undefined}
          onPrivacyToggle={sessionState === 'connected' ? togglePrivacy : undefined}
          drawerTab={drawerTab}
          activeFileTransferCount={activeFileTransferCount}
          onMonitorSelect={selectMonitor}
          onPrevMonitor={() => cycleMonitor(-1)}
          onNextMonitor={() => cycleMonitor(1)}
          onTierSelect={selectQualityTier}
          onPresetSelect={selectPreset}
          onScaleModeChange={setViewScaleMode}
          onZoomChange={(nextZoom) => updateTransform(nextZoom, transformRef.current.pan)}
          onZoomStep={stepZoom}
          onPointerLockToggle={togglePointerLock}
          onAudioToggle={() => (audioMuted ? unlockAudio() : setAudioMuted(true))}
          onDrawerToggle={(drawer) => setDrawerTab((current) => current === drawer ? 'none' : drawer)}
          onRequestKeyframe={() => sessionController?.requestKeyframe()}
          onFullscreenToggle={toggleFullscreen}
          onDisconnect={disconnect}
        />
      )}

      <input
        ref={imeInputRef}
        className="ime-capture-input"
        data-testid="ime-capture-input"
        hidden={!imeActive}
        tabIndex={-1}
        autoComplete="off"
        spellCheck={false}
        aria-label={COPY.remote.imeCaptureToggle}
        onBlur={resetImeComposition}
        onKeyDown={(e) => {
          if (!e.nativeEvent.isComposing && !imeCompositionRef.current.composing) {
            imeCompositionRef.current.committedText = '';
          }
        }}
        onCompositionStart={() => {
          imeCompositionRef.current = { composing: true, committedText: '' };
        }}
        onCompositionEnd={handleImeCompositionEnd}
        onInput={handleImeInput}
      />

      {!miniWindowActive && imeActive && (
        <div className="field-hint" role="status">{COPY.remote.imeCaptureActiveHint}</div>
      )}

      {!miniWindowActive && (
        <RemoteAgentTakeoverBanner
          ownershipState={ownershipState}
          agentTask={agentTask}
          isFullscreen={isFullscreen}
          onHumanTakeover={handleHumanTakeover}
        />
      )}

      {isGameMouse && (
        <button
          type="button"
          className="mouse-lock-banner"
          data-testid="mouse-lock-banner"
          onClick={() => void handleMouseModeChange('smart')}
        >
          <Crosshair size={14} aria-hidden="true" />
          <span>{COPY.remote.mouseLockBanner}</span>
        </button>
      )}

      {!miniWindowActive && controlPrefs.mouseMode === 'emulated' && privacyActive && (
        <div className="alert-banner" data-tone="warn" role="status" data-testid="emulated-privacy-caveat">
          <span>{COPY.remote.emulatedPrivacyCaveat}</span>
        </div>
      )}

      {!miniWindowActive && secondScreenActive && !sessionEnded && (
        <div className="second-screen-status-bar" role="status" data-testid="second-screen-status-bar">
          <span className="pill" data-tone="accent">{COPY.remote.secondScreenActiveBadge}</span>
          <span className="agent-meta">
            {secondScreenOrientation === 'portrait' ? COPY.remote.secondScreenPortrait : COPY.remote.secondScreenLandscape}
          </span>
          <button
            type="button"
            className="btn btn-sm"
            data-testid="second-screen-exit-banner-btn"
            onClick={handleToggleSecondScreen}
          >
            {COPY.remote.secondScreenExit}
          </button>
        </div>
      )}

      {!miniWindowActive && (adaptiveDegraded || webCodecsFailed || Boolean(advancedDegradedNotice)) && !degradationDismissed && (
        <div className="alert-banner degradation-banner" data-tone="warn" role="status" data-testid="degradation-banner">
          <span>
            {advancedDegradedNotice
              ? advancedDegradedNotice
              : webCodecsFailed
                ? COPY.remote.advancedCodecDegradedNotice
                : degradedTarget
                  ? `已自动降至 ${degradedTarget.maxWidth > 0 ? `${degradedTarget.maxWidth}px` : '原画'} / ${degradedTarget.fps} FPS / ${degradedTarget.bitrateKbps} kbps 保流畅`
                  : `${COPY.remote.adaptiveQualityActive}（已自动降码保流畅）`}
          </span>
          <div className="remote-toolbar-group">
            <button
              type="button"
              className="btn btn-sm btn-primary"
              data-testid="undo-degradation-btn"
              onClick={handleUndoDegradation}
            >
              {COPY.remote.degradedUndoAction}
            </button>
            <button
              type="button"
              className="btn btn-sm btn-ghost"
              aria-label={COPY.devices.closeDrawer}
              onClick={() => setDegradationDismissed(true)}
            >
              <X size={14} aria-hidden="true" />
            </button>
          </div>
        </div>
      )}

      {showVirtualDisplayMismatch && (
        <div className="alert-banner" data-tone="accent" role="status" data-testid="virtual-display-mismatch-banner">
          <span>
            {COPY.remote.virtualDisplayMismatchSuggest(
              virtualDisplayMismatch.hostResolution,
              virtualDisplayMismatch.localResolution,
            )}
          </span>
          <div className="remote-toolbar-group">
            <button
              type="button"
              className="btn btn-sm btn-primary"
              data-testid="virtual-display-mismatch-apply-btn"
              onClick={() => {
                setMismatchDismissed(true);
                sendDisplayCommand({
                  op: 'create_virtual_display',
                  width: virtualDisplayMismatch.recommendedMode.width,
                  height: virtualDisplayMismatch.recommendedMode.height,
                  refresh_hz: virtualDisplayMismatch.recommendedMode.refreshHz,
                });
              }}
            >
              {COPY.remote.virtualDisplayMismatchAction}
            </button>
            <button
              type="button"
              className="btn btn-sm"
              data-testid="virtual-display-mismatch-dismiss-btn"
              onClick={() => setMismatchDismissed(true)}
            >
              {COPY.remote.virtualDisplayMismatchDismiss}
            </button>
          </div>
        </div>
      )}

      {!miniWindowActive && !inputPrefs.adaptiveQuality && !highRttDismissed && stats?.rttMs != null && stats.rttMs >= 180 && (
        <div className="alert-banner" data-tone="warn" role="status" data-testid="high-rtt-suggestion">
          <span>{COPY.remote.highRttSuggestion}</span>
          <div className="remote-toolbar-group">
            <button
              type="button"
              className="btn btn-sm btn-primary"
              data-testid="enable-adaptive-quality-btn"
              onClick={() => {
                onInputPrefChange('adaptiveQuality', true);
                setHighRttDismissed(false);
              }}
            >
              开启自适应
            </button>
            <button
              type="button"
              className="btn btn-sm btn-ghost"
              aria-label={COPY.devices.closeDrawer}
              onClick={() => setHighRttDismissed(true)}
            >
              <X size={14} aria-hidden="true" />
            </button>
          </div>
        </div>
      )}

      {!miniWindowActive && pointerLockUnsupported && (
        <div className="alert-banner" data-tone="warn" role="status">
          <span>{COPY.remote.pointerLockUnsupported}</span>
        </div>
      )}

      {!miniWindowActive && migrationNotice && drawerTab !== 'quality' && (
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

      {!miniWindowActive && sessionNotice && (
        <div className="alert-banner" data-tone={sessionNotice.tone ?? 'ok'} role="status">
          <span>{sessionNotice.message}</span>
        </div>
      )}

      {!miniWindowActive && drawerTab !== 'shortcuts' && <RemoteFeatureNotice notice={featureNotice} />}

      {!miniWindowActive && errorMessage && !showErrorOverlay && (
        <div className="alert-banner" data-tone="danger">
          <span>{errorMessage}</span>
        </div>
      )}

      {!miniWindowActive && slowNegotiationNotice && !hasVideoFrame && !useWebCodecsCanvas && (
        <div className="alert-banner" data-tone="warn" role="status">
          <span>{slowNegotiationNotice}</span>
        </div>
      )}

      {!miniWindowActive && audioBlocked && (
        <div className="alert-banner" data-tone="warn">
          <span>{COPY.remote.unlockAudioPrompt}</span>
          <button type="button" className="btn btn-sm btn-primary" onClick={unlockAudio}>
            {COPY.remote.audioOn}
          </button>
        </div>
      )}

      <div className="remote-body" style={isFullscreen ? { minHeight: 'min(260px, 45dvh)' } : undefined}>
        <div className="remote-stage-layout" style={{ position: 'relative', display: 'flex', flex: 1, minWidth: 0 }}>
          {renderStageMedia(false)}
          {!miniWindowActive && hasStage && (isCompactViewport || (isFullscreen && hudCollapsed)) && (
            <RemoteDraggableBall
              touchMode={touchMode}
              rightClickMode={rightClickMode}
              dragLocked={dragLocked}
              privacyScreenActive={privacyActive}
              onPrivacyToggle={sessionState === 'connected' ? togglePrivacy : undefined}
              onSendSas={handleSendSas}
              onTouchModeToggle={() => setTouchMode((current) => current === 'immersive' ? 'trackpad' : 'immersive')}
              onRightClickModeToggle={() => setRightClickMode((current) => !current)}
              onDragLockToggle={toggleDragLock}
              onSyncLockKeys={handleSyncLockKeys}
              onResetInput={handleResetInput}
              onOpenQuality={() => setDrawerTab('quality')}
              onOpenShortcuts={() => setDrawerTab('shortcuts')}
              onOpenAgent={() => setDrawerTab('agent')}
              onDisconnect={disconnect}
            />
          )}
        </div>

        {!miniWindowActive && <RemoteDrawers activeDrawer={drawerTab} {...sharedDrawersProps} />}
      </div>

      {!miniWindowActive && (
        <RemoteTouchBar
          touchMode={touchMode}
          setTouchMode={setTouchMode}
          rightClickMode={rightClickMode}
          onRightClickModeToggle={() => setRightClickMode((current) => !current)}
          dragLocked={dragLocked}
          toggleDragLock={toggleDragLock}
          stickyModifiers={stickyModifiers}
          toggleStickyModifier={toggleStickyModifier}
          onClickMouseButton={(button) => sendClick(button, clickPoint())}
          sendShortcut={sendShortcut}
          releaseInputs={releaseInputs}
        />
      )}
    </div>
  );
};
