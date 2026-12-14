/**
 * 浏览器 Web Gamepad API 到 Windows XInput 虚拟手柄的映射与轮询器（最多 4 路手柄）。
 *
 * 职责：
 * - 将 W3C Standard Gamepad 按键、扳机与双摇杆精确映射到 XInput 位掩码与有符号 16 位轴值；
 * - 提供径向死区平滑重映射、状态差分去重与 `requestAnimationFrame` 轮询生命周期管理；
 * - 支持将远端回传的 XInput 双马达震动指令通过 `vibrationActuator.playEffect` 安全触发到本地手柄。
 */

import { MAX_GAMEPAD_SLOTS, type GamepadState } from '../../protocol/messages';

const MAX_DEADZONE = 0.45;
const DEFAULT_DEADZONE = 0.12;
const RUMBLE_DURATION_MS = 250;

/** 与 Windows `XUSB_GAMEPAD` / `telekin-protocol` 严格对齐的 XInput 按键位掩码。 */
export const XINPUT_BUTTONS = {
  DPAD_UP: 0x0001,
  DPAD_DOWN: 0x0002,
  DPAD_LEFT: 0x0004,
  DPAD_RIGHT: 0x0008,
  START: 0x0010,
  BACK: 0x0020,
  LEFT_THUMB: 0x0040,
  RIGHT_THUMB: 0x0080,
  LEFT_SHOULDER: 0x0100,
  RIGHT_SHOULDER: 0x0200,
  GUIDE: 0x0400,
  A: 0x1000,
  B: 0x2000,
  X: 0x4000,
  Y: 0x8000,
} as const;

const STANDARD_BUTTON_MAPPINGS: ReadonlyArray<readonly [index: number, mask: number]> = [
  [0, XINPUT_BUTTONS.A],
  [1, XINPUT_BUTTONS.B],
  [2, XINPUT_BUTTONS.X],
  [3, XINPUT_BUTTONS.Y],
  [4, XINPUT_BUTTONS.LEFT_SHOULDER],
  [5, XINPUT_BUTTONS.RIGHT_SHOULDER],
  [8, XINPUT_BUTTONS.BACK],
  [9, XINPUT_BUTTONS.START],
  [10, XINPUT_BUTTONS.LEFT_THUMB],
  [11, XINPUT_BUTTONS.RIGHT_THUMB],
  [12, XINPUT_BUTTONS.DPAD_UP],
  [13, XINPUT_BUTTONS.DPAD_DOWN],
  [14, XINPUT_BUTTONS.DPAD_LEFT],
  [15, XINPUT_BUTTONS.DPAD_RIGHT],
  [16, XINPUT_BUTTONS.GUIDE],
];

export interface GamepadVibrationActuatorLike {
  playEffect?: (
    type: 'dual-rumble',
    params: {
      startDelay: number;
      duration: number;
      strongMagnitude: number;
      weakMagnitude: number;
    },
  ) => Promise<unknown>;
}

/** 兼容浏览器原生 `Gamepad` 与单元测试桩对象的最小手柄接口。 */
export interface GamepadLike {
  readonly index: number;
  readonly id: string;
  readonly connected: boolean;
  readonly buttons: ReadonlyArray<{ pressed: boolean; value: number }>;
  readonly axes: ReadonlyArray<number>;
  readonly vibrationActuator?: GamepadVibrationActuatorLike | null;
}

export interface GamepadSlotSummary {
  slot: number;
  id: string;
  connected: boolean;
}

export interface GamepadPollerCallbacks {
  onConnectChange: (slot: number, connected: boolean) => void;
  onState: (state: GamepadState) => void;
  onSlotsChanged?: (slots: GamepadSlotSummary[]) => void;
}

export interface WebGamepadPollerOptions {
  deadzone?: number;
  rumbleEnabled?: boolean;
  getGamepads?: () => ReadonlyArray<GamepadLike | null>;
}

/** 将死区半径裁剪至 `[0, 0.45]`，防御非有限浮点值。 */
function sanitizeDeadzone(deadzone: number, fallback: number): number {
  if (!Number.isFinite(deadzone)) return fallback;
  return Math.min(MAX_DEADZONE, Math.max(0, deadzone));
}

/** 对二维摇杆向量应用径向死区，并将有效幅值从 `[deadzone, 1]` 平滑重映射到 `[0, 1]`。 */
export function applyRadialDeadzone(
  x: number,
  y: number,
  deadzone: number,
): { x: number; y: number } {
  const safeX = Number.isFinite(x) ? x : 0;
  const safeY = Number.isFinite(y) ? y : 0;
  const dz = sanitizeDeadzone(deadzone, 0);
  const magnitude = Math.hypot(safeX, safeY);

  if (!Number.isFinite(magnitude) || magnitude <= dz || magnitude === 0) {
    return { x: 0, y: 0 };
  }

  const clampedMag = Math.min(1, magnitude);
  const scaledMag = (clampedMag - dz) / (1 - dz);
  const factor = scaledMag / magnitude;
  const outX = safeX * factor;
  const outY = safeY * factor;

  return {
    x: outX === 0 ? 0 : outX,
    y: outY === 0 ? 0 : outY,
  };
}

/**
 * 将归一化摇杆轴 `[-1, 1]` 映射为 XInput 16 位有符号整数 `[-32768, 32767]`。
 * W3C Gamepad Y 轴向下为正，而 XInput `sThumbLY`/`sThumbRY` 向上为正，传入 `invertY = true` 翻转符号。
 */
export function axisToInt16(value: number, invertY = false): number {
  if (!Number.isFinite(value)) return 0;
  const signed = invertY ? -value : value;
  const clamped = Math.min(1, Math.max(-1, signed));
  const quantized = clamped >= 0 ? Math.round(clamped * 32767) : Math.round(clamped * 32768);
  return quantized === 0 ? 0 : quantized;
}

/** 将模拟扳机输入 `[0, 1]` 映射为 XInput 8 位无符号整数 `[0, 255]`。 */
export function triggerToUint8(value: number): number {
  if (!Number.isFinite(value)) return 0;
  const clamped = Math.min(1, Math.max(0, value));
  return Math.round(clamped * 255);
}

/** 读取 W3C 标准扳机按键值：优先取模拟 `value`，缺失或数字触发时回退至 `pressed ? 1 : 0`。 */
function readTriggerInput(button: { pressed: boolean; value: number } | undefined): number {
  if (!button) return 0;
  if (Number.isFinite(button.value) && button.value > 0) {
    return button.value;
  }
  return button.pressed ? 1 : 0;
}

/** 将 W3C Standard Gamepad 快照映射为协议层 `GamepadState`（XInput 格式）。 */
export function mapStandardGamepadToXInput(
  gp: GamepadLike,
  slot: number,
  deadzone: number,
): GamepadState {
  const safeSlot = Number.isFinite(slot)
    ? Math.min(MAX_GAMEPAD_SLOTS - 1, Math.max(0, Math.trunc(slot)))
    : 0;

  let buttons = 0;
  for (const [index, mask] of STANDARD_BUTTON_MAPPINGS) {
    if (gp.buttons[index]?.pressed) {
      buttons |= mask;
    }
  }

  const leftTrigger = triggerToUint8(readTriggerInput(gp.buttons[6]));
  const rightTrigger = triggerToUint8(readTriggerInput(gp.buttons[7]));

  const leftStick = applyRadialDeadzone(gp.axes[0] ?? 0, gp.axes[1] ?? 0, deadzone);
  const rightStick = applyRadialDeadzone(gp.axes[2] ?? 0, gp.axes[3] ?? 0, deadzone);

  return {
    slot: safeSlot,
    buttons,
    left_trigger: leftTrigger,
    right_trigger: rightTrigger,
    thumb_lx: axisToInt16(leftStick.x, false),
    thumb_ly: axisToInt16(leftStick.y, true),
    thumb_rx: axisToInt16(rightStick.x, false),
    thumb_ry: axisToInt16(rightStick.y, true),
  };
}

/** 比较两帧手柄输入状态是否一致（忽略递增序号 `seq`）。 */
export function gamepadStateEqual(a: GamepadState | null, b: GamepadState): boolean {
  if (!a) return false;
  return (
    a.slot === b.slot &&
    a.buttons === b.buttons &&
    a.left_trigger === b.left_trigger &&
    a.right_trigger === b.right_trigger &&
    a.thumb_lx === b.thumb_lx &&
    a.thumb_ly === b.thumb_ly &&
    a.thumb_rx === b.thumb_rx &&
    a.thumb_ry === b.thumb_ry
  );
}

/** 默认浏览器手柄读取器，兼容非浏览器测试环境与受限权限策略。 */
function defaultGetGamepads(): ReadonlyArray<GamepadLike | null> {
  if (typeof navigator === 'undefined' || typeof navigator.getGamepads !== 'function') {
    return [];
  }
  try {
    const pads = navigator.getGamepads();
    return pads ? Array.from(pads) : [];
  } catch {
    return [];
  }
}

interface ActiveSlotEntry {
  deviceIndex: number;
  id: string;
  gamepad: GamepadLike;
}

/**
 * 基于 `requestAnimationFrame` 的 Web Gamepad 轮询控制器。
 *
 * 负责维护最多 4 个稳定槽位的插拔检测、状态差分上报与双马达震动转发。
 */
export class WebGamepadPoller {
  private readonly callbacks: GamepadPollerCallbacks;
  private readonly getGamepads: () => ReadonlyArray<GamepadLike | null>;
  private deadzone: number;
  private rumbleEnabled: boolean;
  private running = false;
  private rafId: number | null = null;
  private readonly slotByDeviceIndex = new Map<number, number>();
  private readonly activeSlots = new Map<number, ActiveSlotEntry>();
  private readonly lastStates = new Map<number, GamepadState>();

  constructor(callbacks: GamepadPollerCallbacks, options?: WebGamepadPollerOptions) {
    this.callbacks = callbacks;
    this.deadzone = sanitizeDeadzone(options?.deadzone ?? DEFAULT_DEADZONE, DEFAULT_DEADZONE);
    this.rumbleEnabled = options?.rumbleEnabled ?? true;
    this.getGamepads = options?.getGamepads ?? defaultGetGamepads;
  }

  /** 启动帧级轮询；若已在运行则忽略重复调用。 */
  start(): void {
    if (this.running) return;
    this.running = true;

    const tick = (): void => {
      this.rafId = null;
      if (!this.running) return;
      this.pollOnce();
      if (this.running && typeof globalThis.requestAnimationFrame === 'function') {
        this.rafId = globalThis.requestAnimationFrame(tick);
      }
    };

    tick();
  }

  /** 停止轮询、取消挂起的动画帧，并向所有已连接槽位发送断开事件。 */
  stop(): void {
    this.running = false;
    if (this.rafId !== null) {
      if (typeof globalThis.cancelAnimationFrame === 'function') {
        globalThis.cancelAnimationFrame(this.rafId);
      }
      this.rafId = null;
    }

    if (this.activeSlots.size === 0) return;

    const slotsToDisconnect = Array.from(this.activeSlots.keys()).sort((a, b) => a - b);
    this.activeSlots.clear();
    this.slotByDeviceIndex.clear();
    this.lastStates.clear();

    for (const slot of slotsToDisconnect) {
      this.callbacks.onConnectChange(slot, false);
    }
    this.callbacks.onSlotsChanged?.([]);
  }

  /** 运行时更新摇杆死区与震动开关偏好。 */
  setOptions(options: { deadzone?: number; rumbleEnabled?: boolean }): void {
    if (options.deadzone !== undefined) {
      this.deadzone = sanitizeDeadzone(options.deadzone, this.deadzone);
    }
    if (options.rumbleEnabled !== undefined) {
      this.rumbleEnabled = Boolean(options.rumbleEnabled);
    }
  }

  /** 执行单次手柄状态采样：同步插拔槽位，并仅在输入发生变化时触发 `onState`。 */
  pollOnce(): void {
    const rawList = this.safeReadGamepads();
    const connectedByDeviceIndex = new Map<number, GamepadLike>();

    for (const gp of rawList) {
      if (!gp || !gp.connected || !Number.isFinite(gp.index)) continue;
      const deviceIndex = Math.trunc(gp.index);
      if (!connectedByDeviceIndex.has(deviceIndex)) {
        connectedByDeviceIndex.set(deviceIndex, gp);
      }
    }

    let slotsChanged = false;

    const disconnectedSlots: number[] = [];
    for (const [slot, entry] of this.activeSlots) {
      if (!connectedByDeviceIndex.has(entry.deviceIndex)) {
        disconnectedSlots.push(slot);
      }
    }
    disconnectedSlots.sort((a, b) => a - b);

    for (const slot of disconnectedSlots) {
      const entry = this.activeSlots.get(slot);
      if (entry) {
        this.slotByDeviceIndex.delete(entry.deviceIndex);
      }
      this.activeSlots.delete(slot);
      this.lastStates.delete(slot);
      slotsChanged = true;
      this.callbacks.onConnectChange(slot, false);
    }

    const newlyConnectedSlots: number[] = [];
    for (const [deviceIndex, gp] of connectedByDeviceIndex) {
      let slot = this.slotByDeviceIndex.get(deviceIndex);
      if (slot === undefined) {
        const allocated = this.allocateSlot(deviceIndex);
        if (allocated === null) continue;
        slot = allocated;
        this.slotByDeviceIndex.set(deviceIndex, slot);
        this.activeSlots.set(slot, { deviceIndex, id: gp.id, gamepad: gp });
        this.lastStates.delete(slot);
        newlyConnectedSlots.push(slot);
        slotsChanged = true;
      } else {
        const prev = this.activeSlots.get(slot);
        if (!prev || prev.id !== gp.id) {
          slotsChanged = true;
        }
        this.activeSlots.set(slot, { deviceIndex, id: gp.id, gamepad: gp });
      }
    }

    newlyConnectedSlots.sort((a, b) => a - b);
    for (const slot of newlyConnectedSlots) {
      this.callbacks.onConnectChange(slot, true);
    }

    if (slotsChanged) {
      this.callbacks.onSlotsChanged?.(this.getConnectedSlots());
    }

    const activeSlotOrder = Array.from(this.activeSlots.keys()).sort((a, b) => a - b);
    for (const slot of activeSlotOrder) {
      const entry = this.activeSlots.get(slot);
      if (!entry) continue;
      const nextState = mapStandardGamepadToXInput(entry.gamepad, slot, this.deadzone);
      const prevState = this.lastStates.get(slot) ?? null;
      if (!gamepadStateEqual(prevState, nextState)) {
        this.lastStates.set(slot, nextState);
        this.callbacks.onState(nextState);
      }
    }
  }

  /** 将远端回传的 XInput 震动马达强度（0–255）下发至对应槽位的本地手柄。 */
  applyRumble(slot: number, largeMotor: number, smallMotor: number): boolean {
    if (!this.rumbleEnabled) return false;
    const entry = this.activeSlots.get(slot);
    const actuator = entry?.gamepad.vibrationActuator;
    if (!actuator || typeof actuator.playEffect !== 'function') {
      return false;
    }

    const strongMagnitude = Number.isFinite(largeMotor)
      ? Math.min(1, Math.max(0, largeMotor / 255))
      : 0;
    const weakMagnitude = Number.isFinite(smallMotor)
      ? Math.min(1, Math.max(0, smallMotor / 255))
      : 0;

    try {
      const result = actuator.playEffect('dual-rumble', {
        startDelay: 0,
        duration: RUMBLE_DURATION_MS,
        strongMagnitude,
        weakMagnitude,
      });
      if (result && typeof result.catch === 'function') {
        void result.catch(() => {
          // 忽略浏览器权限策略或硬件不支持触发震动时的异步拒绝
        });
      }
      return true;
    } catch {
      return false;
    }
  }

  /** 返回按槽位升序排列的当前已连接手柄摘要列表。 */
  getConnectedSlots(): GamepadSlotSummary[] {
    return Array.from(this.activeSlots.entries())
      .sort(([slotA], [slotB]) => slotA - slotB)
      .map(([slot, entry]) => ({
        slot,
        id: entry.id,
        connected: true,
      }));
  }

  private safeReadGamepads(): ReadonlyArray<GamepadLike | null> {
    try {
      return this.getGamepads() ?? [];
    } catch {
      return [];
    }
  }

  private allocateSlot(deviceIndex: number): number | null {
    if (
      deviceIndex >= 0 &&
      deviceIndex < MAX_GAMEPAD_SLOTS &&
      !this.activeSlots.has(deviceIndex)
    ) {
      return deviceIndex;
    }
    for (let slot = 0; slot < MAX_GAMEPAD_SLOTS; slot += 1) {
      if (!this.activeSlots.has(slot)) {
        return slot;
      }
    }
    return null;
  }
}
