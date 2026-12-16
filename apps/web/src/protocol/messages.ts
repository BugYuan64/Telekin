/**
 * 与 Rust `telekin-protocol` v2 严格对齐的 TypeScript 协议模型与本地配置存储。
 *
 * 职责：
 * - 定义账号资料、账号绑定设备摘要、信令 WebSocket 帧与 WebRTC 双 DataChannel 控制帧类型；
 * - 提供登录会话令牌、连接参数、ICE 配置与 Windows 本机被控偏好的安全持久化读写。
 */

import qualityPresetsJson from '../../../../crates/telekin-protocol/quality-presets.json';
import { DEFAULT_LOCAL_SHORTCUTS, sanitizeLocalShortcuts } from '../components/remote/RemoteShortcuts';
import { COPY } from '../copy/zhCN';
import { getNativeAndroidDeviceName, type HostEncoderPreference } from '../desktop/tauriBridge';

export const DEFAULT_SIGNALING_WS_URL = 'wss://remote.wsnbb.shop/ws';
export const POINTER_CHANNEL_LABEL = 'pointer';
export const CONTROL_CHANNEL_LABEL = 'control';
export const MEDIA_CHANNEL_LABEL = 'media_raw';
export const MEDIA_KEYFRAME_CHANNEL_LABEL = 'media_key';
export const FILE_CHANNEL_LABEL = 'file_transfer';
export const MAX_VIRTUAL_MONITORS = 4;
export const MAX_TOUCH_POINTS = 10;
export const MAX_GAMEPAD_SLOTS = 4;
export const MAX_CLIPBOARD_HTML_BYTES = 512 * 1024;
export const MAX_CLIPBOARD_IMAGE_BASE64_BYTES = 3 * 1024 * 1024;

export type AudioProcessingMode = 'raw_stereo' | 'voice_aec' | 'night_normalize';
export type SecondScreenOrientation = 'landscape' | 'portrait';

export interface AudioDeviceInfo {
  id: string;
  name: string;
  is_default?: boolean;
  is_virtual?: boolean;
}

export interface GamepadState {
  slot: number;
  seq?: number;
  buttons: number;
  left_trigger: number;
  right_trigger: number;
  thumb_lx: number;
  thumb_ly: number;
  thumb_rx: number;
  thumb_ry: number;
}

export interface ClipboardSyncPayload {
  text: string;
  html?: string;
  image_png_base64?: string;
}

export type TouchEventPhase = 'down' | 'move' | 'up' | 'cancel';

export interface TouchPoint {
  id: number;
  x: number;
  y: number;
  pressure?: number;
  radius_x?: number;
  radius_y?: number;
}

export type TouchMode = 'immersive' | 'trackpad';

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

export type DeviceKind = 'desktop' | 'mobile' | 'tablet';
export type DeviceOs = 'windows' | 'macos' | 'linux' | 'android' | 'ios' | 'web';

export interface ClientDeviceInfo {
  device_id: string;
  display_name: string;
  device_kind: DeviceKind;
  os: DeviceOs;
  linked_host_id?: string | null;
}

export interface ClientDeviceSummary {
  device_id: string;
  display_name: string;
  device_kind: DeviceKind;
  os: DeviceOs;
  online: boolean;
  bound_at_ms: number;
  last_seen_ms: number;
  linked_host_id?: string | null;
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
  | { type: 'client_auth'; token: string; device?: ClientDeviceInfo }
  | {
      type: 'client_authenticated';
      user: UserProfile;
      hosts: HostSummary[];
      active_host_id?: string | null;
      client_devices?: ClientDeviceSummary[];
    }
  | { type: 'client_list_hosts' }
  | {
      type: 'host_list';
      hosts: HostSummary[];
      active_host_id?: string | null;
      client_devices?: ClientDeviceSummary[];
    }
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

export type VideoCodec = 'h264' | 'h265' | 'av1';
export type ChromaSubsampling = 'yuv420' | 'yuv444';
export type ColorDepth = 'bit8' | 'bit10_hdr10';
export type MediaTransportMode = 'webrtc_rtp' | 'webcodecs_dc';
export type PrivilegeLevel = 'standard_user' | 'elevated_admin' | 'system_service';
export type PrivacyScreenMode = 'off' | 'dwm_curtain' | 'virtual_display_only';
export type ControlOwnershipMode = 'unowned' | 'human' | 'builtin_agent' | 'external_agent';

export function isAgentOwnershipMode(mode: ControlOwnershipMode | null | undefined): boolean {
  return mode === 'builtin_agent' || mode === 'external_agent';
}

export interface ControlOwnershipState {
  mode: ControlOwnershipMode;
  epoch: number;
  agent_paused: boolean;
  external_agent_allowed: boolean;
  active_actor?: string | null;
  active_task_id?: string | null;
}

export type ObservationCoordSpace = 'native_monitor' | 'observation_image';
export type ObserveMode = 'auto' | 'hybrid' | 'ui_tree_only' | 'vision_only';
export type ObservationImageFormat = 'jpeg' | 'png';
export type UiTreeStatus = 'ok' | 'sparse' | 'timed_out' | 'unavailable' | 'skipped' | 'unsupported_platform';
export type ObservationChannelHint = 'ui_tree' | 'hybrid' | 'vision';

export interface AgentPoint {
  x: number;
  y: number;
}

export interface UiElementRect extends AgentPoint {
  width: number;
  height: number;
}

export interface UiElementNode {
  element_id: string;
  control_type: string;
  name: string;
  automation_id?: string | null;
  value?: string | null;
  is_password: boolean;
  enabled: boolean;
  focused: boolean;
  interactive: boolean;
  rect: UiElementRect;
  image_rect?: UiElementRect | null;
  patterns?: string[];
}

export interface UiTreeSnapshot {
  status: UiTreeStatus;
  window_title?: string | null;
  process_id?: number | null;
  capture_ms: number;
  total_visited: number;
  truncated: boolean;
  elements: UiElementNode[];
}

export interface EncodedObservationImage {
  format: ObservationImageFormat;
  mime_type: string;
  width: number;
  height: number;
  source_width: number;
  source_height: number;
  byte_len: number;
  annotated: boolean;
  data_base64: string;
}

export interface HybridObserveOptions {
  monitor_index?: number;
  mode?: ObserveMode;
  max_edge?: number;
  quality?: number;
  format?: ObservationImageFormat;
  annotate_elements?: boolean;
  max_ui_nodes?: number;
  ui_timeout_ms?: number;
  query?: string | null;
}

export interface ObservationSnapshotMeta {
  observation_id: number;
  topology_generation: number;
  monitor_index: number;
  left: number;
  top: number;
  width: number;
  height: number;
  captured_at_ms: number;
  image_width: number;
  image_height: number;
  ui_tree_status: UiTreeStatus;
  recommended_channel: ObservationChannelHint;
  ui_element_count: number;
}

export interface HybridObservation {
  meta: ObservationSnapshotMeta;
  ui_tree: UiTreeSnapshot;
  image?: EncodedObservationImage | null;
  recommended_channel: ObservationChannelHint;
  routing_reason: string;
}

export type AgentAction =
  | { kind: 'screenshot_observe'; monitor_index: number }
  | { kind: 'observe_hybrid'; options?: HybridObserveOptions }
  | { kind: 'click_element'; element_id: string; button: MouseButtonKind }
  | { kind: 'invoke_element'; element_id: string }
  | { kind: 'set_element_value'; element_id: string; text: string; submit?: boolean }
  | { kind: 'move'; at: AgentPoint }
  | { kind: 'click'; at: AgentPoint; button: MouseButtonKind }
  | { kind: 'double_click'; at: AgentPoint; button: MouseButtonKind }
  | { kind: 'drag'; from: AgentPoint; to: AgentPoint; button: MouseButtonKind; duration_ms: number }
  | { kind: 'scroll'; at: AgentPoint; delta_x: number; delta_y: number }
  | { kind: 'type_text'; text: string }
  | { kind: 'key_press'; code: string }
  | { kind: 'shortcut'; codes: string[] }
  | { kind: 'sync_lock_keys'; caps_lock: boolean; num_lock: boolean; scroll_lock: boolean }
  | { kind: 'clipboard_read' }
  | { kind: 'clipboard_write'; text: string }
  | { kind: 'release_all' };

export interface AgentActionRequest {
  request_id: string;
  expected_control_epoch?: number | null;
  observation_id?: number | null;
  coord_space?: ObservationCoordSpace;
  action: AgentAction;
}

export type AgentActionStatus =
  | 'observed'
  | 'injected'
  | 'dry_run'
  | 'rejected'
  | 'interrupted'
  | 'partially_injected';

export type AgentErrorCode =
  | 'invalid_action'
  | 'stale_observation'
  | 'out_of_bounds_target'
  | 'element_not_found'
  | 'ownership_changed'
  | 'controller_busy'
  | 'permission_denied'
  | 'rate_limited'
  | 'unsupported_platform'
  | 'capture_unavailable'
  | 'injection_failed';

export interface AgentActionOutcome {
  request_id: string;
  status: AgentActionStatus;
  control_epoch: number;
  error_code?: AgentErrorCode | null;
  message: string;
  events_accepted: number;
  channel_used?: ObservationChannelHint | null;
  clipboard_text?: string | null;
  observation?: ObservationSnapshotMeta | null;
}

export type AgentTaskStatus = 'idle' | 'running' | 'completed' | 'interrupted_by_human' | 'failed' | 'cancelled';

export interface AgentStepRecord {
  step_index: number;
  timestamp_ms: number;
  channel: ObservationChannelHint;
  action_kind: string;
  action_summary: string;
  status: string;
  detail: string;
}

export interface AgentTaskReport {
  task_id: string;
  source: ControlOwnershipMode;
  actor: string;
  goal: string;
  status: AgentTaskStatus;
  started_at_ms: number;
  updated_at_ms: number;
  finished_at_ms?: number | null;
  current_step: number;
  max_steps: number;
  progress_percent: number;
  current_phase: string;
  ui_tree_actions: number;
  vision_actions: number;
  steps: AgentStepRecord[];
  summary?: string | null;
  last_error?: string | null;
}

export interface AgentReportSnapshot {
  ownership: ControlOwnershipState;
  active_task?: AgentTaskReport | null;
  recent_tasks: AgentTaskReport[];
}

export interface BuiltinAgentTaskRequest {
  goal: string;
  monitor_index?: number;
  observe_mode?: ObserveMode;
  max_steps?: number;
  api_base_url?: string | null;
  api_key?: string | null;
  model?: string | null;
  dry_run?: boolean;
}

export type MouseMode = 'smart' | 'game' | 'emulated';
export type FileConflictPolicy = 'rename' | 'overwrite' | 'skip';
export type ConsentStatus = 'pending' | 'approved' | 'rejected';

export type LocalShortcutAction =
  | 'toggle_fullscreen'
  | 'toggle_hud'
  | 'toggle_game_mouse'
  | 'prev_monitor'
  | 'next_monitor'
  | 'zoom_reset'
  | 'zoom_in'
  | 'zoom_out'
  | 'toggle_mini_window'
  | 'send_sas';

export interface LocalShortcutBinding {
  action: LocalShortcutAction;
  combo: string;
  enabled: boolean;
}

export interface SessionConsentState {
  status: ConsentStatus;
  host_name: string;
  client_name: string;
  reason?: string | null;
}

export type VirtualDisplayCommand =
  | {
      op: 'apply_mode';
      monitor_index: number;
      width: number;
      height: number;
      refresh_hz: number;
    }
  | {
      op: 'create_virtual_display';
      width: number;
      height: number;
      refresh_hz: number;
    }
  | { op: 'remove_virtual_display'; monitor_index: number }
  | { op: 'restore_all' }
  | { op: 'refresh_topology' };

export interface HostFeatureState {
  privilege_level: PrivilegeLevel;
  can_send_sas: boolean;
  privacy_screen: PrivacyScreenMode;
  virtual_display_driver?: string | null;
  virtual_monitor_count: number;
  max_virtual_monitors?: number;
  auto_restore_display_on_disconnect?: boolean;
  active_codec: VideoCodec;
  active_chroma: ChromaSubsampling;
  active_color_depth: ColorDepth;
  active_transport: MediaTransportMode;
  supported_codecs: VideoCodec[];
  supports_yuv444: boolean;
  supports_hdr10: boolean;
  supports_multi_touch?: boolean;
  max_touch_points?: number;
  capture_pixel_format?: string | null;
  input_backend?: string | null;
  gpu_adapter?: string | null;
  codec_policy_notes?: string[];
  supports_gamepad?: boolean;
  max_gamepads?: number;
  gamepad_driver?: string | null;
  audio_devices?: AudioDeviceInfo[];
  active_audio_device_id?: string | null;
  audio_processing_mode?: AudioProcessingMode;
  host_audio_muted?: boolean;
}

export interface FeatureActionResult {
  ok: boolean;
  feature: string;
  message: string;
}

export type QualityTier = 'smooth' | 'hd' | 'qhd' | 'native';

export interface QualityTierSpec {
  id: QualityTier;
  label: string;
  maxWidth: number;
  baseBitrateKbps: number;
  description: string;
}

export const STREAM_CONFIG_SCHEMA_VERSION = qualityPresetsJson.schema_version;
export const QUALITY_FPS_SPEC = { ...qualityPresetsJson.fps } as const;
export const QUALITY_BITRATE_SPEC = { ...qualityPresetsJson.bitrate } as const;
export const QUALITY_TIER_SPECS: readonly QualityTierSpec[] = qualityPresetsJson.tiers.map((tier) => ({
  id: tier.id as QualityTier,
  label: tier.label,
  maxWidth: tier.max_width,
  baseBitrateKbps: tier.base_bitrate_kbps,
  description: tier.description,
}));

/** 解析画质档位枚举，兼容旧别名 `fhd -> qhd`。 */
export function parseQualityTier(raw: unknown): QualityTier | null {
  if (typeof raw !== 'string') return null;
  const normalized = raw.trim().toLowerCase();
  if (normalized === 'smooth' || normalized === 'hd' || normalized === 'qhd' || normalized === 'native') {
    return normalized;
  }
  if (normalized === 'fhd') return 'qhd';
  return null;
}

/** 按档位 ID 返回唯一数据源定义的档位规格。 */
export function getQualityTierSpec(tier: QualityTier): QualityTierSpec {
  return QUALITY_TIER_SPECS.find((item) => item.id === tier) ?? QUALITY_TIER_SPECS[1];
}

/** 按最大宽度推导最接近的画质档位（0 表示原画）。 */
export function inferQualityTierFromMaxWidth(maxWidth: number): QualityTier {
  if (!Number.isFinite(maxWidth) || maxWidth <= 0 || maxWidth >= 3200) return 'native';
  if (maxWidth < 1600) return 'smooth';
  if (maxWidth < 2240) return 'hd';
  return 'qhd';
}

/** 根据目标帧率计算相对于 30fps 基准码率的缩放系数（[0.6, 2.0]）。 */
export function qualityFpsFactor(fps: number): number {
  const safeFps = Number.isFinite(fps) ? fps : QUALITY_BITRATE_SPEC.reference_fps;
  const clampedFps = Math.min(QUALITY_FPS_SPEC.protocol_max, Math.max(QUALITY_FPS_SPEC.protocol_min, safeFps));
  const rawFactor = Math.pow(clampedFps / QUALITY_BITRATE_SPEC.reference_fps, QUALITY_BITRATE_SPEC.fps_exponent);
  return Math.min(QUALITY_BITRATE_SPEC.max_factor, Math.max(QUALITY_BITRATE_SPEC.min_factor, rawFactor));
}

/** 计算给定档位与帧率下的有效码率（kbps）；若指定手动覆盖码率则直接裁剪返回。 */
export function effectiveBitrateFor(
  tier: QualityTier,
  fps: number,
  customBitrateKbps?: number | null,
): number {
  const { min_kbps: minKbps, max_kbps: maxKbps, round_step_kbps: roundStep } = QUALITY_BITRATE_SPEC;
  if (customBitrateKbps != null && Number.isFinite(customBitrateKbps)) {
    return Math.min(maxKbps, Math.max(minKbps, Math.round(customBitrateKbps)));
  }
  const spec = getQualityTierSpec(tier);
  const rounded = Math.round((spec.baseBitrateKbps * qualityFpsFactor(fps)) / roundStep) * roundStep;
  return Math.min(maxKbps, Math.max(minKbps, rounded));
}

export type MobileNetworkKind = 'wifi' | 'cellular' | 'unknown';

export interface NetworkInformationLike {
  type?: string | null;
  effectiveType?: string | null;
}

/** 识别移动端当前网络类型；不可用或未知一律返回 `unknown`（按 30fps 保守默认处理）。 */
export function detectMobileNetworkKind(conn?: NetworkInformationLike | null): MobileNetworkKind {
  const connection =
    conn !== undefined
      ? conn
      : typeof navigator !== 'undefined'
        ? (navigator as Navigator & { connection?: NetworkInformationLike }).connection
        : undefined;
  const rawType = typeof connection?.type === 'string' ? connection.type.trim().toLowerCase() : '';
  if (rawType === 'wifi' || rawType === 'ethernet') return 'wifi';
  if (rawType === 'cellular') return 'cellular';
  return 'unknown';
}

export interface LegacyPresetMigration {
  tier: QualityTier;
  fps: number;
  allowHighFps?: boolean;
}

/** 将 v1 旧画质预设 ID 映射为解耦后的档位与帧率组合。 */
export function migrateLegacyPresetId(presetId: string): LegacyPresetMigration | null {
  switch (presetId) {
    case 'smooth':
      return { tier: 'smooth', fps: 30 };
    case 'balanced':
      return { tier: 'hd', fps: 60 };
    case 'ultra':
      return { tier: 'qhd', fps: 60 };
    case 'nativeHighFps':
      return { tier: 'native', fps: 120, allowHighFps: true };
    default:
      return null;
  }
}

export interface StreamConfig {
  embed_cursor?: boolean;
  quality_tier?: QualityTier;
  fps: number;
  bitrate_kbps: number;
  monitor_index?: number;
  audio_enabled?: boolean;
  max_width?: number;
  codec?: VideoCodec;
  chroma?: ChromaSubsampling;
  color_depth?: ColorDepth;
  transport_mode?: MediaTransportMode;
  audio_device_id?: string;
  audio_processing_mode?: AudioProcessingMode;
  mute_host_audio?: boolean;
}

export interface RemoteCursorState {
  x: number;
  y: number;
  shape: CursorShapeKind;
  visible: boolean;
}

export type PointerMessage =
  | ({ type: 'cursor_state' } & RemoteCursorState)
  | { type: 'mouse_move'; seq?: number; x: number; y: number }
  | { type: 'mouse_move_relative'; seq?: number; dx: number; dy: number }
  | { type: 'mouse_wheel'; delta_x: number; delta_y: number }
  | { type: 'touch_move'; seq?: number; points: TouchPoint[] }
  | ({ type: 'gamepad_state' } & GamepadState);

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
      seq?: number;
      button: MouseButtonKind;
      pressed: boolean;
      x?: number;
      y?: number;
    }
  | {
      type: 'touch_event';
      seq?: number;
      phase: TouchEventPhase;
      points: TouchPoint[];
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
  | {
      type: 'clipboard_sync';
      text: string;
      seq: number;
      source: ClipboardSource;
      html?: string;
      image_png_base64?: string;
    }
  | ({ type: 'stream_config' } & StreamConfig)
  | { type: 'request_keyframe' }
  | { type: 'send_sas' }
  | { type: 'set_privacy_screen'; enabled: boolean }
  | { type: 'virtual_display_control'; command: VirtualDisplayCommand }
  | ({ type: 'host_feature_state' } & HostFeatureState)
  | ({ type: 'feature_action_result' } & FeatureActionResult)
  | { type: 'request_human_takeover' }
  | { type: 'set_external_agent_allowed'; allowed: boolean }
  | { type: 'builtin_agent_start'; request: BuiltinAgentTaskRequest }
  | { type: 'builtin_agent_cancel'; task_id?: string | null }
  | { type: 'request_agent_snapshot' }
  | ({ type: 'control_ownership_changed' } & ControlOwnershipState)
  | ({ type: 'agent_task_update' } & AgentTaskReport)
  | ({ type: 'agent_report_snapshot' } & AgentReportSnapshot)
  | { type: 'agent_action'; request: AgentActionRequest }
  | ({ type: 'agent_action_outcome' } & AgentActionOutcome)
  | ({ type: 'host_telemetry' } & HostTelemetry)
  | {
      type: 'file_transfer_offer';
      transfer_id: string;
      file_name: string;
      file_size: number;
      conflict_policy?: FileConflictPolicy;
    }
  | {
      type: 'file_transfer_accept';
      transfer_id: string;
      offset: number;
      resolved_name: string;
      receive_dir: string;
    }
  | {
      type: 'file_transfer_complete';
      transfer_id: string;
      saved_path: string;
      bytes_written: number;
      skipped?: boolean;
    }
  | { type: 'file_transfer_error'; transfer_id: string; reason: string }
  | { type: 'file_transfer_cancel'; transfer_id: string }
  | { type: 'file_transfer_pause'; transfer_id: string }
  | { type: 'file_transfer_resume'; transfer_id: string }
  | { type: 'file_transfer_paused'; transfer_id: string; offset: number }
  | { type: 'gamepad_connect'; slot: number; connected: boolean }
  | { type: 'gamepad_rumble'; slot: number; large_motor: number; small_motor: number }
  | { type: 'refresh_audio_devices' }
  | ({ type: 'session_consent_state' } & SessionConsentState)
  | { type: 'ping_control'; ts_ms: number }
  | { type: 'pong_control'; ts_ms: number };

export interface ClientSettings {
  signalingUrl: string;
  clientName: string;
  streamConfigVersion: number;
  streamConfigCustomized: boolean;
  defaultQualityTier: QualityTier;
  defaultFps: number;
  defaultBitrateKbps: number;
  defaultMaxWidth: number;
  customBitrateKbps: number | null;
  allowHighFps: boolean;
  streamConfigMigrationNotice?: string | null;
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
  autoHostOnLogin: boolean;
  requireConsent?: boolean;
  trustedClients?: string[];
  fileReceiveDir?: string;
}

/** 独立版本化存储的本机被控安全、信任控制端与文件接收目录偏好。 */
export interface HostSecurityPrefs {
  requireConsent: boolean;
  trustedClients: string[];
  fileReceiveDir: string;
}

/** 跨系统快捷键按键映射策略（如 macOS Command <-> Windows Ctrl）。 */
export type OsKeyMapMode = 'off' | 'mac_to_win';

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
  /** 跨系统按键映射（默认关闭；开启 mac_to_win 时将 Command 与 Ctrl 互换，便于 macOS 控 Windows）。 */
  osKeyMapMode?: OsKeyMapMode;
}

/** 持久化在本地的 v0.7.0 鼠标模式、游戏灵敏度、本地快捷键与文件冲突策略。 */
export interface RemoteControlPrefs {
  mouseMode: MouseMode;
  gameMouseSpeed: number;
  localShortcuts: LocalShortcutBinding[];
  fileConflictPolicy: FileConflictPolicy;
}

/** 持久化在本地的 v0.8.0 移动端触控手势、键位映射与悬浮监控偏好。 */
export interface MobileControlPrefs {
  touchMode: TouchMode;
  showFloatingMouse: boolean;
  showTelemetryPill: boolean;
  adaptivePointerCurve: boolean;
  inertialScroll: boolean;
  hapticFeedback: boolean;
  keyMappingEnabled: boolean;
  activeKeyMappingProfileId: string;
  keyMappingOpacity: number;
}

/** 持久化在本地的虚拟手柄与客户端音频策略偏好。 */
export interface GamepadPrefs {
  enabled: boolean;
  deadzone: number;
  rumbleEnabled: boolean;
}

export interface AudioClientPrefs {
  processingMode: AudioProcessingMode;
  muteHostAudio: boolean;
  outputSinkId: string;
}

const LOCAL_HOST_STORAGE_KEY = 'telekin.localHost.v1';
const HOST_SECURITY_STORAGE_KEY = 'telekin.hostSecurity.v1';
const FAVORITE_HOSTS_STORAGE_KEY = 'telekin.favoriteHosts.v1';
const RECENT_HOSTS_STORAGE_KEY = 'telekin.recentHosts.v1';
const HOST_MONITORS_STORAGE_KEY = 'telekin.hostMonitors.v1';
const GAMEPAD_PREFS_STORAGE_KEY = 'telekin.gamepadPrefs.v1';
const AUDIO_CLIENT_PREFS_STORAGE_KEY = 'telekin.audioClientPrefs.v1';
const SETTINGS_STORAGE_KEY = 'telekin.settings.v1';
const AUTH_STORAGE_KEY = 'telekin.auth.v1';
const REMOTE_INPUT_STORAGE_KEY = 'telekin.remoteInput.v1';
const REMOTE_CONTROL_STORAGE_KEY = 'telekin.remoteControl.v1';
const MOBILE_CONTROL_STORAGE_KEY = 'telekin.mobileControl.v1';
const DEVICE_ID_STORAGE_KEY = 'telekin.deviceId.v1';
const MAX_RECENT_HOSTS = 10;
const MAX_REMEMBERED_HOST_MONITORS = 64;
let fallbackDeviceId: string | undefined;

/** 返回内置或构建环境变量指定的默认信令 WebSocket 地址。 */
export function getDefaultSignalingWsUrl(): string {
  const envUrl = (import.meta.env.VITE_SIGNALING_WS_URL as string | undefined)?.trim() ?? '';
  return isValidSignalingWsUrl(envUrl) ? envUrl : DEFAULT_SIGNALING_WS_URL;
}

export type DefaultStreamConfigEntry = Readonly<
  Required<Pick<StreamConfig, 'quality_tier' | 'fps' | 'bitrate_kbps' | 'max_width'>>
>;

function buildDefaultStreamConfigEntry(entry: { tier: string; fps: number }): DefaultStreamConfigEntry {
  const tier = parseQualityTier(entry.tier) ?? 'hd';
  const spec = getQualityTierSpec(tier);
  return {
    quality_tier: tier,
    fps: entry.fps,
    bitrate_kbps: effectiveBitrateFor(tier, entry.fps),
    max_width: spec.maxWidth,
  };
}

export const DESKTOP_DEFAULT_STREAM_CONFIG: DefaultStreamConfigEntry = buildDefaultStreamConfigEntry(
  qualityPresetsJson.defaults.desktop,
);

export const MOBILE_WIFI_DEFAULT_STREAM_CONFIG: DefaultStreamConfigEntry = buildDefaultStreamConfigEntry(
  qualityPresetsJson.defaults.mobile_wifi,
);

export const MOBILE_CELLULAR_DEFAULT_STREAM_CONFIG: DefaultStreamConfigEntry = buildDefaultStreamConfigEntry(
  qualityPresetsJson.defaults.mobile_cellular,
);

export const MOBILE_UNKNOWN_DEFAULT_STREAM_CONFIG: DefaultStreamConfigEntry = buildDefaultStreamConfigEntry(
  qualityPresetsJson.defaults.mobile_unknown,
);

export const MOBILE_DEFAULT_STREAM_CONFIG: DefaultStreamConfigEntry = MOBILE_CELLULAR_DEFAULT_STREAM_CONFIG;

export const LEGACY_V1_DESKTOP_DEFAULT_STREAM_CONFIG = {
  fps: 30,
  bitrate_kbps: 4000,
  max_width: 1920,
} as const;

export const LEGACY_V1_MOBILE_DEFAULT_STREAM_CONFIG = {
  fps: 60,
  bitrate_kbps: 3000,
  max_width: 1280,
} as const;

/** 按端类型与移动端网络类型返回未自定义时的默认推流参数。 */
export function getDefaultStreamConfigForContext(
  isMobileClient: boolean,
  mobileNetworkKind?: MobileNetworkKind,
): Required<Pick<StreamConfig, 'quality_tier' | 'fps' | 'bitrate_kbps' | 'max_width'>> {
  if (!isMobileClient) {
    return { ...DESKTOP_DEFAULT_STREAM_CONFIG };
  }
  const network = mobileNetworkKind ?? detectMobileNetworkKind();
  if (network === 'wifi') return { ...MOBILE_WIFI_DEFAULT_STREAM_CONFIG };
  if (network === 'cellular') return { ...MOBILE_CELLULAR_DEFAULT_STREAM_CONFIG };
  return { ...MOBILE_UNKNOWN_DEFAULT_STREAM_CONFIG };
}

/** 解析默认推流参数：未自定义时桌面 1080p60、移动 Wi‑Fi 1080p60、移动蜂窝/未知网络 1080p30；已自定义则保持用户值。 */
export function resolveDefaultStreamConfig(
  settings: Partial<
    Pick<
      ClientSettings,
      | 'streamConfigCustomized'
      | 'defaultQualityTier'
      | 'defaultFps'
      | 'defaultBitrateKbps'
      | 'defaultMaxWidth'
      | 'customBitrateKbps'
    >
  > &
    Pick<ClientSettings, 'defaultFps' | 'defaultBitrateKbps' | 'defaultMaxWidth'>,
  isMobileClient: boolean,
  mobileNetworkKind?: MobileNetworkKind,
): Required<Pick<StreamConfig, 'quality_tier' | 'fps' | 'bitrate_kbps' | 'max_width'>> {
  const hasCustomBitrate = settings.customBitrateKbps != null && Number.isFinite(settings.customBitrateKbps);
  const matchesKnownDefaultTriple =
    (settings.defaultFps === DESKTOP_DEFAULT_STREAM_CONFIG.fps &&
      settings.defaultBitrateKbps === DESKTOP_DEFAULT_STREAM_CONFIG.bitrate_kbps &&
      settings.defaultMaxWidth === DESKTOP_DEFAULT_STREAM_CONFIG.max_width) ||
    (settings.defaultFps === MOBILE_CELLULAR_DEFAULT_STREAM_CONFIG.fps &&
      settings.defaultBitrateKbps === MOBILE_CELLULAR_DEFAULT_STREAM_CONFIG.bitrate_kbps &&
      settings.defaultMaxWidth === MOBILE_CELLULAR_DEFAULT_STREAM_CONFIG.max_width);
  const matchesDefaultTier =
    settings.defaultQualityTier == null || settings.defaultQualityTier === DESKTOP_DEFAULT_STREAM_CONFIG.quality_tier;

  if (settings.streamConfigCustomized !== true && !hasCustomBitrate && matchesDefaultTier && matchesKnownDefaultTriple) {
    return getDefaultStreamConfigForContext(isMobileClient, mobileNetworkKind);
  }

  const tier = parseQualityTier(settings.defaultQualityTier) ?? inferQualityTierFromMaxWidth(settings.defaultMaxWidth);
  const fps = Math.min(
    QUALITY_FPS_SPEC.protocol_max,
    Math.max(QUALITY_FPS_SPEC.protocol_min, Math.round(settings.defaultFps)),
  );
  const maxWidth = Math.max(0, Math.round(settings.defaultMaxWidth));
  const bitrateKbps = hasCustomBitrate
    ? effectiveBitrateFor(tier, fps, settings.customBitrateKbps)
    : Math.min(
        QUALITY_BITRATE_SPEC.max_kbps,
        Math.max(QUALITY_BITRATE_SPEC.min_kbps, Math.round(settings.defaultBitrateKbps)),
      );

  return {
    quality_tier: tier,
    fps,
    bitrate_kbps: bitrateKbps,
    max_width: maxWidth,
  };
}

/** 返回默认网页客户端连接与画质配置。 */
export function createDefaultClientSettings(): ClientSettings {
  return {
    signalingUrl: '',
    clientName: detectDefaultClientName(),
    streamConfigVersion: STREAM_CONFIG_SCHEMA_VERSION,
    streamConfigCustomized: false,
    defaultQualityTier: DESKTOP_DEFAULT_STREAM_CONFIG.quality_tier,
    defaultFps: DESKTOP_DEFAULT_STREAM_CONFIG.fps,
    defaultBitrateKbps: DESKTOP_DEFAULT_STREAM_CONFIG.bitrate_kbps,
    defaultMaxWidth: DESKTOP_DEFAULT_STREAM_CONFIG.max_width,
    customBitrateKbps: null,
    allowHighFps: false,
    streamConfigMigrationNotice: null,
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

/** 优先读取已保存的设备标识，存储不可用时在当前页面中复用。 */
function getOrCreateClientDeviceId(): string {
  let storage: Storage | undefined;
  try {
    storage = typeof window === 'undefined' ? undefined : window.localStorage;
    const savedId = storage?.getItem(DEVICE_ID_STORAGE_KEY);
    if (savedId && /^[a-zA-Z0-9_-]{3,64}$/.test(savedId)) {
      fallbackDeviceId = savedId;
      return savedId;
    }
  } catch {
    // 隐私模式或嵌入环境可能禁止本地存储。
  }

  if (!fallbackDeviceId) {
    const bytes = new Uint8Array(6);
    if (globalThis.crypto?.getRandomValues) {
      globalThis.crypto.getRandomValues(bytes);
    } else {
      bytes.forEach((_, index) => { bytes[index] = Math.floor(Math.random() * 256); });
    }
    fallbackDeviceId = `dev-${Array.from(bytes, (byte) => byte.toString(16).padStart(2, '0')).join('')}`;
  }
  try {
    storage?.setItem(DEVICE_ID_STORAGE_KEY, fallbackDeviceId);
  } catch {
    // 写入受限时仍可使用当前页面的设备标识。
  }
  return fallbackDeviceId;
}

/** 为账号自动绑定生成稳定标识、设备类别与可识别的设备名称。 */
export function getOrCreateClientDeviceInfo(options: {
  platformOs: string;
  isTauri: boolean;
  customName?: string;
  linkedHostId?: string | null;
}): ClientDeviceInfo {
  const { platformOs, isTauri, customName, linkedHostId } = options;
  const ua = typeof navigator === 'undefined' ? '' : navigator.userAgent;
  const minScreen = typeof screen === 'undefined' ? 0 : Math.min(screen.width, screen.height);
  const name = customName?.trim();
  let os: DeviceOs = 'web';
  let deviceKind: DeviceKind = 'desktop';
  let displayName: string = name || COPY.clientNames.defaultWeb;

  if (platformOs === 'android' || /Android/i.test(ua)) {
    os = 'android';
    deviceKind = /Tablet|Pad/i.test(ua) || (minScreen >= 600 && !/Mobile/i.test(ua)) ? 'tablet' : 'mobile';
    const genericName = /^(?:android(?:[ -]?(?:浏览器|browser|webview))?|chrome(?: mobile)?|telekin web|webview)$/i;
    const uaModel = /;\s*([^;()]+?)\s+Build\//i.exec(ua)?.[1]?.trim();
    const customAndroidName = name && !genericName.test(name) ? name : undefined;
    displayName = getNativeAndroidDeviceName() || customAndroidName || uaModel
      || (deviceKind === 'tablet' ? 'Android 平板' : 'Android 手机');
  } else if (platformOs === 'ios' || /iPhone|iPad|iPod/i.test(ua)) {
    os = 'ios';
    deviceKind = /iPad/i.test(ua) ? 'tablet' : 'mobile';
    displayName = name || (deviceKind === 'tablet' ? 'iPad' : /iPod/i.test(ua) ? 'iPod' : 'iPhone');
  } else if (platformOs === 'windows' || /Windows/i.test(ua)) {
    os = 'windows';
    displayName = name || (isTauri ? 'Windows 电脑' : COPY.clientNames.windows);
  } else if (platformOs === 'macos' || /Mac/i.test(ua)) {
    os = 'macos';
    displayName = name || (isTauri ? 'Mac 电脑' : COPY.clientNames.macos);
  } else if (platformOs === 'linux' || /Linux/i.test(ua)) {
    os = 'linux';
    displayName = name || 'Linux 电脑';
  }

  return {
    device_id: getOrCreateClientDeviceId(),
    display_name: displayName,
    device_kind: deviceKind,
    os,
    linked_host_id: linkedHostId ?? null,
  };
}

/** 显式配置优先；留空或无效时默认使用内置的 VPS 信令服务器地址。 */
export function resolveSignalingWsUrl(configuredUrl: string): string {
  const trimmed = configuredUrl.trim();
  if (isValidSignalingWsUrl(trimmed)) {
    return trimmed;
  }
  return getDefaultSignalingWsUrl();
}

/** 校验显式配置的 WebSocket 地址格式。 */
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
  const wsUrl = resolveSignalingWsUrl(configuredWsUrl);
  try {
    const u = new URL(wsUrl);
    const httpProto = u.protocol === 'wss:' ? 'https:' : 'http:';
    return `${httpProto}//${u.host}`;
  } catch {
    return 'https://remote.wsnbb.shop';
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
    autoHostOnLogin: true,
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
      autoHostOnLogin: typeof parsed.autoHostOnLogin === 'boolean' ? parsed.autoHostOnLogin : defaults.autoHostOnLogin,
      ...(typeof parsed.requireConsent === 'boolean' ? { requireConsent: parsed.requireConsent } : {}),
      ...(Array.isArray(parsed.trustedClients) ? { trustedClients: sanitizeStringList(parsed.trustedClients) } : {}),
      ...(typeof parsed.fileReceiveDir === 'string' ? { fileReceiveDir: parsed.fileReceiveDir.trim() } : {}),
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

export interface ClientSettingsMigrationOptions {
  isMobileClient?: boolean;
  mobileNetworkKind?: MobileNetworkKind;
}

type RawClientSettingsRecord = Partial<ClientSettings> & {
  defaultPresetId?: string;
  presetId?: string;
};

function detectRuntimeIsMobileClient(): boolean {
  if (typeof navigator !== 'undefined' && /Android|iPhone|iPad|iPod|Mobile/i.test(navigator.userAgent)) {
    return true;
  }
  if (typeof window !== 'undefined') {
    return window.matchMedia?.('(pointer: coarse)').matches ?? false;
  }
  return false;
}

function sanitizeCustomIceServers(raw: unknown): IceServerConfig[] {
  if (!Array.isArray(raw)) return [];
  return raw.filter(
    (s): s is IceServerConfig =>
      Boolean(s) && Array.isArray(s.urls) && s.urls.length > 0 && typeof s.urls[0] === 'string',
  );
}

/**
 * 将 v1 客户端设置迁移为 v2 解耦画质配置：
 * - 未自定义且命中旧桌面 (30/4000/1920) 或旧移动 (60/3000/1280) 默认三元组时，升级到 v2 对应端默认值并生成一次性提示；
 * - 未自定义且显式携带旧预设 ID 时按预设映射迁移；
 * - 已自定义配置严格保留用户数值（fps 裁剪至 15–120，保留自定义码率标记），绝不覆盖用户偏好。
 */
export function migrateClientSettingsV1ToV2(
  parsed: RawClientSettingsRecord,
  options?: ClientSettingsMigrationOptions,
): ClientSettings {
  const defaults = createDefaultClientSettings();
  const isMobile = options?.isMobileClient ?? detectRuntimeIsMobileClient();
  const networkKind = options?.mobileNetworkKind ?? (isMobile ? detectMobileNetworkKind() : undefined);
  const contextDefault = getDefaultStreamConfigForContext(isMobile, networkKind);

  const base = {
    signalingUrl: typeof parsed.signalingUrl === 'string' ? parsed.signalingUrl : defaults.signalingUrl,
    clientName:
      typeof parsed.clientName === 'string' && parsed.clientName.trim()
        ? parsed.clientName.trim().slice(0, 64)
        : defaults.clientName,
    customIceServers: sanitizeCustomIceServers(parsed.customIceServers),
  };

  if (typeof parsed.streamConfigVersion === 'number' && parsed.streamConfigVersion >= STREAM_CONFIG_SCHEMA_VERSION) {
    const defaultMaxWidth =
      typeof parsed.defaultMaxWidth === 'number' && Number.isFinite(parsed.defaultMaxWidth)
        ? Math.max(0, Math.round(parsed.defaultMaxWidth))
        : contextDefault.max_width;
    const defaultFps =
      typeof parsed.defaultFps === 'number' && Number.isFinite(parsed.defaultFps)
        ? Math.min(QUALITY_FPS_SPEC.protocol_max, Math.max(QUALITY_FPS_SPEC.protocol_min, Math.round(parsed.defaultFps)))
        : contextDefault.fps;
    const defaultQualityTier =
      parseQualityTier(parsed.defaultQualityTier) ?? inferQualityTierFromMaxWidth(defaultMaxWidth);
    const customBitrateKbps =
      typeof parsed.customBitrateKbps === 'number' && Number.isFinite(parsed.customBitrateKbps)
        ? Math.min(
            QUALITY_BITRATE_SPEC.max_kbps,
            Math.max(QUALITY_BITRATE_SPEC.min_kbps, Math.round(parsed.customBitrateKbps)),
          )
        : null;
    const defaultBitrateKbps =
      customBitrateKbps != null
        ? customBitrateKbps
        : typeof parsed.defaultBitrateKbps === 'number' && Number.isFinite(parsed.defaultBitrateKbps)
          ? Math.min(
              QUALITY_BITRATE_SPEC.max_kbps,
              Math.max(QUALITY_BITRATE_SPEC.min_kbps, Math.round(parsed.defaultBitrateKbps)),
            )
          : effectiveBitrateFor(defaultQualityTier, defaultFps);
    const allowHighFps =
      typeof parsed.allowHighFps === 'boolean'
        ? parsed.allowHighFps || defaultFps > QUALITY_FPS_SPEC.max
        : defaultFps > QUALITY_FPS_SPEC.max;
    const streamConfigMigrationNotice =
      typeof parsed.streamConfigMigrationNotice === 'string' && parsed.streamConfigMigrationNotice.trim()
        ? parsed.streamConfigMigrationNotice
        : null;

    return {
      ...base,
      streamConfigVersion: STREAM_CONFIG_SCHEMA_VERSION,
      streamConfigCustomized: typeof parsed.streamConfigCustomized === 'boolean' ? parsed.streamConfigCustomized : false,
      defaultQualityTier,
      defaultFps,
      defaultBitrateKbps,
      defaultMaxWidth,
      customBitrateKbps,
      allowHighFps,
      streamConfigMigrationNotice,
    };
  }

  // v1 或缺失版本号记录
  const legacyPresetKey = typeof parsed.defaultPresetId === 'string'
    ? parsed.defaultPresetId
    : typeof parsed.presetId === 'string'
      ? parsed.presetId
      : undefined;
  const legacyPreset = parsed.streamConfigCustomized !== true && legacyPresetKey
    ? migrateLegacyPresetId(legacyPresetKey)
    : null;
  if (legacyPreset) {
    const spec = getQualityTierSpec(legacyPreset.tier);
    const migratedBitrate = effectiveBitrateFor(legacyPreset.tier, legacyPreset.fps);
    return {
      ...base,
      streamConfigVersion: STREAM_CONFIG_SCHEMA_VERSION,
      streamConfigCustomized: false,
      defaultQualityTier: legacyPreset.tier,
      defaultFps: legacyPreset.fps,
      defaultBitrateKbps: migratedBitrate,
      defaultMaxWidth: spec.maxWidth,
      customBitrateKbps: null,
      allowHighFps: Boolean(legacyPreset.allowHighFps || legacyPreset.fps > QUALITY_FPS_SPEC.max),
      streamConfigMigrationNotice:
        legacyPreset.fps >= 60 ? COPY.remote.streamConfigUpgradeNotice60 : COPY.remote.streamConfigUpgradeNotice30,
    };
  }

  const hasRawFps = typeof parsed.defaultFps === 'number' && Number.isFinite(parsed.defaultFps);
  const hasRawBitrate = typeof parsed.defaultBitrateKbps === 'number' && Number.isFinite(parsed.defaultBitrateKbps);
  const hasRawWidth = typeof parsed.defaultMaxWidth === 'number' && Number.isFinite(parsed.defaultMaxWidth);
  const rawFps = hasRawFps ? Math.round(parsed.defaultFps!) : LEGACY_V1_DESKTOP_DEFAULT_STREAM_CONFIG.fps;
  const rawBitrate = hasRawBitrate
    ? Math.round(parsed.defaultBitrateKbps!)
    : LEGACY_V1_DESKTOP_DEFAULT_STREAM_CONFIG.bitrate_kbps;
  const rawMaxWidth = hasRawWidth
    ? Math.round(parsed.defaultMaxWidth!)
    : LEGACY_V1_DESKTOP_DEFAULT_STREAM_CONFIG.max_width;

  const matchesOldDesktop =
    rawFps === LEGACY_V1_DESKTOP_DEFAULT_STREAM_CONFIG.fps &&
    rawBitrate === LEGACY_V1_DESKTOP_DEFAULT_STREAM_CONFIG.bitrate_kbps &&
    rawMaxWidth === LEGACY_V1_DESKTOP_DEFAULT_STREAM_CONFIG.max_width;
  const matchesOldMobile =
    rawFps === LEGACY_V1_MOBILE_DEFAULT_STREAM_CONFIG.fps &&
    rawBitrate === LEGACY_V1_MOBILE_DEFAULT_STREAM_CONFIG.bitrate_kbps &&
    rawMaxWidth === LEGACY_V1_MOBILE_DEFAULT_STREAM_CONFIG.max_width;

  if (parsed.streamConfigCustomized !== true && (matchesOldDesktop || matchesOldMobile)) {
    return {
      ...base,
      streamConfigVersion: STREAM_CONFIG_SCHEMA_VERSION,
      streamConfigCustomized: false,
      defaultQualityTier: contextDefault.quality_tier,
      defaultFps: contextDefault.fps,
      defaultBitrateKbps: contextDefault.bitrate_kbps,
      defaultMaxWidth: contextDefault.max_width,
      customBitrateKbps: null,
      allowHighFps: false,
      streamConfigMigrationNotice:
        contextDefault.fps >= 60 ? COPY.remote.streamConfigUpgradeNotice60 : COPY.remote.streamConfigUpgradeNotice30,
    };
  }

  // 用户自定义配置：不改数值，仅按 max_width 归档并升级 schemaVersion = 2
  const preservedFps = Math.min(
    QUALITY_FPS_SPEC.high_fps_max,
    Math.max(QUALITY_FPS_SPEC.min, rawFps),
  );
  const preservedBitrate = Math.min(
    QUALITY_BITRATE_SPEC.max_kbps,
    Math.max(QUALITY_BITRATE_SPEC.min_kbps, rawBitrate),
  );
  const preservedMaxWidth = Math.max(0, rawMaxWidth);
  const inferredTier =
    parseQualityTier(parsed.defaultQualityTier) ?? inferQualityTierFromMaxWidth(preservedMaxWidth);
  const autoBitrate = effectiveBitrateFor(inferredTier, preservedFps);
  const customBitrateKbps = preservedBitrate !== autoBitrate ? preservedBitrate : null;

  return {
    ...base,
    streamConfigVersion: STREAM_CONFIG_SCHEMA_VERSION,
    streamConfigCustomized: true,
    defaultQualityTier: inferredTier,
    defaultFps: preservedFps,
    defaultBitrateKbps: preservedBitrate,
    defaultMaxWidth: preservedMaxWidth,
    customBitrateKbps,
    allowHighFps:
      typeof parsed.allowHighFps === 'boolean'
        ? parsed.allowHighFps || preservedFps > QUALITY_FPS_SPEC.max
        : preservedFps > QUALITY_FPS_SPEC.max,
    streamConfigMigrationNotice: null,
  };
}

/** 安全加载本地持久化的连接与 ICE 配置，并在首次加载 v1 配置时自动执行迁移。 */
export function loadClientSettings(
  storage?: Pick<Storage, 'getItem'> & Partial<Pick<Storage, 'setItem'>>,
  options?: ClientSettingsMigrationOptions,
): ClientSettings {
  const defaults = createDefaultClientSettings();
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    const raw = store?.getItem(SETTINGS_STORAGE_KEY);
    if (!raw) return defaults;
    const parsed = JSON.parse(raw) as RawClientSettingsRecord | null;
    if (!parsed || typeof parsed !== 'object') return defaults;
    const needsMigration =
      typeof parsed.streamConfigVersion !== 'number' ||
      parsed.streamConfigVersion < STREAM_CONFIG_SCHEMA_VERSION;
    const migrated = migrateClientSettingsV1ToV2(parsed, options);
    if (needsMigration) {
      try {
        store?.setItem?.(SETTINGS_STORAGE_KEY, JSON.stringify(migrated));
      } catch {
        // 忽略受限环境写入失败
      }
    }
    return migrated;
  } catch {
    return defaults;
  }
}

/** 持久化客户端连接与 ICE 配置。 */
export function saveClientSettings(
  settings: ClientSettings,
  storage?: Pick<Storage, 'setItem'>,
): void {
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    store?.setItem(SETTINGS_STORAGE_KEY, JSON.stringify(settings));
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
      ...(parsed.osKeyMapMode === 'off' || parsed.osKeyMapMode === 'mac_to_win'
        ? { osKeyMapMode: parsed.osKeyMapMode }
        : {}),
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

/** 去重并清洗字符串列表（保留顺序，忽略空白项）。 */
function sanitizeStringList(raw: unknown, maxItems = 64): string[] {
  if (!Array.isArray(raw)) return [];
  const seen = new Set<string>();
  const result: string[] = [];
  for (const item of raw) {
    if (typeof item !== 'string') continue;
    const trimmed = item.trim();
    if (!trimmed || seen.has(trimmed)) continue;
    seen.add(trimmed);
    result.push(trimmed);
    if (result.length >= maxItems) break;
  }
  return result;
}

/** 返回默认的本机安全与文件接收偏好（默认关闭本机弹窗确认，保留同账号直连）。 */
export function createDefaultHostSecurityPrefs(): HostSecurityPrefs {
  return {
    requireConsent: false,
    trustedClients: [],
    fileReceiveDir: '',
  };
}

/** 安全加载本机安全确认、信任控制端与文件接收目录偏好。 */
export function loadHostSecurityPrefs(storage?: Pick<Storage, 'getItem'>): HostSecurityPrefs {
  const defaults = createDefaultHostSecurityPrefs();
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    const raw = store?.getItem(HOST_SECURITY_STORAGE_KEY);
    if (!raw) return defaults;
    const parsed = JSON.parse(raw) as Partial<HostSecurityPrefs> | null;
    if (!parsed || typeof parsed !== 'object') return defaults;
    return {
      requireConsent: typeof parsed.requireConsent === 'boolean' ? parsed.requireConsent : defaults.requireConsent,
      trustedClients: sanitizeStringList(parsed.trustedClients),
      fileReceiveDir: typeof parsed.fileReceiveDir === 'string' ? parsed.fileReceiveDir.trim() : defaults.fileReceiveDir,
    };
  } catch {
    return defaults;
  }
}

/** 持久化本机安全确认、信任控制端与文件接收目录偏好。 */
export function saveHostSecurityPrefs(
  prefs: HostSecurityPrefs,
  storage?: Pick<Storage, 'setItem'>,
): void {
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    const sanitized: HostSecurityPrefs = {
      requireConsent: Boolean(prefs.requireConsent),
      trustedClients: sanitizeStringList(prefs.trustedClients),
      fileReceiveDir: typeof prefs.fileReceiveDir === 'string' ? prefs.fileReceiveDir.trim() : '',
    };
    store?.setItem(HOST_SECURITY_STORAGE_KEY, JSON.stringify(sanitized));
  } catch {
    // 忽略受限存储异常
  }
}

/** 读取已收藏的远程主机 ID 列表。 */
export function loadFavoriteHostIds(storage?: Pick<Storage, 'getItem'>): string[] {
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    const raw = store?.getItem(FAVORITE_HOSTS_STORAGE_KEY);
    if (!raw) return [];
    return sanitizeStringList(JSON.parse(raw));
  } catch {
    return [];
  }
}

/** 保存已收藏的远程主机 ID 列表。 */
export function saveFavoriteHostIds(
  ids: string[],
  storage?: Pick<Storage, 'setItem'>,
): void {
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    store?.setItem(FAVORITE_HOSTS_STORAGE_KEY, JSON.stringify(sanitizeStringList(ids)));
  } catch {
    // 忽略受限存储异常
  }
}

/** 读取最近连接过的远程主机 ID 列表（按最近优先排序）。 */
export function loadRecentHostIds(storage?: Pick<Storage, 'getItem'>): string[] {
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    const raw = store?.getItem(RECENT_HOSTS_STORAGE_KEY);
    if (!raw) return [];
    return sanitizeStringList(JSON.parse(raw), MAX_RECENT_HOSTS);
  } catch {
    return [];
  }
}

/** 将指定主机 ID 记录为最近连接并置顶，返回更新后的列表。 */
export function recordRecentHostId(
  hostId: string,
  storage?: Pick<Storage, 'getItem' | 'setItem'>,
): string[] {
  const trimmed = hostId.trim();
  const current = loadRecentHostIds(storage);
  if (!trimmed) return current;
  const next = [trimmed, ...current.filter((id) => id !== trimmed)].slice(0, MAX_RECENT_HOSTS);
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    store?.setItem(RECENT_HOSTS_STORAGE_KEY, JSON.stringify(next));
  } catch {
    // 忽略受限存储异常
  }
  return next;
}

/** 返回默认的远程鼠标模式、本地快捷键与文件冲突策略配置。 */
export function createDefaultRemoteControlPrefs(): RemoteControlPrefs {
  return {
    mouseMode: 'smart',
    gameMouseSpeed: 1.0,
    localShortcuts: DEFAULT_LOCAL_SHORTCUTS.map((binding) => ({ ...binding })),
    fileConflictPolicy: 'rename',
  };
}

/** 安全加载本地持久化的远程鼠标模式、本地快捷键与文件冲突策略。 */
export function loadRemoteControlPrefs(storage?: Pick<Storage, 'getItem'>): RemoteControlPrefs {
  const defaults = createDefaultRemoteControlPrefs();
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    const raw = store?.getItem(REMOTE_CONTROL_STORAGE_KEY);
    if (!raw) return defaults;
    const parsed = JSON.parse(raw) as Partial<RemoteControlPrefs> | null;
    if (!parsed || typeof parsed !== 'object') return defaults;

    const mouseMode: MouseMode =
      parsed.mouseMode === 'smart' || parsed.mouseMode === 'game' || parsed.mouseMode === 'emulated'
        ? parsed.mouseMode
        : defaults.mouseMode;
    const fileConflictPolicy: FileConflictPolicy =
      parsed.fileConflictPolicy === 'rename' ||
      parsed.fileConflictPolicy === 'overwrite' ||
      parsed.fileConflictPolicy === 'skip'
        ? parsed.fileConflictPolicy
        : defaults.fileConflictPolicy;

    return {
      mouseMode,
      gameMouseSpeed: readPreferenceMultiplier(parsed.gameMouseSpeed, defaults.gameMouseSpeed, 0.2, 3.0),
      localShortcuts: sanitizeLocalShortcuts(parsed.localShortcuts),
      fileConflictPolicy,
    };
  } catch {
    return defaults;
  }
}

/** 持久化远程鼠标模式、本地快捷键与文件冲突策略。 */
export function saveRemoteControlPrefs(
  prefs: RemoteControlPrefs,
  storage?: Pick<Storage, 'setItem'>,
): void {
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    const sanitized: RemoteControlPrefs = {
      mouseMode:
        prefs.mouseMode === 'smart' || prefs.mouseMode === 'game' || prefs.mouseMode === 'emulated'
          ? prefs.mouseMode
          : 'smart',
      gameMouseSpeed: readPreferenceMultiplier(prefs.gameMouseSpeed, 1.0, 0.2, 3.0),
      localShortcuts: sanitizeLocalShortcuts(prefs.localShortcuts),
      fileConflictPolicy:
        prefs.fileConflictPolicy === 'rename' ||
        prefs.fileConflictPolicy === 'overwrite' ||
        prefs.fileConflictPolicy === 'skip'
          ? prefs.fileConflictPolicy
          : 'rename',
    };
    store?.setItem(REMOTE_CONTROL_STORAGE_KEY, JSON.stringify(sanitized));
  } catch {
    // 忽略受限存储异常
  }
}

/** 将归一化坐标裁剪到 `[0, 1]`，防御异常浮点数。 */
export function clampNormalized(value: number): number {
  if (!Number.isFinite(value)) return 0;
  return Math.min(1, Math.max(0, value));
}

/** 返回默认的移动端触控、键位映射与手势增强配置。 */
export function createDefaultMobileControlPrefs(): MobileControlPrefs {
  return {
    touchMode: 'trackpad',
    showFloatingMouse: true,
    showTelemetryPill: true,
    adaptivePointerCurve: true,
    inertialScroll: true,
    hapticFeedback: true,
    keyMappingEnabled: false,
    activeKeyMappingProfileId: 'preset-fps-action',
    keyMappingOpacity: 0.72,
  };
}

const VALID_TOUCH_MODES = new Set<TouchMode>(['immersive', 'trackpad']);

/** 安全加载本地持久化的移动端触控与键位映射偏好，旧版已移除模式自动回退至相对触控。 */
export function loadMobileControlPrefs(storage?: Pick<Storage, 'getItem'>): MobileControlPrefs {
  const defaults = createDefaultMobileControlPrefs();
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    const raw = store?.getItem(MOBILE_CONTROL_STORAGE_KEY);
    if (!raw) return defaults;
    const parsed = JSON.parse(raw) as Partial<MobileControlPrefs> | null;
    if (!parsed || typeof parsed !== 'object') return defaults;

    const touchMode: TouchMode =
      typeof parsed.touchMode === 'string' && VALID_TOUCH_MODES.has(parsed.touchMode as TouchMode)
        ? (parsed.touchMode as TouchMode)
        : defaults.touchMode;
    const keyMappingEnabled = typeof parsed.keyMappingEnabled === 'boolean'
      ? parsed.keyMappingEnabled
      : defaults.keyMappingEnabled;

    return {
      touchMode,
      showFloatingMouse:
        typeof parsed.showFloatingMouse === 'boolean' ? parsed.showFloatingMouse : defaults.showFloatingMouse,
      showTelemetryPill:
        typeof parsed.showTelemetryPill === 'boolean' ? parsed.showTelemetryPill : defaults.showTelemetryPill,
      adaptivePointerCurve:
        typeof parsed.adaptivePointerCurve === 'boolean' ? parsed.adaptivePointerCurve : defaults.adaptivePointerCurve,
      inertialScroll:
        typeof parsed.inertialScroll === 'boolean' ? parsed.inertialScroll : defaults.inertialScroll,
      hapticFeedback:
        typeof parsed.hapticFeedback === 'boolean' ? parsed.hapticFeedback : defaults.hapticFeedback,
      keyMappingEnabled,
      activeKeyMappingProfileId:
        typeof parsed.activeKeyMappingProfileId === 'string' && parsed.activeKeyMappingProfileId.trim()
          ? parsed.activeKeyMappingProfileId.trim()
          : defaults.activeKeyMappingProfileId,
      keyMappingOpacity: readPreferenceMultiplier(parsed.keyMappingOpacity, defaults.keyMappingOpacity, 0.25, 0.95),
    };
  } catch {
    return defaults;
  }
}

/** 持久化移动端触控与键位映射偏好。 */
export function saveMobileControlPrefs(
  prefs: MobileControlPrefs,
  storage?: Pick<Storage, 'setItem'>,
): void {
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    const touchMode: TouchMode = VALID_TOUCH_MODES.has(prefs.touchMode) ? prefs.touchMode : 'trackpad';
    const sanitized: MobileControlPrefs = {
      touchMode,
      showFloatingMouse: Boolean(prefs.showFloatingMouse),
      showTelemetryPill: Boolean(prefs.showTelemetryPill),
      adaptivePointerCurve: Boolean(prefs.adaptivePointerCurve),
      inertialScroll: Boolean(prefs.inertialScroll),
      hapticFeedback: Boolean(prefs.hapticFeedback),
      keyMappingEnabled: Boolean(prefs.keyMappingEnabled),
      activeKeyMappingProfileId:
        typeof prefs.activeKeyMappingProfileId === 'string' && prefs.activeKeyMappingProfileId.trim()
          ? prefs.activeKeyMappingProfileId.trim()
          : 'preset-fps-action',
      keyMappingOpacity: readPreferenceMultiplier(prefs.keyMappingOpacity, 0.72, 0.25, 0.95),
    };
    store?.setItem(MOBILE_CONTROL_STORAGE_KEY, JSON.stringify(sanitized));
  } catch {
    // 忽略受限存储异常
  }
}

/** 读取按远端主机 ID 记忆的上次所选显示器映射表。 */
export function loadRememberedMonitors(storage?: Pick<Storage, 'getItem'>): Record<string, number> {
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    const raw = store?.getItem(HOST_MONITORS_STORAGE_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw) as Record<string, unknown> | null;
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return {};
    const result: Record<string, number> = {};
    for (const [hostId, value] of Object.entries(parsed)) {
      const trimmed = hostId.trim();
      if (!trimmed) continue;
      if (typeof value === 'number' && Number.isInteger(value) && value >= 0 && value <= 64) {
        result[trimmed] = value;
      }
    }
    return result;
  } catch {
    return {};
  }
}

/** 查询指定主机上次选择的有效显示器索引；若该显示器已不存在则返回 undefined。 */
export function getRememberedMonitorIndex(
  hostId: string | null | undefined,
  monitors: readonly MonitorInfo[] | undefined,
  storage?: Pick<Storage, 'getItem'>,
): number | undefined {
  const trimmed = hostId?.trim();
  if (!trimmed) return undefined;
  const map = loadRememberedMonitors(storage);
  const remembered = map[trimmed];
  if (remembered === undefined) return undefined;
  if (monitors && monitors.length > 0 && !monitors.some((m) => m.index === remembered)) {
    return undefined;
  }
  return remembered;
}

/** 按主机 ID 持久化当前选择的显示器索引（保留最近 64 台主机记录）。 */
export function saveRememberedMonitorIndex(
  hostId: string | null | undefined,
  monitorIndex: number,
  storage?: Pick<Storage, 'getItem' | 'setItem'>,
): void {
  const trimmed = hostId?.trim();
  if (!trimmed || !Number.isInteger(monitorIndex) || monitorIndex < 0 || monitorIndex > 64) return;
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    const current = loadRememberedMonitors(store);
    const entries = Object.entries(current).filter(([key]) => key !== trimmed);
    entries.push([trimmed, monitorIndex]);
    const bounded = entries.slice(-MAX_REMEMBERED_HOST_MONITORS);
    store?.setItem(HOST_MONITORS_STORAGE_KEY, JSON.stringify(Object.fromEntries(bounded)));
  } catch {
    // 忽略受限存储异常
  }
}

/** 返回默认手柄转发偏好。 */
export function createDefaultGamepadPrefs(): GamepadPrefs {
  return {
    enabled: true,
    deadzone: 0.12,
    rumbleEnabled: true,
  };
}

/** 加载本地手柄转发偏好。 */
export function loadGamepadPrefs(storage?: Pick<Storage, 'getItem'>): GamepadPrefs {
  const defaults = createDefaultGamepadPrefs();
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    const raw = store?.getItem(GAMEPAD_PREFS_STORAGE_KEY);
    if (!raw) return defaults;
    const parsed = JSON.parse(raw) as Partial<GamepadPrefs> | null;
    if (!parsed || typeof parsed !== 'object') return defaults;
    return {
      enabled: typeof parsed.enabled === 'boolean' ? parsed.enabled : defaults.enabled,
      deadzone: readPreferenceMultiplier(parsed.deadzone, defaults.deadzone, 0.0, 0.45),
      rumbleEnabled: typeof parsed.rumbleEnabled === 'boolean' ? parsed.rumbleEnabled : defaults.rumbleEnabled,
    };
  } catch {
    return defaults;
  }
}

/** 保存本地手柄转发偏好。 */
export function saveGamepadPrefs(prefs: GamepadPrefs, storage?: Pick<Storage, 'setItem'>): void {
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    const sanitized: GamepadPrefs = {
      enabled: Boolean(prefs.enabled),
      deadzone: readPreferenceMultiplier(prefs.deadzone, 0.12, 0.0, 0.45),
      rumbleEnabled: Boolean(prefs.rumbleEnabled),
    };
    store?.setItem(GAMEPAD_PREFS_STORAGE_KEY, JSON.stringify(sanitized));
  } catch {
    // 忽略受限存储异常
  }
}

const VALID_AUDIO_MODES = new Set<AudioProcessingMode>(['raw_stereo', 'voice_aec', 'night_normalize']);

/** 返回默认客户端音频策略偏好。 */
export function createDefaultAudioClientPrefs(): AudioClientPrefs {
  return {
    processingMode: 'raw_stereo',
    muteHostAudio: false,
    outputSinkId: '',
  };
}

/** 加载客户端音频策略偏好。 */
export function loadAudioClientPrefs(storage?: Pick<Storage, 'getItem'>): AudioClientPrefs {
  const defaults = createDefaultAudioClientPrefs();
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    const raw = store?.getItem(AUDIO_CLIENT_PREFS_STORAGE_KEY);
    if (!raw) return defaults;
    const parsed = JSON.parse(raw) as Partial<AudioClientPrefs> | null;
    if (!parsed || typeof parsed !== 'object') return defaults;
    return {
      processingMode:
        typeof parsed.processingMode === 'string' && VALID_AUDIO_MODES.has(parsed.processingMode as AudioProcessingMode)
          ? (parsed.processingMode as AudioProcessingMode)
          : defaults.processingMode,
      muteHostAudio: typeof parsed.muteHostAudio === 'boolean' ? parsed.muteHostAudio : defaults.muteHostAudio,
      outputSinkId: typeof parsed.outputSinkId === 'string' ? parsed.outputSinkId.trim() : defaults.outputSinkId,
    };
  } catch {
    return defaults;
  }
}

/** 保存客户端音频策略偏好。 */
export function saveAudioClientPrefs(prefs: AudioClientPrefs, storage?: Pick<Storage, 'setItem'>): void {
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    const sanitized: AudioClientPrefs = {
      processingMode: VALID_AUDIO_MODES.has(prefs.processingMode) ? prefs.processingMode : 'raw_stereo',
      muteHostAudio: Boolean(prefs.muteHostAudio),
      outputSinkId: typeof prefs.outputSinkId === 'string' ? prefs.outputSinkId.trim() : '',
    };
    store?.setItem(AUDIO_CLIENT_PREFS_STORAGE_KEY, JSON.stringify(sanitized));
  } catch {
    // 忽略受限存储异常
  }
}
