/**
 * 移动端触控手势数学、惯性滚动物理、双击按住拖拽识别、多点触控帧构建与模式互斥校验。
 *
 * 职责：
 * - 提供无 DOM 副作用的纯函数手势计算，便于远程视口复用与单元测试；
 * - 提供轻量级 rAF 惯性滚动控制器，支持随时取消与清理；
 * - 统一校验平板多点触控模式与按键映射浮层的显式互斥规则。
 */

import { COPY } from '../../copy/zhCN';
import {
  MAX_TOUCH_POINTS,
  clampNormalized,
  type TouchMode,
  type TouchPoint,
} from '../../protocol/messages';

const ADAPTIVE_DT_MIN_MS = 4;
const ADAPTIVE_DT_MAX_MS = 80;
const ADAPTIVE_SLOW_SPEED = 0.18;
const ADAPTIVE_FAST_SPEED = 0.75;
const ADAPTIVE_MAX_SPEED_REF = 2.25;
const ADAPTIVE_MIN_GAIN = 0.62;
const ADAPTIVE_MAX_GAIN = 1.85;

const SCROLL_EMA_ALPHA = 0.45;
const SCROLL_DT_MIN_MS = 4;
const SCROLL_DT_MAX_MS = 80;
const SCROLL_MAX_SPEED = 6;
const SCROLL_DEFAULT_FRAME_MS = 16;
const SCROLL_DEFAULT_FRICTION = 0.91;
const SCROLL_DEFAULT_MIN_SPEED = 0.03;
const SCROLL_RELEASE_MIN_SPEED = 0.12;
const SCROLL_STALE_FEED_MS = 120;

const TAP_DRAG_DEFAULT_WINDOW_MS = 280;
const TAP_DRAG_DEFAULT_MAX_DISTANCE_PX = 28;
const TOUCH_RADIUS_MAX_PX = 200;

export interface TouchSampleLike {
  identifier: number;
  clientX: number;
  clientY: number;
  force?: number;
  radiusX?: number;
  radiusY?: number;
}

export interface AdaptivePointerResult {
  dx: number;
  dy: number;
  gain: number;
}

export interface ScrollVelocitySample {
  vx: number;
  vy: number;
}

export interface TapDragMemory {
  lastTapAtMs: number;
  lastTapPoint: { x: number; y: number };
}

export type MobileModeConflictKind = 'tablet_touch_vs_key_mapping';

export interface MobileModeValidationResult {
  allowed: boolean;
  conflict?: MobileModeConflictKind;
  message?: string;
  resolutionLabel?: string;
}

function finiteOrZero(value: number): number {
  return Number.isFinite(value) ? value : 0;
}

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

function smoothstep(t: number): number {
  const u = clamp(t, 0, 1);
  return u * u * (3 - 2 * u);
}

/**
 * 根据滑动速度（CSS px/ms）计算自适应指针位移增益：
 * - 慢速微调（< 0.18 px/ms）：平滑降至 0.62..1.0，便于点按小按钮；
 * - 常规范围（0.18..0.75 px/ms）：保持 1.0 线性映射；
 * - 快速轻甩（> 0.75 px/ms）：平滑抬升至 1.85，方便跨屏移动。
 */
export function computeAdaptivePointerDelta(
  dx: number,
  dy: number,
  dtMs: number,
  enabled: boolean,
): AdaptivePointerResult {
  const safeDx = finiteOrZero(dx);
  const safeDy = finiteOrZero(dy);
  if (!enabled || !Number.isFinite(dx) || !Number.isFinite(dy) || !Number.isFinite(dtMs)) {
    return { dx: safeDx, dy: safeDy, gain: 1 };
  }

  const safeDt = clamp(dtMs, ADAPTIVE_DT_MIN_MS, ADAPTIVE_DT_MAX_MS);
  const speed = Math.hypot(safeDx, safeDy) / safeDt;

  let gain = 1;
  if (speed < ADAPTIVE_SLOW_SPEED) {
    const t = smoothstep(speed / ADAPTIVE_SLOW_SPEED);
    gain = ADAPTIVE_MIN_GAIN + (1 - ADAPTIVE_MIN_GAIN) * t;
  } else if (speed > ADAPTIVE_FAST_SPEED) {
    const t = smoothstep((speed - ADAPTIVE_FAST_SPEED) / (ADAPTIVE_MAX_SPEED_REF - ADAPTIVE_FAST_SPEED));
    gain = 1 + (ADAPTIVE_MAX_GAIN - 1) * t;
  }

  return {
    dx: safeDx * gain,
    dy: safeDy * gain,
    gain,
  };
}

/**
 * 使用指数移动平均（alpha = 0.45）更新双指滚动速度（px/ms），
 * 安全裁剪时间间隔到 `[4, 80]` ms 并将速度限制在 `±6 px/ms`。
 */
export function updateScrollVelocity(
  current: ScrollVelocitySample,
  dx: number,
  dy: number,
  dtMs: number,
): ScrollVelocitySample {
  const prevVx = Number.isFinite(current.vx)
    ? clamp(current.vx, -SCROLL_MAX_SPEED, SCROLL_MAX_SPEED)
    : 0;
  const prevVy = Number.isFinite(current.vy)
    ? clamp(current.vy, -SCROLL_MAX_SPEED, SCROLL_MAX_SPEED)
    : 0;
  const safeDx = finiteOrZero(dx);
  const safeDy = finiteOrZero(dy);
  const safeDt = Number.isFinite(dtMs)
    ? clamp(dtMs, SCROLL_DT_MIN_MS, SCROLL_DT_MAX_MS)
    : SCROLL_DEFAULT_FRAME_MS;

  const instVx = clamp(safeDx / safeDt, -SCROLL_MAX_SPEED, SCROLL_MAX_SPEED);
  const instVy = clamp(safeDy / safeDt, -SCROLL_MAX_SPEED, SCROLL_MAX_SPEED);

  return {
    vx: clamp(prevVx * (1 - SCROLL_EMA_ALPHA) + instVx * SCROLL_EMA_ALPHA, -SCROLL_MAX_SPEED, SCROLL_MAX_SPEED),
    vy: clamp(prevVy * (1 - SCROLL_EMA_ALPHA) + instVy * SCROLL_EMA_ALPHA, -SCROLL_MAX_SPEED, SCROLL_MAX_SPEED),
  };
}

/** 推进单帧惯性滚动物理，按 `friction^(frameMs / 16)` 衰减速度直至低于停止阈值。 */
export function stepInertialScroll(
  velocity: ScrollVelocitySample,
  frameMs = SCROLL_DEFAULT_FRAME_MS,
  friction = SCROLL_DEFAULT_FRICTION,
  minSpeed = SCROLL_DEFAULT_MIN_SPEED,
): { deltaX: number; deltaY: number; nextVelocity: ScrollVelocitySample; active: boolean } {
  const safeVx = finiteOrZero(velocity.vx);
  const safeVy = finiteOrZero(velocity.vy);
  const safeFrameMs = Number.isFinite(frameMs) && frameMs > 0 ? frameMs : SCROLL_DEFAULT_FRAME_MS;
  const safeFriction = Number.isFinite(friction) ? clamp(friction, 0, 1) : SCROLL_DEFAULT_FRICTION;
  const safeMinSpeed = Number.isFinite(minSpeed) && minSpeed >= 0 ? minSpeed : SCROLL_DEFAULT_MIN_SPEED;

  if (Math.hypot(safeVx, safeVy) < safeMinSpeed) {
    return {
      deltaX: 0,
      deltaY: 0,
      nextVelocity: { vx: 0, vy: 0 },
      active: false,
    };
  }

  const deltaX = safeVx * safeFrameMs;
  const deltaY = safeVy * safeFrameMs;
  const decay = Math.pow(safeFriction, safeFrameMs / SCROLL_DEFAULT_FRAME_MS);
  const nextVx = safeVx * decay;
  const nextVy = safeVy * decay;
  const active = Math.hypot(nextVx, nextVy) >= safeMinSpeed;

  return {
    deltaX,
    deltaY,
    nextVelocity: active ? { vx: nextVx, vy: nextVy } : { vx: 0, vy: 0 },
    active,
  };
}

/** 基于 `requestAnimationFrame` 的轻量惯性滚动驱动器，负责抬手后的减速惯性回调与清理。 */
export class InertialScrollController {
  private readonly onWheel: (deltaX: number, deltaY: number) => void;
  private velocity: ScrollVelocitySample = { vx: 0, vy: 0 };
  private lastFeedAtMs: number | null = null;
  private lastFrameAtMs: number | null = null;
  private rafId: number | null = null;
  private active = false;

  constructor(onWheel: (deltaX: number, deltaY: number) => void) {
    this.onWheel = onWheel;
  }

  private now(): number {
    if (typeof performance !== 'undefined' && typeof performance.now === 'function') {
      return performance.now();
    }
    return Date.now();
  }

  /** 喂入一次双指滚动位移增量以持续估计释放速度。 */
  public feed(dx: number, dy: number, nowMs?: number): void {
    if (this.active || this.rafId !== null) {
      this.cancel();
    }
    const ts = typeof nowMs === 'number' && Number.isFinite(nowMs) ? nowMs : this.now();
    let dtMs = SCROLL_DEFAULT_FRAME_MS;
    if (this.lastFeedAtMs !== null) {
      const elapsed = ts - this.lastFeedAtMs;
      if (elapsed > SCROLL_STALE_FEED_MS || elapsed < 0) {
        this.velocity = { vx: 0, vy: 0 };
      } else {
        dtMs = elapsed;
      }
    }
    this.velocity = updateScrollVelocity(this.velocity, dx, dy, dtMs);
    this.lastFeedAtMs = ts;
  }

  /** 抬手后按开关与释放速度决定是否启动 rAF 惯性滑行。 */
  public release(enabled: boolean): void {
    if (this.rafId !== null && typeof globalThis.cancelAnimationFrame === 'function') {
      globalThis.cancelAnimationFrame(this.rafId);
      this.rafId = null;
    }
    if (!enabled) {
      this.cancel();
      return;
    }

    const speed = Math.hypot(this.velocity.vx, this.velocity.vy);
    if (speed < SCROLL_RELEASE_MIN_SPEED) {
      this.cancel();
      return;
    }

    const raf = globalThis.requestAnimationFrame;
    if (typeof raf !== 'function') {
      this.cancel();
      return;
    }

    this.active = true;
    this.lastFrameAtMs = null;
    this.rafId = raf(this.tick);
  }

  /** 立即取消正在运行的惯性滚动并清零速度状态。 */
  public cancel(): void {
    if (this.rafId !== null && typeof globalThis.cancelAnimationFrame === 'function') {
      globalThis.cancelAnimationFrame(this.rafId);
    }
    this.rafId = null;
    this.active = false;
    this.velocity = { vx: 0, vy: 0 };
    this.lastFeedAtMs = null;
    this.lastFrameAtMs = null;
  }

  /** `cancel()` 的语义别名，便于组件卸载时统一清理。 */
  public stop(): void {
    this.cancel();
  }

  /** 返回当前是否处于惯性滚动动画阶段。 */
  public isActive(): boolean {
    return this.active;
  }

  private readonly tick = (timestampMs: number): void => {
    if (!this.active) return;
    this.rafId = null;

    const frameMs =
      this.lastFrameAtMs === null
        ? SCROLL_DEFAULT_FRAME_MS
        : clamp(timestampMs - this.lastFrameAtMs, 4, 64);
    this.lastFrameAtMs = timestampMs;

    const step = stepInertialScroll(this.velocity, frameMs);
    this.velocity = step.nextVelocity;

    if (step.deltaX !== 0 || step.deltaY !== 0) {
      this.onWheel(step.deltaX, step.deltaY);
    }
    if (!this.active) return;

    if (step.active && typeof globalThis.requestAnimationFrame === 'function') {
      this.rafId = globalThis.requestAnimationFrame(this.tick);
    } else {
      this.cancel();
    }
  };
}

/** 判断新一次单指按下是否落在上一次轻点的时间窗与距离窗内，从而进入“双击按住拖拽”。 */
export function shouldStartTapDrag(
  memory: TapDragMemory | null,
  point: { x: number; y: number },
  nowMs: number,
  windowMs = TAP_DRAG_DEFAULT_WINDOW_MS,
  maxDistancePx = TAP_DRAG_DEFAULT_MAX_DISTANCE_PX,
): boolean {
  if (!memory) return false;
  if (
    !Number.isFinite(memory.lastTapAtMs) ||
    !Number.isFinite(nowMs) ||
    !Number.isFinite(memory.lastTapPoint.x) ||
    !Number.isFinite(memory.lastTapPoint.y) ||
    !Number.isFinite(point.x) ||
    !Number.isFinite(point.y)
  ) {
    return false;
  }

  const safeWindowMs = Number.isFinite(windowMs) && windowMs >= 0 ? windowMs : TAP_DRAG_DEFAULT_WINDOW_MS;
  const safeMaxDist =
    Number.isFinite(maxDistancePx) && maxDistancePx >= 0
      ? maxDistancePx
      : TAP_DRAG_DEFAULT_MAX_DISTANCE_PX;

  const elapsed = nowMs - memory.lastTapAtMs;
  if (elapsed < 0 || elapsed > safeWindowMs) return false;

  const distance = Math.hypot(point.x - memory.lastTapPoint.x, point.y - memory.lastTapPoint.y);
  return distance <= safeMaxDist;
}

/** 将浏览器触点列表映射为协议 `TouchPoint[]`（去重、上限 10 点、坐标与压感/半径裁剪）。 */
export function buildNormalizedTouchPoints(
  touches: ArrayLike<TouchSampleLike>,
  mapPoint: (clientX: number, clientY: number) => { x: number; y: number },
): TouchPoint[] {
  const result: TouchPoint[] = [];
  const seen = new Set<number>();

  for (let i = 0; i < touches.length; i += 1) {
    if (result.length >= MAX_TOUCH_POINTS) break;
    const sample = touches[i];
    if (
      !sample ||
      !Number.isFinite(sample.identifier) ||
      !Number.isFinite(sample.clientX) ||
      !Number.isFinite(sample.clientY)
    ) {
      continue;
    }

    const id = Math.trunc(sample.identifier) >>> 0;
    if (seen.has(id)) continue;
    seen.add(id);

    const mapped = mapPoint(sample.clientX, sample.clientY);
    const point: TouchPoint = {
      id,
      x: clampNormalized(mapped.x),
      y: clampNormalized(mapped.y),
    };

    if (typeof sample.force === 'number' && Number.isFinite(sample.force) && sample.force > 0) {
      point.pressure = clamp(sample.force, 0, 1);
    }
    if (typeof sample.radiusX === 'number' && Number.isFinite(sample.radiusX)) {
      point.radius_x = clamp(sample.radiusX, 0, TOUCH_RADIUS_MAX_PX);
    }
    if (typeof sample.radiusY === 'number' && Number.isFinite(sample.radiusY)) {
      point.radius_y = clamp(sample.radiusY, 0, TOUCH_RADIUS_MAX_PX);
    }

    result.push(point);
  }

  return result;
}

/** 校验目标触控模式与按键映射开关组合是否冲突（平板多点与按键映射显式互斥）。 */
export function validateMobileModeCombination(
  nextTouchMode: TouchMode,
  nextKeyMappingEnabled: boolean,
): MobileModeValidationResult {
  if (nextTouchMode === 'tablet_touch' && nextKeyMappingEnabled) {
    return {
      allowed: false,
      conflict: 'tablet_touch_vs_key_mapping',
      message: COPY.remote.mobileDock.modeConflictTabletVsKeyMap,
      resolutionLabel: COPY.remote.mobileDock.modeConflictSwitchToImmersive,
    };
  }
  return { allowed: true };
}

/** 校验在当前按键映射状态下切换到指定触控模式是否允许。 */
export function validateTouchModeSwitch(
  nextTouchMode: TouchMode,
  currentKeyMappingEnabled: boolean,
): MobileModeValidationResult {
  if (nextTouchMode === 'tablet_touch' && currentKeyMappingEnabled) {
    return {
      allowed: false,
      conflict: 'tablet_touch_vs_key_mapping',
      message: COPY.remote.mobileDock.modeConflictTabletVsKeyMap,
      resolutionLabel: COPY.remote.mobileDock.modeConflictDisableKeyMap,
    };
  }
  return { allowed: true };
}

/** 校验在当前触控模式下切换按键映射开关是否允许。 */
export function validateKeyMappingToggle(
  nextEnabled: boolean,
  currentTouchMode: TouchMode,
): MobileModeValidationResult {
  if (nextEnabled && currentTouchMode === 'tablet_touch') {
    return {
      allowed: false,
      conflict: 'tablet_touch_vs_key_mapping',
      message: COPY.remote.mobileDock.modeConflictTabletVsKeyMap,
      resolutionLabel: COPY.remote.mobileDock.modeConflictSwitchToImmersive,
    };
  }
  return { allowed: true };
}
