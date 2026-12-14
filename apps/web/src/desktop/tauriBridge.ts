/**
 * Tauri v2 跨端原生桥接模块（Windows 控/被控一体端 + Android 控制端 + 网页端安全降级）。
 *
 * 职责：
 * - 运行期自动识别当前是否运行在 Tauri 桌面/移动容器内，纯网页浏览器中安全降级零报错；
 * - 统一封装与 `apps/web/src-tauri` 对应的 IPC 命令与事件订阅（运行平台、本机被控环境探测、
 *   进程内 `telekin-host` 启停与状态推送、Windows 托盘最小化偏好、系统能力探测与服务管理）；
 * - 作为前端组件与 Rust Tauri 后端之间唯一的类型化契约来源。
 */

import type { MonitorInfo, PrivilegeLevel, VideoCodec } from '../protocol/messages';

/** 运行时平台信息（与 Rust `RuntimePlatformInfo` 一一对应）。 */
export interface RuntimePlatformInfo {
  is_tauri: boolean;
  os: 'windows' | 'android' | 'macos' | 'linux' | 'web';
  can_host_desktop: boolean;
  app_version: string;
}

export type MobileHapticKind = 'click' | 'heavy' | 'tick';

export interface AndroidDeviceTierInfo {
  sdkInt: number;
  isTablet: boolean;
  maxTouchPoints: number;
}

/** Android WebView 通过原生接口提供设备型号、横屏切换、触觉反馈、音频路由与设备层级信息。 */
export interface TelekinAndroidBridge {
  setScreenOrientation?: (mode: 'landscape' | 'portrait' | 'unspecified') => void;
  getDeviceName?: () => string;
  performHapticFeedback?: (kind: MobileHapticKind) => void;
  getDeviceTierInfo?: () => string;
  setAudioCommunicationMode?: (voiceAec: boolean) => void;
}

type AndroidBridgeWindow = Window & { TelekinAndroid?: TelekinAndroidBridge };
type LockableScreenOrientation = ScreenOrientation & { lock?: (orientation: string) => Promise<void> };
let remoteLandscapeRequested = false;

/** 读取 Android 原生设备名称，接口不可用时由调用方选择回退名称。 */
export function getNativeAndroidDeviceName(): string | null {
  if (typeof window === 'undefined') return null;
  try {
    return (window as AndroidBridgeWindow).TelekinAndroid?.getDeviceName?.()?.trim() || null;
  } catch {
    return null;
  }
}

/** 读取 Android 原生设备能力信息（API 版本、平板形态与最大触点数），不可用时返回 null。 */
export function getNativeAndroidDeviceTierInfo(): AndroidDeviceTierInfo | null {
  if (typeof window === 'undefined') return null;
  try {
    const raw = (window as AndroidBridgeWindow).TelekinAndroid?.getDeviceTierInfo?.();
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<AndroidDeviceTierInfo> | null;
    if (!parsed || typeof parsed !== 'object') return null;
    return {
      sdkInt: typeof parsed.sdkInt === 'number' && Number.isFinite(parsed.sdkInt) ? Math.trunc(parsed.sdkInt) : 0,
      isTablet: Boolean(parsed.isTablet),
      maxTouchPoints:
        typeof parsed.maxTouchPoints === 'number' && Number.isFinite(parsed.maxTouchPoints)
          ? Math.max(1, Math.trunc(parsed.maxTouchPoints))
          : 10,
    };
  } catch {
    return null;
  }
}

const HAPTIC_VIBRATE_MS: Record<MobileHapticKind, number> = {
  tick: 10,
  click: 16,
  heavy: 28,
};

/** 触发移动端轻量触觉反馈（优先 Android 原生触觉通道，网页端降级至 Vibration API）。 */
export function triggerMobileHaptic(kind: MobileHapticKind = 'click', enabled = true): boolean {
  if (!enabled || typeof window === 'undefined') return false;
  try {
    const bridge = (window as AndroidBridgeWindow).TelekinAndroid;
    if (bridge?.performHapticFeedback) {
      bridge.performHapticFeedback(kind);
      return true;
    }
  } catch {
    // 原生触觉失败时回退到标准浏览器接口。
  }
  try {
    if (typeof navigator !== 'undefined' && typeof navigator.vibrate === 'function') {
      return Boolean(navigator.vibrate(HAPTIC_VIBRATE_MS[kind] ?? 16));
    }
  } catch {
    // 忽略浏览器振动权限限制。
  }
  return false;
}

/** 结合运行平台、浏览器标识与指针类型识别移动或触控设备。 */
export function isMobileOrTouchClient(platformOs?: string): boolean {
  return platformOs === 'android' || platformOs === 'ios'
    || (typeof navigator !== 'undefined' && /Android|iPhone|iPad|iPod|Mobile/i.test(navigator.userAgent))
    || (typeof window !== 'undefined' && (window.matchMedia?.('(pointer: coarse)').matches ?? false));
}

/** 进入远控横屏，网页上尽力使用全屏和方向锁定。 */
export async function enterRemoteLandscapeMode(): Promise<void> {
  await setRemoteScreenOrientation('landscape');
}

/** 切换远控或副屏模式的屏幕方向锁定（支持横屏、竖屏或恢复系统默认）。 */
export async function setRemoteScreenOrientation(
  mode: 'landscape' | 'portrait' | 'unspecified',
): Promise<void> {
  if (typeof window === 'undefined') return;
  if (mode === 'unspecified') {
    await exitRemoteLandscapeMode();
    return;
  }
  remoteLandscapeRequested = true;
  let nativeOrientationSet = false;
  try {
    const bridge = (window as AndroidBridgeWindow).TelekinAndroid;
    if (bridge?.setScreenOrientation) {
      bridge.setScreenOrientation(mode);
      nativeOrientationSet = true;
    }
  } catch {
    // 原生调用失败时尝试使用网页全屏。
  }
  try {
    if ((!isTauriRuntime() || !nativeOrientationSet) && !document.fullscreenElement) {
      await document.documentElement.requestFullscreen?.();
    }
  } catch {
    // 全屏可能需要用户手势。
  }
  if (!remoteLandscapeRequested) {
    await exitRemoteLandscapeMode();
    return;
  }
  try {
    const orientation = typeof screen === 'undefined' ? window.screen?.orientation : screen.orientation;
    await (orientation as LockableScreenOrientation | undefined)?.lock?.(mode);
  } catch {
    // 网页容器可能不支持方向锁定。
  }
  if (!remoteLandscapeRequested) await exitRemoteLandscapeMode();
}

/** 在 Android 原生容器中切换语音防回声/媒体播放音频路由模式。 */
export function setAndroidAudioCommunicationMode(voiceAec: boolean): boolean {
  if (typeof window === 'undefined') return false;
  try {
    const bridge = (window as AndroidBridgeWindow).TelekinAndroid;
    if (bridge?.setAudioCommunicationMode) {
      bridge.setAudioCommunicationMode(voiceAec);
      return true;
    }
  } catch {
    // 网页或旧版原生容器忽略。
  }
  return false;
}

/** 释放远控横屏与根元素全屏，恢复系统方向和导航栏。 */
export async function exitRemoteLandscapeMode(): Promise<void> {
  if (typeof window === 'undefined') return;
  remoteLandscapeRequested = false;
  try {
    (window as AndroidBridgeWindow).TelekinAndroid?.setScreenOrientation?.('unspecified');
  } catch {
    // 原生接口不可用时继续恢复网页状态。
  }
  try {
    const orientation = typeof screen === 'undefined' ? window.screen?.orientation : screen.orientation;
    orientation?.unlock?.();
  } catch {
    // 网页容器可能不支持解除方向锁定。
  }
  try {
    if (document.fullscreenElement === document.documentElement) await document.exitFullscreen?.();
  } catch {
    // 全屏可能已经由用户退出。
  }
}

/** 本机 Windows 被控端硬件与 FFmpeg 环境探测结果（与 Rust `LocalHostEnvInfo` 一一对应）。 */
export interface LocalHostEnvInfo {
  supported: boolean;
  default_host_id: string;
  default_display_name: string;
  monitors: MonitorInfo[];
  ffmpeg_available: boolean;
  detected_encoder: string | null;
  ffmpeg_error: string | null;
}

/** 本机特权、Windows 服务、虚拟显示器与编码能力快照。 */
export interface Stage3CapabilitiesSnapshot {
  privilege_level: PrivilegeLevel;
  service_installed: boolean;
  service_running: boolean;
  can_send_sas: boolean;
  service_detail: string;
  virtual_display_driver: string | null;
  virtual_monitor_count: number;
  supported_codecs: VideoCodec[];
  supports_yuv444: boolean;
  supports_hdr10: boolean;
  native_platform: string;
}

/** Windows 服务操作结果及操作完成后的能力快照。 */
export interface ServiceActionResult {
  ok: boolean;
  message: string;
  snapshot: Stage3CapabilitiesSnapshot;
}

/** 本机内嵌被控服务生命周期状态。 */
export type LocalHostLifecycle = 'stopped' | 'connecting' | 'online' | 'controlling' | 'error';

/** 本机内嵌被控服务实时状态快照（与 Rust `LocalHostStatusSnapshot` 一一对应）。 */
export interface LocalHostStatusSnapshot {
  lifecycle: LocalHostLifecycle;
  host_id: string | null;
  display_name: string | null;
  encoder_label: string | null;
  monitor_count: number;
  active_client_name: string | null;
  last_error: string | null;
  minimize_to_tray: boolean;
}

/** 编码器偏好选项，与 `telekin-host` `EncoderPreference` 保持一致。 */
export type HostEncoderPreference = 'auto' | 'amf' | 'nvenc' | 'qsv' | 'mf' | 'x264';

/** 悬浮小窗原生窗口状态快照（与 Rust `MiniWindowState` 一一对应）。 */
export interface MiniWindowState {
  enabled: boolean;
  always_on_top: boolean;
  opacity: number;
  supported: boolean;
}

/** 被控端收到的远程连接本机确认请求事件（与 Rust `HostConsentRequestEvent` 一一对应）。 */
export interface HostConsentRequestEvent {
  session_id: string;
  client_name: string;
  host_id: string;
}

/** 被控端用户对远程接入请求的决策动作。 */
export type HostConsentDecision = 'approve' | 'approve_and_trust' | 'reject';

/** 启动内嵌 Windows 被控服务入参（与 Rust `StartLocalHostParams` 一一对应）。 */
export interface StartLocalHostParams {
  signaling_url: string;
  access_token: string;
  email: string;
  host_id: string;
  display_name: string;
  fps: number;
  bitrate_kbps: number;
  max_width: number;
  monitor_index: number;
  encoder: HostEncoderPreference;
  audio_enabled: boolean;
  clipboard_enabled: boolean;
  ffmpeg_path?: string;
  minimize_to_tray: boolean;
  require_consent?: boolean;
  trusted_clients?: string[];
  file_receive_dir?: string;
}

/** Tauri Rust -> 前端事件名常量。 */
export const TAURI_EVENTS = {
  hostStatus: 'telekin://host-status',
  consentRequest: 'telekin://consent-request',
} as const;

const WEB_PLATFORM_FALLBACK: RuntimePlatformInfo = {
  is_tauri: false,
  os: 'web',
  can_host_desktop: false,
  app_version: 'web',
};

const STOPPED_HOST_FALLBACK: LocalHostStatusSnapshot = {
  lifecycle: 'stopped',
  host_id: null,
  display_name: null,
  encoder_label: null,
  monitor_count: 0,
  active_client_name: null,
  last_error: null,
  minimize_to_tray: true,
};

const UNSUPPORTED_MINI_WINDOW_FALLBACK: MiniWindowState = {
  enabled: false,
  always_on_top: false,
  opacity: 1,
  supported: false,
};

/** 判断当前页面是否运行在 Tauri 原生容器内（支持桌面端与 Android 端）。 */
export function isTauriRuntime(): boolean {
  if (typeof window === 'undefined') {
    return false;
  }
  const win = window as Window & { __TAURI_INTERNALS__?: unknown };
  if (win.__TAURI_INTERNALS__ !== undefined) {
    return true;
  }
  const host = window.location?.hostname ?? '';
  const proto = window.location?.protocol ?? '';
  return host === 'tauri.localhost' || host.endsWith('.tauri.localhost') || proto === 'tauri:';
}

/** 动态调用 Tauri IPC 命令；纯网页环境下不加载原生桥接。 */
async function invokeTauri<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  const { invoke } = await import('@tauri-apps/api/core');
  return invoke<T>(command, args);
}

/** 获取当前运行平台信息（纯网页环境返回 `web` 降级对象）。 */
export async function getRuntimePlatform(): Promise<RuntimePlatformInfo> {
  if (!isTauriRuntime()) {
    return WEB_PLATFORM_FALLBACK;
  }
  try {
    return await invokeTauri<RuntimePlatformInfo>('get_runtime_platform');
  } catch {
    return WEB_PLATFORM_FALLBACK;
  }
}

/** 探测本机 Windows 显示器、默认主机名与 FFmpeg 硬件编码器可用性。 */
export async function probeLocalHostEnv(ffmpegPath?: string): Promise<LocalHostEnvInfo> {
  if (!isTauriRuntime()) {
    return {
      supported: false,
      default_host_id: '',
      default_display_name: '',
      monitors: [],
      ffmpeg_available: false,
      detected_encoder: null,
      ffmpeg_error: null,
    };
  }
  return invokeTauri<LocalHostEnvInfo>('probe_local_host_env', {
    ffmpegPath: ffmpegPath?.trim() || undefined,
  });
}

/** 探测本机能力，网页环境或 IPC 调用失败时返回 null。 */
export async function probeStage3Capabilities(ffmpegPath?: string): Promise<Stage3CapabilitiesSnapshot | null> {
  if (!isTauriRuntime()) return null;
  try {
    return await invokeTauri<Stage3CapabilitiesSnapshot>('probe_stage3_capabilities', {
      ffmpegPath: ffmpegPath?.trim() || undefined,
    });
  } catch {
    return null;
  }
}

/** 执行 Windows 服务操作，网页环境返回 null，IPC 失败交由调用方处理。 */
export async function manageWindowsService(
  action: 'install' | 'uninstall' | 'status',
): Promise<ServiceActionResult | null> {
  if (!isTauriRuntime()) return null;
  return invokeTauri<ServiceActionResult>('manage_windows_service', { action });
}

/** 获取当前内嵌被控服务状态快照。 */
export async function getLocalHostStatus(): Promise<LocalHostStatusSnapshot> {
  if (!isTauriRuntime()) {
    return STOPPED_HOST_FALLBACK;
  }
  return invokeTauri<LocalHostStatusSnapshot>('get_local_host_status');
}

/** 启动内嵌 Windows 被控服务（自动使用当前账号登录态令牌绑定上线）。 */
export async function startLocalHost(
  params: StartLocalHostParams,
): Promise<LocalHostStatusSnapshot> {
  return invokeTauri<LocalHostStatusSnapshot>('start_local_host', { params });
}

/** 优雅停止内嵌 Windows 被控服务并关闭当前远程会话。 */
export async function stopLocalHost(): Promise<LocalHostStatusSnapshot> {
  if (!isTauriRuntime()) {
    return STOPPED_HOST_FALLBACK;
  }
  return invokeTauri<LocalHostStatusSnapshot>('stop_local_host');
}

/** 更新 Windows 桌面端「关闭窗口时最小化到系统托盘」偏好。 */
export async function setMinimizeToTray(enabled: boolean): Promise<boolean> {
  if (!isTauriRuntime()) {
    return false;
  }
  return invokeTauri<boolean>('set_minimize_to_tray', { enabled });
}

/**
 * 订阅内嵌被控服务状态推送事件。
 *
 * @returns 取消订阅清理函数；纯网页环境下返回空操作函数。
 */
export async function subscribeLocalHostStatus(
  handler: (snapshot: LocalHostStatusSnapshot) => void,
): Promise<() => void> {
  if (!isTauriRuntime()) {
    return () => undefined;
  }
  const { listen } = await import('@tauri-apps/api/event');
  const unlisten = await listen<LocalHostStatusSnapshot>(TAURI_EVENTS.hostStatus, (event) => {
    handler(event.payload);
  });
  return unlisten;
}

/** 切换桌面端原生悬浮小窗（置顶/尺寸/透明），网页与移动端安全降级为 `supported: false`。 */
export async function setMiniWindowMode(options: {
  enabled: boolean;
  alwaysOnTop: boolean;
  width?: number;
  height?: number;
  opacity?: number;
}): Promise<MiniWindowState> {
  if (!isTauriRuntime()) {
    return UNSUPPORTED_MINI_WINDOW_FALLBACK;
  }
  try {
    return await invokeTauri<MiniWindowState>('set_mini_window_mode', {
      enabled: options.enabled,
      alwaysOnTop: options.alwaysOnTop,
      width: options.width,
      height: options.height,
      opacity: options.opacity,
    });
  } catch {
    return UNSUPPORTED_MINI_WINDOW_FALLBACK;
  }
}

/** 回复被控端本机确认弹窗的授权决定（同意、永久信任或拒绝）。 */
export async function respondHostConsent(
  sessionId: string,
  decision: HostConsentDecision,
  reason?: string,
): Promise<boolean> {
  if (!isTauriRuntime()) {
    return false;
  }
  try {
    return await invokeTauri<boolean>('respond_host_consent', {
      sessionId,
      decision,
      reason: reason?.trim() || undefined,
    });
  } catch {
    return false;
  }
}

/**
 * 订阅被控端远程接入本机确认请求事件。
 *
 * @returns 取消订阅清理函数；纯网页环境下返回空操作函数。
 */
export async function subscribeHostConsentRequests(
  handler: (req: HostConsentRequestEvent) => void,
): Promise<() => void> {
  if (!isTauriRuntime()) {
    return () => undefined;
  }
  const { listen } = await import('@tauri-apps/api/event');
  const unlisten = await listen<HostConsentRequestEvent>(TAURI_EVENTS.consentRequest, (event) => {
    handler(event.payload);
  });
  return unlisten;
}
