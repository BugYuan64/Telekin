/**
 * 移动端远程桌面按键映射（虚拟按键、虚拟摇杆、径向技能轮盘）数据领域模型、
 * 几何判定纯函数、本地持久化与 JSON 导入/导出校验模块。
 *
 * 职责：
 * - 定义版本化键位方案结构（Schema v1）与 3 套横屏无重叠内置预设方案；
 * - 提供虚拟摇杆 8 向死区判定与径向技能轮盘扇区命中纯函数；
 * - 提供严格的 Schema 清洗、localStorage 读写、默认方案还原与 JSON 导入/导出能力。
 */

import { clampNormalized, type MouseButtonKind } from '../../protocol/messages';

export const KEY_MAPPING_SCHEMA_VERSION = 1;
export const KEY_MAPPING_STORAGE_KEY = 'telekin.keyMappingProfiles.v1';

const MIN_COORD = 0.05;
const MAX_COORD = 0.95;
const MIN_SIZE = 38;
const MAX_SIZE = 180;
const MIN_OPACITY = 0.25;
const MAX_OPACITY = 0.95;
const DEFAULT_OPACITY = 0.72;
const MIN_DEADZONE = 0.05;
const MAX_DEADZONE = 0.6;
const DEFAULT_DEADZONE = 0.2;
const MIN_WHEEL_SLOTS = 2;
const MAX_WHEEL_SLOTS = 8;
const MAX_CONTROLS_PER_PROFILE = 32;
const DEFAULT_WHEEL_CANCEL_RADIUS_PX = 24;

const VALID_MOUSE_BUTTONS = new Set<MouseButtonKind>(['left', 'right', 'middle', 'back', 'forward']);

export type KeyMappingButtonAction =
  | { type: 'key'; code: string; hold: boolean }
  | { type: 'shortcut'; codes: string[] }
  | { type: 'mouse'; button: MouseButtonKind; hold: boolean }
  | { type: 'macro'; macroId: string };

export interface KeyMappingButtonControl {
  kind: 'button';
  id: string;
  label: string;
  x: number;
  y: number;
  size: number;
  action: KeyMappingButtonAction;
}

export interface KeyMappingJoystickControl {
  kind: 'joystick';
  id: string;
  label: string;
  x: number;
  y: number;
  size: number;
  upCode: string;
  downCode: string;
  leftCode: string;
  rightCode: string;
  deadzone: number;
}

export interface KeyMappingWheelSlot {
  id: string;
  label: string;
  codes: string[];
}

export interface KeyMappingWheelControl {
  kind: 'wheel';
  id: string;
  label: string;
  x: number;
  y: number;
  size: number;
  slots: KeyMappingWheelSlot[];
}

export type KeyMappingControl =
  | KeyMappingButtonControl
  | KeyMappingJoystickControl
  | KeyMappingWheelControl;

export interface KeyMappingProfile {
  id: string;
  name: string;
  builtin?: boolean;
  opacity: number;
  controls: KeyMappingControl[];
}

/** 布局编辑器常用快捷绑定的精选键码列表。 */
export const COMMON_BINDABLE_KEYS: ReadonlyArray<{ label: string; code: string }> = [
  { label: 'W', code: 'KeyW' },
  { label: 'A', code: 'KeyA' },
  { label: 'S', code: 'KeyS' },
  { label: 'D', code: 'KeyD' },
  { label: 'Q', code: 'KeyQ' },
  { label: 'E', code: 'KeyE' },
  { label: 'R', code: 'KeyR' },
  { label: 'F', code: 'KeyF' },
  { label: 'G', code: 'KeyG' },
  { label: 'C', code: 'KeyC' },
  { label: 'V', code: 'KeyV' },
  { label: 'X', code: 'KeyX' },
  { label: 'Z', code: 'KeyZ' },
  { label: 'B', code: 'KeyB' },
  { label: 'Space', code: 'Space' },
  { label: 'Shift', code: 'ShiftLeft' },
  { label: 'Ctrl', code: 'ControlLeft' },
  { label: 'Alt', code: 'AltLeft' },
  { label: 'Win', code: 'MetaLeft' },
  { label: 'Tab', code: 'Tab' },
  { label: 'Esc', code: 'Escape' },
  { label: 'Enter', code: 'Enter' },
  { label: 'Del', code: 'Delete' },
  { label: 'Backspace', code: 'Backspace' },
  { label: '1', code: 'Digit1' },
  { label: '2', code: 'Digit2' },
  { label: '3', code: 'Digit3' },
  { label: '4', code: 'Digit4' },
  { label: '5', code: 'Digit5' },
  { label: '6', code: 'Digit6' },
  { label: '↑', code: 'ArrowUp' },
  { label: '↓', code: 'ArrowDown' },
  { label: '←', code: 'ArrowLeft' },
  { label: '→', code: 'ArrowRight' },
  { label: 'F1', code: 'F1' },
  { label: 'F2', code: 'F2' },
  { label: 'F3', code: 'F3' },
  { label: 'F4', code: 'F4' },
  { label: 'F5', code: 'F5' },
] as const;

const CODE_DISPLAY_MAP: Readonly<Record<string, string>> = {
  Space: 'Space',
  ShiftLeft: 'Shift',
  ShiftRight: 'Shift',
  ControlLeft: 'Ctrl',
  ControlRight: 'Ctrl',
  AltLeft: 'Alt',
  AltRight: 'Alt',
  MetaLeft: 'Win',
  MetaRight: 'Win',
  Escape: 'Esc',
  Enter: 'Enter',
  Tab: 'Tab',
  Delete: 'Del',
  Backspace: '⌫',
  ArrowUp: '↑',
  ArrowDown: '↓',
  ArrowLeft: '←',
  ArrowRight: '→',
};

/** 将 DOM `KeyboardEvent.code` 转换为紧凑的按钮/徽章展示标签。 */
export function formatKeyCodeLabel(code: string): string {
  const trimmed = code.trim();
  if (!trimmed) return '';
  if (CODE_DISPLAY_MAP[trimmed]) return CODE_DISPLAY_MAP[trimmed];
  if (/^Key[A-Z]$/.test(trimmed)) return trimmed.slice(3);
  if (/^Digit[0-9]$/.test(trimmed)) return trimmed.slice(5);
  return trimmed;
}

/** 3 套经过横屏布局排布、避让右侧 Dock 且互不重叠的内置预设方案。 */
export const BUILTIN_KEY_MAPPING_PROFILES: readonly KeyMappingProfile[] = [
  {
    id: 'preset-fps-action',
    name: '动作 / 通用游戏',
    builtin: true,
    opacity: 0.72,
    controls: [
      {
        kind: 'joystick',
        id: 'fps-joy-wasd',
        label: 'WASD',
        x: 0.16,
        y: 0.70,
        size: 124,
        upCode: 'KeyW',
        downCode: 'KeyS',
        leftCode: 'KeyA',
        rightCode: 'KeyD',
        deadzone: 0.2,
      },
      {
        kind: 'button',
        id: 'fps-btn-tab',
        label: '背包',
        x: 0.10,
        y: 0.20,
        size: 50,
        action: { type: 'key', code: 'Tab', hold: false },
      },
      {
        kind: 'button',
        id: 'fps-btn-esc',
        label: '菜单',
        x: 0.20,
        y: 0.20,
        size: 50,
        action: { type: 'key', code: 'Escape', hold: false },
      },
      {
        kind: 'button',
        id: 'fps-btn-shift',
        label: '冲刺',
        x: 0.12,
        y: 0.42,
        size: 56,
        action: { type: 'key', code: 'ShiftLeft', hold: true },
      },
      {
        kind: 'button',
        id: 'fps-btn-e',
        label: '交互',
        x: 0.64,
        y: 0.56,
        size: 54,
        action: { type: 'key', code: 'KeyE', hold: true },
      },
      {
        kind: 'button',
        id: 'fps-btn-r',
        label: '换弹',
        x: 0.68,
        y: 0.36,
        size: 52,
        action: { type: 'key', code: 'KeyR', hold: false },
      },
      {
        kind: 'button',
        id: 'fps-btn-space',
        label: '跳',
        x: 0.72,
        y: 0.82,
        size: 62,
        action: { type: 'key', code: 'Space', hold: true },
      },
      {
        kind: 'wheel',
        id: 'fps-wheel-skills',
        label: '技能',
        x: 0.78,
        y: 0.62,
        size: 68,
        slots: [
          { id: 'slot-1', label: '1', codes: ['Digit1'] },
          { id: 'slot-2', label: '2', codes: ['Digit2'] },
          { id: 'slot-3', label: '3', codes: ['Digit3'] },
          { id: 'slot-4', label: '4', codes: ['Digit4'] },
          { id: 'slot-q', label: 'Q', codes: ['KeyQ'] },
          { id: 'slot-f', label: 'F', codes: ['KeyF'] },
        ],
      },
    ],
  },
  {
    id: 'preset-moba-rpg',
    name: 'RPG / 技能轮盘',
    builtin: true,
    opacity: 0.72,
    controls: [
      {
        kind: 'joystick',
        id: 'moba-joy-wasd',
        label: 'WASD',
        x: 0.16,
        y: 0.70,
        size: 124,
        upCode: 'KeyW',
        downCode: 'KeyS',
        leftCode: 'KeyA',
        rightCode: 'KeyD',
        deadzone: 0.2,
      },
      {
        kind: 'button',
        id: 'moba-btn-b',
        label: '回城',
        x: 0.14,
        y: 0.32,
        size: 52,
        action: { type: 'key', code: 'KeyB', hold: false },
      },
      {
        kind: 'button',
        id: 'moba-btn-f',
        label: '点燃',
        x: 0.62,
        y: 0.54,
        size: 54,
        action: { type: 'key', code: 'KeyF', hold: false },
      },
      {
        kind: 'button',
        id: 'moba-btn-d',
        label: '闪现',
        x: 0.62,
        y: 0.76,
        size: 54,
        action: { type: 'key', code: 'KeyD', hold: false },
      },
      {
        kind: 'wheel',
        id: 'moba-wheel-skills',
        label: '技能',
        x: 0.78,
        y: 0.58,
        size: 72,
        slots: [
          { id: 'slot-q', label: 'Q', codes: ['KeyQ'] },
          { id: 'slot-w', label: 'W', codes: ['KeyW'] },
          { id: 'slot-e', label: 'E', codes: ['KeyE'] },
          { id: 'slot-r', label: 'R', codes: ['KeyR'] },
        ],
      },
      {
        kind: 'button',
        id: 'moba-btn-lmb',
        label: '左键',
        x: 0.76,
        y: 0.82,
        size: 58,
        action: { type: 'mouse', button: 'left', hold: true },
      },
      {
        kind: 'button',
        id: 'moba-btn-rmb',
        label: '右键',
        x: 0.84,
        y: 0.34,
        size: 56,
        action: { type: 'mouse', button: 'right', hold: true },
      },
    ],
  },
  {
    id: 'preset-productivity',
    name: '效率 / 剪辑浮层',
    builtin: true,
    opacity: 0.72,
    controls: [
      {
        kind: 'button',
        id: 'prod-btn-undo',
        label: '撤销',
        x: 0.12,
        y: 0.44,
        size: 54,
        action: { type: 'shortcut', codes: ['ControlLeft', 'KeyZ'] },
      },
      {
        kind: 'button',
        id: 'prod-btn-redo',
        label: '重做',
        x: 0.22,
        y: 0.44,
        size: 54,
        action: { type: 'shortcut', codes: ['ControlLeft', 'KeyY'] },
      },
      {
        kind: 'button',
        id: 'prod-btn-copy',
        label: '复制',
        x: 0.12,
        y: 0.64,
        size: 54,
        action: { type: 'shortcut', codes: ['ControlLeft', 'KeyC'] },
      },
      {
        kind: 'button',
        id: 'prod-btn-paste',
        label: '粘贴',
        x: 0.22,
        y: 0.64,
        size: 54,
        action: { type: 'shortcut', codes: ['ControlLeft', 'KeyV'] },
      },
      {
        kind: 'button',
        id: 'prod-btn-save',
        label: '保存',
        x: 0.12,
        y: 0.82,
        size: 54,
        action: { type: 'shortcut', codes: ['ControlLeft', 'KeyS'] },
      },
      {
        kind: 'button',
        id: 'prod-btn-play',
        label: '播放',
        x: 0.74,
        y: 0.82,
        size: 62,
        action: { type: 'key', code: 'Space', hold: false },
      },
      {
        kind: 'wheel',
        id: 'prod-wheel-tools',
        label: '工具',
        x: 0.78,
        y: 0.56,
        size: 70,
        slots: [
          { id: 'slot-esc', label: 'Esc', codes: ['Escape'] },
          { id: 'slot-enter', label: 'Enter', codes: ['Enter'] },
          { id: 'slot-tab', label: 'Tab', codes: ['Tab'] },
          { id: 'slot-del', label: 'Del', codes: ['Delete'] },
          { id: 'slot-wind', label: 'Win+D', codes: ['MetaLeft', 'KeyD'] },
          { id: 'slot-alttab', label: 'Alt+Tab', codes: ['AltLeft', 'Tab'] },
        ],
      },
    ],
  },
];

function clampRange(value: number, min: number, max: number): number {
  if (!Number.isFinite(value)) return min;
  return Math.min(max, Math.max(min, value));
}

function clampCoord(value: number): number {
  return Math.min(MAX_COORD, Math.max(MIN_COORD, clampNormalized(value)));
}

/**
 * 计算虚拟摇杆当前触发的 8 向键码集合（确定性顺序：`up` -> `down` -> `left` -> `right`）。
 *
 * 规则：
 * - 归一化偏移距离 `hypot(dx, dy) / max(1, radius)` 小于死区 `clamp(deadzone, 0.05, 0.6)` 时返回 `[]`；
 * - 360° 均分为 8 个 45° 扇区（±22.5°），正交方向返回 1 个键，斜向返回 2 个键。
 */
export function computeJoystickActiveKeys(
  dx: number,
  dy: number,
  radius: number,
  deadzone: number,
  bindings: Pick<KeyMappingJoystickControl, 'upCode' | 'downCode' | 'leftCode' | 'rightCode'>,
): string[] {
  if (!Number.isFinite(dx) || !Number.isFinite(dy)) return [];
  const safeRadius = Number.isFinite(radius) ? Math.max(1, radius) : 1;
  const clampedDeadzone = Number.isFinite(deadzone)
    ? clampRange(deadzone, MIN_DEADZONE, MAX_DEADZONE)
    : DEFAULT_DEADZONE;
  const dist = Math.hypot(dx, dy) / safeRadius;
  if (dist < clampedDeadzone) return [];

  const twoPi = Math.PI * 2;
  const angleFromTop = (((Math.atan2(dy, dx) + Math.PI / 2) % twoPi) + twoPi) % twoPi;
  const sector = Math.min(7, Math.max(0, Math.floor(((angleFromTop + Math.PI / 8) % twoPi) / (Math.PI / 4))));

  // 严格按 up -> down -> left -> right 确定性顺序输出
  const up = bindings.upCode.trim();
  const down = bindings.downCode.trim();
  const left = bindings.leftCode.trim();
  const right = bindings.rightCode.trim();

  let rawKeys: string[];
  switch (sector) {
    case 0:
      rawKeys = [up];
      break;
    case 1:
      rawKeys = [up, right];
      break;
    case 2:
      rawKeys = [right];
      break;
    case 3:
      rawKeys = [down, right];
      break;
    case 4:
      rawKeys = [down];
      break;
    case 5:
      rawKeys = [down, left];
      break;
    case 6:
      rawKeys = [left];
      break;
    case 7:
      rawKeys = [up, left];
      break;
    default:
      rawKeys = [];
      break;
  }

  const result: string[] = [];
  for (const code of rawKeys) {
    if (code && !result.includes(code)) {
      result.push(code);
    }
  }
  return result;
}

/**
 * 计算径向技能轮盘当前命中的槽位索引（`0 .. slotCount - 1`），位于中心取消区或非法槽位数时返回 `-1`。
 *
 * 规则：
 * - 槽位 `0` 以正上方（`-Math.PI / 2`）为中心，其余槽位按顺时针等距排布。
 */
export function computeWheelSectorIndex(
  dx: number,
  dy: number,
  slotCount: number,
  cancelRadiusPx = DEFAULT_WHEEL_CANCEL_RADIUS_PX,
): number {
  if (!Number.isFinite(dx) || !Number.isFinite(dy) || !Number.isFinite(slotCount)) return -1;
  const count = Math.floor(slotCount);
  const cancelRadius = Number.isFinite(cancelRadiusPx) ? Math.max(0, cancelRadiusPx) : DEFAULT_WHEEL_CANCEL_RADIUS_PX;
  if (count <= 0 || Math.hypot(dx, dy) < cancelRadius) return -1;

  const twoPi = Math.PI * 2;
  const sectorSpan = twoPi / count;
  const angleFromTop = (((Math.atan2(dy, dx) + Math.PI / 2) % twoPi) + twoPi) % twoPi;
  const shifted = (angleFromTop + sectorSpan / 2) % twoPi;
  const index = Math.floor(shifted / sectorSpan);
  return Math.min(count - 1, Math.max(0, index));
}

function cloneControl(control: KeyMappingControl): KeyMappingControl {
  if (control.kind === 'button') {
    const action = control.action;
    const clonedAction: KeyMappingButtonAction =
      action.type === 'shortcut'
        ? { type: 'shortcut', codes: [...action.codes] }
        : { ...action };
    return { ...control, action: clonedAction };
  }
  if (control.kind === 'joystick') {
    return { ...control };
  }
  return {
    ...control,
    slots: control.slots.map((slot) => ({ ...slot, codes: [...slot.codes] })),
  };
}

function cloneProfile(profile: KeyMappingProfile): KeyMappingProfile {
  const next: KeyMappingProfile = {
    id: profile.id,
    name: profile.name,
    opacity: profile.opacity,
    controls: profile.controls.map(cloneControl),
  };
  if (profile.builtin !== undefined) {
    next.builtin = profile.builtin;
  }
  return next;
}

/** 返回深拷贝后的默认内置键位方案列表。 */
export function createDefaultKeyMappingProfiles(): KeyMappingProfile[] {
  return BUILTIN_KEY_MAPPING_PROFILES.map(cloneProfile);
}

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return Boolean(value) && typeof value === 'object' && !Array.isArray(value);
}

function sanitizeNonEmptyString(value: unknown, maxLen: number): string | null {
  if (typeof value !== 'string') return null;
  const trimmed = value.trim();
  if (!trimmed) return null;
  return trimmed.slice(0, maxLen);
}

function sanitizeCodeList(raw: unknown): string[] | null {
  if (!Array.isArray(raw)) return null;
  const codes: string[] = [];
  for (const item of raw) {
    const code = sanitizeNonEmptyString(item, 32);
    if (!code) return null;
    if (!codes.includes(code)) {
      codes.push(code);
    }
    if (codes.length >= 6) break;
  }
  return codes.length > 0 ? codes : null;
}

function sanitizeButtonAction(raw: unknown): KeyMappingButtonAction | null {
  if (!isPlainObject(raw) || typeof raw.type !== 'string') return null;
  switch (raw.type) {
    case 'key': {
      const code = sanitizeNonEmptyString(raw.code, 32);
      if (!code) return null;
      if (raw.hold !== undefined && typeof raw.hold !== 'boolean') return null;
      return { type: 'key', code, hold: Boolean(raw.hold) };
    }
    case 'shortcut': {
      const codes = sanitizeCodeList(raw.codes);
      if (!codes) return null;
      return { type: 'shortcut', codes };
    }
    case 'mouse': {
      if (typeof raw.button !== 'string' || !VALID_MOUSE_BUTTONS.has(raw.button as MouseButtonKind)) {
        return null;
      }
      if (raw.hold !== undefined && typeof raw.hold !== 'boolean') return null;
      return { type: 'mouse', button: raw.button as MouseButtonKind, hold: Boolean(raw.hold) };
    }
    case 'macro': {
      const macroId = sanitizeNonEmptyString(raw.macroId, 64);
      if (!macroId) return null;
      return { type: 'macro', macroId };
    }
    default:
      return null;
  }
}

function sanitizeControl(raw: unknown): KeyMappingControl | null {
  if (!isPlainObject(raw) || typeof raw.kind !== 'string') return null;
  const id = sanitizeNonEmptyString(raw.id, 64);
  const label = sanitizeNonEmptyString(raw.label, 24);
  if (!id || !label) return null;
  if (
    typeof raw.x !== 'number' ||
    !Number.isFinite(raw.x) ||
    typeof raw.y !== 'number' ||
    !Number.isFinite(raw.y) ||
    typeof raw.size !== 'number' ||
    !Number.isFinite(raw.size)
  ) {
    return null;
  }

  const x = clampCoord(raw.x);
  const y = clampCoord(raw.y);
  const size = Math.round(clampRange(raw.size, MIN_SIZE, MAX_SIZE));

  if (raw.kind === 'button') {
    const action = sanitizeButtonAction(raw.action);
    if (!action) return null;
    return { kind: 'button', id, label, x, y, size, action };
  }

  if (raw.kind === 'joystick') {
    const upCode = sanitizeNonEmptyString(raw.upCode, 32);
    const downCode = sanitizeNonEmptyString(raw.downCode, 32);
    const leftCode = sanitizeNonEmptyString(raw.leftCode, 32);
    const rightCode = sanitizeNonEmptyString(raw.rightCode, 32);
    if (!upCode || !downCode || !leftCode || !rightCode) return null;
    if (raw.deadzone !== undefined && (typeof raw.deadzone !== 'number' || !Number.isFinite(raw.deadzone))) {
      return null;
    }
    const deadzone =
      raw.deadzone === undefined ? DEFAULT_DEADZONE : clampRange(raw.deadzone, MIN_DEADZONE, MAX_DEADZONE);
    return {
      kind: 'joystick',
      id,
      label,
      x,
      y,
      size,
      upCode,
      downCode,
      leftCode,
      rightCode,
      deadzone,
    };
  }

  if (raw.kind === 'wheel') {
    if (!Array.isArray(raw.slots)) return null;
    const slots: KeyMappingWheelSlot[] = [];
    const seenSlotIds = new Set<string>();
    for (const rawSlot of raw.slots) {
      if (!isPlainObject(rawSlot)) return null;
      const slotId = sanitizeNonEmptyString(rawSlot.id, 48);
      const slotLabel = sanitizeNonEmptyString(rawSlot.label, 16);
      const codes = sanitizeCodeList(rawSlot.codes);
      if (!slotId || !slotLabel || !codes) return null;
      const uniqueSlotId = seenSlotIds.has(slotId) ? `${slotId}-${slots.length + 1}` : slotId;
      seenSlotIds.add(uniqueSlotId);
      slots.push({ id: uniqueSlotId, label: slotLabel, codes });
      if (slots.length >= MAX_WHEEL_SLOTS) break;
    }
    if (slots.length < MIN_WHEEL_SLOTS) return null;
    return { kind: 'wheel', id, label, x, y, size, slots };
  }

  return null;
}

/**
 * 严格校验并清洗单个键位方案对象：
 * - 坐标 `x`/`y` 裁剪至 `0.05..0.95`；
 * - 尺寸 `size` 裁剪至 `38..180`；
 * - 透明度 `opacity` 裁剪至 `0.25..0.95`；
 * - 轮盘槽位严格限制为 `2..8` 项，单方案最多保留 32 个控件。
 */
export function sanitizeKeyMappingProfile(raw: unknown): KeyMappingProfile | null {
  if (!isPlainObject(raw)) return null;
  const id = sanitizeNonEmptyString(raw.id, 64);
  const name = sanitizeNonEmptyString(raw.name, 48);
  if (!id || !name) return null;
  if (raw.builtin !== undefined && typeof raw.builtin !== 'boolean') return null;
  if (raw.opacity !== undefined && (typeof raw.opacity !== 'number' || !Number.isFinite(raw.opacity))) {
    return null;
  }
  if (!Array.isArray(raw.controls)) return null;

  const controls: KeyMappingControl[] = [];
  const seenIds = new Set<string>();
  const capped = raw.controls.slice(0, MAX_CONTROLS_PER_PROFILE);
  for (const rawControl of capped) {
    const sanitized = sanitizeControl(rawControl);
    if (!sanitized) return null;
    const uniqueId = seenIds.has(sanitized.id) ? `${sanitized.id}-${controls.length + 1}` : sanitized.id;
    seenIds.add(uniqueId);
    controls.push(uniqueId === sanitized.id ? sanitized : { ...sanitized, id: uniqueId });
  }

  const opacity =
    raw.opacity === undefined ? DEFAULT_OPACITY : clampRange(raw.opacity, MIN_OPACITY, MAX_OPACITY);

  const profile: KeyMappingProfile = { id, name, opacity, controls };
  if (raw.builtin !== undefined) {
    profile.builtin = raw.builtin;
  }
  return profile;
}

/** 安全加载本地持久化的键位方案列表，损坏或为空时自动回退至默认预设。 */
export function loadKeyMappingProfiles(storage?: Pick<Storage, 'getItem'>): KeyMappingProfile[] {
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    const raw = store?.getItem(KEY_MAPPING_STORAGE_KEY);
    if (!raw) return createDefaultKeyMappingProfiles();
    const parsed = JSON.parse(raw) as unknown;
    if (!Array.isArray(parsed)) return createDefaultKeyMappingProfiles();

    const profiles: KeyMappingProfile[] = [];
    const seenIds = new Set<string>();
    for (const item of parsed) {
      const sanitized = sanitizeKeyMappingProfile(item);
      if (!sanitized || seenIds.has(sanitized.id)) continue;
      seenIds.add(sanitized.id);
      profiles.push(sanitized);
    }
    return profiles.length > 0 ? profiles : createDefaultKeyMappingProfiles();
  } catch {
    return createDefaultKeyMappingProfiles();
  }
}

/** 清洗并持久化键位方案列表至 localStorage。 */
export function saveKeyMappingProfiles(
  profiles: readonly KeyMappingProfile[],
  storage?: Pick<Storage, 'setItem'>,
): void {
  try {
    const store = storage ?? (typeof window !== 'undefined' ? window.localStorage : undefined);
    const sanitizedList: KeyMappingProfile[] = [];
    const seenIds = new Set<string>();
    for (const item of profiles) {
      const sanitized = sanitizeKeyMappingProfile(item);
      if (!sanitized || seenIds.has(sanitized.id)) continue;
      seenIds.add(sanitized.id);
      sanitizedList.push(sanitized);
    }
    const payload = sanitizedList.length > 0 ? sanitizedList : createDefaultKeyMappingProfiles();
    store?.setItem(KEY_MAPPING_STORAGE_KEY, JSON.stringify(payload));
  } catch {
    // 忽略受限存储异常
  }
}

/** 还原为内置默认键位方案并写入存储。 */
export function restoreDefaultKeyMappingProfiles(
  storage?: Pick<Storage, 'setItem'>,
): KeyMappingProfile[] {
  const defaults = createDefaultKeyMappingProfiles();
  saveKeyMappingProfiles(defaults, storage);
  return defaults;
}

/** 导出带版本号封装的键位方案格式化 JSON 文本。 */
export function exportKeyMappingProfileJson(profile: KeyMappingProfile): string {
  const normalized = sanitizeKeyMappingProfile(profile) ?? cloneProfile(profile);
  return JSON.stringify(
    {
      schemaVersion: KEY_MAPPING_SCHEMA_VERSION,
      profile: normalized,
    },
    null,
    2,
  );
}

/**
 * 解析并校验导入的键位方案 JSON（同时兼容 `{ schemaVersion: 1, profile }` 封装格式与裸 `KeyMappingProfile` 对象）。
 */
export function importKeyMappingProfileJson(
  rawJson: string,
): { ok: true; profile: KeyMappingProfile } | { ok: false; error: string } {
  if (typeof rawJson !== 'string' || !rawJson.trim()) {
    return { ok: false, error: '请先粘贴要导入的键位配置 JSON 内容' };
  }

  let parsed: unknown;
  try {
    parsed = JSON.parse(rawJson);
  } catch {
    return { ok: false, error: 'JSON 语法格式有误，请检查括号、引号和逗号是否完整' };
  }

  if (!isPlainObject(parsed)) {
    return { ok: false, error: 'JSON 根节点必须是键位方案对象' };
  }

  let candidate: unknown = parsed;
  if ('profile' in parsed || 'schemaVersion' in parsed) {
    if (
      parsed.schemaVersion !== undefined &&
      parsed.schemaVersion !== KEY_MAPPING_SCHEMA_VERSION
    ) {
      return {
        ok: false,
        error: `不支持的配置版本（schemaVersion=${String(parsed.schemaVersion)}），当前仅支持版本 ${KEY_MAPPING_SCHEMA_VERSION}`,
      };
    }
    if (!('profile' in parsed)) {
      return { ok: false, error: '缺少 profile 字段，请确认导出 JSON 结构完整' };
    }
    candidate = parsed.profile;
  }

  const sanitized = sanitizeKeyMappingProfile(candidate);
  if (!sanitized) {
    return {
      ok: false,
      error: '键位方案结构校验失败：请检查方案 ID、名称、控件坐标/动作绑定及轮盘槽位（需 2~8 项）',
    };
  }
  if (sanitized.controls.length === 0) {
    return {
      ok: false,
      error: '键位方案至少需要包含 1 个有效控件，无法导入空方案',
    };
  }

  return { ok: true, profile: sanitized };
}

function generateControlId(prefix: string, existingCount: number): string {
  const suffix = Math.random().toString(36).slice(2, 6);
  return `${prefix}-${existingCount + 1}-${suffix}`;
}

/** 创建一个放置在安全画布区域内的新虚拟按键控件。 */
export function createNewButtonControl(existingCount: number): KeyMappingButtonControl {
  const offset = (Math.max(0, existingCount) % 6) * 0.04;
  return {
    kind: 'button',
    id: generateControlId('btn', existingCount),
    label: `键${existingCount + 1}`,
    x: clampCoord(0.46 + offset),
    y: clampCoord(0.42 + (Math.max(0, existingCount) % 4) * 0.05),
    size: 56,
    action: { type: 'key', code: 'Space', hold: false },
  };
}

/** 创建一个放置在安全画布区域内的新虚拟摇杆控件。 */
export function createNewJoystickControl(existingCount: number): KeyMappingJoystickControl {
  const offset = (Math.max(0, existingCount) % 4) * 0.03;
  return {
    kind: 'joystick',
    id: generateControlId('joy', existingCount),
    label: 'WASD',
    x: clampCoord(0.20 + offset),
    y: clampCoord(0.66 - offset),
    size: 120,
    upCode: 'KeyW',
    downCode: 'KeyS',
    leftCode: 'KeyA',
    rightCode: 'KeyD',
    deadzone: DEFAULT_DEADZONE,
  };
}

/** 创建一个放置在安全画布区域内的新径向技能轮盘控件。 */
export function createNewWheelControl(existingCount: number): KeyMappingWheelControl {
  const offset = (Math.max(0, existingCount) % 4) * 0.03;
  return {
    kind: 'wheel',
    id: generateControlId('wheel', existingCount),
    label: '轮盘',
    x: clampCoord(0.70 - offset),
    y: clampCoord(0.54 + offset),
    size: 68,
    slots: [
      { id: 'slot-1', label: '1', codes: ['Digit1'] },
      { id: 'slot-2', label: '2', codes: ['Digit2'] },
      { id: 'slot-3', label: '3', codes: ['Digit3'] },
      { id: 'slot-4', label: '4', codes: ['Digit4'] },
    ],
  };
}
