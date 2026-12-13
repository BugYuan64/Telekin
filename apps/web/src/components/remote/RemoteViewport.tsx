/** Orchestrates the remote media stage, session input, and viewport controls. */

import React, { useCallback, useEffect, useRef, useState } from 'react';
import { MousePointer2, X } from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import { enterRemoteLandscapeMode, exitRemoteLandscapeMode } from '../../desktop/tauriBridge';
import { probeClientMediaCapabilities, isProfileSupportedByClient, type ClientMediaCapabilities } from '../../media/MediaCodecProbe';
import { WebCodecsRenderer } from '../../media/WebCodecsRenderer';
import {
  isAgentOwnershipMode, loadRemoteInputPreferences, saveRemoteInputPreferences,
  type AgentTaskReport, type ChromaSubsampling, type ColorDepth, type ControlOwnershipState, type CursorShapeKind, type FeatureActionResult,
  type HostFeatureState, type HostSummary, type MediaTransportMode, type MouseButtonKind,
  type PrivacyScreenMode, type RemoteInputPreferences, type StreamConfig, type VideoCodec, type VirtualDisplayCommand,
} from '../../protocol/messages';
import type { ConnectionStats, RemoteSessionController } from '../../rtc/remoteSession';
import {
  MobileMouseOverlay,
  MobileRemotePanels,
  MobileRightDock,
  type MobilePanelTab,
} from './MobileRemoteControls';
import { RemoteAgentTakeoverBanner } from './RemoteAgentDrawer';
import { RemoteDraggableBall } from './RemoteDraggableBall';
import { RemoteDrawers, RemoteFeatureNotice, type DisplayModePreset, type RemoteDrawer } from './RemoteDrawers';
import { RemoteFloatingHud } from './RemoteFloatingHud';
import { RemoteTouchBar, type TouchMode } from './RemoteTouchBar';
import {
  clampPanOffset,
  computeMatchedDisplayMode,
  computeScaledVideoRect,
  computeTrackpadCursorStep,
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
export type { TouchMode } from './RemoteTouchBar';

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

/** The 22 x 26 viewport matches the CSS hotspot offsets in device-independent pixels. */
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
    <svg viewBox="0 0 22 26" width="22" height="26" fill="#d8ff2e" stroke="#111827" strokeWidth="1.8" strokeLinejoin="round">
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
  remoteClipboardNotice: string | null;
  defaultStreamConfig: StreamConfig;
  errorMessage: string | null;
  autoLandscape?: boolean;
  mobileController?: boolean;
  slowNegotiationNotice?: string | null;
  onGoDevices: () => void;
  onDisconnect: () => void;
}

/** Renders the stream and forwards stage input through the active session controller. */
export const RemoteViewport: React.FC<RemoteViewportProps> = ({
  host, sessionState, sessionController, mediaStream, stats, remoteClipboardText,
  remoteClipboardNotice, defaultStreamConfig, errorMessage, autoLandscape, mobileController,
  slowNegotiationNotice, onGoDevices, onDisconnect,
}) => {
  const isMobileRemote = mobileController ?? Boolean(autoLandscape);
  const workspaceRef = useRef<HTMLDivElement>(null);
  const stageRef = useRef<HTMLDivElement>(null);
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
  const lastDirectPointRef = useRef<Point>({ x: 0.5, y: 0.5 });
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
  const [showPointerLockHint, setShowPointerLockHint] = useState(false);
  const [hudCollapsed, setHudCollapsed] = useState(false);
  const [inputPrefs, setInputPrefs] = useState(loadRemoteInputPreferences);
  const [remoteCursorShape, setRemoteCursorShape] = useState<CursorShapeKind>('default');
  const [adaptiveDegraded, setAdaptiveDegraded] = useState(false);
  const [sessionNotice, setSessionNotice] = useState<{ message: string; tone?: 'warn' } | null>(null);
  const [drawerTab, setDrawerTab] = useState<RemoteDrawer | 'none'>('none');
  const [mobilePanel, setMobilePanel] = useState<MobilePanelTab>('none');
  const [showFloatingMouse, setShowFloatingMouse] = useState(true);
  const touchModeUserSetRef = useRef(false);
  const [touchMode, setTouchModeState] = useState<TouchMode>(isMobileRemote ? 'trackpad' : 'direct');
  const setTouchMode = useCallback((next: TouchMode | ((current: TouchMode) => TouchMode)) => {
    touchModeUserSetRef.current = true;
    setTouchModeState(next);
  }, []);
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
  const [clipboardStatus, setClipboardStatus] = useState<string | null>(null);
  const [mobileTextDraft, setMobileTextDraft] = useState('');

  const [fps, setFps] = useState(defaultStreamConfig.fps);
  const [bitrateKbps, setBitrateKbps] = useState(defaultStreamConfig.bitrate_kbps);
  const [maxWidth, setMaxWidth] = useState(defaultStreamConfig.max_width ?? 1920);
  const [monitorDraft, setMonitorDraft] = useState<number>();
  const [codec, setCodec] = useState<VideoCodec>(defaultStreamConfig.codec ?? WEBRTC_PROFILE.codec);
  const [chroma, setChroma] = useState<ChromaSubsampling>(defaultStreamConfig.chroma ?? WEBRTC_PROFILE.chroma);
  const [colorDepth, setColorDepth] = useState<ColorDepth>(defaultStreamConfig.color_depth ?? WEBRTC_PROFILE.color_depth);
  const reportedMonitor = stats?.hostTelemetry?.monitor_index
    ?? defaultStreamConfig.monitor_index ?? host?.monitors[0]?.index ?? 0;
  const monitorIndex = monitorDraft ?? reportedMonitor;
  const hideLocalCursor = isPointerLocked || inputPrefs.hideLocalCursor;
  const desiredEmbedCursor = isMobileRemote ? touchMode === 'direct' : hideLocalCursor;
  const streamConfigRef = useRef<StreamConfig>({
    fps, bitrate_kbps: bitrateKbps, max_width: maxWidth, embed_cursor: desiredEmbedCursor,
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
      setTouchModeState('trackpad');
    }
  }, [isMobileRemote]);

  // 移动端相对触控连接就绪时，主动将远端鼠标对齐到当前常驻虚拟光标位置。
  useEffect(() => {
    if (!isMobileRemote || touchMode !== 'trackpad' || sessionState !== 'connected' || !sessionController) return;
    const pos = virtualCursorRef.current;
    sessionController.sendMouseMove(pos.x, pos.y);
  }, [isMobileRemote, sessionController, sessionState, touchMode]);

  useEffect(() => {
    saveRemoteInputPreferences(inputPrefs);
  }, [inputPrefs]);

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
    if (imeActive) imeInputRef.current?.focus({ preventScroll: true });
  }, [imeActive]);

  useEffect(() => {
    setRemoteCursorShape('default');
    lastSyncedLockKeysRef.current = null;
    lockKeysSyncedForFocusRef.current = false;
    sessionController?.setCursorShapeListener(setRemoteCursorShape);
    return () => sessionController?.setCursorShapeListener(null);
  }, [sessionController]);

  useEffect(() => {
    if (!sessionController) return;
    const followAgent = isMobileRemote && touchMode === 'trackpad' && isAgentOwnershipMode(ownershipState?.mode);
    sessionController.setCursorStateListener((state) => {
      setRemoteCursorShape(state.shape);
      // A delayed host position must never override a local gesture or drag.
      if (!followAgent || touchTrackRef.current || dragLockedRef.current || pressedMouseButtonsRef.current.size) return;
      const point = { x: state.x, y: state.y };
      virtualCursorRef.current = point;
      setVirtualCursor(point);
    });
    return () => sessionController.setCursorStateListener(null);
  }, [isMobileRemote, ownershipState?.mode, sessionController, touchMode]);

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
      fps, bitrate_kbps: bitrateKbps, max_width: maxWidth, monitor_index: monitorIndex,
      audio_enabled: !audioMuted, embed_cursor: desiredEmbedCursor,
      ...WEBRTC_PROFILE,
    };
  }, [fps, bitrateKbps, maxWidth, monitorIndex, audioMuted, desiredEmbedCursor]);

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
    webCodecsRendererRef.current?.attachCanvas(canvasRef.current);
  }, [hasStage, useWebCodecsCanvas]);

  useEffect(() => {
    const config = {
      fps: defaultStreamConfig.fps,
      bitrate_kbps: defaultStreamConfig.bitrate_kbps,
      max_width: defaultStreamConfig.max_width ?? 1920,
      monitor_index: defaultStreamConfig.monitor_index,
      codec: defaultStreamConfig.codec,
      chroma: defaultStreamConfig.chroma,
      color_depth: defaultStreamConfig.color_depth,
      transport_mode: defaultStreamConfig.transport_mode,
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
    setCodec(config.codec ?? WEBRTC_PROFILE.codec);
    setChroma(config.chroma ?? WEBRTC_PROFILE.chroma);
    setColorDepth(config.color_depth ?? WEBRTC_PROFILE.color_depth);
  }, [sessionController, sessionEnded, defaultStreamConfig.fps, defaultStreamConfig.bitrate_kbps,
    defaultStreamConfig.max_width, defaultStreamConfig.monitor_index, defaultStreamConfig.codec,
    defaultStreamConfig.chroma, defaultStreamConfig.color_depth, defaultStreamConfig.transport_mode,
    resetAdaptiveQuality]);
  const surfaceSize = useWebCodecsCanvas ? videoSize : rtcVideoSize;
  const videoWidth = surfaceSize.width || stats?.videoWidth || 1920;
  const videoHeight = surfaceSize.height || stats?.videoHeight || 1080;
  const activePreset = QUALITY_PRESETS.find((preset) => (
    preset.fps === fps && preset.bitrateKbps === bitrateKbps && preset.maxWidth === maxWidth
  ))?.id;

  useEffect(() => {
    if (remoteClipboardText) setClipboardDraft(remoteClipboardText);
  }, [remoteClipboardText]);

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

  /** Reads the last applied transform so batched clicks accumulate before React renders. */
  const stepZoom = (delta: number) => updateTransform(transformRef.current.zoom + delta, transformRef.current.pan);

  useEffect(() => {
    const stage = stageRef.current;
    if (!stage) return;
    const syncStageSize = () => {
      setStageSize({ width: stage.clientWidth, height: stage.clientHeight });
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

  /** Clears local sticky/drag state and releases all remotely held inputs. */
  const releaseInputs = useCallback(() => {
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
    lockKeysSyncedForFocusRef.current = false;
  }, [releaseMouseButtons, sessionController]);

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
      setShowPointerLockHint(locked);
      if (ownsPointerLock && !locked) releaseInputs();
      ownsPointerLock = locked;
    };
    const onPointerLockError = () => {
      if (document.activeElement === stage || document.activeElement === imeInputRef.current) {
        setPointerLockUnsupported(true);
      }
    };
    document.addEventListener('fullscreenchange', onFullscreenChange);
    document.addEventListener('pointerlockchange', onPointerLockChange);
    document.addEventListener('pointerlockerror', onPointerLockError);
    window.addEventListener('mouseup', releaseMouseButtons);
    window.addEventListener('blur', releaseInputs);
    onFullscreenChange();
    setIsPointerLocked(ownsPointerLock);
    setShowPointerLockHint(ownsPointerLock);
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

  useEffect(() => {
    if (sessionEnded) {
      releaseInputs();
      exitPointerLock();
      setCssImmersive(false);
      setImeActive(false);
    }
  }, [exitPointerLock, releaseInputs, sessionEnded]);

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
  const focusRemoteInput = () => {
    const input = imeActive ? imeInputRef.current : stageRef.current;
    input?.focus({ preventScroll: true });
  };

  /** Requests relative mouse input and surfaces browser rejection. */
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
    focusRemoteInput();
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
    if (pressed) {
      focusRemoteInput();
      pressedMouseButtonsRef.current.add(button);
    } else if (!pressedMouseButtonsRef.current.delete(button)) {
      return;
    }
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

  /** Keeps the pointer-lock chord local and forwards ordinary key repeats. */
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

  /** Begins a touch sequence or upgrades it to a two-finger gesture (scoped to stage touches). */
  const handleTouchStart = (e: React.TouchEvent<HTMLDivElement>) => {
    const touches = e.targetTouches.length > 0 ? e.targetTouches : e.touches;
    if (!sessionController || touches.length === 0) return;
    const previous = touchTrackRef.current;
    window.clearTimeout(previous?.longPressTimer);
    const { point, distance } = measureTouches(touches);
    const track: TouchTrack = {
      start: point,
      last: point,
      moved: previous?.moved ?? false,
      fingerCount: touches.length,
      pinch: touches.length >= 2 ? { initialDistance: distance, distance, active: false } : undefined,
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

  /** Forwards one-finger motion against the same video geometry used for clicks (1:1 relative in trackpad mode). */
  const handleTouchMove = (e: React.TouchEvent<HTMLDivElement>) => {
    const track = touchTrackRef.current;
    const stage = stageRef.current;
    const touches = e.targetTouches.length > 0 ? e.targetTouches : e.touches;
    if (!sessionController || !stage || !track || !touches.length || touches.length !== track.fingerCount) return;
    const { point, distance } = measureTouches(touches);
    if (track.pinch) {
      moveTwoFingers(track, point, distance);
    } else {
      const moveThreshold = touchMode === 'trackpad' ? 4 : 8;
      if (Math.hypot(point.x - track.start.x, point.y - track.start.y) > moveThreshold) {
        track.moved = true;
        window.clearTimeout(track.longPressTimer);
      }
      if (touchMode === 'direct') {
        const pos = computeCoords(point.x, point.y);
        lastDirectPointRef.current = pos;
        sessionController.sendMouseMove(pos.x, pos.y);
      } else {
        const box = computeScaledVideoRect(stage.clientWidth, stage.clientHeight, videoWidth, videoHeight, viewScaleMode);
        const next = computeTrackpadCursorStep(
          virtualCursorRef.current,
          point.x - track.last.x,
          point.y - track.last.y,
          box,
          transformRef.current.zoom,
          inputPrefs.pointerSensitivity,
        );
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

  /** Confirms when the control channel accepts a nonempty clipboard draft. */
  const handlePushClipboard = () => {
    if (!sessionController || !clipboardDraft) return;
    if (sessionController.sendClipboard(clipboardDraft)) {
      setClipboardStatus(COPY.remote.clipboardSyncedToHost);
    }
  };

  /** Copies the draft to the local clipboard and reports a permission failure. */
  const handleCopyLocal = async () => {
    if (!clipboardDraft) return;
    try {
      await navigator.clipboard.writeText(clipboardDraft);
      setClipboardStatus(COPY.remote.clipboardCopiedHint);
    } catch {
      setClipboardStatus(COPY.remote.clipboardReadError);
    }
  };

  /** Reads the local clipboard before pushing it to the host. */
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
    const decision = evaluateAdaptiveQuality(current, sample, userTargetRef.current, Date.now());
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
  }, [applyStreamConfig, inputPrefs.adaptiveQuality, monitorIndex, resetAdaptiveQuality,
    sessionController, sessionState, stats, transportMode]);

  /** Keeps manual quality selections as the baseline for later adaptive changes. */
  const applyManualQuality = (target: AdaptiveQualityTarget, monitor: number, profile?:
    Pick<StreamConfig, 'codec' | 'chroma' | 'color_depth' | 'transport_mode'>) => {
    userTargetRef.current = target;
    adaptiveSampleRef.current = stats;
    resetAdaptiveQuality();
    setSessionNotice((current) => current?.message === COPY.remote.adaptiveQualityRecovered ? null : current);
    return applyStreamConfig({
      ...streamConfigRef.current,
      ...profile,
      fps: target.fps, bitrate_kbps: target.bitrateKbps, max_width: target.maxWidth, monitor_index: monitor,
    });
  };

  /** Applies the drawer form, including edits made since the last quick selection. */
  const handleApplyQuality = (e: React.FormEvent) => {
    e.preventDefault();
    const desiredTransport: MediaTransportMode = codec !== 'h264' || chroma === 'yuv444' || colorDepth === 'bit10_hdr10'
      ? 'webcodecs_dc' : 'webrtc_rtp';
    const target = { fps, bitrateKbps, maxWidth };
    if (desiredTransport === 'webcodecs_dc' && clientMediaCaps
      && !isProfileSupportedByClient(clientMediaCaps, codec, chroma, colorDepth)) {
      showWebCodecsFallback();
      applyManualQuality(target, monitorIndex, WEBRTC_PROFILE);
      return;
    }
    if (applyManualQuality(target, monitorIndex, {
      codec, chroma, color_depth: colorDepth, transport_mode: desiredTransport,
    }) && desiredTransport === 'webcodecs_dc') {
      webCodecsFailedRef.current = false;
      setWebCodecsFailed(false);
      setFeatureNotice((notice) => notice?.message === COPY.remote.webCodecsFallbackNotice ? null : notice);
    }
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
    exitLandscape();
    onDisconnect();
  };

  const goDevices = () => {
    exitLandscape();
    onGoDevices();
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
        <button type="button" className="btn btn-primary" onClick={goDevices}>
          {COPY.remote.goDevices}
        </button>
      </div>
    );
  }

  // Host telemetry can report dimensions before the active surface has received a frame.
  const hasVideoFrame = !useWebCodecsCanvas && rtcVideoSize.width > 0;
  const videoBox = computeScaledVideoRect(stageSize.width, stageSize.height, videoWidth, videoHeight, viewScaleMode);
  const clickPoint = () => touchMode === 'direct' ? lastDirectPointRef.current : virtualCursorRef.current;

  const handleMobileMouseButtonChange = useCallback((button: MouseButtonKind, pressed: boolean) => {
    if (!sessionController) return;
    const point = touchMode === 'direct' ? lastDirectPointRef.current : virtualCursorRef.current;
    if (pressed) {
      pressedMouseButtonsRef.current.add(button);
    } else {
      pressedMouseButtonsRef.current.delete(button);
    }
    sessionController.sendMouseButton(button, pressed, point.x, point.y);
  }, [sessionController, touchMode]);

  const handleMobileScrollWheel = useCallback((deltaY: number) => {
    if (!sessionController) return;
    const { deltaX, deltaY: scaledY } = applyWheelPreferences(0, deltaY, 0, inputPrefs);
    sessionController.sendMouseWheel(deltaX, scaledY);
  }, [inputPrefs, sessionController]);

  const showAlwaysVisibleCursor = touchMode === 'trackpad' && !isPointerLocked && !sessionEnded;
  const cursorStyle: React.CSSProperties = stageSize.width > 0 && stageSize.height > 0
    ? {
        left: stageSize.width / 2 + pan.x + (videoBox.left + virtualCursor.x * videoBox.width - stageSize.width / 2) * zoom,
        top: stageSize.height / 2 + pan.y + (videoBox.top + virtualCursor.y * videoBox.height - stageSize.height / 2) * zoom,
      }
    : {
        left: `${virtualCursor.x * 100}%`,
        top: `${virtualCursor.y * 100}%`,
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
            className="mobile-virtual-cursor"
            style={cursorStyle}
            aria-hidden="true"
            data-cursor-shape={remoteCursorShape}
            data-testid="mobile-virtual-cursor"
          >
            <MobileVirtualCursorSvg shape={remoteCursorShape} />
          </div>
        ) : sessionState === 'connected' ? (
          <div className="virtual-cursor" style={cursorStyle} />
        ) : null
      )}

      {!((mediaStream && hasVideoFrame) || hasRawVideoFrame) && (
        <div className="viewport-overlay-center">
          <div className="waiting-radar" aria-hidden="true" />
          <strong style={{ fontSize: 15 }}>{COPY.sessionState[sessionState]}</strong>
          <span style={{ fontSize: 13, color: 'var(--text-secondary)' }}>
            {COPY.remote.waitingVideo}
          </span>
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

          <MobileMouseOverlay
            visible={showFloatingMouse && !sessionEnded}
            onMouseButtonChange={handleMobileMouseButtonChange}
            onScrollWheel={handleMobileScrollWheel}
          />

          <div className="mobile-remote-banners">
            <RemoteAgentTakeoverBanner
              ownershipState={ownershipState}
              agentTask={agentTask}
              isFullscreen={false}
              onHumanTakeover={handleHumanTakeover}
            />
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
            touchMode={touchMode}
            onTouchModeChange={setTouchMode}
            showFloatingMouse={showFloatingMouse}
            onToggleFloatingMouse={setShowFloatingMouse}
            audioMuted={audioMuted}
            onAudioToggle={() => (audioMuted ? unlockAudio() : setAudioMuted(true))}
            privacyActive={privacyActive}
            onPrivacyToggle={sessionState === 'connected' ? togglePrivacy : undefined}
            inputPrefs={inputPrefs}
            onInputPrefChange={onInputPrefChange}
            onMonitorSelect={selectMonitor}
            onPresetSelect={selectPreset}
            onRequestKeyframe={() => sessionController?.requestKeyframe()}
            onOpenDrawer={(drawer) => setDrawerTab(drawer)}
            onGoDevices={goDevices}
            onDisconnect={disconnect}
            stickyModifiers={stickyModifiers}
            onToggleStickyModifier={toggleStickyModifier}
            onSendShortcut={sendShortcut}
            onSendSas={handleSendSas}
            onReleaseInputs={releaseInputs}
            mobileTextDraft={mobileTextDraft}
            onMobileTextDraftChange={setMobileTextDraft}
            onDirectTextSubmit={handleDirectText}
            onMobilePasteText={handleMobilePasteText}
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
                <RemoteDrawers
                  activeDrawer={drawerTab}
                  agent={{
                    connected: sessionState === 'connected' && Boolean(sessionController),
                    ownershipState, agentTask, recentTasks: recentAgentTasks, monitorIndex,
                    onHumanTakeover: handleHumanTakeover,
                    onStart: (request) => sessionController?.startBuiltinAgent(request) ?? false,
                    onCancel: (taskId) => sessionController?.cancelBuiltinAgent(taskId) ?? false,
                    onSetExternalAllowed: (allowed) => sessionController?.setExternalAgentAllowed(allowed) ?? false,
                  }}
                  clipboard={{
                    remoteClipboardNotice, clipboardStatus, clipboardDraft, setClipboardDraft,
                    handlePushClipboard, handleCopyLocal, handleReadLocalAndPush,
                  }}
                  quality={{
                    host, fps, setFps, bitrateKbps, setBitrateKbps, maxWidth, setMaxWidth, monitorIndex, setMonitorDraft,
                    audioVolume, setAudioVolume, useWebCodecsCanvas, codec, setCodec, chroma, setChroma, colorDepth, setColorDepth,
                    virtualDisplayDriver: hostFeatureState?.virtual_display_driver,
                    displayMode, setDisplayMode, sendDisplayCommand, onMatchClientResolution: matchClientResolution,
                    inputPrefs, onInputPrefChange, handleApplyQuality,
                  }}
                  shortcuts={{
                    sendShortcut, releaseInputs, handleSyncLockKeys, handleResetInput,
                    privilegeLevel: hostFeatureState?.privilege_level,
                    handleSendSas, privacyActive, togglePrivacy, featureNotice, mobileTextDraft, setMobileTextDraft,
                    handleDirectText, handleMobilePasteText,
                  }}
                />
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
          onShowDesktop={() => sendShortcut(['MetaLeft', 'KeyD'])}
          onShowTaskView={() => sendShortcut(['MetaLeft', 'Tab'])}
        />
      </div>
    );
  }

  return (
    <div
      ref={workspaceRef}
      className="remote-workspace"
      data-fullscreen={isFullscreen}
      data-immersive={cssImmersive ? 'true' : 'false'}
      style={isFullscreen ? {
        boxSizing: 'border-box',
        ...(cssImmersive
          ? { paddingBlockStart: 'calc(max(4px, env(safe-area-inset-top)) + 40px)' }
          : { backgroundColor: 'var(--bg-canvas)', overflow: 'auto', padding: '44px 8px 8px' }),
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
        compactCollapsible={isCompactViewport}
        defaultCollapsed={isShortLandscape}
        isPointerLocked={isPointerLocked}
        adaptiveDegraded={adaptiveDegraded}
        fullscreenEdgeReveal={inputPrefs.fullscreenEdgeReveal}
        onCollapsedChange={setHudCollapsed}
        audioMuted={audioMuted}
        privacyScreenActive={privacyActive}
        transportMode={transportMode}
        webCodecsFps={webCodecsFps}
        imeActive={imeActive}
        onImeToggle={sessionState === 'connected' ? toggleIme : undefined}
        onPrivacyToggle={sessionState === 'connected' ? togglePrivacy : undefined}
        drawerTab={drawerTab}
        onMonitorSelect={selectMonitor}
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

      {imeActive && (
        <div className="field-hint" role="status">{COPY.remote.imeCaptureActiveHint}</div>
      )}

      <RemoteAgentTakeoverBanner ownershipState={ownershipState} agentTask={agentTask}
        isFullscreen={isFullscreen} onHumanTakeover={handleHumanTakeover} />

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
        <div className="alert-banner" data-tone={sessionNotice.tone ?? 'ok'} role="status">
          <span>{sessionNotice.message}</span>
        </div>
      )}

      {drawerTab !== 'shortcuts' && <RemoteFeatureNotice notice={featureNotice} />}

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

      <div className="remote-body" style={isFullscreen ? { minHeight: 'min(260px, 45dvh)' } : undefined}>
        <div className="remote-stage-layout" style={{ position: 'relative', display: 'flex', flex: 1, minWidth: 0 }}>
          {renderStageMedia(false)}
          {hasStage && (isCompactViewport || (isFullscreen && hudCollapsed)) && (
            <RemoteDraggableBall
              touchMode={touchMode}
              rightClickMode={rightClickMode}
              dragLocked={dragLocked}
              privacyScreenActive={privacyActive}
              onPrivacyToggle={sessionState === 'connected' ? togglePrivacy : undefined}
              onSendSas={handleSendSas}
              onTouchModeToggle={() => setTouchMode((current) => current === 'direct' ? 'trackpad' : 'direct')}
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

        <RemoteDrawers
          activeDrawer={drawerTab}
          agent={{
            connected: sessionState === 'connected' && Boolean(sessionController),
            ownershipState, agentTask, recentTasks: recentAgentTasks, monitorIndex,
            onHumanTakeover: handleHumanTakeover,
            onStart: (request) => sessionController?.startBuiltinAgent(request) ?? false,
            onCancel: (taskId) => sessionController?.cancelBuiltinAgent(taskId) ?? false,
            onSetExternalAllowed: (allowed) => sessionController?.setExternalAgentAllowed(allowed) ?? false,
          }}
          clipboard={{
            remoteClipboardNotice, clipboardStatus, clipboardDraft, setClipboardDraft,
            handlePushClipboard, handleCopyLocal, handleReadLocalAndPush,
          }}
          quality={{
            host, fps, setFps, bitrateKbps, setBitrateKbps, maxWidth, setMaxWidth, monitorIndex, setMonitorDraft,
            audioVolume, setAudioVolume, useWebCodecsCanvas, codec, setCodec, chroma, setChroma, colorDepth, setColorDepth,
            virtualDisplayDriver: hostFeatureState?.virtual_display_driver,
            displayMode, setDisplayMode, sendDisplayCommand, onMatchClientResolution: matchClientResolution,
            inputPrefs, onInputPrefChange, handleApplyQuality,
          }}
          shortcuts={{
            sendShortcut, releaseInputs, handleSyncLockKeys, handleResetInput,
            privilegeLevel: hostFeatureState?.privilege_level,
            handleSendSas, privacyActive, togglePrivacy, featureNotice, mobileTextDraft, setMobileTextDraft,
            handleDirectText, handleMobilePasteText,
          }}
        />
      </div>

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
    </div>
  );
};
