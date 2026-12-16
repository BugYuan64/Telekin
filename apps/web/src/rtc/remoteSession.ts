/**
 * 浏览器侧 WebRTC 远程会话控制器。
 *
 * 职责：
 * - 创建并管理 `RTCPeerConnection`，协商 H.264 视频轨、Opus 音频轨与数据通道；
 * - 缓存远端在 `setRemoteDescription` 前到达的 Trickle ICE 候选；
 * - 周期采集 `getStats()`（FPS、分辨率、码率、丢包、RTT 与 ICE 路径类型 P2P/TURN）；
 * - 提供输入、画质调节、远端系统功能和剪贴板同步接口，并重组原始媒体帧。
 */

import { COPY } from '../copy/zhCN';
import { MediaFrameAssembler, type AssembledMediaFrame } from '../media/MediaFrameAssembler';
import {
  CONTROL_CHANNEL_LABEL,
  FILE_CHANNEL_LABEL,
  MAX_TOUCH_POINTS,
  MEDIA_CHANNEL_LABEL,
  MEDIA_KEYFRAME_CHANNEL_LABEL,
  POINTER_CHANNEL_LABEL,
  clampNormalized,
  type AgentActionOutcome,
  type AgentActionRequest,
  type AgentReportSnapshot,
  type AgentTaskReport,
  type BuiltinAgentTaskRequest,
  type ClipboardSyncPayload,
  type ControlMessage,
  type ControlOwnershipState,
  type CursorShapeKind,
  type FeatureActionResult,
  type FileConflictPolicy,
  type GamepadState,
  type HostFeatureState,
  type HostTelemetry,
  type IceServerConfig,
  type MouseButtonKind,
  type PointerMessage,
  type RemoteCursorState,
  type SessionConsentState,
  type StreamConfig,
  type TouchEventPhase,
  type TouchPoint,
  type VirtualDisplayCommand,
} from '../protocol/messages';

const FILE_CHUNK_SIZE_BYTES = 32 * 1024;
const FILE_CHANNEL_HIGH_WATER_BYTES = 512 * 1024;
const FILE_CHANNEL_LOW_WATER_BYTES = 128 * 1024;
const FILE_OFFER_TIMEOUT_MS = 15_000;
const FILE_DRAIN_POLL_MS = 12;
const FILE_PROGRESS_EMIT_INTERVAL_MS = 80;
const POINTER_CHANNEL_HIGH_WATER_BYTES = 8192;
const POINTER_CHANNEL_LOW_WATER_BYTES = 4096;
const POINTER_DRAIN_FALLBACK_MS = 16;
const TOUCH_RADIUS_MAX_PX = 200;
const fileIdEncoder = new TextEncoder();

/** 清洗并裁剪多点触控帧：上限 10 点、按触点 ID 去重、归一化坐标与可选压感/半径合法化。 */
function sanitizeTouchPoints(points: readonly TouchPoint[]): TouchPoint[] {
  if (!Array.isArray(points) || points.length === 0) return [];
  const seen = new Set<number>();
  const sanitized: TouchPoint[] = [];
  for (const point of points) {
    if (sanitized.length >= MAX_TOUCH_POINTS) break;
    if (!point || !Number.isFinite(point.id)) continue;
    const id = Math.trunc(point.id) >>> 0;
    if (seen.has(id)) continue;
    seen.add(id);
    const clean: TouchPoint = {
      id,
      x: clampNormalized(point.x),
      y: clampNormalized(point.y),
    };
    if (typeof point.pressure === 'number' && Number.isFinite(point.pressure) && point.pressure > 0) {
      clean.pressure = Math.min(1, point.pressure);
    }
    if (typeof point.radius_x === 'number' && Number.isFinite(point.radius_x)) {
      clean.radius_x = Math.min(TOUCH_RADIUS_MAX_PX, Math.max(0, point.radius_x));
    }
    if (typeof point.radius_y === 'number' && Number.isFinite(point.radius_y)) {
      clean.radius_y = Math.min(TOUCH_RADIUS_MAX_PX, Math.max(0, point.radius_y));
    }
    sanitized.push(clean);
  }
  return sanitized;
}

export type FileTransferStatus =
  | 'offering'
  | 'transferring'
  | 'paused'
  | 'completed'
  | 'skipped'
  | 'cancelled'
  | 'error';

export interface FileTransferItem {
  transferId: string;
  fileName: string;
  resolvedName?: string;
  fileSize: number;
  bytesSent: number;
  status: FileTransferStatus;
  speedBps: number;
  savedPath?: string;
  receiveDir?: string;
  error?: string;
}

export type SendableFile =
  | File
  | {
      name: string;
      size: number;
      slice: (start: number, end: number) => Blob | { arrayBuffer(): Promise<ArrayBuffer> };
    };

type FileOfferOutcome =
  | { kind: 'accepted'; offset: number }
  | { kind: 'completed'; skipped: boolean }
  | { kind: 'error'; reason: string }
  | { kind: 'cancelled' };

interface PendingFileOffer {
  resolve: (outcome: FileOfferOutcome) => void;
  timer: ReturnType<typeof setTimeout>;
}

/**
 * 编码 `file_transfer` DataChannel 二进制分片帧，与 Rust 端严格对齐：
 * `[u16 LE id_len][id_utf8][u64 LE offset][chunk]`。
 */
export function encodeFileChunkPacket(
  transferId: string,
  offset: number,
  chunk: Uint8Array,
): Uint8Array<ArrayBuffer> {
  const idBytes = fileIdEncoder.encode(transferId);
  if (idBytes.byteLength === 0 || idBytes.byteLength > 0xffff) {
    throw new RangeError(`Invalid transferId byte length: ${idBytes.byteLength}`);
  }
  const packet = new Uint8Array(2 + idBytes.byteLength + 8 + chunk.byteLength);
  const view = new DataView(packet.buffer, packet.byteOffset, packet.byteLength);
  view.setUint16(0, idBytes.byteLength, true);
  packet.set(idBytes, 2);
  const safeOffset = Number.isFinite(offset) && offset >= 0 ? Math.trunc(offset) : 0;
  view.setBigUint64(2 + idBytes.byteLength, BigInt(safeOffset), true);
  packet.set(chunk, 2 + idBytes.byteLength + 8);
  return packet;
}

export type IcePathKind = 'host' | 'srflx' | 'prflx' | 'relay' | 'unknown';

export interface ConnectionStats {
  connectionState: RTCPeerConnectionState;
  iceState: RTCIceConnectionState;
  icePath: IcePathKind;
  rttMs: number | null;
  videoFps: number;
  videoWidth: number;
  videoHeight: number;
  bitrateKbps: number;
  packetsLost: number;
  packetsLostDelta: number;
  hostTelemetry: HostTelemetry | null;
}

export interface RemoteSessionCallbacks {
  onSendOffer: (sessionId: string, sdp: string) => void;
  onSendIceCandidate: (
    sessionId: string,
    candidate: string,
    sdpMid: string | null,
    sdpMlineIndex: number | null,
  ) => void;
  onMediaStream: (stream: MediaStream) => void;
  onStats: (stats: ConnectionStats) => void;
  onClipboardFromHost: (text: string, seq: number) => void;
  onClipboardPayloadFromHost?: (payload: ClipboardSyncPayload, seq: number) => void;
  onDataChannelReady: () => void;
  onConnectionClosed: (reason: string) => void;
  onNegotiationSlow?: (iceState: RTCIceConnectionState) => void;
}

/** 持有单个 RTC 连接，向调用方回传媒体、状态、剪贴板与信令事件。 */
export class RemoteSessionController {
  public readonly sessionId: string;
  private readonly pc: RTCPeerConnection;
  private readonly pointerChannel: RTCDataChannel;
  private readonly controlChannel: RTCDataChannel;
  private inputSeq = 0;
  private pendingAbsMove: Extract<PointerMessage, { type: 'mouse_move' }> | null = null;
  private pendingRelMove: Extract<PointerMessage, { type: 'mouse_move_relative' }> | null = null;
  private pendingWheel: Extract<PointerMessage, { type: 'mouse_wheel' }> | null = null;
  private pendingTouchMove: Extract<PointerMessage, { type: 'touch_move' }> | null = null;
  private readonly pendingGamepads = new Map<number, Extract<PointerMessage, { type: 'gamepad_state' }>>();
  private pointerFlushTimer: ReturnType<typeof setTimeout> | null = null;
  private lastCursorState: RemoteCursorState | null = null;
  private cursorStateListener: ((state: RemoteCursorState) => void) | null = null;
  private readonly mediaKeyChannel: RTCDataChannel;
  private readonly mediaChannel: RTCDataChannel;
  private readonly fileChannel: RTCDataChannel;
  private readonly mediaAssembler = new MediaFrameAssembler();
  private readonly remoteStream: MediaStream;
  private readonly callbacks: RemoteSessionCallbacks;
  private readonly pendingRemoteCandidates: RTCIceCandidateInit[] = [];
  private remoteDescriptionReady = false;
  private negotiationTimer: number | null = null;
  private statsTimer: number | null = null;
  private lastVideoBytes = 0;
  private lastPacketsLost = 0;
  private lastStatsTimestamp = 0;
  private lastHostTelemetry: HostTelemetry | null = null;
  private lastFeatureState: HostFeatureState | null = null;
  private lastCursorShape: CursorShapeKind = 'default';
  private lastOwnershipState: ControlOwnershipState | null = null;
  private lastAgentSnapshot: Omit<AgentReportSnapshot, 'ownership'> | null = null;
  private lastConsentState: SessionConsentState | null = null;
  private cursorShapeListener: ((shape: CursorShapeKind) => void) | null = null;
  private featureStateListener: ((state: HostFeatureState) => void) | null = null;
  private featureResultListener: ((result: FeatureActionResult) => void) | null = null;
  private ownershipListener: ((state: ControlOwnershipState) => void) | null = null;
  private agentTaskListener: ((report: AgentTaskReport) => void) | null = null;
  private agentSnapshotListener: ((snapshot: AgentReportSnapshot) => void) | null = null;
  private agentOutcomeListener: ((outcome: AgentActionOutcome) => void) | null = null;
  private rawMediaFrameListener: ((frame: AssembledMediaFrame) => void) | null = null;
  private consentStateListener: ((state: SessionConsentState) => void) | null = null;
  private fileTransferListener: ((items: FileTransferItem[]) => void) | null = null;
  private gamepadRumbleListener: ((rumble: { slot: number; large_motor: number; small_motor: number }) => void) | null = null;
  private readonly fileTransfers = new Map<string, FileTransferItem>();
  private readonly activeFileSources = new Map<string, SendableFile>();
  private readonly activeFilePumps = new Map<string, number>();
  private readonly pendingFileOffers = new Map<string, PendingFileOffer>();
  private readonly fileDrainWaiters = new Set<() => void>();
  private fileTransferSeq = 0;
  private filePumpSeq = 0;
  private controlRttMs: number | null = null;
  private clipboardSeq = 0;
  private disposed = false;

  /** 根据会话 ID 和 ICE 配置创建接收端连接与数据通道，初始化失败时抛出浏览器异常。 */
  constructor(
    sessionId: string,
    iceServers: IceServerConfig[],
    callbacks: RemoteSessionCallbacks,
  ) {
    this.sessionId = sessionId;
    this.callbacks = callbacks;
    this.remoteStream = new MediaStream();

    this.pc = new RTCPeerConnection({
      iceServers: iceServers.map((s) => ({
        urls: s.urls,
        username: s.username,
        credential: s.credential,
      })),
    });

    // 显式声明仅接收音视频轨，确保浏览器生成的 SDP Offer 携带视频与音频媒体行
    this.pc.addTransceiver('video', { direction: 'recvonly' });
    this.pc.addTransceiver('audio', { direction: 'recvonly' });

    // 指针通道采用无序零重传，保证高频率光标移动不被旧包队头阻塞
    this.pointerChannel = this.pc.createDataChannel(POINTER_CHANNEL_LABEL, {
      ordered: false,
      maxRetransmits: 0,
    });

    // 控制通道采用可靠有序传输，确保按键、点击、剪贴板与画质设置准确送达
    this.controlChannel = this.pc.createDataChannel(CONTROL_CHANNEL_LABEL, {
      ordered: true,
    });

    // 原始媒体分片允许乱序到达，避免重传阻塞后续视频帧。
    this.mediaChannel = this.pc.createDataChannel(MEDIA_CHANNEL_LABEL, {
      ordered: false,
      maxRetransmits: 2,
    });
    this.mediaChannel.binaryType = 'arraybuffer';
    this.mediaKeyChannel = this.pc.createDataChannel(MEDIA_KEYFRAME_CHANNEL_LABEL, {
      ordered: true,
    });
    this.mediaKeyChannel.binaryType = 'arraybuffer';

    // 文件传输通道采用可靠有序二进制传输，避免与控制指令争抢顺序并支持背压流控。
    this.fileChannel = this.pc.createDataChannel(FILE_CHANNEL_LABEL, {
      ordered: true,
    });
    this.fileChannel.binaryType = 'arraybuffer';

    this.bindPeerEvents();
    this.bindChannelEvents();
  }

  /** 创建并转发 SDP Offer，协商失败或 SDP 为空时拒绝 Promise。 */
  public async startOffer(): Promise<void> {
    if (this.disposed) return;
    this.clearNegotiationTimer();
    this.negotiationTimer = window.setTimeout(() => {
      this.negotiationTimer = null;
      const iceState = this.pc.iceConnectionState;
      if (!this.disposed && iceState !== 'connected' && iceState !== 'completed') {
        this.callbacks.onNegotiationSlow?.(iceState);
      }
    }, 18_000);

    try {
      const offer = await this.pc.createOffer();
      if (this.disposed) return;
      await this.pc.setLocalDescription(offer);
      if (this.disposed) return;
      if (!offer.sdp) {
        throw new Error(COPY.remote.offerEmptyError);
      }
      this.callbacks.onSendOffer(this.sessionId, offer.sdp);
      this.startStatsLoop();
    } catch (error) {
      this.clearNegotiationTimer();
      throw error;
    }
  }

  /** 应用 SDP Answer 并补放候选，SDP 失败时拒绝 Promise，单条候选错误可忽略。 */
  public async handleRemoteAnswer(sdp: string): Promise<void> {
    if (this.disposed) return;
    await this.pc.setRemoteDescription({ type: 'answer', sdp });
    this.remoteDescriptionReady = true;
    while (this.pendingRemoteCandidates.length > 0) {
      const candidate = this.pendingRemoteCandidates.shift();
      if (candidate) {
        await this.pc.addIceCandidate(candidate).catch(() => undefined);
      }
    }
  }

  /** 接收远端 ICE 候选，在远端 SDP 就绪前暂存，并忽略无法应用的候选。 */
  public async addRemoteIceCandidate(
    candidate: string,
    sdpMid?: string | null,
    sdpMlineIndex?: number | null,
  ): Promise<void> {
    if (this.disposed || !candidate) return;
    const init: RTCIceCandidateInit = {
      candidate,
      sdpMid: sdpMid ?? undefined,
      sdpMLineIndex: sdpMlineIndex ?? undefined,
    };
    if (!this.remoteDescriptionReady) {
      this.pendingRemoteCandidates.push(init);
      return;
    }
    await this.pc.addIceCandidate(init).catch(() => undefined);
  }

  /** 发送归一化光标位置 `(0..1, 0..1)`。 */
  public sendMouseMove(x: number, y: number): void {
    this.sendPointer({
      type: 'mouse_move',
      seq: this.nextInputSeq(),
      x: clampNormalized(x),
      y: clampNormalized(y),
    });
  }

  /** 发送指针锁定模式下的相对鼠标像素位移增量 `(dx, dy)`。 */
  public sendMouseMoveRelative(dx: number, dy: number): void {
    if (!Number.isFinite(dx) || !Number.isFinite(dy)) return;
    if (dx === 0 && dy === 0) return;
    this.sendPointer({
      type: 'mouse_move_relative',
      seq: this.nextInputSeq(),
      dx,
      dy,
    });
  }

  /** 发送滚轮增量。 */
  public sendMouseWheel(deltaX: number, deltaY: number): void {
    this.sendPointer({
      type: 'mouse_wheel',
      delta_x: Number.isFinite(deltaX) ? deltaX : 0,
      delta_y: Number.isFinite(deltaY) ? deltaY : 0,
    });
  }

  /** 发送鼠标按键按下/抬起，可选附带坐标以保证触控点击先落点再触发。 */
  public sendMouseButton(
    button: MouseButtonKind,
    pressed: boolean,
    x?: number,
    y?: number,
  ): void {
    this.flushPendingPointerIfReady();
    this.sendControl({
      type: 'mouse_button',
      seq: this.nextInputSeq(),
      button,
      pressed,
      ...(typeof x === 'number' && typeof y === 'number'
        ? { x: clampNormalized(x), y: clampNormalized(y) }
        : {}),
    });
  }

  /** 通过低延迟无序指针通道发送高频多点触控移动帧（空触点列表忽略）。 */
  public sendTouchMove(points: TouchPoint[]): void {
    const sanitized = sanitizeTouchPoints(points);
    if (sanitized.length === 0) return;
    this.sendPointer({
      type: 'touch_move',
      seq: this.nextInputSeq(),
      points: sanitized,
    });
  }

  /**
   * 发送多点触控生命周期事件：
   * - `move` 走低延迟 `pointer` 通道；
   * - `down` / `up` / `cancel` 走可靠有序 `control` 通道，避免触点粘连；
   * - 仅 `up` 与 `cancel` 允许空触点数组（用于释放/取消全部触点）。
   */
  public sendTouchEvent(phase: TouchEventPhase, points: TouchPoint[]): boolean {
    const sanitized = sanitizeTouchPoints(points);
    if (phase === 'move') {
      if (sanitized.length === 0) return false;
      this.sendTouchMove(sanitized);
      return this.pointerChannel.readyState === 'open' && !this.disposed;
    }
    if (sanitized.length === 0 && phase !== 'cancel' && phase !== 'up') {
      return false;
    }
    this.flushPendingPointerIfReady();
    return this.sendControl({
      type: 'touch_event',
      seq: this.nextInputSeq(),
      phase,
      points: sanitized,
    });
  }

  /** 发送标准 `KeyboardEvent.code` 按键事件。 */
  public sendKeyEvent(code: string, pressed: boolean): void {
    if (!code) return;
    this.flushPendingPointerIfReady();
    this.sendControl({ type: 'key_event', code, pressed });
  }

  /** 通知被控端立即释放全部按住的按键。 */
  public releaseAllKeys(): void {
    this.sendControl({ type: 'release_all_keys' });
  }

  /** 发送组合快捷键。 */
  public sendShortcut(codes: string[]): void {
    if (codes.length === 0) return;
    this.sendControl({ type: 'shortcut', codes });
  }

  /** 向远端系统直接注入 Unicode 文本（不覆盖远端剪贴板）。 */
  public sendTextInput(text: string): boolean {
    if (!text) return false;
    return this.sendControl({ type: 'text_input', text });
  }

  /** 同步大小写/数字/滚动锁定键状态至远端 Windows。 */
  public sendLockKeysSync(capsLock: boolean, numLock: boolean, scrollLock: boolean): boolean {
    return this.sendControl({
      type: 'lock_keys_sync',
      caps_lock: capsLock,
      num_lock: numLock,
      scroll_lock: scrollLock,
    });
  }

  /** 注册远端 Windows 光标形态变更监听器，供视口即时同步 CSS 光标。 */
  public setCursorShapeListener(listener: ((shape: CursorShapeKind) => void) | null): void {
    this.cursorShapeListener = listener;
    listener?.(this.lastCursorShape);
  }

  private nextInputSeq(): number {
    this.inputSeq = this.inputSeq >= 0xffff_ffff ? 1 : this.inputSeq + 1;
    return this.inputSeq;
  }

  public setCursorStateListener(listener: ((state: RemoteCursorState) => void) | null): void {
    this.cursorStateListener = listener;
    if (this.lastCursorState) listener?.(this.lastCursorState);
  }

  /** 推送富文本或图片剪贴板负载至被控端 Windows 剪贴板。 */
  public sendClipboardPayload(payload: ClipboardSyncPayload): boolean {
    this.clipboardSeq += 1;
    return this.sendControl({
      type: 'clipboard_sync',
      text: payload.text,
      seq: this.clipboardSeq,
      source: 'client',
      ...(payload.html ? { html: payload.html } : {}),
      ...(payload.image_png_base64 ? { image_png_base64: payload.image_png_base64 } : {}),
    });
  }

  /** 推送文本至被控端 Windows 剪贴板。 */
  public sendClipboard(text: string): boolean {
    return this.sendClipboardPayload({ text });
  }

  /** 通知被控端挂载或卸载指定槽位的虚拟游戏手柄。 */
  public sendGamepadConnect(slot: number, connected: boolean): boolean {
    return this.sendControl({ type: 'gamepad_connect', slot, connected });
  }

  /** 通过低延迟指针通道发送高频游戏手柄状态帧。 */
  public sendGamepadState(state: GamepadState): void {
    this.sendPointer({
      type: 'gamepad_state',
      ...state,
      seq: this.nextInputSeq(),
    });
  }

  /** 注册或注销来自被控端的游戏手柄震动反馈监听器。 */
  public setGamepadRumbleListener(
    listener: ((rumble: { slot: number; large_motor: number; small_motor: number }) => void) | null,
  ): void {
    this.gamepadRumbleListener = listener;
  }

  /** 请求被控端重新枚举音频输出与虚拟声卡设备列表。 */
  public refreshAudioDevices(): boolean {
    return this.sendControl({ type: 'refresh_audio_devices' });
  }

  /** 运行时调整被控端帧率、码率、分辨率上限、显示器或音频开关。 */
  public updateStreamConfig(config: StreamConfig): boolean {
    return this.sendControl({
      type: 'stream_config',
      ...config,
    });
  }

  /** 主动请求被控端立即发送 H.264 关键帧。 */
  public requestKeyframe(): boolean {
    return this.sendControl({ type: 'request_keyframe' });
  }

  /** Requests human control over the current session. */
  public requestHumanTakeover(): boolean {
    return this.sendControl({ type: 'request_human_takeover' });
  }

  public startBuiltinAgent(request: BuiltinAgentTaskRequest): boolean {
    return this.sendControl({ type: 'builtin_agent_start', request });
  }

  public cancelBuiltinAgent(taskId?: string): boolean {
    return this.sendControl({ type: 'builtin_agent_cancel', task_id: taskId });
  }

  public setExternalAgentAllowed(allowed: boolean): boolean {
    return this.sendControl({ type: 'set_external_agent_allowed', allowed });
  }

  public requestAgentSnapshot(): boolean {
    return this.sendControl({ type: 'request_agent_snapshot' });
  }

  /** Forwards an agent action to the host for execution. */
  public sendAgentAction(request: AgentActionRequest): boolean {
    return this.sendControl({ type: 'agent_action', request });
  }

  /** 请求被控端发送 Windows 安全注意序列。 */
  public sendSas(): boolean {
    return this.sendControl({ type: 'send_sas' });
  }

  /** 请求被控端打开或关闭隐私屏。 */
  public setPrivacyScreen(enabled: boolean): boolean {
    return this.sendControl({ type: 'set_privacy_screen', enabled });
  }

  /** 将虚拟显示器操作交给被控端执行。 */
  public sendVirtualDisplayCommand(command: VirtualDisplayCommand): boolean {
    return this.sendControl({ type: 'virtual_display_control', command });
  }

  /** Registers a feature listener and replays the last host snapshot. */
  public setFeatureStateListener(listener: ((state: HostFeatureState) => void) | null): void {
    this.featureStateListener = listener;
    if (this.lastFeatureState !== null) listener?.(this.lastFeatureState);
  }

  /** Registers an ownership listener and replays the last host snapshot. */
  public setOwnershipListener(listener: ((state: ControlOwnershipState) => void) | null): void {
    this.ownershipListener = listener;
    if (this.lastOwnershipState !== null) listener?.(this.lastOwnershipState);
  }

  public setAgentTaskListener(listener: ((report: AgentTaskReport) => void) | null): void {
    this.agentTaskListener = listener;
    const report = this.lastAgentSnapshot?.active_task ?? this.lastAgentSnapshot?.recent_tasks[0];
    if (report) listener?.(report);
  }

  public setAgentSnapshotListener(listener: ((snapshot: AgentReportSnapshot) => void) | null): void {
    this.agentSnapshotListener = listener;
    this.emitAgentSnapshot();
  }

  /** Subscribes to new agent action outcomes for the current view. */
  public setAgentOutcomeListener(listener: ((outcome: AgentActionOutcome) => void) | null): void {
    this.agentOutcomeListener = listener;
  }

  /** 注册或注销远端功能操作结果监听器。 */
  public setFeatureResultListener(listener: ((result: FeatureActionResult) => void) | null): void {
    this.featureResultListener = listener;
  }

  /** 注册或注销完整编码帧监听器。 */
  public setRawMediaFrameListener(listener: ((frame: AssembledMediaFrame) => void) | null): void {
    this.rawMediaFrameListener = listener;
  }

  /** 注册被控端接入同意状态监听器，并立即回放最近一条状态快照。 */
  public setConsentStateListener(listener: ((state: SessionConsentState) => void) | null): void {
    this.consentStateListener = listener;
    if (this.lastConsentState !== null) {
      listener?.(this.lastConsentState);
    }
  }

  /** 注册文件传输队列监听器，并立即回放当前传输列表。 */
  public setFileTransferListener(listener: ((items: FileTransferItem[]) => void) | null): void {
    this.fileTransferListener = listener;
    listener?.(this.snapshotFileTransfers());
  }

  /**
   * 发起端到端文件传输：先通过控制通道发送 offer 并等待被控端确认，
   * 再通过 `file_transfer` 可靠二进制通道按 32 KiB 分片背压流式推送。
   */
  public async sendFile(
    file: SendableFile,
    conflictPolicy: FileConflictPolicy = 'rename',
  ): Promise<string> {
    this.fileTransferSeq += 1;
    const transferId = `ft-${Date.now()}-${this.fileTransferSeq}`;
    const fileSize = Number.isFinite(file.size) && file.size > 0 ? Math.trunc(file.size) : 0;
    const item: FileTransferItem = {
      transferId,
      fileName: file.name,
      fileSize,
      bytesSent: 0,
      status: 'offering',
      speedBps: 0,
    };
    this.fileTransfers.set(transferId, item);
    this.activeFileSources.set(transferId, file);
    this.emitFileTransfers();

    if (this.disposed) {
      item.status = 'cancelled';
      this.activeFileSources.delete(transferId);
      this.emitFileTransfers();
      return transferId;
    }

    const offerPromise = this.awaitFileOffer(transferId);
    const offerSent = this.sendControl({
      type: 'file_transfer_offer',
      transfer_id: transferId,
      file_name: file.name,
      file_size: fileSize,
      conflict_policy: conflictPolicy,
    });
    if (!offerSent) {
      item.status = 'error';
      item.error = '控制通道未就绪';
      item.speedBps = 0;
      this.activeFileSources.delete(transferId);
      this.resolvePendingFileOffer(transferId, { kind: 'error', reason: item.error });
      this.emitFileTransfers();
      return transferId;
    }

    const offerOutcome = await offerPromise;
    if (offerOutcome.kind !== 'accepted') {
      this.activeFileSources.delete(transferId);
      return transferId;
    }

    if (this.disposed || item.status !== 'transferring') {
      return transferId;
    }

    await this.pumpFileChunks(transferId, file, offerOutcome.offset);
    return transferId;
  }

  /** 从指定字节偏移量按 32 KiB 分片背压流式推送文件内容。 */
  private async pumpFileChunks(
    transferId: string,
    file: SendableFile,
    startOffset: number,
  ): Promise<void> {
    const item = this.fileTransfers.get(transferId);
    if (!item || this.disposed || item.status !== 'transferring') {
      return;
    }

    const token = ++this.filePumpSeq;
    this.activeFilePumps.set(transferId, token);

    const fileSize = item.fileSize;
    let offset = Math.max(0, Math.min(fileSize, Number.isFinite(startOffset) ? Math.trunc(startOffset) : 0));
    const initialOffset = offset;
    const startedAtMs = Date.now();
    let lastEmitAtMs = 0;

    const isPumpActive = () =>
      !this.disposed &&
      item.status === 'transferring' &&
      this.activeFilePumps.get(transferId) === token;

    try {
      if (fileSize === 0) {
        if (this.fileChannel.readyState !== 'open') {
          item.status = 'error';
          item.error = '文件传输通道未就绪';
          item.speedBps = 0;
          this.activeFileSources.delete(transferId);
          this.emitFileTransfers();
          return;
        }
        this.fileChannel.send(encodeFileChunkPacket(transferId, 0, new Uint8Array(0)));
        this.emitFileTransfers();
        return;
      }

      while (offset < fileSize) {
        if (!isPumpActive()) {
          return;
        }
        if (this.fileChannel.readyState !== 'open') {
          item.status = 'error';
          item.error = '文件传输通道已关闭';
          item.speedBps = 0;
          this.activeFileSources.delete(transferId);
          this.emitFileTransfers();
          return;
        }

        while (
          isPumpActive() &&
          this.fileChannel.readyState === 'open' &&
          (this.fileChannel.bufferedAmount ?? 0) > FILE_CHANNEL_HIGH_WATER_BYTES
        ) {
          await this.waitForFileChannelDrain();
        }

        if (!isPumpActive()) {
          return;
        }
        if (this.fileChannel.readyState !== 'open') {
          item.status = 'error';
          item.error = '文件传输通道已关闭';
          item.speedBps = 0;
          this.activeFileSources.delete(transferId);
          this.emitFileTransfers();
          return;
        }

        const end = Math.min(fileSize, offset + FILE_CHUNK_SIZE_BYTES);
        const buffer = await file.slice(offset, end).arrayBuffer();
        if (!isPumpActive()) {
          return;
        }
        if (this.fileChannel.readyState !== 'open') {
          item.status = 'error';
          item.error = '文件传输通道已关闭';
          item.speedBps = 0;
          this.activeFileSources.delete(transferId);
          this.emitFileTransfers();
          return;
        }

        const chunk = new Uint8Array(buffer);
        if (chunk.byteLength === 0) {
          item.status = 'error';
          item.error = '读取文件分片失败';
          item.speedBps = 0;
          this.activeFileSources.delete(transferId);
          this.emitFileTransfers();
          return;
        }

        const packet = encodeFileChunkPacket(transferId, offset, chunk);
        this.fileChannel.send(packet);
        offset += chunk.byteLength;
        item.bytesSent = offset;

        const nowMs = Date.now();
        const elapsedSec = Math.max(0.05, (nowMs - startedAtMs) / 1000);
        item.speedBps = Math.round((offset - initialOffset) / elapsedSec);

        if (
          offset >= fileSize ||
          lastEmitAtMs === 0 ||
          nowMs - lastEmitAtMs >= FILE_PROGRESS_EMIT_INTERVAL_MS
        ) {
          lastEmitAtMs = nowMs;
          this.emitFileTransfers();
        }
      }
    } catch (error) {
      if (isPumpActive()) {
        item.status = 'error';
        item.error = error instanceof Error ? error.message : String(error);
        item.speedBps = 0;
        this.activeFileSources.delete(transferId);
        this.emitFileTransfers();
      }
    } finally {
      if (this.activeFilePumps.get(transferId) === token) {
        this.activeFilePumps.delete(transferId);
      }
    }
  }

  /** 暂停正在传输中的文件任务，并通知被控端保留当前已落盘字节。 */
  public pauseFileTransfer(transferId: string): boolean {
    if (this.disposed) return false;
    const item = this.fileTransfers.get(transferId);
    if (!item || item.status !== 'transferring') return false;
    item.status = 'paused';
    item.speedBps = 0;
    this.activeFilePumps.delete(transferId);
    this.flushFileDrainWaiters();
    this.sendControl({ type: 'file_transfer_pause', transfer_id: transferId });
    this.emitFileTransfers();
    return true;
  }

  /** 请求恢复已暂停的文件传输，待被控端返回权威偏移量后继续分片推送。 */
  public resumeFileTransfer(transferId: string): boolean {
    if (this.disposed) return false;
    const item = this.fileTransfers.get(transferId);
    if (!item || item.status !== 'paused' || !this.activeFileSources.has(transferId)) {
      return false;
    }
    return this.sendControl({ type: 'file_transfer_resume', transfer_id: transferId });
  }

  /** 取消进行中的文件传输并通知被控端清理临时 `.part` 文件。 */
  public cancelFileTransfer(transferId: string): void {
    const item = this.fileTransfers.get(transferId);
    if (!item) return;
    if (
      item.status === 'completed' ||
      item.status === 'skipped' ||
      item.status === 'cancelled' ||
      item.status === 'error'
    ) {
      return;
    }
    item.status = 'cancelled';
    item.speedBps = 0;
    this.activeFileSources.delete(transferId);
    this.activeFilePumps.delete(transferId);
    this.resolvePendingFileOffer(transferId, { kind: 'cancelled' });
    this.flushFileDrainWaiters();
    this.sendControl({ type: 'file_transfer_cancel', transfer_id: transferId });
    this.emitFileTransfers();
  }

  /** 清除已完成、已跳过、已取消或失败的历史文件传输项。 */
  public clearFinishedFileTransfers(): void {
    let removed = false;
    for (const [transferId, item] of this.fileTransfers) {
      if (item.status !== 'offering' && item.status !== 'transferring' && item.status !== 'paused') {
        this.fileTransfers.delete(transferId);
        this.activeFileSources.delete(transferId);
        removed = true;
      }
    }
    if (removed) {
      this.emitFileTransfers();
    }
  }

  /** 清理监听器和媒体缓存，并释放连接与定时采集器。 */
  public dispose(): void {
    if (this.disposed) return;
    this.releaseAllKeys();
    this.disposed = true;
    for (const [transferId, pending] of this.pendingFileOffers) {
      globalThis.clearTimeout(pending.timer);
      pending.resolve({ kind: 'cancelled' });
      this.pendingFileOffers.delete(transferId);
    }
    for (const item of this.fileTransfers.values()) {
      if (item.status === 'offering' || item.status === 'transferring' || item.status === 'paused') {
        item.status = 'cancelled';
        item.speedBps = 0;
      }
    }
    this.activeFileSources.clear();
    this.activeFilePumps.clear();
    this.flushFileDrainWaiters();
    this.cursorShapeListener = null;
    this.featureStateListener = null;
    this.featureResultListener = null;
    this.ownershipListener = null;
    this.agentTaskListener = null;
    this.agentSnapshotListener = null;
    this.lastAgentSnapshot = null;
    this.lastOwnershipState = null;
    this.lastConsentState = null;
    this.consentStateListener = null;
    this.fileTransferListener = null;
    this.gamepadRumbleListener = null;
    this.agentOutcomeListener = null;
    this.rawMediaFrameListener = null;
    this.pc.onicecandidate = null;
    this.pc.ontrack = null;
    this.pc.onconnectionstatechange = null;
    this.pc.oniceconnectionstatechange = null;
    this.controlChannel.onopen = null;
    this.controlChannel.onmessage = null;
    this.pointerChannel.onmessage = null;
    this.pointerChannel.onbufferedamountlow = null;
    this.clearPendingPointer();
    this.cursorStateListener = null;
    this.lastCursorState = null;
    this.mediaChannel.onmessage = null;
    this.mediaKeyChannel.onmessage = null;
    this.fileChannel.onmessage = null;
    this.fileChannel.onbufferedamountlow = null;
    this.mediaAssembler.reset();
    this.clearNegotiationTimer();
    if (this.statsTimer !== null) {
      window.clearInterval(this.statsTimer);
      this.statsTimer = null;
    }
    try {
      this.pointerChannel.close();
      this.controlChannel.close();
      this.mediaChannel.close();
      this.mediaKeyChannel.close();
      this.fileChannel.close();
      this.pc.close();
    } catch {
      // 忽略已关闭资源的清理异常
    }
  }

  /** 清除尚未触发的协商耗时提示。 */
  private clearNegotiationTimer(): void {
    if (this.negotiationTimer === null) return;
    window.clearTimeout(this.negotiationTimer);
    this.negotiationTimer = null;
  }

  /** 清理尚未冲刷的指针待发消息与兜底定时器。 */
  private clearPointerFlushTimer(): void {
    if (this.pointerFlushTimer === null) return;
    globalThis.clearTimeout(this.pointerFlushTimer);
    this.pointerFlushTimer = null;
  }

  private hasPendingPointer(): boolean {
    return (
      this.pendingAbsMove !== null ||
      this.pendingRelMove !== null ||
      this.pendingWheel !== null ||
      this.pendingTouchMove !== null ||
      this.pendingGamepads.size > 0
    );
  }

  private clearPendingPointer(): void {
    this.pendingAbsMove = null;
    this.pendingRelMove = null;
    this.pendingWheel = null;
    this.pendingTouchMove = null;
    this.pendingGamepads.clear();
    this.clearPointerFlushTimer();
  }

  private coalescePendingPointer(message: PointerMessage): void {
    switch (message.type) {
      case 'mouse_move':
        this.pendingAbsMove = message;
        this.pendingRelMove = null;
        break;
      case 'mouse_move_relative':
        if (this.pendingRelMove) {
          this.pendingRelMove = {
            type: 'mouse_move_relative',
            seq: message.seq,
            dx: this.pendingRelMove.dx + message.dx,
            dy: this.pendingRelMove.dy + message.dy,
          };
        } else {
          this.pendingRelMove = message;
        }
        break;
      case 'mouse_wheel':
        if (this.pendingWheel) {
          this.pendingWheel = {
            type: 'mouse_wheel',
            delta_x: this.pendingWheel.delta_x + message.delta_x,
            delta_y: this.pendingWheel.delta_y + message.delta_y,
          };
        } else {
          this.pendingWheel = message;
        }
        break;
      case 'touch_move':
        this.pendingTouchMove = message;
        break;
      case 'gamepad_state':
        this.pendingGamepads.set(message.slot, message);
        break;
      case 'cursor_state':
        break;
    }
  }

  private sendPointerRaw(message: PointerMessage): boolean {
    try {
      this.pointerChannel.send(JSON.stringify(message));
      return true;
    } catch {
      // 忽略关闭瞬间的发送失败
      return false;
    }
  }

  private flushPendingPointerIfReady(): void {
    if (
      !this.disposed &&
      this.pointerChannel.readyState === 'open' &&
      this.hasPendingPointer() &&
      (this.pointerChannel.bufferedAmount ?? 0) <= POINTER_CHANNEL_HIGH_WATER_BYTES
    ) {
      this.flushPendingPointer();
    }
  }

  /** 在指针通道出现背压时安排缓冲排空冲刷（事件驱动 + 16ms 兜底定时器）。 */
  private schedulePointerFlush(): void {
    try {
      this.pointerChannel.bufferedAmountLowThreshold = POINTER_CHANNEL_LOW_WATER_BYTES;
    } catch {
      // 部分测试替身或浏览器环境可能限制写入阈值。
    }
    if (this.pointerFlushTimer !== null) return;
    this.pointerFlushTimer = globalThis.setTimeout(() => {
      this.pointerFlushTimer = null;
      this.flushPendingPointer();
    }, POINTER_DRAIN_FALLBACK_MS);
  }

  /** 缓冲排空后按序补发各类型待发指针消息，保证最终光标落点、滚轮、触控与手柄帧永不丢失。 */
  private flushPendingPointer(): void {
    if (this.disposed || this.pointerChannel.readyState !== 'open') {
      this.clearPendingPointer();
      return;
    }
    if (!this.hasPendingPointer()) {
      this.clearPointerFlushTimer();
      return;
    }

    const canSend = () =>
      !this.disposed &&
      this.pointerChannel.readyState === 'open' &&
      (this.pointerChannel.bufferedAmount ?? 0) <= POINTER_CHANNEL_HIGH_WATER_BYTES;

    const sendSlot = (msg: PointerMessage): boolean => {
      if (this.sendPointerRaw(msg)) return true;
      if (this.disposed || this.pointerChannel.readyState !== 'open') {
        this.clearPendingPointer();
      }
      return false;
    };

    if (this.pendingAbsMove) {
      if (!canSend()) {
        this.schedulePointerFlush();
        return;
      }
      const msg = this.pendingAbsMove;
      this.pendingAbsMove = null;
      if (!sendSlot(msg)) return;
    }

    if (this.pendingRelMove) {
      if (!canSend()) {
        this.schedulePointerFlush();
        return;
      }
      const msg = this.pendingRelMove;
      this.pendingRelMove = null;
      if (!sendSlot(msg)) return;
    }

    if (this.pendingWheel) {
      if (!canSend()) {
        this.schedulePointerFlush();
        return;
      }
      const msg = this.pendingWheel;
      this.pendingWheel = null;
      if (!sendSlot(msg)) return;
    }

    if (this.pendingTouchMove) {
      if (!canSend()) {
        this.schedulePointerFlush();
        return;
      }
      const msg = this.pendingTouchMove;
      this.pendingTouchMove = null;
      if (!sendSlot(msg)) return;
    }

    for (const [slot, msg] of this.pendingGamepads) {
      if (!canSend()) {
        this.schedulePointerFlush();
        return;
      }
      this.pendingGamepads.delete(slot);
      if (!sendSlot(msg)) return;
    }

    if (!this.hasPendingPointer()) {
      this.clearPointerFlushTimer();
    }
  }

  /** 通过低延迟通道发送指针帧；缓冲积压时按类型分槽合批，排空后按序补发。 */
  private sendPointer(message: PointerMessage): void {
    if (this.disposed || this.pointerChannel.readyState !== 'open') return;
    if ((this.pointerChannel.bufferedAmount ?? 0) > POINTER_CHANNEL_HIGH_WATER_BYTES) {
      this.coalescePendingPointer(message);
      this.schedulePointerFlush();
      return;
    }

    if (this.hasPendingPointer()) {
      if (message.type === 'mouse_move') {
        // 新绝对位置直接覆盖旧待发绝对与相对位移，无需先发旧坐标。
        this.pendingAbsMove = null;
        this.pendingRelMove = null;
        this.flushPendingPointer();
        if ((this.pointerChannel.bufferedAmount ?? 0) > POINTER_CHANNEL_HIGH_WATER_BYTES) {
          this.pendingAbsMove = message;
          this.schedulePointerFlush();
          return;
        }
      } else {
        this.coalescePendingPointer(message);
        this.flushPendingPointer();
        return;
      }
    }

    this.sendPointerRaw(message);
  }

  /** 通过可靠通道排队发送控制帧，连接已释放或通道未就绪时返回 false。 */
  private sendControl(message: ControlMessage): boolean {
    if (this.disposed || this.controlChannel.readyState !== 'open') return false;
    try {
      this.controlChannel.send(JSON.stringify(message));
      return true;
    } catch {
      // Sending can fail if the channel closes or its send buffer fills.
      return false;
    }
  }

  /** 转发本地 ICE 候选、合并远端媒体轨，并报告终止状态。 */
  private bindPeerEvents(): void {
    this.pc.onicecandidate = (event) => {
      if (this.disposed || !event.candidate || !event.candidate.candidate) return;
      this.callbacks.onSendIceCandidate(
        this.sessionId,
        event.candidate.candidate,
        event.candidate.sdpMid,
        event.candidate.sdpMLineIndex,
      );
    };

    this.pc.ontrack = (event) => {
      if (this.disposed) return;
      const receiver = event.receiver as (RTCRtpReceiver & {
        jitterBufferTarget?: number | null;
        playoutDelayHint?: number;
      }) | undefined;
      if (receiver) {
        try {
          if ('jitterBufferTarget' in receiver) receiver.jitterBufferTarget = 0;
          if ('playoutDelayHint' in receiver) receiver.playoutDelayHint = 0;
        } catch {
          // Ignore unsupported browser implementations.
        }
      }
      if (event.streams && event.streams[0]) {
        event.streams[0].getTracks().forEach((track) => {
          if (!this.remoteStream.getTrackById(track.id)) {
            this.remoteStream.addTrack(track);
          }
        });
      } else if (!this.remoteStream.getTrackById(event.track.id)) {
        this.remoteStream.addTrack(event.track);
      }
      this.callbacks.onMediaStream(new MediaStream(this.remoteStream.getTracks()));
    };

    this.pc.onconnectionstatechange = () => {
      if (this.disposed) return;
      this.emitQuickStats();
      if (this.pc.connectionState === 'connected') this.clearNegotiationTimer();
      if (this.pc.iceConnectionState === 'failed') return;
      if (this.pc.connectionState === 'failed' || this.pc.connectionState === 'closed') {
        this.callbacks.onConnectionClosed(COPY.remote.rtcStateClosed(this.pc.connectionState));
      }
    };

    this.pc.oniceconnectionstatechange = () => {
      if (this.disposed) return;
      const iceState = this.pc.iceConnectionState;
      if (iceState === 'connected' || iceState === 'completed' || iceState === 'failed') {
        this.clearNegotiationTimer();
      }
      if (iceState === 'failed') {
        this.callbacks.onConnectionClosed(COPY.remote.iceFailedHint);
        return;
      }
      this.emitQuickStats();
    };
  }

  /** 处理控制消息及原始媒体分片，向监听器交付完整帧。 */
  private bindChannelEvents(): void {
    this.controlChannel.onopen = () => {
      if (this.disposed) return;
      this.callbacks.onDataChannelReady();
      this.requestKeyframe();
      this.requestAgentSnapshot();
    };

    try {
      this.pointerChannel.bufferedAmountLowThreshold = POINTER_CHANNEL_LOW_WATER_BYTES;
    } catch {
      // 部分测试替身或浏览器环境可能限制写入阈值。
    }
    this.pointerChannel.onbufferedamountlow = () => {
      this.flushPendingPointer();
    };

    this.pointerChannel.onmessage = ({ data }) => {
      if (this.disposed || typeof data !== 'string') return;
      let msg: PointerMessage;
      try {
        msg = JSON.parse(data);
      } catch {
        return;
      }
      if (msg?.type !== 'cursor_state' || !Number.isFinite(msg.x) || !Number.isFinite(msg.y)
        || typeof msg.shape !== 'string' || typeof msg.visible !== 'boolean') return;
      const { x, y, shape, visible } = msg;
      this.lastCursorState = { x, y, shape, visible };
      this.cursorStateListener?.(this.lastCursorState);
      if (shape !== this.lastCursorShape) {
        this.lastCursorShape = shape;
        this.cursorShapeListener?.(shape);
      }
    };

    const handleMediaChunk = ({ data }: MessageEvent) => {
      if (this.disposed || !(data instanceof ArrayBuffer || data instanceof Uint8Array)) return;
      const frame = this.mediaAssembler.pushChunk(data);
      if (frame) this.rawMediaFrameListener?.(frame);
    };

    this.mediaChannel.onmessage = handleMediaChunk;
    this.mediaKeyChannel.onmessage = handleMediaChunk;
    this.fileChannel.onbufferedamountlow = () => {
      this.flushFileDrainWaiters();
    };

    this.controlChannel.onmessage = (event) => {
      if (this.disposed || typeof event.data !== 'string') return;
      try {
        const msg = JSON.parse(event.data) as ControlMessage;
        if (msg.type === 'clipboard_sync' && msg.source === 'host') {
          this.callbacks.onClipboardPayloadFromHost?.(
            {
              text: msg.text,
              html: msg.html,
              image_png_base64: msg.image_png_base64,
            },
            msg.seq,
          );
          this.callbacks.onClipboardFromHost(msg.text, msg.seq);
        } else if (msg.type === 'host_telemetry') {
          this.lastHostTelemetry = {
            capture_fps: msg.capture_fps,
            encode_fps: msg.encode_fps,
            encoder: msg.encoder,
            width: msg.width,
            height: msg.height,
            monitor_index: msg.monitor_index,
            audio_active: msg.audio_active,
            bitrate_kbps: msg.bitrate_kbps,
          };
        } else if (msg.type === 'cursor_shape') {
          this.lastCursorShape = msg.shape;
          this.cursorShapeListener?.(msg.shape);
        } else if (msg.type === 'host_feature_state') {
          const { type: _type, ...state } = msg;
          this.lastFeatureState = state;
          this.featureStateListener?.(state);
        } else if (msg.type === 'control_ownership_changed') {
          const { type: _type, ...state } = msg;
          this.lastOwnershipState = state;
          this.ownershipListener?.(state);
          this.emitAgentSnapshot();
        } else if (msg.type === 'agent_task_update') {
          const { type: _type, ...report } = msg;
          this.recordAgentTask(report);
        } else if (msg.type === 'agent_report_snapshot') {
          const { ownership, active_task, recent_tasks } = msg;
          this.lastOwnershipState = ownership;
          this.lastAgentSnapshot = {
            active_task,
            recent_tasks: [...recent_tasks].sort((first, second) => second.updated_at_ms - first.updated_at_ms),
          };
          this.ownershipListener?.(ownership);
          this.emitAgentSnapshot();
        } else if (msg.type === 'agent_action_outcome') {
          const { type: _type, ...outcome } = msg;
          this.agentOutcomeListener?.(outcome);
        } else if (msg.type === 'feature_action_result') {
          const { type: _type, ...result } = msg;
          this.featureResultListener?.(result);
        } else if (msg.type === 'session_consent_state') {
          const { type: _type, ...state } = msg;
          this.lastConsentState = state;
          this.consentStateListener?.(state);
        } else if (msg.type === 'file_transfer_accept') {
          const item = this.fileTransfers.get(msg.transfer_id);
          const wasPaused = item?.status === 'paused';
          const hadPendingOffer = this.pendingFileOffers.has(msg.transfer_id);
          if (item && item.status !== 'cancelled' && item.status !== 'completed' && item.status !== 'skipped' && item.status !== 'error') {
            if (msg.resolved_name) item.resolvedName = msg.resolved_name;
            if (msg.receive_dir) item.receiveDir = msg.receive_dir;
            item.bytesSent = Math.max(0, Math.min(item.fileSize, msg.offset));
            item.status = 'transferring';
            this.emitFileTransfers();
          }
          this.resolvePendingFileOffer(msg.transfer_id, { kind: 'accepted', offset: msg.offset });
          if (wasPaused && !hadPendingOffer) {
            this.handleFileResume(msg.transfer_id, msg.offset);
          }
        } else if (msg.type === 'file_transfer_paused') {
          const item = this.fileTransfers.get(msg.transfer_id);
          if (
            item &&
            item.status !== 'completed' &&
            item.status !== 'skipped' &&
            item.status !== 'cancelled' &&
            item.status !== 'error'
          ) {
            item.bytesSent = Math.max(0, Math.min(item.fileSize, msg.offset));
            item.status = 'paused';
            item.speedBps = 0;
            this.activeFilePumps.delete(msg.transfer_id);
            this.flushFileDrainWaiters();
            this.emitFileTransfers();
          }
        } else if (msg.type === 'file_transfer_complete') {
          const item = this.fileTransfers.get(msg.transfer_id);
          if (item && item.status !== 'cancelled') {
            item.status = msg.skipped ? 'skipped' : 'completed';
            item.savedPath = msg.saved_path;
            item.bytesSent = msg.skipped ? item.bytesSent : Math.max(item.bytesSent, msg.bytes_written);
            item.speedBps = 0;
            this.emitFileTransfers();
          }
          this.activeFileSources.delete(msg.transfer_id);
          this.activeFilePumps.delete(msg.transfer_id);
          this.resolvePendingFileOffer(msg.transfer_id, { kind: 'completed', skipped: Boolean(msg.skipped) });
        } else if (msg.type === 'file_transfer_error') {
          const item = this.fileTransfers.get(msg.transfer_id);
          if (item && item.status !== 'cancelled') {
            item.status = 'error';
            item.error = msg.reason;
            item.speedBps = 0;
            this.emitFileTransfers();
          }
          this.activeFileSources.delete(msg.transfer_id);
          this.activeFilePumps.delete(msg.transfer_id);
          this.resolvePendingFileOffer(msg.transfer_id, { kind: 'error', reason: msg.reason });
        } else if (msg.type === 'file_transfer_cancel') {
          const item = this.fileTransfers.get(msg.transfer_id);
          if (item && (item.status === 'offering' || item.status === 'transferring' || item.status === 'paused')) {
            item.status = 'cancelled';
            item.speedBps = 0;
            this.emitFileTransfers();
          }
          this.activeFileSources.delete(msg.transfer_id);
          this.activeFilePumps.delete(msg.transfer_id);
          this.resolvePendingFileOffer(msg.transfer_id, { kind: 'cancelled' });
          this.flushFileDrainWaiters();
        } else if (msg.type === 'gamepad_rumble') {
          this.gamepadRumbleListener?.({
            slot: msg.slot,
            large_motor: msg.large_motor,
            small_motor: msg.small_motor,
          });
        } else if (msg.type === 'pong_control') {
          this.controlRttMs = Math.max(0, Date.now() - msg.ts_ms);
        }
      } catch {
        // 忽略非法控制帧
      }
    };
  }

  private recordAgentTask(report: AgentTaskReport): void {
    let activeTask = this.lastAgentSnapshot?.active_task ?? null;
    const recentTasks = (this.lastAgentSnapshot?.recent_tasks ?? [])
      .filter((task) => task.task_id !== report.task_id);
    if (report.status === 'running') {
      activeTask = report;
    } else if (activeTask?.task_id === report.task_id) {
      activeTask = null;
    }
    if (report.status !== 'running' && report.status !== 'idle') {
      recentTasks.push(report);
      recentTasks.sort((first, second) => second.updated_at_ms - first.updated_at_ms);
    }
    this.lastAgentSnapshot = { active_task: activeTask, recent_tasks: recentTasks };
    this.agentTaskListener?.(report);
    this.emitAgentSnapshot();
  }

  private emitAgentSnapshot(): void {
    if (this.lastAgentSnapshot && this.lastOwnershipState) {
      this.agentSnapshotListener?.({ ...this.lastAgentSnapshot, ownership: this.lastOwnershipState });
    }
  }

  private snapshotFileTransfers(): FileTransferItem[] {
    return Array.from(this.fileTransfers.values(), (item) => ({ ...item }));
  }

  private emitFileTransfers(): void {
    this.fileTransferListener?.(this.snapshotFileTransfers());
  }

  private handleFileResume(transferId: string, offset: number): void {
    const file = this.activeFileSources.get(transferId);
    if (!file) return;
    void this.pumpFileChunks(transferId, file, offset);
  }

  private awaitFileOffer(transferId: string): Promise<FileOfferOutcome> {
    return new Promise<FileOfferOutcome>((resolve) => {
      const timer = globalThis.setTimeout(() => {
        this.pendingFileOffers.delete(transferId);
        this.activeFileSources.delete(transferId);
        const item = this.fileTransfers.get(transferId);
        if (item && item.status === 'offering') {
          item.status = 'error';
          item.error = '等待被控端确认文件传输超时';
          item.speedBps = 0;
          this.emitFileTransfers();
        }
        resolve({ kind: 'error', reason: 'timeout' });
      }, FILE_OFFER_TIMEOUT_MS);
      this.pendingFileOffers.set(transferId, { resolve, timer });
    });
  }

  private resolvePendingFileOffer(transferId: string, outcome: FileOfferOutcome): void {
    const pending = this.pendingFileOffers.get(transferId);
    if (!pending) return;
    globalThis.clearTimeout(pending.timer);
    this.pendingFileOffers.delete(transferId);
    pending.resolve(outcome);
  }

  private flushFileDrainWaiters(): void {
    if (this.fileDrainWaiters.size === 0) return;
    const waiters = Array.from(this.fileDrainWaiters);
    this.fileDrainWaiters.clear();
    for (const wake of waiters) {
      wake();
    }
  }

  private waitForFileChannelDrain(): Promise<void> {
    try {
      this.fileChannel.bufferedAmountLowThreshold = FILE_CHANNEL_LOW_WATER_BYTES;
    } catch {
      // 部分测试替身或浏览器环境可能限制写入阈值。
    }
    return new Promise<void>((resolve) => {
      let settled = false;
      const done = () => {
        if (settled) return;
        settled = true;
        globalThis.clearTimeout(timer);
        this.fileDrainWaiters.delete(done);
        resolve();
      };
      const timer = globalThis.setTimeout(done, FILE_DRAIN_POLL_MS);
      this.fileDrainWaiters.add(done);
    });
  }

  /** 在状态变化时立即发布连接概况，等待下一轮采样补齐指标。 */
  private emitQuickStats(): void {
    this.callbacks.onStats({
      connectionState: this.pc.connectionState,
      iceState: this.pc.iceConnectionState,
      icePath: 'unknown',
      rttMs: this.controlRttMs,
      videoFps: 0,
      videoWidth: this.lastHostTelemetry?.width ?? 0,
      videoHeight: this.lastHostTelemetry?.height ?? 0,
      bitrateKbps: 0,
      packetsLost: 0,
      packetsLostDelta: 0,
      hostTelemetry: this.lastHostTelemetry,
    });
  }

  /** 启动周期性统计与心跳采样，忽略单次 getStats 读取失败。 */
  private startStatsLoop(): void {
    if (this.disposed || this.statsTimer !== null) return;
    this.statsTimer = window.setInterval(async () => {
      if (this.disposed) return;
      if (this.controlChannel.readyState === 'open') {
        this.sendControl({ type: 'ping_control', ts_ms: Date.now() });
      }
      try {
        const report = await this.pc.getStats();
        if (this.disposed) return;
        let videoFps = 0;
        let videoWidth = this.lastHostTelemetry?.width ?? 0;
        let videoHeight = this.lastHostTelemetry?.height ?? 0;
        let bitrateKbps = 0;
        let packetsLost = 0;
        let rttMs: number | null = this.controlRttMs;
        let selectedPairId: string | null = null;
        let localCandidateId: string | null = null;
        const candidateTypes = new Map<string, string>();

        report.forEach((stat) => {
          if (stat.type === 'inbound-rtp' && stat.kind === 'video') {
            if (typeof stat.framesPerSecond === 'number') {
              videoFps = Math.round(stat.framesPerSecond);
            }
            if (typeof stat.frameWidth === 'number' && stat.frameWidth > 0) {
              videoWidth = stat.frameWidth;
            }
            if (typeof stat.frameHeight === 'number' && stat.frameHeight > 0) {
              videoHeight = stat.frameHeight;
            }
            if (typeof stat.packetsLost === 'number') {
              packetsLost = Math.max(0, stat.packetsLost);
            }
            if (typeof stat.bytesReceived === 'number' && typeof stat.timestamp === 'number') {
              if (this.lastStatsTimestamp > 0 && stat.timestamp > this.lastStatsTimestamp) {
                const deltaBytes = Math.max(0, stat.bytesReceived - this.lastVideoBytes);
                const deltaSec = (stat.timestamp - this.lastStatsTimestamp) / 1000;
                bitrateKbps = Math.round((deltaBytes * 8) / 1000 / deltaSec);
              }
              this.lastVideoBytes = stat.bytesReceived;
              this.lastStatsTimestamp = stat.timestamp;
            }
          } else if (stat.type === 'transport' && typeof stat.selectedCandidatePairId === 'string') {
            selectedPairId = stat.selectedCandidatePairId;
          } else if (stat.type === 'local-candidate' && typeof stat.candidateType === 'string') {
            candidateTypes.set(stat.id, stat.candidateType);
          }
        });

        report.forEach((stat) => {
          if (
            stat.type === 'candidate-pair' &&
            (stat.id === selectedPairId || (stat.nominated && stat.state === 'succeeded'))
          ) {
            if (typeof stat.currentRoundTripTime === 'number') {
              rttMs = Math.round(stat.currentRoundTripTime * 1000);
            }
            if (typeof stat.localCandidateId === 'string') {
              localCandidateId = stat.localCandidateId;
            }
          }
        });

        const rawType = localCandidateId ? candidateTypes.get(localCandidateId) : undefined;
        const icePath: IcePathKind =
          rawType === 'host' || rawType === 'srflx' || rawType === 'prflx' || rawType === 'relay'
            ? rawType
            : 'unknown';

        const packetsLostDelta = Math.max(0, packetsLost - this.lastPacketsLost);
        this.lastPacketsLost = packetsLost;

        this.callbacks.onStats({
          connectionState: this.pc.connectionState,
          iceState: this.pc.iceConnectionState,
          icePath,
          rttMs,
          videoFps,
          videoWidth,
          videoHeight,
          bitrateKbps,
          packetsLost,
          packetsLostDelta,
          hostTelemetry: this.lastHostTelemetry,
        });
      } catch {
        // 忽略瞬时统计读取失败
      }
    }, 1000);
  }
}
