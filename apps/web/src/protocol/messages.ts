/**
 * 与 Rust `telekin-protocol` v2 严格对齐的 TypeScript 协议模型与本地配置存储。
 *
 * 职责：
 * - 定义账号资料、账号绑定设备摘要、信令 WebSocket 帧与 WebRTC 双 DataChannel 控制帧类型；
 * - 提供登录会话令牌、连接参数与 ICE 配置的安全持久化读写。
 */

import { COPY } from '../copy/zhCN';

export const POINTER_CHANNEL_LABEL = 'pointer';
export const CONTROL_CHANNEL_LABEL = 'control';

export interface UserProfile {
  user_id: string;
  email: string;
  display_name: string;
  created_at_ms: number;
}

export interface AuthSession {
  accessToken: string;
  user: UserProfile;
}

export interface IceServerConfig {
  urls: string[];
  username?: string;
  credential?: string;
}

export interface MonitorInfo {
  index: number;
  name: string;
  width: number;
  height: number;
  left: number;
  top: number;
  primary: boolean;
}

export interface HostCapabilities {
  video_codecs: string[];
  audio: boolean;
  clipboard: boolean;
  max_fps: number;
}

export interface HostSummary {
  host_id: string;
  display_name: string;
  online: boolean;
  monitors: MonitorInfo[];
  capabilities: HostCapabilities;
  bound_at_ms: number;
  last_seen_ms: number;
  active_session: boolean;
  active_client_name?: string | null;
}

/** 信令与 REST 接口共享的协议错误码集合。 */
export const ERROR_CODES = [
  'invalid_payload',
  'invalid_host_id',
  'invalid_email',
  'invalid_password',
  'email_already_exists',
  'auth_required',
  'auth_failed',
  'host_not_found',
  'host_id_taken',
  'already_controlling',
  'host_busy',
  'rate_limited',
  'session_not_found',
  'unauthorized',
  'internal_error',
] as const;

export type ErrorCode = (typeof ERROR_CODES)[number];

export type SignalingMessage =
  | { type: 'client_auth'; token: string }
  | {
      type: 'client_authenticated';
      user: UserProfile;
      hosts: HostSummary[];
      active_host_id?: string | null;
    }
  | { type: 'client_list_hosts' }
  | { type: 'host_list'; hosts: HostSummary[]; active_host_id?: string | null }
  | {
      type: 'session_request';
      host_id: string;
      client_name: string;
      force_switch?: boolean;
    }
  | {
      type: 'session_accepted';
      session_id: string;
      host: HostSummary;
      ice_servers: IceServerConfig[];
    }
  | {
      type: 'session_rejected';
      host_id: string;
      code: ErrorCode;
      reason: string;
      active_host_id?: string | null;
    }
  | { type: 'rtc_offer'; session_id: string; sdp: string }
  | { type: 'rtc_answer'; session_id: string; sdp: string }
  | {
      type: 'rtc_ice_candidate';
      session_id: string;
      candidate: string;
      sdp_mid?: string | null;
      sdp_mline_index?: number | null;
    }
  | { type: 'session_close'; session_id: string; reason?: string }
  | { type: 'ping'; ts_ms: number }
  | { type: 'pong'; ts_ms: number }
  | { type: 'error'; code: ErrorCode; message: string };

export type MouseButtonKind = 'left' | 'right' | 'middle' | 'back' | 'forward';
export type ClipboardSource = 'host' | 'client';

export interface StreamConfig {
  fps: number;
  bitrate_kbps: number;
  monitor_index?: number;
  audio_enabled?: boolean;
  max_width?: number;
}

export type PointerMessage =
  | { type: 'mouse_move'; x: number; y: number }
  | { type: 'mouse_wheel'; delta_x: number; delta_y: number };

export interface HostTelemetry {
  capture_fps: number;
  encode_fps: number;
  encoder: string;
  width: number;
  height: number;
  monitor_index: number;
  audio_active: boolean;
  bitrate_kbps: number;
}

export type ControlMessage =
  | {
      type: 'mouse_button';
      button: MouseButtonKind;
      pressed: boolean;
      x?: number;
      y?: number;
    }
  | { type: 'key_event'; code: string; pressed: boolean }
  | { type: 'release_all_keys' }
  | { type: 'shortcut'; codes: string[] }
  | { type: 'clipboard_sync'; text: string; seq: number; source: ClipboardSource }
  | ({ type: 'stream_config' } & StreamConfig)
  | { type: 'request_keyframe' }
  | ({ type: 'host_telemetry' } & HostTelemetry)
  | { type: 'ping_control'; ts_ms: number }
  | { type: 'pong_control'; ts_ms: number };

export interface ClientSettings {
  signalingUrl: string;
  clientName: string;
  defaultFps: number;
  defaultBitrateKbps: number;
  defaultMaxWidth: number;
  customIceServers: IceServerConfig[];
}

const SETTINGS_STORAGE_KEY = 'telekin.settings.v1';
const AUTH_STORAGE_KEY = 'telekin.auth.v1';

/** 返回默认网页客户端连接与画质配置。 */
export function createDefaultClientSettings(): ClientSettings {
  const envUrl = (import.meta.env.VITE_SIGNALING_WS_URL as string | undefined)?.trim() ?? '';
  return {
    signalingUrl: envUrl,
    clientName: detectDefaultClientName(),
    defaultFps: 30,
    defaultBitrateKbps: 4000,
    defaultMaxWidth: 1920,
    customIceServers: [],
  };
}

/** 按浏览器平台选择本地化控制端名称，无法识别平台时使用通用名称。 */
function detectDefaultClientName(): string {
  if (typeof navigator === 'undefined') {
    return COPY.clientNames.defaultWeb;
  }
  const ua = navigator.userAgent;
  if (/Android/i.test(ua)) return COPY.clientNames.android;
  if (/iPhone|iPad/i.test(ua)) return COPY.clientNames.ios;
  if (/Windows/i.test(ua)) return COPY.clientNames.windows;
  if (/Mac/i.test(ua)) return COPY.clientNames.macos;
  return COPY.clientNames.defaultWeb;
}

/** 解析最终信令 WebSocket 地址（用户显式配置优先，否则回落到当前同源 `/ws`）。 */
export function resolveSignalingWsUrl(configuredUrl: string): string {
  const trimmed = configuredUrl.trim();
  if (trimmed) {
    return trimmed;
  }
  if (typeof window === 'undefined') {
    return 'ws://127.0.0.1:9000/ws';
  }
  const protocol = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
  return `${protocol}//${window.location.host}/ws`;
}

/** 由信令 WebSocket 地址推导对应的 HTTP REST API 根路径。 */
export function resolveApiBaseUrl(configuredWsUrl: string): string {
  const trimmed = configuredWsUrl.trim();
  if (!trimmed) {
    return typeof window !== 'undefined' ? window.location.origin : 'http://127.0.0.1:9000';
  }
  try {
    const u = new URL(trimmed);
    const httpProto = u.protocol === 'wss:' ? 'https:' : 'http:';
    return `${httpProto}//${u.host}`;
  } catch {
    return typeof window !== 'undefined' ? window.location.origin : 'http://127.0.0.1:9000';
  }
}

/** 安全加载本地持久化的登录会话。 */
export function loadAuthSession(): AuthSession | null {
  try {
    const raw = window.localStorage.getItem(AUTH_STORAGE_KEY);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<AuthSession> | null;
    if (
      parsed &&
      typeof parsed.accessToken === 'string' &&
      parsed.accessToken.length > 0 &&
      parsed.user &&
      typeof parsed.user.user_id === 'string' &&
      typeof parsed.user.email === 'string'
    ) {
      return {
        accessToken: parsed.accessToken,
        user: parsed.user,
      };
    }
    return null;
  } catch {
    return null;
  }
}

/** 持久化登录会话。 */
export function saveAuthSession(session: AuthSession | null): void {
  try {
    if (!session) {
      window.localStorage.removeItem(AUTH_STORAGE_KEY);
    } else {
      window.localStorage.setItem(AUTH_STORAGE_KEY, JSON.stringify(session));
    }
  } catch {
    // 忽略受限存储异常
  }
}

/** 安全加载本地持久化的连接与 ICE 配置。 */
export function loadClientSettings(): ClientSettings {
  const defaults = createDefaultClientSettings();
  try {
    const raw = window.localStorage.getItem(SETTINGS_STORAGE_KEY);
    if (!raw) return defaults;
    const parsed = JSON.parse(raw) as Partial<ClientSettings>;
    return {
      signalingUrl: typeof parsed.signalingUrl === 'string' ? parsed.signalingUrl : defaults.signalingUrl,
      clientName:
        typeof parsed.clientName === 'string' && parsed.clientName.trim()
          ? parsed.clientName.trim().slice(0, 64)
          : defaults.clientName,
      defaultFps:
        typeof parsed.defaultFps === 'number' && Number.isFinite(parsed.defaultFps)
          ? Math.min(60, Math.max(5, Math.round(parsed.defaultFps)))
          : defaults.defaultFps,
      defaultBitrateKbps:
        typeof parsed.defaultBitrateKbps === 'number' && Number.isFinite(parsed.defaultBitrateKbps)
          ? Math.min(20000, Math.max(300, Math.round(parsed.defaultBitrateKbps)))
          : defaults.defaultBitrateKbps,
      defaultMaxWidth:
        typeof parsed.defaultMaxWidth === 'number' && Number.isFinite(parsed.defaultMaxWidth)
          ? Math.max(0, Math.round(parsed.defaultMaxWidth))
          : defaults.defaultMaxWidth,
      customIceServers: Array.isArray(parsed.customIceServers)
        ? parsed.customIceServers.filter(
            (s): s is IceServerConfig =>
              Boolean(s) && Array.isArray(s.urls) && s.urls.length > 0 && typeof s.urls[0] === 'string',
          )
        : [],
    };
  } catch {
    return defaults;
  }
}

/** 持久化客户端连接与 ICE 配置。 */
export function saveClientSettings(settings: ClientSettings): void {
  try {
    window.localStorage.setItem(SETTINGS_STORAGE_KEY, JSON.stringify(settings));
  } catch {
    // 忽略受限环境存储失败
  }
}

/** 将归一化坐标裁剪到 `[0, 1]`，防御异常浮点数。 */
export function clampNormalized(value: number): number {
  if (!Number.isFinite(value)) return 0;
  return Math.min(1, Math.max(0, value));
}
