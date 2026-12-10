/**
 * 远程桌面交互视口与控制工作台组件。
 *
 * 职责：
 * - 渲染 WebRTC H.264 视频与 Opus 系统音频流，自动处理 `object-fit: contain` 黑边坐标映射；
 * - 支持桌面端键鼠全功能控制（5 键鼠标、滚轮、标准物理键码、失焦防粘键与全屏）；
 * - 支持手机/平板双触控模式（直触模式 / 虚拟触控板模式）与一键输入法文本粘贴；
 * - 提供实时遥测 HUD（ICE 路径 P2P/TURN、RTT、FPS、分辨率、码率）、画质/显示器调节与双向剪贴板抽屉。
 */

import React, { useEffect, useRef, useState } from 'react';
import {
  Clipboard,
  Copy,
  Hand,
  KeyRound,
  Maximize2,
  Minimize2,
  MousePointer2,
  PhoneOff,
  RefreshCw,
  Send,
  Sliders,
  Volume2,
  VolumeX,
} from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import {
  clampNormalized,
  type HostSummary,
  type MouseButtonKind,
  type StreamConfig,
} from '../../protocol/messages';
import type { ConnectionStats, RemoteSessionController } from '../../rtc/remoteSession';

export type TouchMode = 'direct' | 'trackpad';

interface VideoBox {
  left: number;
  top: number;
  width: number;
  height: number;
}

/**
 * 计算 `object-fit: contain` 下 `<video>` 真实画面渲染矩形，
 * 确保任意窗口比例下点击位置都精确映射到远程桌面 `[0, 1]` 归一化坐标。
 */
export function computeContainedVideoRect(
  containerWidth: number,
  containerHeight: number,
  videoWidth: number,
  videoHeight: number,
): VideoBox {
  if (containerWidth <= 0 || containerHeight <= 0 || videoWidth <= 0 || videoHeight <= 0) {
    return { left: 0, top: 0, width: Math.max(1, containerWidth), height: Math.max(1, containerHeight) };
  }
  const containerRatio = containerWidth / containerHeight;
  const videoRatio = videoWidth / videoHeight;
  if (containerRatio > videoRatio) {
    const height = containerHeight;
    const width = height * videoRatio;
    return { left: (containerWidth - width) / 2, top: 0, width, height };
  }
  const width = containerWidth;
  const height = width / videoRatio;
  return { left: 0, top: (containerHeight - height) / 2, width, height };
}

/** 将客户端指针坐标 `(clientX, clientY)` 转换为 `<video>` 实际画面内的归一化坐标。 */
export function clientPointToNormalized(
  clientX: number,
  clientY: number,
  elementRect: DOMRect,
  videoWidth: number,
  videoHeight: number,
): { x: number; y: number } {
  const box = computeContainedVideoRect(
    elementRect.width,
    elementRect.height,
    videoWidth,
    videoHeight,
  );
  const localX = clientX - elementRect.left - box.left;
  const localY = clientY - elementRect.top - box.top;
  return {
    x: clampNormalized(localX / box.width),
    y: clampNormalized(localY / box.height),
  };
}

/** 将浏览器鼠标按键编号转换为远程输入协议使用的名称。 */
function browserButtonToKind(button: number): MouseButtonKind {
  switch (button) {
    case 0:
      return 'left';
    case 1:
      return 'middle';
    case 2:
      return 'right';
    case 3:
      return 'back';
    case 4:
      return 'forward';
    default:
      return 'left';
  }
}

const QUICK_SHORTCUTS: Array<{ label: string; codes: string[] }> = [
  { label: 'Win', codes: ['MetaLeft'] },
  { label: 'Alt+Tab', codes: ['AltLeft', 'Tab'] },
  { label: 'Win+D', codes: ['MetaLeft', 'KeyD'] },
  { label: 'Ctrl+C', codes: ['ControlLeft', 'KeyC'] },
  { label: 'Ctrl+V', codes: ['ControlLeft', 'KeyV'] },
  { label: COPY.remote.shortcutTaskManager, codes: ['ControlLeft', 'ShiftLeft', 'Escape'] },
  { label: 'Esc', codes: ['Escape'] },
];

interface RemoteViewportProps {
  host: HostSummary | null;
  sessionState: 'idle' | 'authenticating' | 'negotiating' | 'connected' | 'failed' | 'closed';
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

/** 渲染远程媒体、遥测与控制工具，通过可用会话转发键鼠和触控输入。 */
export const RemoteViewport: React.FC<RemoteViewportProps> = ({
  host,
  sessionState,
  sessionController,
  mediaStream,
  stats,
  remoteClipboardText,
  remoteClipboardNotice,
  defaultStreamConfig,
  errorMessage,
  onGoDevices,
  onDisconnect,
}) => {
  const stageRef = useRef<HTMLDivElement | null>(null);
  const videoRef = useRef<HTMLVideoElement | null>(null);
  const lastMoveSentAtRef = useRef<number>(0);

  const [audioMuted, setAudioMuted] = useState(false);
  const [audioVolume, setAudioVolume] = useState(0.85);
  const [audioBlocked, setAudioBlocked] = useState(false);
  const [isFullscreen, setIsFullscreen] = useState(false);
  const [drawerTab, setDrawerTab] = useState<'none' | 'clipboard' | 'quality' | 'shortcuts'>('none');
  const [touchMode, setTouchMode] = useState<TouchMode>('direct');
  const [dragLocked, setDragLocked] = useState(false);

  // 虚拟触控板光标状态（0..1 归一化坐标）
  const [virtualCursor, setVirtualCursor] = useState<{ x: number; y: number }>({ x: 0.5, y: 0.5 });
  const touchTrackRef = useRef<{
    lastX: number;
    lastY: number;
    startX: number;
    startY: number;
    moved: boolean;
    fingerCount: number;
    longPressTimer: number | null;
  }>({
    lastX: 0,
    lastY: 0,
    startX: 0,
    startY: 0,
    moved: false,
    fingerCount: 0,
    longPressTimer: null,
  });

  // 剪贴板面板状态
  const [clipboardDraft, setClipboardDraft] = useState('');
  const [clipboardStatus, setClipboardStatus] = useState<string | null>(null);
  const [mobileTextDraft, setMobileTextDraft] = useState('');

  // 画质参数表单状态
  const [fps, setFps] = useState(defaultStreamConfig.fps);
  const [bitrateKbps, setBitrateKbps] = useState(defaultStreamConfig.bitrate_kbps);
  const [maxWidth, setMaxWidth] = useState(defaultStreamConfig.max_width ?? 1920);
  const [monitorIndex, setMonitorIndex] = useState(defaultStreamConfig.monitor_index ?? 0);

  useEffect(() => {
    if (remoteClipboardText) {
      setClipboardDraft(remoteClipboardText);
    }
  }, [remoteClipboardText]);

  useEffect(() => {
    const video = videoRef.current;
    if (!video) return;
    if (!mediaStream) {
      video.srcObject = null;
      return;
    }
    video.srcObject = mediaStream;
    video.volume = audioVolume;
    video.muted = audioMuted;
    video
      .play()
      .then(() => setAudioBlocked(false))
      .catch(() => {
        // 浏览器阻止带音频自动播放时，自动先静音启播并提示用户一键解锁声音
        video.muted = true;
        setAudioMuted(true);
        setAudioBlocked(true);
        video.play().catch(() => undefined);
      });
  }, [mediaStream]);

  useEffect(() => {
    const video = videoRef.current;
    if (!video) return;
    video.muted = audioMuted;
    video.volume = audioVolume;
  }, [audioMuted, audioVolume]);

  useEffect(() => {
    const onFsChange = () => {
      setIsFullscreen(Boolean(document.fullscreenElement));
    };
    const onWindowBlur = () => {
      sessionController?.releaseAllKeys();
    };
    document.addEventListener('fullscreenchange', onFsChange);
    window.addEventListener('blur', onWindowBlur);
    return () => {
      document.removeEventListener('fullscreenchange', onFsChange);
      window.removeEventListener('blur', onWindowBlur);
    };
  }, [sessionController]);

  // 绑定非被动滚轮事件，避免远程滚动触发外层页面滚动
  useEffect(() => {
    const el = stageRef.current;
    if (!el || !sessionController) return;
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      sessionController.sendMouseWheel(e.deltaX, e.deltaY);
    };
    el.addEventListener('wheel', onWheel, { passive: false });
    return () => el.removeEventListener('wheel', onWheel);
  }, [sessionController]);

  /** 基于媒体实际画面映射指针坐标，视频节点缺失时回退到中心。 */
  const computeCoords = (clientX: number, clientY: number) => {
    const video = videoRef.current;
    if (!video) return { x: 0.5, y: 0.5 };
    const rect = video.getBoundingClientRect();
    return clientPointToNormalized(
      clientX,
      clientY,
      rect,
      video.videoWidth || stats?.videoWidth || 1920,
      video.videoHeight || stats?.videoHeight || 1080,
    );
  };

  /** 限制高频移动事件的发送速率，并转发归一化坐标。 */
  const handleMouseMove = (e: React.MouseEvent<HTMLDivElement>) => {
    if (!sessionController) return;
    const now = performance.now();
    // 120Hz 发送节流，兼顾丝滑跟手与 DataChannel 带宽
    if (now - lastMoveSentAtRef.current < 8) return;
    lastMoveSentAtRef.current = now;
    const { x, y } = computeCoords(e.clientX, e.clientY);
    sessionController.sendMouseMove(x, y);
  };

  /** 聚焦视口，并将按下事件与点击位置一并发送。 */
  const handleMouseDown = (e: React.MouseEvent<HTMLDivElement>) => {
    if (!sessionController) return;
    e.preventDefault();
    stageRef.current?.focus();
    const { x, y } = computeCoords(e.clientX, e.clientY);
    sessionController.sendMouseButton(browserButtonToKind(e.button), true, x, y);
  };

  /** 将释放事件与当前指针位置一并发送。 */
  const handleMouseUp = (e: React.MouseEvent<HTMLDivElement>) => {
    if (!sessionController) return;
    e.preventDefault();
    const { x, y } = computeCoords(e.clientX, e.clientY);
    sessionController.sendMouseButton(browserButtonToKind(e.button), false, x, y);
  };

  /** 拦截视口内的默认快捷键，仅发送首次物理按键按下事件。 */
  const handleKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (!sessionController) return;
    e.preventDefault();
    if (!e.repeat) {
      sessionController.sendKeyEvent(e.code, true);
    }
  };

  /** 转发物理键释放，防止远端保持按下状态。 */
  const handleKeyUp = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (!sessionController) return;
    e.preventDefault();
    sessionController.sendKeyEvent(e.code, false);
  };

  /** 取消尚未触发的长按右键计时器。 */
  const clearTouchLongPress = () => {
    if (touchTrackRef.current.longPressTimer !== null) {
      window.clearTimeout(touchTrackRef.current.longPressTimer);
      touchTrackRef.current.longPressTimer = null;
    }
  };

  /** 记录手势起点与指头数，直触单指长按时模拟右击。 */
  const handleTouchStart = (e: React.TouchEvent<HTMLDivElement>) => {
    if (!sessionController || e.touches.length === 0) return;
    clearTouchLongPress();
    const t = e.touches[0];
    touchTrackRef.current = {
      lastX: t.clientX,
      lastY: t.clientY,
      startX: t.clientX,
      startY: t.clientY,
      moved: false,
      fingerCount: e.touches.length,
      longPressTimer: null,
    };

    if (touchMode === 'direct' && e.touches.length === 1) {
      const { x, y } = computeCoords(t.clientX, t.clientY);
      sessionController.sendMouseMove(x, y);
      touchTrackRef.current.longPressTimer = window.setTimeout(() => {
        if (!touchTrackRef.current.moved) {
          sessionController.sendMouseButton('right', true, x, y);
          sessionController.sendMouseButton('right', false, x, y);
          touchTrackRef.current.moved = true;
        }
      }, 450);
    }
  };

  /** 区分直触移动、触控板相对移动和双指滚动。 */
  const handleTouchMove = (e: React.TouchEvent<HTMLDivElement>) => {
    if (!sessionController || e.touches.length === 0) return;
    const t = e.touches[0];
    const dx = t.clientX - touchTrackRef.current.lastX;
    const dy = t.clientY - touchTrackRef.current.lastY;
    if (
      Math.hypot(t.clientX - touchTrackRef.current.startX, t.clientY - touchTrackRef.current.startY) >
      8
    ) {
      touchTrackRef.current.moved = true;
      clearTouchLongPress();
    }
    touchTrackRef.current.lastX = t.clientX;
    touchTrackRef.current.lastY = t.clientY;

    // 双指滑动映射为滚轮滚动
    if (e.touches.length >= 2) {
      sessionController.sendMouseWheel(-dx * 2.5, -dy * 2.5);
      return;
    }

    if (touchMode === 'direct') {
      const { x, y } = computeCoords(t.clientX, t.clientY);
      sessionController.sendMouseMove(x, y);
    } else {
      const el = stageRef.current;
      const w = el?.clientWidth || 800;
      const h = el?.clientHeight || 450;
      setVirtualCursor((prev) => {
        const next = {
          x: clampNormalized(prev.x + (dx * 1.35) / w),
          y: clampNormalized(prev.y + (dy * 1.35) / h),
        };
        sessionController.sendMouseMove(next.x, next.y);
        return next;
      });
    }
  };

  /** 将未发生移动的单指和双指点按分别转换为左击和右击。 */
  const handleTouchEnd = () => {
    if (!sessionController) return;
    clearTouchLongPress();
    const { moved, fingerCount, startX, startY } = touchTrackRef.current;
    if (!moved) {
      if (fingerCount >= 2) {
        const pos =
          touchMode === 'direct' ? computeCoords(startX, startY) : virtualCursor;
        sessionController.sendMouseButton('right', true, pos.x, pos.y);
        sessionController.sendMouseButton('right', false, pos.x, pos.y);
      } else if (fingerCount === 1) {
        const pos =
          touchMode === 'direct' ? computeCoords(startX, startY) : virtualCursor;
        sessionController.sendMouseButton('left', true, pos.x, pos.y);
        sessionController.sendMouseButton('left', false, pos.x, pos.y);
      }
    }
  };

  /** 请求进入或退出全屏，忽略浏览器拒绝或缺少支持。 */
  const toggleFullscreen = () => {
    const el = stageRef.current;
    if (!el) return;
    if (!document.fullscreenElement) {
      el.requestFullscreen?.().catch(() => undefined);
    } else {
      document.exitFullscreen?.().catch(() => undefined);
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

  /** 先发送输入法文本，再延迟发送远程粘贴快捷键。 */
  const handleMobilePasteText = () => {
    if (!sessionController || !mobileTextDraft) return;
    sessionController.sendClipboard(mobileTextDraft);
    window.setTimeout(() => {
      sessionController.sendShortcut(['ControlLeft', 'KeyV']);
    }, 60);
    setMobileTextDraft('');
  };

  /** 将当前画质、显示器和音频配置提交给已有会话。 */
  const handleApplyQuality = (e: React.FormEvent) => {
    e.preventDefault();
    if (!sessionController) return;
    sessionController.updateStreamConfig({
      fps,
      bitrate_kbps: bitrateKbps,
      max_width: maxWidth,
      monitor_index: monitorIndex,
      audio_enabled: !audioMuted,
    });
  };

  /** 同步切换触控板拖拽状态和远程鼠标左键状态。 */
  const toggleDragLock = () => {
    if (!sessionController) return;
    const next = !dragLocked;
    setDragLocked(next);
    sessionController.sendMouseButton('left', next, virtualCursor.x, virtualCursor.y);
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

  const iceTone =
    stats?.icePath === 'host' || stats?.icePath === 'srflx' || stats?.icePath === 'prflx'
      ? 'ok'
      : stats?.icePath === 'relay'
        ? 'warn'
        : 'accent';

  const hasVideoFrame = (stats?.videoWidth ?? 0) > 0 || (videoRef.current?.videoWidth ?? 0) > 0;

  return (
    <div className="remote-workspace">
      <div className="remote-toolbar">
        <div className="remote-toolbar-group">
          <strong>{host?.display_name ?? host?.host_id ?? COPY.remote.pageTitle}</strong>
          <span className="pill" data-tone={sessionState === 'connected' ? 'ok' : 'warn'}>
            {COPY.sessionState[sessionState]}
          </span>
          <span className="pill" data-tone={iceTone} data-testid="ice-path-pill">
            {COPY.icePath[stats?.icePath ?? 'unknown']}
          </span>
          <span className="pill mono" data-testid="telemetry-pill">
            {stats?.rttMs != null ? `${stats.rttMs} ms` : '-- ms'} · {stats?.videoFps ?? 0} FPS ·{' '}
            {stats?.videoWidth ?? 0}×{stats?.videoHeight ?? 0} · {stats?.bitrateKbps ?? 0} kbps
          </span>
          {stats?.hostTelemetry?.encoder && (
            <span className="pill mono">{stats.hostTelemetry.encoder}</span>
          )}
        </div>

        <div className="remote-toolbar-group">
          <button
            type="button"
            className="btn btn-sm"
            onClick={() => (audioMuted ? unlockAudio() : setAudioMuted(true))}
            aria-label={audioMuted ? COPY.remote.audioOff : COPY.remote.audioOn}
          >
            {audioMuted ? <VolumeX size={15} /> : <Volume2 size={15} />}
            <span>{audioMuted ? COPY.remote.audioOff : COPY.remote.audioOn}</span>
          </button>

          <button
            type="button"
            className="btn btn-sm"
            onClick={() => setDrawerTab((t) => (t === 'clipboard' ? 'none' : 'clipboard'))}
          >
            <Clipboard size={15} />
            <span>{COPY.remote.clipboardTitle}</span>
          </button>

          <button
            type="button"
            className="btn btn-sm"
            onClick={() => setDrawerTab((t) => (t === 'quality' ? 'none' : 'quality'))}
          >
            <Sliders size={15} />
            <span>{COPY.remote.qualityTitle}</span>
          </button>

          <button
            type="button"
            className="btn btn-sm"
            onClick={() => setDrawerTab((t) => (t === 'shortcuts' ? 'none' : 'shortcuts'))}
          >
            <KeyRound size={15} />
            <span>{COPY.remote.shortcutsTitle}</span>
          </button>

          <button
            type="button"
            className="btn btn-sm"
            onClick={() => sessionController?.requestKeyframe()}
            title={COPY.remote.requestKeyframe}
          >
            <RefreshCw size={15} />
          </button>

          <button type="button" className="btn btn-sm" onClick={toggleFullscreen}>
            {isFullscreen ? <Minimize2 size={15} /> : <Maximize2 size={15} />}
            <span>{isFullscreen ? COPY.remote.exitFullscreen : COPY.remote.fullscreen}</span>
          </button>

          <button type="button" className="btn btn-sm btn-danger" onClick={onDisconnect}>
            <PhoneOff size={15} />
            <span>{COPY.remote.disconnect}</span>
          </button>
        </div>
      </div>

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

      <div className="remote-body">
        <div
          ref={stageRef}
          className="viewport-stage"
          tabIndex={0}
          onMouseMove={handleMouseMove}
          onMouseDown={handleMouseDown}
          onMouseUp={handleMouseUp}
          onContextMenu={(e) => e.preventDefault()}
          onKeyDown={handleKeyDown}
          onKeyUp={handleKeyUp}
          onTouchStart={handleTouchStart}
          onTouchMove={handleTouchMove}
          onTouchEnd={handleTouchEnd}
          data-testid="remote-viewport"
        >
          <video
            ref={videoRef}
            className="viewport-video"
            autoPlay
            playsInline
            data-testid="remote-video"
          />

          {touchMode === 'trackpad' && sessionState === 'connected' && (
            <div
              className="virtual-cursor"
              style={{
                left: `${virtualCursor.x * 100}%`,
                top: `${virtualCursor.y * 100}%`,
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
                    max={12000}
                    step={400}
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
                      onChange={(e) => setMonitorIndex(Number(e.target.value))}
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
                      onClick={() => sessionController?.sendShortcut(sc.codes)}
                    >
                      {sc.label}
                    </button>
                  ))}
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => sessionController?.releaseAllKeys()}
                  >
                    {COPY.remote.releaseKeys}
                  </button>
                </div>

                <div className="form-stack" style={{ marginTop: 8 }}>
                  <input
                    className="input"
                    value={mobileTextDraft}
                    onChange={(e) => setMobileTextDraft(e.target.value)}
                    placeholder={COPY.remote.sendTextPlaceholder}
                  />
                  <button
                    type="button"
                    className="btn btn-sm btn-primary"
                    onClick={handleMobilePasteText}
                  >
                    {COPY.remote.sendAndPaste}
                  </button>
                </div>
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
          {touchMode === 'trackpad' && (
            <span className="field-hint" style={{ marginTop: 0 }}>
              {COPY.remote.touchPadHint}
            </span>
          )}
        </div>

        <div className="remote-toolbar-group">
          <button
            type="button"
            className="btn btn-sm"
            onClick={() => {
              sessionController?.sendMouseButton('left', true, virtualCursor.x, virtualCursor.y);
              sessionController?.sendMouseButton('left', false, virtualCursor.x, virtualCursor.y);
            }}
          >
            {COPY.remote.leftClick}
          </button>
          <button
            type="button"
            className="btn btn-sm"
            onClick={() => {
              sessionController?.sendMouseButton('right', true, virtualCursor.x, virtualCursor.y);
              sessionController?.sendMouseButton('right', false, virtualCursor.x, virtualCursor.y);
            }}
          >
            {COPY.remote.rightClick}
          </button>
          <button
            type="button"
            className="btn btn-sm"
            onClick={() => {
              sessionController?.sendMouseButton('middle', true, virtualCursor.x, virtualCursor.y);
              sessionController?.sendMouseButton('middle', false, virtualCursor.x, virtualCursor.y);
            }}
          >
            {COPY.remote.middleClick}
          </button>
          <button
            type="button"
            className={dragLocked ? 'btn btn-sm btn-primary' : 'btn btn-sm'}
            onClick={toggleDragLock}
          >
            {COPY.remote.dragLock}
          </button>
        </div>
      </div>
    </div>
  );
};
