/** Owns the remote media stage, session input, touch gestures, and control drawers. */

import React, { useCallback, useEffect, useRef, useState } from 'react';
import { Copy, Hand, MousePointer2, Send, X } from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import {
  clampNormalized, loadRemoteInputPreferences, saveRemoteInputPreferences,
  type CursorShapeKind, type HostSummary, type MouseButtonKind, type RemoteInputPreferences, type StreamConfig,
} from '../../protocol/messages';
import type { ConnectionStats, RemoteSessionController } from '../../rtc/remoteSession';
import { RemoteDraggableBall } from './RemoteDraggableBall';
import { RemoteFloatingHud, type RemoteDrawer } from './RemoteFloatingHud';
import {
  clampPanOffset,
  computeScaledVideoRect,
  computeTransformedPointToNormalized,
  createAdaptiveQualityState,
  cursorShapeToCss,
  evaluateAdaptiveQuality,
  normalizeWheelDelta,
  type AdaptiveQualityTarget,
  QUALITY_PRESETS,
  type QualityPreset,
  type VideoBox,
  type ViewScaleMode,
} from './RemoteInputMath';

export { clientPointToNormalized, computeContainedVideoRect } from './RemoteInputMath';
export type TouchMode = 'direct' | 'trackpad';

type Point = { x: number; y: number };
type LockKeyStates = [capsLock: boolean, numLock: boolean, scrollLock: boolean];
type ViewTransform = { zoom: number; pan: Point };
type TouchTrack = {
  start: Point;
  last: Point;
  moved: boolean;
  fingerCount: number;
  longPressTimer?: number;
  pinch?: { initialDistance: number; distance: number; active: boolean };
};

const OBJECT_FIT = { fit: 'contain', fill: 'cover', native: 'none' } as const;
const INITIAL_TRANSFORM: ViewTransform = { zoom: 1, pan: { x: 0, y: 0 } };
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
const LOCK_KEYS = ['CapsLock', 'NumLock', 'ScrollLock'] as const;
const FULLSCREEN_KEYS = ['Escape', 'AltLeft', 'AltRight', 'Tab', 'MetaLeft', 'MetaRight'];
const MOUSE_BUTTONS: readonly MouseButtonKind[] = ['left', 'middle', 'right', 'back', 'forward'];
const STICKY_MODIFIERS = [
  { label: 'Ctrl', code: 'ControlLeft' },
  { label: 'Alt', code: 'AltLeft' },
  { label: 'Shift', code: 'ShiftLeft' },
  { label: 'Win', code: 'MetaLeft' },
];
const QUICK_KEYS = [
  { label: 'Esc', code: 'Escape' },
  { label: 'Tab', code: 'Tab' },
  { label: 'Del', code: 'Delete' },
  { label: '↑', code: 'ArrowUp' },
  { label: '↓', code: 'ArrowDown' },
  { label: '←', code: 'ArrowLeft' },
  { label: '→', code: 'ArrowRight' },
];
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
  { label: QUICK_KEYS[0].label, codes: [QUICK_KEYS[0].code] },
];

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

interface RemoteViewportProps {
  host: HostSummary | null;
  sessionState: keyof typeof COPY.sessionState;
  sessionController: RemoteSessionController | null;
  mediaStream: MediaStream | null;
  stats: ConnectionStats | null;
  remoteClipboardText: string;
  remoteClipboardNotice: string | null;
  defaultStreamConfig: StreamConfig;
  errorMessage: string | null;
  onGoDevices: () => void;
  onDisconnect: () => void;
}

/** Renders the stream and forwards stage input through the active session controller. */
export const RemoteViewport: React.FC<RemoteViewportProps> = ({
  host, sessionState, sessionController, mediaStream, stats, remoteClipboardText,
  remoteClipboardNotice, defaultStreamConfig, errorMessage, onGoDevices, onDisconnect,
}) => {
  const workspaceRef = useRef<HTMLDivElement>(null);
  const stageRef = useRef<HTMLDivElement>(null);
  const videoRef = useRef<HTMLVideoElement>(null);
  const touchTrackRef = useRef<TouchTrack | null>(null);
  const transformRef = useRef(INITIAL_TRANSFORM);
  const virtualCursorRef = useRef<Point>({ x: 0.5, y: 0.5 });
  const lastDirectPointRef = useRef<Point>({ x: 0.5, y: 0.5 });
  const suppressedKeysRef = useRef(new Set<string>());
  const pressedKeysRef = useRef(new Set<string>());
  const stickyModifiersRef = useRef<ReadonlySet<string>>(new Set());
  const dragLockedRef = useRef(false);
  const lastMoveSentAtRef = useRef(-Infinity);
  const lockKeysRef = useRef<LockKeyStates>([false, false, false]);
  const lastSyncedLockKeysRef = useRef<LockKeyStates | null>(null);
  const lockKeysSyncedForFocusRef = useRef(false);

  const [audioMuted, setAudioMuted] = useState(false);
  const [audioVolume, setAudioVolume] = useState(0.85);
  const [audioBlocked, setAudioBlocked] = useState(false);
  const [isFullscreen, setIsFullscreen] = useState(false);
  const [isPointerLocked, setIsPointerLocked] = useState(false);
  const [pointerLockUnsupported, setPointerLockUnsupported] = useState(false);
  const [showPointerLockHint, setShowPointerLockHint] = useState(false);
  const [hudCollapsed, setHudCollapsed] = useState(false);
  const [inputPrefs, setInputPrefs] = useState(loadRemoteInputPreferences);
  const [remoteCursorShape, setRemoteCursorShape] = useState<CursorShapeKind>('default');
  const [adaptiveDegraded, setAdaptiveDegraded] = useState(false);
  const [sessionNotice, setSessionNotice] = useState<{ message: string } | null>(null);
  const [drawerTab, setDrawerTab] = useState<RemoteDrawer | 'none'>('none');
  const [touchMode, setTouchMode] = useState<TouchMode>('direct');
  const [rightClickMode, setRightClickMode] = useState(false);
  const [dragLocked, setDragLocked] = useState(false);
  const [stickyModifiers, setStickyModifiers] = useState<ReadonlySet<string>>(stickyModifiersRef.current);
  const [viewScaleMode, setViewScaleMode] = useState<ViewScaleMode>('fit');
  const [{ zoom, pan }, setTransform] = useState(INITIAL_TRANSFORM);
  const [virtualCursor, setVirtualCursor] = useState(virtualCursorRef.current);
  const [stageSize, setStageSize] = useState({ width: 0, height: 0 });
  const [videoSize, setVideoSize] = useState({ width: 0, height: 0 });

  const [clipboardDraft, setClipboardDraft] = useState('');
  const [clipboardStatus, setClipboardStatus] = useState<string | null>(null);
  const [mobileTextDraft, setMobileTextDraft] = useState('');

  const [fps, setFps] = useState(defaultStreamConfig.fps);
  const [bitrateKbps, setBitrateKbps] = useState(defaultStreamConfig.bitrate_kbps);
  const [maxWidth, setMaxWidth] = useState(defaultStreamConfig.max_width ?? 1920);
  const [monitorDraft, setMonitorDraft] = useState<number>();
  const reportedMonitor = stats?.hostTelemetry?.monitor_index
    ?? defaultStreamConfig.monitor_index ?? host?.monitors[0]?.index ?? 0;
  const monitorIndex = monitorDraft ?? reportedMonitor;
  const streamConfigRef = useRef<StreamConfig>({ fps, bitrate_kbps: bitrateKbps, max_width: maxWidth });

  const userTargetRef = useRef<AdaptiveQualityTarget>({ fps, bitrateKbps, maxWidth });
  const adaptiveStateRef = useRef(createAdaptiveQualityState());
  const adaptiveSampleRef = useRef<ConnectionStats | null>(null);

  const hasStage = Boolean(host) || sessionState !== 'idle';
  const isCompactViewport = stageSize.width > 0 ? stageSize.width <= 960
    : typeof window !== 'undefined' && window.innerWidth <= 960;
  const hideLocalCursor = isPointerLocked || inputPrefs.hideLocalCursor;

  useEffect(() => {
    saveRemoteInputPreferences(inputPrefs);
  }, [inputPrefs]);

  useEffect(() => {
    setRemoteCursorShape('default');
    lastSyncedLockKeysRef.current = null;
    lockKeysSyncedForFocusRef.current = false;
    sessionController?.setCursorShapeListener(setRemoteCursorShape);
    return () => sessionController?.setCursorShapeListener(null);
  }, [sessionController]);

  useEffect(() => {
    if (!sessionNotice) return;
    const timer = window.setTimeout(() => setSessionNotice(null), 3000);
    return () => window.clearTimeout(timer);
  }, [sessionNotice]);

  const resetAdaptiveQuality = useCallback(() => {
    adaptiveStateRef.current = createAdaptiveQualityState();
    setAdaptiveDegraded(false);
  }, []);

  useEffect(() => {
    const config = {
      fps: defaultStreamConfig.fps,
      bitrate_kbps: defaultStreamConfig.bitrate_kbps,
      max_width: defaultStreamConfig.max_width ?? 1920,
      monitor_index: defaultStreamConfig.monitor_index,
    };
    streamConfigRef.current = config;
    userTargetRef.current = { fps: config.fps, bitrateKbps: config.bitrate_kbps, maxWidth: config.max_width };
    adaptiveSampleRef.current = null;
    resetAdaptiveQuality();
    setSessionNotice(null);
    setFps(config.fps);
    setBitrateKbps(config.bitrate_kbps);
    setMaxWidth(config.max_width);
    setMonitorDraft(config.monitor_index);
  }, [sessionController, defaultStreamConfig.fps, defaultStreamConfig.bitrate_kbps,
    defaultStreamConfig.max_width, defaultStreamConfig.monitor_index, resetAdaptiveQuality]);
  const videoWidth = videoSize.width || stats?.videoWidth || 1920;
  const videoHeight = videoSize.height || stats?.videoHeight || 1080;
  const activePreset = QUALITY_PRESETS.find((preset) => (
    preset.fps === fps && preset.bitrateKbps === bitrateKbps && preset.maxWidth === maxWidth
  ))?.id;

  useEffect(() => {
    if (remoteClipboardText) setClipboardDraft(remoteClipboardText);
  }, [remoteClipboardText]);

  useEffect(() => {
    const video = videoRef.current;
    if (!video) return;
    setVideoSize({ width: 0, height: 0 });
    video.srcObject = mediaStream;
    if (!mediaStream) return;
    let cancelled = false;
    video.play()
      .then(() => { if (!cancelled) setAudioBlocked(false); })
      .catch(() => {
        if (cancelled) return;
        video.muted = true;
        setAudioMuted(true);
        setAudioBlocked(true);
        video.play().catch(() => undefined);
      });
    return () => { cancelled = true; };
  }, [mediaStream, hasStage]);

  useEffect(() => {
    const video = videoRef.current;
    if (!video) return;
    video.muted = audioMuted;
    video.volume = audioVolume;
  }, [audioMuted, audioVolume, hasStage]);

  /** Updates zoom and pan together so pointer math sees the latest gesture sample. */
  const updateTransform = useCallback((nextZoom: number, nextPan: Point) => {
    const stage = stageRef.current;
    if (!stage) return;
    const scale = Math.max(1, Math.min(4, nextZoom));
    const clamped = clampPanOffset(nextPan.x, nextPan.y, stage.clientWidth, stage.clientHeight, scale);
    transformRef.current = { zoom: scale, pan: clamped };
    setTransform(transformRef.current);
  }, []);

  useEffect(() => {
    const stage = stageRef.current;
    if (!stage) return;
    const observer = new ResizeObserver(() => {
      setStageSize({ width: stage.clientWidth, height: stage.clientHeight });
      const current = transformRef.current;
      updateTransform(current.zoom, current.pan);
    });
    observer.observe(stage);
    return () => observer.disconnect();
  }, [hasStage, updateTransform]);

  /** Releases physical keys when focus leaves the stage while preserving intentional sticky holds. */
  const releasePhysicalKeys = () => {
    for (const code of pressedKeysRef.current) {
      if (!stickyModifiersRef.current.has(code)) sessionController?.sendKeyEvent(code, false);
    }
    pressedKeysRef.current.clear();
    suppressedKeysRef.current.clear();
    lockKeysSyncedForFocusRef.current = false;
  };

  /** Clears local sticky/drag state and releases all remotely held inputs. */
  const releaseInputs = useCallback(() => {
    sessionController?.releaseAllKeys();
    stickyModifiersRef.current = new Set();
    setStickyModifiers(stickyModifiersRef.current);
    pressedKeysRef.current.clear();
    dragLockedRef.current = false;
    setDragLocked(false);
    suppressedKeysRef.current.clear();
    window.clearTimeout(touchTrackRef.current?.longPressTimer);
    touchTrackRef.current = null;
    lockKeysSyncedForFocusRef.current = false;
  }, [sessionController]);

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
    let ownsFullscreen = false;
    let ownsPointerLock = document.pointerLockElement === stage;
    const onFullscreenChange = () => {
      const fullscreen = document.fullscreenElement === workspace;
      setIsFullscreen(fullscreen);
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
      setShowPointerLockHint(locked);
      if (ownsPointerLock && !locked) releaseInputs();
      ownsPointerLock = locked;
    };
    const onPointerLockError = () => {
      if (document.activeElement === stage) setPointerLockUnsupported(true);
    };
    document.addEventListener('fullscreenchange', onFullscreenChange);
    document.addEventListener('pointerlockchange', onPointerLockChange);
    document.addEventListener('pointerlockerror', onPointerLockError);
    window.addEventListener('blur', releaseInputs);
    onFullscreenChange();
    setIsPointerLocked(ownsPointerLock);
    setShowPointerLockHint(ownsPointerLock);
    return () => {
      document.removeEventListener('fullscreenchange', onFullscreenChange);
      document.removeEventListener('pointerlockchange', onPointerLockChange);
      document.removeEventListener('pointerlockerror', onPointerLockError);
      window.removeEventListener('blur', releaseInputs);
      if (document.pointerLockElement === stage) document.exitPointerLock?.();
      if (ownsFullscreen) keyboard?.unlock?.();
      releaseInputs();
    };
  }, [exitPointerLock, hasStage, releaseInputs]);

  useEffect(() => {
    if (sessionState === 'closed' || sessionState === 'failed') {
      releaseInputs();
      exitPointerLock();
    }
  }, [exitPointerLock, releaseInputs, sessionState]);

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
      clientX, clientY, measureStage(stage), video?.videoWidth || videoWidth, video?.videoHeight || videoHeight,
      viewScaleMode, current.zoom, current.pan.x, current.pan.y,
    );
  };

  /** Focuses the stage before requesting relative mouse input and surfaces browser rejection. */
  const togglePointerLock = async () => {
    const stage = stageRef.current;
    if (!stage) return;
    if (document.pointerLockElement === stage) {
      exitPointerLock();
      return;
    }
    if (!stage.requestPointerLock) {
      setPointerLockUnsupported(true);
      return;
    }
    setPointerLockUnsupported(false);
    stage.focus({ preventScroll: true });
    try {
      await stage.requestPointerLock();
    } catch {
      setPointerLockUnsupported(true);
    }
  };

  /** Samples absolute motion at up to 120 Hz and forwards every relative delta to the controller. */
  const handleMouseMove = (e: React.MouseEvent<HTMLDivElement>) => {
    if (!sessionController) return;
    if (isPointerLocked) {
      const sensitivity = inputPrefs.pointerSensitivity;
      sessionController.sendMouseMoveRelative(e.movementX * sensitivity, e.movementY * sensitivity);
      return;
    }
    const now = performance.now();
    if (now - lastMoveSentAtRef.current < 1000 / 120) return;
    lastMoveSentAtRef.current = now;
    const point = computeCoords(e.clientX, e.clientY);
    lastDirectPointRef.current = point;
    sessionController.sendMouseMove(point.x, point.y);
  };

  /** Sends mouse buttons with absolute coordinates only outside pointer lock. */
  const handleMouseButton = (e: React.MouseEvent<HTMLDivElement>, pressed: boolean) => {
    const button = MOUSE_BUTTONS[e.button];
    if (!sessionController || !button) return;
    e.preventDefault();
    if (pressed) stageRef.current?.focus({ preventScroll: true });
    if (isPointerLocked) {
      sessionController.sendMouseButton(button, pressed);
      return;
    }
    const point = computeCoords(e.clientX, e.clientY);
    lastDirectPointRef.current = point;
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
    exitPointerLock();
    updateTransform(INITIAL_TRANSFORM.zoom, INITIAL_TRANSFORM.pan);
  };

  /** Keeps the pointer-lock chord local and forwards ordinary key repeats. */
  const handleKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (!sessionController || e.target !== e.currentTarget) return;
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
    if (e.ctrlKey && e.altKey && e.code === 'KeyL') {
      if (!e.repeat) {
        suppressedKeysRef.current.add(e.code);
        void togglePointerLock();
      }
      return;
    }
    if (isPointerLocked && e.code === 'Escape') {
      suppressedKeysRef.current.add(e.code);
      exitPointerLock();
      return;
    }
    if (!suppressedKeysRef.current.has(e.code)) {
      pressedKeysRef.current.add(e.code);
      sessionController.sendKeyEvent(e.code, true);
    }
  };

  /** Releases a physical key unless a local shortcut or a sticky modifier still owns it. */
  const handleKeyUp = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (!sessionController || e.target !== e.currentTarget) return;
    e.preventDefault();
    if (pressedKeysRef.current.delete(e.code) && !stickyModifiersRef.current.has(e.code)) {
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
    sessionController?.sendMouseButton(button, true, point.x, point.y);
    sessionController?.sendMouseButton(button, false, point.x, point.y);
  };

  /** Begins a touch sequence or upgrades it to a two-finger gesture. */
  const handleTouchStart = (e: React.TouchEvent<HTMLDivElement>) => {
    if (!sessionController || e.touches.length === 0) return;
    const previous = touchTrackRef.current;
    window.clearTimeout(previous?.longPressTimer);
    const { point, distance } = measureTouches(e.touches);
    const track: TouchTrack = {
      start: point,
      last: point,
      moved: previous?.moved ?? false,
      fingerCount: e.touches.length,
      pinch: e.touches.length >= 2 ? { initialDistance: distance, distance, active: false } : undefined,
    };
    touchTrackRef.current = track;
    if (touchMode !== 'direct' || track.fingerCount !== 1) return;
    const pos = computeCoords(point.x, point.y);
    lastDirectPointRef.current = pos;
    sessionController.sendMouseMove(pos.x, pos.y);
    if (!dragLockedRef.current) {
      track.longPressTimer = window.setTimeout(() => {
        if (touchTrackRef.current !== track || track.moved || dragLockedRef.current) return;
        sendClick('right', pos);
        track.moved = true;
      }, 450);
    }
  };

  /** Anchors pinch zoom to the previous midpoint and uses parallel motion for pan or wheel. */
  const moveTwoFingers = (track: TouchTrack, point: Point, distance: number) => {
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
      track.moved = true;
    } else if (track.moved || Math.hypot(point.x - track.start.x, point.y - track.start.y) > 8) {
      track.moved = true;
      if (current.zoom > 1.05) {
        updateTransform(current.zoom, { x: current.pan.x + dx, y: current.pan.y + dy });
      } else {
        const { deltaX, deltaY } = applyWheelPreferences(-dx * 2.5, -dy * 2.5, 0, inputPrefs);
        sessionController?.sendMouseWheel(deltaX, deltaY);
      }
    }
    pinch.distance = distance;
  };

  /** Forwards one-finger motion against the same video geometry used for clicks. */
  const handleTouchMove = (e: React.TouchEvent<HTMLDivElement>) => {
    const track = touchTrackRef.current;
    const stage = stageRef.current;
    if (!sessionController || !stage || !track || !e.touches.length || e.touches.length !== track.fingerCount) return;
    const { point, distance } = measureTouches(e.touches);
    if (track.pinch) {
      moveTwoFingers(track, point, distance);
    } else {
      if (Math.hypot(point.x - track.start.x, point.y - track.start.y) > 8) {
        track.moved = true;
        window.clearTimeout(track.longPressTimer);
      }
      if (touchMode === 'direct') {
        const pos = computeCoords(point.x, point.y);
        lastDirectPointRef.current = pos;
        sessionController.sendMouseMove(pos.x, pos.y);
      } else {
        const box = computeScaledVideoRect(stage.clientWidth, stage.clientHeight, videoWidth, videoHeight, viewScaleMode);
        const current = virtualCursorRef.current;
        const scale = transformRef.current.zoom;
        const sensitivity = 1.35 * inputPrefs.pointerSensitivity;
        const next = {
          x: clampNormalized(current.x + (point.x - track.last.x) * sensitivity / (box.width * scale)),
          y: clampNormalized(current.y + (point.y - track.last.y) * sensitivity / (box.height * scale)),
        };
        virtualCursorRef.current = next;
        setVirtualCursor(next);
        sessionController.sendMouseMove(next.x, next.y);
      }
    }
    track.last = point;
  };

  /** Completes a tap only when all fingers lift, or cancels without synthesizing a click. */
  const finishTouch = (remainingFingers: number, cancelled: boolean) => {
    const track = touchTrackRef.current;
    if (!track) return;
    window.clearTimeout(track.longPressTimer);
    if (remainingFingers && !cancelled) return;
    touchTrackRef.current = null;
    if (cancelled) {
      if (dragLockedRef.current) releaseInputs();
      return;
    }
    if (track.moved || dragLockedRef.current) return;
    const point = touchMode === 'direct' ? computeCoords(track.start.x, track.start.y) : virtualCursorRef.current;
    sendClick(track.fingerCount >= 2 || rightClickMode ? 'right' : 'left', point);
  };

  /** Requests fullscreen for the workspace, including its HUD, drawers, and touch controls. */
  const toggleFullscreen = () => {
    const workspace = workspaceRef.current;
    if (!workspace) return;
    if (document.fullscreenElement === workspace) {
      document.exitFullscreen?.().catch(() => undefined);
    } else {
      workspace.requestFullscreen?.().catch(() => undefined);
    }
  };

  /** 在用户操作后解除静音并重试播放，忽略浏览器拒绝。 */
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

  /** 发送非空剪贴板草稿，控制通道接受后显示同步提示。 */
  const handlePushClipboard = () => {
    if (!sessionController || !clipboardDraft) return;
    if (sessionController.sendClipboard(clipboardDraft)) {
      setClipboardStatus(COPY.remote.clipboardSyncedToHost);
    }
  };

  /** 将草稿写入本机剪贴板，权限失败时展示提示。 */
  const handleCopyLocal = async () => {
    if (!clipboardDraft) return;
    try {
      await navigator.clipboard.writeText(clipboardDraft);
      setClipboardStatus(COPY.remote.clipboardCopiedHint);
    } catch {
      setClipboardStatus(COPY.remote.clipboardReadError);
    }
  };

  /** 读取本机剪贴板并推送远端，读取失败时展示提示。 */
  const handleReadLocalAndPush = async () => {
    if (!sessionController) return;
    try {
      const text = await navigator.clipboard.readText();
      setClipboardDraft(text);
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
    const next = { ...config, audio_enabled: !audioMuted };
    if (!sessionController?.updateStreamConfig(next)) return false;
    streamConfigRef.current = next;
    return true;
  }, [audioMuted, sessionController]);

  /** Processes each stats sample once, retaining the current level if a send fails. */
  useEffect(() => {
    if (sessionState !== 'connected' || !sessionController) return;
    const applyTarget = (target: AdaptiveQualityTarget) => applyStreamConfig({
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
    const decision = evaluateAdaptiveQuality(current, stats, userTargetRef.current);
    if (decision.changed && !applyTarget(decision.target)) return;
    adaptiveStateRef.current = decision.nextState;
    if (decision.changed) {
      setAdaptiveDegraded(decision.isDegraded);
      if (decision.direction === 'up' && !decision.isDegraded) {
        setSessionNotice({ message: COPY.remote.adaptiveQualityRecovered });
      } else if (decision.direction === 'down') {
        setSessionNotice((current) => current?.message === COPY.remote.adaptiveQualityRecovered ? null : current);
      }
    }
  }, [applyStreamConfig, inputPrefs.adaptiveQuality, monitorIndex, resetAdaptiveQuality, sessionController, sessionState, stats]);

  /** Keeps manual quality selections as the baseline for later adaptive changes. */
  const applyManualQuality = (target: AdaptiveQualityTarget, monitor: number) => {
    userTargetRef.current = target;
    adaptiveSampleRef.current = stats;
    resetAdaptiveQuality();
    setSessionNotice((current) => current?.message === COPY.remote.adaptiveQualityRecovered ? null : current);
    applyStreamConfig({
      fps: target.fps, bitrate_kbps: target.bitrateKbps, max_width: target.maxWidth, monitor_index: monitor,
    });
  };

  /** Applies the drawer form, including edits made since the last quick selection. */
  const handleApplyQuality = (e: React.FormEvent) => {
    e.preventDefault();
    applyManualQuality({ fps, bitrateKbps, maxWidth }, monitorIndex);
  };

  /** Syncs the quality fields and applies the preset immediately. */
  const selectPreset = (preset: QualityPreset) => {
    setFps(preset.fps);
    setBitrateKbps(preset.bitrateKbps);
    setMaxWidth(preset.maxWidth);
    applyManualQuality({
      fps: preset.fps, bitrateKbps: preset.bitrateKbps, maxWidth: preset.maxWidth,
    }, streamConfigRef.current.monitor_index ?? reportedMonitor);
  };

  /** Switches the monitor without implicitly submitting unrelated quality edits. */
  const selectMonitor = (index: number) => {
    setMonitorDraft(index);
    applyStreamConfig({ ...streamConfigRef.current, monitor_index: index });
  };

  /** Holds the left button across touch events and releases it at the last remote position. */
  const toggleDragLock = () => {
    if (!sessionController) return;
    const next = !dragLockedRef.current;
    const point = touchMode === 'direct' ? lastDirectPointRef.current : virtualCursorRef.current;
    dragLockedRef.current = next;
    setDragLocked(next);
    sessionController.sendMouseButton('left', next, point.x, point.y);
  };

  /** Releases input before closing the session. */
  const disconnect = () => {
    releaseInputs();
    exitPointerLock();
    onDisconnect();
  };

  if (!host && sessionState === 'idle') {
    return (
      <div
        className="surface-card view-enter"
        style={{
          margin: 'auto',
          maxWidth: 480,
          textAlign: 'center',
          padding: '44px 32px',
          borderRadius: 'var(--radius-lg)',
        }}
      >
        <div
          className="sidebar-brand-mark"
          style={{ width: 52, height: 52, margin: '0 auto 16px', borderRadius: 14 }}
          aria-hidden="true"
        >
          <MousePointer2 size={24} />
        </div>
        <h1 className="page-title" style={{ fontSize: 20 }}>
          {COPY.remote.emptyTitle}
        </h1>
        <p className="page-desc" style={{ margin: '10px auto 22px' }}>
          {COPY.remote.emptyDesc}
        </p>
        <button type="button" className="btn btn-primary" onClick={onGoDevices}>
          {COPY.remote.goDevices}
        </button>
      </div>
    );
  }

  const hasVideoFrame = (stats?.videoWidth ?? 0) > 0 || videoSize.width > 0;
  const videoBox = computeScaledVideoRect(stageSize.width, stageSize.height, videoWidth, videoHeight, viewScaleMode);
  const clickPoint = () => touchMode === 'direct' ? lastDirectPointRef.current : virtualCursorRef.current;

  return (
    <div
      ref={workspaceRef}
      className="remote-workspace"
      data-fullscreen={isFullscreen}
      style={isFullscreen ? {
        backgroundColor: 'var(--bg-canvas)', boxSizing: 'border-box', overflow: 'auto', padding: '44px 8px 8px',
      } : undefined}
      onBlur={(e) => {
        if (e.relatedTarget && !e.currentTarget.contains(e.relatedTarget)) releaseInputs();
      }}
    >
      <RemoteFloatingHud
        host={host}
        sessionState={sessionState}
        stats={stats}
        monitorIndex={streamConfigRef.current.monitor_index ?? reportedMonitor}
        activePreset={activePreset}
        viewScaleMode={viewScaleMode}
        zoom={zoom}
        isFullscreen={isFullscreen}
        isPointerLocked={isPointerLocked}
        adaptiveDegraded={adaptiveDegraded}
        fullscreenEdgeReveal={inputPrefs.fullscreenEdgeReveal}
        onCollapsedChange={setHudCollapsed}
        audioMuted={audioMuted}
        drawerTab={drawerTab}
        onMonitorSelect={selectMonitor}
        onPresetSelect={selectPreset}
        onScaleModeChange={setViewScaleMode}
        onZoomChange={(nextZoom) => updateTransform(nextZoom, nextZoom === 1 ? INITIAL_TRANSFORM.pan : pan)}
        onPointerLockToggle={togglePointerLock}
        onAudioToggle={() => (audioMuted ? unlockAudio() : setAudioMuted(true))}
        onDrawerToggle={(drawer) => setDrawerTab((current) => current === drawer ? 'none' : drawer)}
        onRequestKeyframe={() => sessionController?.requestKeyframe()}
        onFullscreenToggle={toggleFullscreen}
        onDisconnect={disconnect}
      />

      {isPointerLocked && showPointerLockHint && (
        <button
          type="button"
          className="btn btn-sm pill"
          style={{ alignSelf: 'center' }}
          onClick={() => setShowPointerLockHint(false)}
        >
          {COPY.remote.pointerLockHint}
          <X size={14} aria-hidden="true" />
        </button>
      )}

      {pointerLockUnsupported && (
        <div className="alert-banner" data-tone="warn" role="status">
          <span>{COPY.remote.pointerLockUnsupported}</span>
        </div>
      )}

      {sessionNotice && (
        <div className="alert-banner" data-tone="ok" role="status">
          <span>{sessionNotice.message}</span>
        </div>
      )}

      {errorMessage && (
        <div className="alert-banner" data-tone="danger">
          <span>{errorMessage}</span>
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

      <div className="remote-body" style={isFullscreen ? { minHeight: 'min(260px, 45dvh)' } : undefined}>
        <div className="remote-stage-layout" style={{ position: 'relative', display: 'flex', flex: 1, minWidth: 0 }}>
          <div
            ref={stageRef}
            className="viewport-stage"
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
            onTouchEnd={(e) => finishTouch(e.touches.length, false)}
            onTouchCancel={() => finishTouch(0, true)}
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
                style={{ objectFit: OBJECT_FIT[viewScaleMode] }}
                onResize={(e) => {
                  const { videoWidth: width, videoHeight: height } = e.currentTarget;
                  setVideoSize({ width, height });
                }}
                data-scale-mode={viewScaleMode}
                data-testid="remote-video"
              />
            </div>

            {touchMode === 'trackpad' && sessionState === 'connected' && !isPointerLocked && (
              <div
                className="virtual-cursor"
                style={{
                  left: stageSize.width / 2 + pan.x + (videoBox.left + virtualCursor.x * videoBox.width - stageSize.width / 2) * zoom,
                  top: stageSize.height / 2 + pan.y + (videoBox.top + virtualCursor.y * videoBox.height - stageSize.height / 2) * zoom,
                }}
              />
            )}

            {(!mediaStream || !hasVideoFrame) && (
              <div className="viewport-overlay-center">
                <div className="waiting-radar" aria-hidden="true" />
                <strong style={{ fontSize: 15 }}>{COPY.sessionState[sessionState]}</strong>
                <span style={{ fontSize: 13, color: 'var(--text-secondary)' }}>
                  {COPY.remote.waitingVideo}
                </span>
              </div>
            )}
          </div>
          {hasStage && (isCompactViewport || (isFullscreen && hudCollapsed)) && (
            <RemoteDraggableBall
              touchMode={touchMode}
              rightClickMode={rightClickMode}
              dragLocked={dragLocked}
              onTouchModeToggle={() => setTouchMode((current) => current === 'direct' ? 'trackpad' : 'direct')}
              onRightClickModeToggle={() => setRightClickMode((current) => !current)}
              onDragLockToggle={toggleDragLock}
              onSyncLockKeys={handleSyncLockKeys}
              onResetInput={handleResetInput}
              onOpenQuality={() => setDrawerTab('quality')}
              onOpenShortcuts={() => setDrawerTab('shortcuts')}
              onDisconnect={disconnect}
            />
          )}
        </div>

        {drawerTab !== 'none' && (
          <aside className="remote-side-drawer">
            {drawerTab === 'clipboard' && (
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
            )}

            {drawerTab === 'quality' && (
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
                    {COPY.remote.volumeLabel}：{Math.round(audioVolume * 100)}%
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

                <button type="submit" className="btn btn-primary btn-sm">
                  {COPY.remote.applyQuality}
                </button>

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
                        onChange={(e) => {
                          const value = e.currentTarget.valueAsNumber;
                          setInputPrefs((current) => ({ ...current, [key]: value }));
                        }}
                      />
                    </label>
                  ))}
                  {INPUT_PREF_TOGGLES.map(({ key, label, testId }) => (
                    <label key={key} className="input-prefs-toggle">
                      <input
                        type="checkbox"
                        checked={inputPrefs[key]}
                        data-testid={testId}
                        onChange={(e) => {
                          const checked = e.currentTarget.checked;
                          setInputPrefs((current) => ({ ...current, [key]: checked }));
                        }}
                      />
                      <span>{label}</span>
                    </label>
                  ))}
                </div>
              </form>
            )}

            {drawerTab === 'shortcuts' && (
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
            )}
          </aside>
        )}
      </div>

      {/* 移动端友好的触控模式与快捷鼠标条 */}
      <div className="touch-controls-bar">
        <div className="remote-toolbar-group">
          <div className="segmented" role="group" aria-label={COPY.remote.touchModeGroupAria}>
            <button
              type="button"
              className="segmented-btn"
              data-selected={touchMode === 'direct' ? 'true' : 'false'}
              onClick={() => setTouchMode('direct')}
            >
              <Hand size={13} style={{ marginRight: 4, verticalAlign: -2 }} />
              {COPY.remote.touchModeDirect}
            </button>
            <button
              type="button"
              className="segmented-btn"
              data-selected={touchMode === 'trackpad' ? 'true' : 'false'}
              onClick={() => setTouchMode('trackpad')}
            >
              <MousePointer2 size={13} style={{ marginRight: 4, verticalAlign: -2 }} />
              {COPY.remote.touchModeTrackpad}
            </button>
          </div>
          <span className="field-hint" style={{ marginTop: 0 }}>
            {touchMode === 'trackpad' ? COPY.remote.touchPadHint : COPY.remote.directTouchHint}
          </span>
        </div>

        <div className="remote-toolbar-group">
          <button type="button" className="btn btn-sm" onClick={() => sendClick('left', clickPoint())}>
            {COPY.remote.leftClick}
          </button>
          <button type="button" className="btn btn-sm" onClick={() => sendClick('right', clickPoint())}>
            {COPY.remote.rightClick}
          </button>
          <button type="button" className="btn btn-sm" onClick={() => sendClick('middle', clickPoint())}>
            {COPY.remote.middleClick}
          </button>
          <button
            type="button"
            className={rightClickMode ? 'btn btn-sm btn-primary' : 'btn btn-sm'}
            aria-pressed={rightClickMode}
            data-testid="right-click-mode-btn"
            onClick={() => setRightClickMode(!rightClickMode)}
          >
            {rightClickMode ? COPY.remote.rightClickModeActive : COPY.remote.rightClickMode}
          </button>
          <button
            type="button"
            className={dragLocked ? 'btn btn-sm btn-primary' : 'btn btn-sm'}
            aria-pressed={dragLocked}
            onClick={toggleDragLock}
          >
            {COPY.remote.dragLock}
          </button>
        </div>

        <div className="remote-toolbar-group" role="group" aria-label={COPY.remote.stickyModifiersAria}>
          {STICKY_MODIFIERS.map(({ label, code }) => {
            const pressed = stickyModifiers.has(code);
            return (
              <button
                key={code}
                type="button"
                className={pressed ? 'btn btn-sm btn-primary' : 'btn btn-sm'}
                aria-pressed={pressed}
                title={pressed ? `${label} ${COPY.remote.stickyActiveSuffix}` : label}
                onClick={() => toggleStickyModifier(code)}
              >
                {label}
              </button>
            );
          })}
          {QUICK_KEYS.map(({ label, code }) => (
            <button key={code} type="button" className="btn btn-sm" onClick={() => sendShortcut([code])}>
              {label}
            </button>
          ))}
          <button type="button" className="btn btn-sm" onClick={releaseInputs}>
            {COPY.remote.releaseKeys}
          </button>
        </div>
      </div>
    </div>
  );
};
