/**
 * 与 Rust `telekin-protocol` v2 严格对齐的 TypeScript 协议模型与本地配置存储。
 *
 * 职责：
 * - 定义账号资料、账号绑定设备摘要、信令 WebSocket 帧与 WebRTC 双 DataChannel 控制帧类型；
 * - 提供登录会话令牌、连接参数、ICE 配置与 Windows 本机被控偏好的安全持久化读写。
 */

import { COPY } from '../copy/zhCN';
import { isTauriRuntime, type HostEncoderPreference } from '../desktop/tauriBridge';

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
export type CursorShapeKind =
  | 'default'
  | 'text'
  | 'pointer'
  | 'move'
  | 'wait'
  | 'progress'
  | 'crosshair'
  | 'ew_resize'
  | 'ns_resize'
  | 'nwse_resize'
  | 'nesw_resize'
  | 'not_allowed'
  | 'hidden';

export interface StreamConfig {
  fps: number;
  bitrate_kbps: number;
  monitor_index?: number;
  audio_enabled?: boolean;
  max_width?: number;
}

export type PointerMessage =
  | { type: 'mouse_move'; x: number; y: number }
  | { type: 'mouse_move_relative'; dx: number; dy: number }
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
  | { type: 'text_input'; text: string }
  | {
      type: 'lock_keys_sync';
      caps_lock: boolean;
      num_lock: boolean;
      scroll_lock: boolean;
    }
  | { type: 'cursor_shape'; shape: CursorShapeKind }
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

/** 独立于控制端连接配置的 Windows 本机被控偏好。 */
export interface LocalHostSettings {
  hostId: string;
  displayName: string;
  fps: number;
  bitrateKbps: number;
  maxWidth: number;
  monitorIndex: number;
  encoder: HostEncoderPreference;
  audioEnabled: boolean;
  clipboardEnabled: boolean;
  ffmpegPath: string;
  minimizeToTray: boolean;
}

/** 持久化在本地的远程键鼠手感、光标和弱网自适应偏好。 */
export interface RemoteInputPreferences {
  /** 指针/相对鼠标/触控板灵敏度倍率（0.4 ~ 3.0）。 */
  pointerSensitivity: number;
  /** 滚轮速度倍率（0.4 ~ 3.0）。 */
  wheelSpeed: number;
  /** 是否反转滚轮方向（自然滚动）。 */
  naturalScroll: boolean;
  /** 是否隐藏本地浏览器光标，仅依赖远端画面光标以避免双光标重影。 */
  hideLocalCursor: boolean;
  /** 是否启用弱网自适应降码与恢复。 */
  adaptiveQuality: boolean;
  /** 全屏收起悬浮工具栏时，鼠标触及顶部热区是否自动唤出工具栏。 */
  fullscreenEdgeReveal: boolean;
}

const LOCAL_HOST_STORAGE_KEY = 'telekin.localHost.v1';
const SETTINGS_STORAGE_KEY = 'telekin.settings.v1';
const AUTH_STORAGE_KEY = 'telekin.auth.v1';
const REMOTE_INPUT_STORAGE_KEY = 'telekin.remoteInput.v1';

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

/** 显式配置优先，网页可回落到同源 `/ws`，原生端留空时等待用户配置。 */
export function resolveSignalingWsUrl(configuredUrl: string): string {
  const trimmed = configuredUrl.trim();
  if (trimmed) {
    return trimmed;
  }
  if (isTauriRuntime()) return '';
  if (typeof window === 'undefined') {
    return 'ws://127.0.0.1:9000/ws';
  }
  const protocol = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
  return `${protocol}//${window.location.host}/ws`;
}

/** 校验原生端显式配置的 WebSocket 地址，避免认证请求回落到容器自身。 */
export function isValidSignalingWsUrl(url: string): boolean {
  if (!url.startsWith('ws://') && !url.startsWith('wss://')) return false;
  try {
    return Boolean(new URL(url).hostname);
  } catch {
    return false;
  }
}

/** 由信令 WebSocket 地址推导对应的 HTTP REST API 根路径。 */
export function resolveApiBaseUrl(configuredWsUrl: string): string {
  const trimmed = configuredWsUrl.trim();
  if (!trimmed) {
    if (isTauriRuntime()) return '';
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

/** 使用被控端默认推流参数，由原生环境探测补全设备标识和名称。 */
export function createDefaultLocalHostSettings(): LocalHostSettings {
  return {
    hostId: '',
    displayName: '',
    fps: 30,
    bitrateKbps: 4000,
    maxWidth: 1920,
    monitorIndex: 0,
    encoder: 'auto',
    audioEnabled: true,
    clipboardEnabled: true,
    ffmpegPath: '',
    minimizeToTray: true,
  };
}

/** 逐项保留有效偏好，存储不可用或数据损坏时回退。 */
export function loadLocalHostSettings(storage?: Pick<Storage, 'getItem'>): LocalHostSettings {
  const defaults = createDefaultLocalHostSettings();
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    const raw = store?.getItem(LOCAL_HOST_STORAGE_KEY);
    if (!raw) return defaults;
    const parsed = JSON.parse(raw) as Partial<LocalHostSettings> | null;
    if (!parsed || typeof parsed !== 'object') return defaults;

    const { encoder } = parsed;
    return {
      hostId: typeof parsed.hostId === 'string' ? parsed.hostId : defaults.hostId,
      displayName: typeof parsed.displayName === 'string' ? parsed.displayName : defaults.displayName,
      fps: readHostInteger(parsed.fps, defaults.fps, 5, 120),
      bitrateKbps: readHostInteger(parsed.bitrateKbps, defaults.bitrateKbps, 300, 50_000),
      maxWidth: readHostInteger(parsed.maxWidth, defaults.maxWidth),
      monitorIndex: readHostInteger(parsed.monitorIndex, defaults.monitorIndex),
      encoder:
        encoder === 'auto' || encoder === 'amf' || encoder === 'nvenc' ||
        encoder === 'qsv' || encoder === 'mf' || encoder === 'x264'
          ? encoder
          : defaults.encoder,
      audioEnabled: typeof parsed.audioEnabled === 'boolean' ? parsed.audioEnabled : defaults.audioEnabled,
      clipboardEnabled: typeof parsed.clipboardEnabled === 'boolean' ? parsed.clipboardEnabled : defaults.clipboardEnabled,
      ffmpegPath: typeof parsed.ffmpegPath === 'string' ? parsed.ffmpegPath : defaults.ffmpegPath,
      minimizeToTray: typeof parsed.minimizeToTray === 'boolean' ? parsed.minimizeToTray : defaults.minimizeToTray,
    };
  } catch {
    return defaults;
  }
}

/** 检查整数偏好是否在原生接口接受的范围内。 */
function readHostInteger(value: number | undefined, fallback: number, min = 0, max = 0xffffffff): number {
  return typeof value === 'number' && Number.isInteger(value) && value >= min && value <= max
    ? value
    : fallback;
}

/** 写入本机偏好，存储受限时继续使用内存配置。 */
export function saveLocalHostSettings(
  settings: LocalHostSettings,
  storage?: Pick<Storage, 'setItem'>,
): void {
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    store?.setItem(LOCAL_HOST_STORAGE_KEY, JSON.stringify(settings));
  } catch {
    // 存储不可用时保留当前页面的内存偏好。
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
          ? Math.min(120, Math.max(5, Math.round(parsed.defaultFps)))
          : defaults.defaultFps,
      defaultBitrateKbps:
        typeof parsed.defaultBitrateKbps === 'number' && Number.isFinite(parsed.defaultBitrateKbps)
          ? Math.min(50000, Math.max(300, Math.round(parsed.defaultBitrateKbps)))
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

/** 返回默认的远程键鼠手感、光标与弱网自适应偏好。 */
export function createDefaultRemoteInputPreferences(): RemoteInputPreferences {
  return {
    pointerSensitivity: 1.0,
    wheelSpeed: 1.0,
    naturalScroll: false,
    hideLocalCursor: false,
    adaptiveQuality: true,
    fullscreenEdgeReveal: true,
  };
}

/** 将倍率偏好安全裁剪到 `[min, max]` 并保留两位小数。 */
function readPreferenceMultiplier(value: number | undefined, fallback: number, min: number, max: number): number {
  if (typeof value !== 'number' || !Number.isFinite(value)) return fallback;
  const clamped = Math.min(max, Math.max(min, value));
  return Math.round(clamped * 100) / 100;
}

/** 安全加载本地持久化的远程键鼠与弱网自适应偏好。 */
export function loadRemoteInputPreferences(
  storage?: Pick<Storage, 'getItem'>,
): RemoteInputPreferences {
  const defaults = createDefaultRemoteInputPreferences();
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    const raw = store?.getItem(REMOTE_INPUT_STORAGE_KEY);
    if (!raw) return defaults;
    const parsed = JSON.parse(raw) as Partial<RemoteInputPreferences> | null;
    if (!parsed || typeof parsed !== 'object') return defaults;
    return {
      pointerSensitivity: readPreferenceMultiplier(parsed.pointerSensitivity, defaults.pointerSensitivity, 0.4, 3.0),
      wheelSpeed: readPreferenceMultiplier(parsed.wheelSpeed, defaults.wheelSpeed, 0.4, 3.0),
      naturalScroll: typeof parsed.naturalScroll === 'boolean' ? parsed.naturalScroll : defaults.naturalScroll,
      hideLocalCursor: typeof parsed.hideLocalCursor === 'boolean' ? parsed.hideLocalCursor : defaults.hideLocalCursor,
      adaptiveQuality: typeof parsed.adaptiveQuality === 'boolean' ? parsed.adaptiveQuality : defaults.adaptiveQuality,
      fullscreenEdgeReveal:
        typeof parsed.fullscreenEdgeReveal === 'boolean'
          ? parsed.fullscreenEdgeReveal
          : defaults.fullscreenEdgeReveal,
    };
  } catch {
    return defaults;
  }
}

/** 持久化远程键鼠与弱网自适应偏好。 */
export function saveRemoteInputPreferences(
  prefs: RemoteInputPreferences,
  storage?: Pick<Storage, 'setItem'>,
): void {
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    store?.setItem(REMOTE_INPUT_STORAGE_KEY, JSON.stringify(prefs));
  } catch {
    // 忽略受限存储异常
  }
}

/** 将归一化坐标裁剪到 `[0, 1]`，防御异常浮点数。 */
export function clampNormalized(value: number): number {
  if (!Number.isFinite(value)) return 0;
  return Math.min(1, Math.max(0, value));
}
