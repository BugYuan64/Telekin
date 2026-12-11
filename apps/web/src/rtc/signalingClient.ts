/**
 * WebSocket 信令客户端模块（v2 账号令牌认证与单控会话协商）。
 *
 * 职责：
 * - 连接后立即发送 `ClientAuth { token, device }` 完成账号绑定视角认证；
 * - 维护指数退避自动重连与心跳；
 * - 将当前账号绑定设备列表、活跃被控设备 ID、会话批准/拒绝及 WebRTC SDP/ICE 事件分发给上层。
 */

import { COPY } from '../copy/zhCN';
import type {
  ClientDeviceInfo,
  ClientDeviceSummary,
  ErrorCode,
  HostSummary,
  IceServerConfig,
  SignalingMessage,
  UserProfile,
} from '../protocol/messages';

export type SignalingStatus = 'disconnected' | 'connecting' | 'connected' | 'reconnecting';

export interface SignalingEvents {
  onStatusChange: (status: SignalingStatus) => void;
  onAuthenticated: (
    user: UserProfile,
    hosts: HostSummary[],
    activeHostId: string | null,
    clientDevices: ClientDeviceSummary[],
  ) => void;
  onAuthInvalid: (message: string) => void;
  onHostList: (hosts: HostSummary[], activeHostId: string | null, clientDevices: ClientDeviceSummary[]) => void;
  onSessionAccepted: (sessionId: string, host: HostSummary, iceServers: IceServerConfig[]) => void;
  onSessionRejected: (
    hostId: string,
    code: ErrorCode,
    reason: string,
    activeHostId: string | null,
  ) => void;
  onRtcAnswer: (sessionId: string, sdp: string) => void;
  onIceCandidate: (
    sessionId: string,
    candidate: string,
    sdpMid?: string | null,
    sdpMlineIndex?: number | null,
  ) => void;
  onSessionClose: (sessionId: string, reason?: string) => void;
  onError: (code: ErrorCode, message: string) => void;
}

/** 维护单个账号的信令连接，将连接状态和协议事件交给调用方。 */
export class SignalingClient {
  private url: string;
  private accessToken: string;
  private deviceInfo?: ClientDeviceInfo;
  private sentDeviceKey: string | undefined;
  private readonly events: SignalingEvents;
  private socket: WebSocket | null = null;
  private reconnectTimer: number | null = null;
  private heartbeatTimer: number | null = null;
  private lastPongAt = 0;
  private reconnectAttempt = 0;
  private closedManually = false;

  /** 接收信令地址、访问令牌和事件回调，由 connect 启动连接。 */
  constructor(url: string, accessToken: string, events: SignalingEvents, deviceInfo?: ClientDeviceInfo) {
    this.url = url;
    this.accessToken = accessToken;
    this.events = events;
    this.deviceInfo = deviceInfo;
  }

  /** 保存下次认证使用的设备资料，并告知调用方当前连接是否需要重新认证。 */
  public setDeviceInfo(info?: ClientDeviceInfo): boolean {
    this.deviceInfo = info;
    return this.socket !== null && this.socket.readyState === WebSocket.OPEN
      && this.sentDeviceKey !== JSON.stringify(info);
  }

  /** 启动连接并使用当前登录令牌进行认证。 */
  public connect(nextUrl?: string, nextToken?: string): void {
    if (nextUrl) this.url = nextUrl;
    if (nextToken) this.accessToken = nextToken;
    this.closedManually = false;
    this.clearTimers();
    this.teardownSocket();
    this.openSocket(false);
  }

  /** 主动关闭连接并停止自动重连。 */
  public disconnect(): void {
    this.closedManually = true;
    this.clearTimers();
    this.teardownSocket();
    this.events.onStatusChange('disconnected');
  }

  /** 发送信令消息；未连接时返回 false。 */
  public send(message: SignalingMessage): boolean {
    if (!this.socket || this.socket.readyState !== WebSocket.OPEN) {
      return false;
    }
    this.socket.send(JSON.stringify(message));
    return true;
  }

  /** 请求刷新本账号名下绑定设备列表。 */
  public requestHostList(): boolean {
    return this.send({ type: 'client_list_hosts' });
  }

  /** 请求控制同账号名下的在线设备；`forceSwitch` 用于用户确认从旧设备切换。 */
  public requestSession(hostId: string, clientName: string, forceSwitch = false): boolean {
    return this.send({
      type: 'session_request',
      host_id: hostId.trim(),
      client_name: clientName.trim() || COPY.clientNames.defaultWeb,
      force_switch: forceSwitch,
    });
  }

  /** 连接并认证当前 WebSocket，忽略过期连接的回调，断线时退避重试。 */
  private openSocket(isReconnect: boolean): void {
    this.events.onStatusChange(isReconnect ? 'reconnecting' : 'connecting');
    let ws: WebSocket;
    try {
      ws = new WebSocket(this.url);
    } catch {
      this.scheduleReconnect();
      return;
    }
    this.socket = ws;

    ws.onopen = () => {
      if (this.socket !== ws) return;
      this.reconnectAttempt = 0;
      this.lastPongAt = Date.now();
      // 建连后立刻发送账号令牌认证，通过后再进入 connected 态
      this.sentDeviceKey = JSON.stringify(this.deviceInfo);
      this.send({
        type: 'client_auth',
        token: this.accessToken,
        ...(this.deviceInfo ? { device: this.deviceInfo } : {}),
      });
      this.startHeartbeat(ws);
    };

    ws.onmessage = (event) => {
      if (this.socket !== ws || typeof event.data !== 'string') return;
      try {
        const msg = JSON.parse(event.data) as SignalingMessage;
        this.handleMessage(msg);
      } catch {
        this.events.onError('invalid_payload', COPY.network.unparseableSignaling);
      }
    };

    ws.onerror = () => {
      // 由 onclose 统一触发状态更新与退避重连
    };

    ws.onclose = () => this.handleSocketClosed(ws);
  }

  /** Retires the current socket and starts reconnecting even if its close handshake stalls. */
  private handleSocketClosed(ws: WebSocket): void {
    if (this.socket !== ws) return;
    this.socket = null;
    this.clearHeartbeat();
    if (this.closedManually) {
      this.events.onStatusChange('disconnected');
    } else {
      this.scheduleReconnect();
    }
  }

  /** 按协议帧类型分发事件，认证失效时停止重连并通知调用方。 */
  private handleMessage(msg: SignalingMessage): void {
    switch (msg.type) {
      case 'client_authenticated':
        this.events.onStatusChange('connected');
        this.events.onAuthenticated(msg.user, msg.hosts, msg.active_host_id ?? null, msg.client_devices ?? []);
        break;
      case 'host_list':
        this.events.onHostList(msg.hosts, msg.active_host_id ?? null, msg.client_devices ?? []);
        break;
      case 'session_accepted':
        this.events.onSessionAccepted(msg.session_id, msg.host, msg.ice_servers);
        break;
      case 'session_rejected':
        this.events.onSessionRejected(
          msg.host_id,
          msg.code,
          msg.reason,
          msg.active_host_id ?? null,
        );
        break;
      case 'rtc_answer':
        this.events.onRtcAnswer(msg.session_id, msg.sdp);
        break;
      case 'rtc_ice_candidate':
        this.events.onIceCandidate(
          msg.session_id,
          msg.candidate,
          msg.sdp_mid,
          msg.sdp_mline_index,
        );
        break;
      case 'session_close':
        this.events.onSessionClose(msg.session_id, msg.reason);
        break;
      case 'error':
        if (msg.code === 'auth_required') {
          this.closedManually = true;
          this.disconnect();
          this.events.onAuthInvalid(msg.message);
        } else {
          this.events.onError(msg.code, msg.message);
        }
        break;
      case 'pong':
        this.lastPongAt = Date.now();
        break;
      case 'ping':
        break;
    }
  }

  /** Sends a heartbeat every 15 seconds and retires a connection that stops acknowledging it. */
  private startHeartbeat(ws: WebSocket): void {
    this.clearHeartbeat();
    this.heartbeatTimer = window.setInterval(() => {
      if (this.socket !== ws) return;
      const now = Date.now();
      if (now - this.lastPongAt > 35_000) {
        ws.close(4000, 'heartbeat_timeout');
        this.handleSocketClosed(ws);
        return;
      }
      this.send({ type: 'ping', ts_ms: now });
    }, 15_000);
  }

  /** 以有上限的指数退避重连，期间主动断开时取消重试。 */
  private scheduleReconnect(): void {
    this.events.onStatusChange('reconnecting');
    const delayMs = Math.min(10_000, 1000 * Math.pow(1.6, this.reconnectAttempt));
    this.reconnectAttempt += 1;
    this.reconnectTimer = window.setTimeout(() => {
      if (!this.closedManually) {
        this.openSocket(true);
      }
    }, delayMs);
  }

  /** 移除旧连接回调后尝试关闭，关闭异常时仍完成引用清理。 */
  private teardownSocket(): void {
    if (this.socket) {
      const old = this.socket;
      this.socket = null;
      old.onopen = null;
      old.onmessage = null;
      old.onerror = null;
      old.onclose = null;
      try {
        old.close();
      } catch {
        // 忽略关闭异常
      }
    }
  }

  /** 停止当前连接的心跳并释放定时器引用。 */
  private clearHeartbeat(): void {
    if (this.heartbeatTimer !== null) {
      window.clearInterval(this.heartbeatTimer);
      this.heartbeatTimer = null;
    }
  }

  /** 同时停止心跳和待执行的重连。 */
  private clearTimers(): void {
    this.clearHeartbeat();
    if (this.reconnectTimer !== null) {
      window.clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
  }
}
