/**
 * 平板与第二设备扩展副屏模式（Second Screen Mode）的纯函数规划与拓扑识别工具。
 *
 * 职责：
 * - 根据控制端屏幕尺寸、像素比、横竖屏方向与刷新率计算偶像素且受上限保护的副屏显示方案；
 * - 在主机支持虚拟显示器时规划新建虚拟屏，否则自动回退至现有非主显示器或当前显示器；
 * - 在虚拟屏创建前后对比主机显示器拓扑快照，定位新接入的非主显示器。
 */

import type { MonitorInfo, SecondScreenOrientation } from '../../protocol/messages';

const MAX_LONG_EDGE = 2560;
const MIN_LONG_EDGE = 960;
const MIN_SHORT_EDGE = 600;
const DEFAULT_SCREEN_WIDTH = 1280;
const DEFAULT_SCREEN_HEIGHT = 800;
const MAX_DPR = 3;

export interface SecondScreenDisplayPlan {
  width: number;
  height: number;
  refreshHz: number;
  orientation: SecondScreenOrientation;
  useVirtualDisplay: boolean;
  targetMonitorIndex?: number;
}

export interface SecondScreenDisplayPlanParams {
  screenWidth: number;
  screenHeight: number;
  dpr: number;
  orientation: SecondScreenOrientation;
  preferredRefreshHz?: number;
  virtualDisplayAvailable: boolean;
  monitors: readonly MonitorInfo[];
  currentMonitorIndex: number;
}

/** 将像素尺寸四舍五入为偶数（适配视频编码器与 Windows 显示模式要求）。 */
function toEvenPixels(value: number): number {
  return Math.round(value / 2) * 2;
}

/** 生成显示器拓扑位置与名称的组合指纹，用于识别重排后的新增显示器。 */
function monitorFingerprint(monitor: MonitorInfo): string {
  return `${monitor.name}\u0000${monitor.left}\u0000${monitor.top}`;
}

/**
 * 为平板或第二设备计算扩展副屏显示方案。
 *
 * - 分辨率按设备长短边比例缩放，长边上限 2560、下限 960×600，且宽高均为偶数；
 * - `landscape` 保证 `width >= height`，`portrait` 保证 `height > width`；
 * - `preferredRefreshHz >= 90` 时选用 120Hz，否则选用 60Hz；
 * - 无虚拟屏驱动时优先复用非主显示器，否则回退至 `currentMonitorIndex`。
 */
export function computeSecondScreenDisplayPlan(
  params: SecondScreenDisplayPlanParams,
): SecondScreenDisplayPlan {
  const safeScreenW =
    Number.isFinite(params.screenWidth) && params.screenWidth > 0
      ? params.screenWidth
      : DEFAULT_SCREEN_WIDTH;
  const safeScreenH =
    Number.isFinite(params.screenHeight) && params.screenHeight > 0
      ? params.screenHeight
      : DEFAULT_SCREEN_HEIGHT;
  const safeDpr = Number.isFinite(params.dpr) ? Math.min(MAX_DPR, Math.max(1, params.dpr)) : 1;

  let longEdge = Math.max(safeScreenW, safeScreenH) * safeDpr;
  let shortEdge = Math.min(safeScreenW, safeScreenH) * safeDpr;

  if (longEdge > MAX_LONG_EDGE) {
    const scale = MAX_LONG_EDGE / longEdge;
    longEdge = MAX_LONG_EDGE;
    shortEdge *= scale;
  }

  const clampedLong = Math.min(MAX_LONG_EDGE, Math.max(MIN_LONG_EDGE, toEvenPixels(longEdge)));
  const clampedShort = Math.min(clampedLong, Math.max(MIN_SHORT_EDGE, toEvenPixels(shortEdge)));

  let width: number;
  let height: number;
  if (params.orientation === 'portrait') {
    height = clampedLong;
    width = clampedShort >= height ? Math.max(MIN_SHORT_EDGE, height - 2) : clampedShort;
  } else {
    width = clampedLong;
    height = clampedShort;
  }

  const refreshHz =
    typeof params.preferredRefreshHz === 'number' &&
    Number.isFinite(params.preferredRefreshHz) &&
    params.preferredRefreshHz >= 90
      ? 120
      : 60;

  if (params.virtualDisplayAvailable) {
    return {
      width,
      height,
      refreshHz,
      orientation: params.orientation,
      useVirtualDisplay: true,
    };
  }

  const currentSecondary = params.monitors.find(
    (monitor) => !monitor.primary && monitor.index === params.currentMonitorIndex,
  );
  const firstSecondary = params.monitors.find((monitor) => !monitor.primary);
  const targetMonitorIndex =
    currentSecondary?.index ?? firstSecondary?.index ?? params.currentMonitorIndex;

  return {
    width,
    height,
    refreshHz,
    orientation: params.orientation,
    useVirtualDisplay: false,
    targetMonitorIndex,
  };
}

/** 从候选新增显示器列表中优先选取最新的非主显示器，否则回退为最新项。 */
function pickNewestPreferredMonitor(candidates: readonly MonitorInfo[]): MonitorInfo | null {
  if (candidates.length === 0) return null;
  for (let i = candidates.length - 1; i >= 0; i -= 1) {
    if (!candidates[i].primary) {
      return candidates[i];
    }
  }
  return candidates[candidates.length - 1];
}

/**
 * 对比创建虚拟屏前后的显示器列表，定位新出现的虚拟显示器。
 *
 * 依次识别：
 * 1. `index` 与 `(name, left, top)` 均未在 `before` 中出现的全新显示器；
 * 2. Windows 重排索引导致 `index` 复用但 `(name, left, top)` 全新的显示器；
 * 3. `index` 未在 `before` 中出现的显示器。
 * 在命中集合中优先返回最新的非主显示器。
 */
export function findNewlyCreatedVirtualMonitor(
  before: readonly MonitorInfo[],
  after: readonly MonitorInfo[],
): MonitorInfo | null {
  if (after.length === 0) return null;

  const beforeIndices = new Set<number>(before.map((monitor) => monitor.index));
  const beforeFingerprints = new Set<string>(before.map(monitorFingerprint));

  const newBoth: MonitorInfo[] = [];
  const newByFingerprint: MonitorInfo[] = [];
  const newByIndex: MonitorInfo[] = [];

  for (const monitor of after) {
    const isNewIndex = !beforeIndices.has(monitor.index);
    const isNewFingerprint = !beforeFingerprints.has(monitorFingerprint(monitor));
    if (isNewIndex && isNewFingerprint) {
      newBoth.push(monitor);
    } else if (isNewFingerprint) {
      newByFingerprint.push(monitor);
    } else if (isNewIndex) {
      newByIndex.push(monitor);
    }
  }

  if (newBoth.length > 0) return pickNewestPreferredMonitor(newBoth);
  if (newByFingerprint.length > 0) return pickNewestPreferredMonitor(newByFingerprint);
  if (newByIndex.length > 0) return pickNewestPreferredMonitor(newByIndex);
  return null;
}
