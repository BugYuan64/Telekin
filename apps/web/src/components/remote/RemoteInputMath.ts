/** Pure geometry, cursor mapping, and adaptive quality rules for the remote viewport. */

import { clampNormalized, type CursorShapeKind } from '../../protocol/messages';

export type ViewScaleMode = 'fit' | 'fill' | 'native';
export type QualityPresetId = 'smooth' | 'balanced' | 'ultra' | 'nativeHighFps';

export interface QualityPreset extends AdaptiveQualityTarget {
  id: QualityPresetId;
}

export interface VideoBox {
  left: number;
  top: number;
  width: number;
  height: number;
}

export const QUALITY_PRESETS: readonly QualityPreset[] = [
  { id: 'smooth', fps: 30, bitrateKbps: 2000, maxWidth: 1280 },
  { id: 'balanced', fps: 60, bitrateKbps: 6000, maxWidth: 1920 },
  { id: 'ultra', fps: 60, bitrateKbps: 15000, maxWidth: 2560 },
  { id: 'nativeHighFps', fps: 120, bitrateKbps: 25000, maxWidth: 0 },
];

/** Maps a CSS viewport to an even, supported virtual-display size in physical pixels. */
export function computeMatchedDisplayMode(
  viewportWidth: number,
  viewportHeight: number,
  dpr: number,
  preferredHz?: number,
): { width: number; height: number; refreshHz: number } {
  const scale = Number.isFinite(dpr) ? Math.min(2, Math.max(1, dpr)) : 1;
  const rawWidth = Math.round((Number.isFinite(viewportWidth) ? viewportWidth : 1920) * scale);
  const rawHeight = Math.round((Number.isFinite(viewportHeight) ? viewportHeight : 1080) * scale);
  return {
    width: Math.min(3840, Math.max(640, rawWidth)) & ~1,
    height: Math.min(2160, Math.max(480, rawHeight)) & ~1,
    refreshHz: preferredHz != null && Number.isFinite(preferredHz) && preferredHz >= 90 ? 120 : 60,
  };
}

/** Returns the centered, letterboxed video rectangle in container coordinates. */
export function computeContainedVideoRect(
  containerWidth: number,
  containerHeight: number,
  videoWidth: number,
  videoHeight: number,
): VideoBox {
  return computeScaledVideoRect(containerWidth, containerHeight, videoWidth, videoHeight, 'fit');
}

/** Returns the centered object-fit rectangle, including clipped portions in fill and native modes. */
export function computeScaledVideoRect(
  containerWidth: number,
  containerHeight: number,
  videoWidth: number,
  videoHeight: number,
  scaleMode: ViewScaleMode,
): VideoBox {
  if (![containerWidth, containerHeight, videoWidth, videoHeight].every(
    (dimension) => Number.isFinite(dimension) && dimension > 0,
  )) {
    return {
      left: 0,
      top: 0,
      width: Number.isFinite(containerWidth) ? Math.max(1, containerWidth) : 1,
      height: Number.isFinite(containerHeight) ? Math.max(1, containerHeight) : 1,
    };
  }

  const widthRatio = containerWidth / videoWidth;
  const heightRatio = containerHeight / videoHeight;
  const scale = scaleMode === 'native' ? 1 : scaleMode === 'fill'
    ? Math.max(widthRatio, heightRatio)
    : Math.min(widthRatio, heightRatio);
  const width = videoWidth * scale;
  const height = videoHeight * scale;
  return { left: (containerWidth - width) / 2, top: (containerHeight - height) / 2, width, height };
}

/** Clamps each translation to the extra space created by scaling about the container center. */
export function clampPanOffset(
  panX: number,
  panY: number,
  containerWidth: number,
  containerHeight: number,
  zoom: number,
): { x: number; y: number } {
  if (!Number.isFinite(zoom) || zoom <= 1) return { x: 0, y: 0 };
  const maxPanX = Number.isFinite(containerWidth) ? Math.max(0, containerWidth) * (zoom - 1) / 2 : 0;
  const maxPanY = Number.isFinite(containerHeight) ? Math.max(0, containerHeight) * (zoom - 1) / 2 : 0;
  return {
    x: Number.isNaN(panX) ? 0 : Math.min(maxPanX, Math.max(-maxPanX, panX)),
    y: Number.isNaN(panY) ? 0 : Math.min(maxPanY, Math.max(-maxPanY, panY)),
  };
}

/** Reverses stage-centered translate/scale, then clamps the point to the displayed video bounds. */
export function computeTransformedPointToNormalized(
  clientX: number,
  clientY: number,
  stageRect: VideoBox,
  videoWidth: number,
  videoHeight: number,
  scaleMode: ViewScaleMode,
  zoom: number,
  panX: number,
  panY: number,
): { x: number; y: number } {
  const box = computeScaledVideoRect(stageRect.width, stageRect.height, videoWidth, videoHeight, scaleMode);
  const centerX = stageRect.width / 2;
  const centerY = stageRect.height / 2;
  const scale = Number.isFinite(zoom) && zoom > 0 ? zoom : 1;
  const localX = centerX + (clientX - stageRect.left - centerX - panX) / scale;
  const localY = centerY + (clientY - stageRect.top - centerY - panY) / scale;
  return {
    x: clampNormalized((localX - box.left) / box.width),
    y: clampNormalized((localY - box.top) / box.height),
  };
}

/** Maps a client point against a contained video without any zoom or pan. */
export function clientPointToNormalized(
  clientX: number,
  clientY: number,
  elementRect: DOMRect,
  videoWidth: number,
  videoHeight: number,
): { x: number; y: number } {
  return computeTransformedPointToNormalized(clientX, clientY, elementRect, videoWidth, videoHeight, 'fit', 1, 0, 0);
}

/**
 * Computes the next normalized cursor coordinates for relative touch-pad motion.
 * At sensitivity 1.0, moving a finger by (deltaX, deltaY) CSS pixels moves the
 * rendered cursor by the exact same (deltaX, deltaY) CSS pixels on screen (1:1).
 */
export function computeTrackpadCursorStep(
  current: { x: number; y: number },
  deltaX: number,
  deltaY: number,
  videoBox: Pick<VideoBox, 'width' | 'height'>,
  zoom: number,
  sensitivity = 1,
): { x: number; y: number } {
  const safeZoom = Number.isFinite(zoom) && zoom > 0 ? zoom : 1;
  const safeSens = Number.isFinite(sensitivity) && sensitivity > 0 ? sensitivity : 1;
  const spanX = Math.max(1, (Number.isFinite(videoBox.width) ? videoBox.width : 1) * safeZoom);
  const spanY = Math.max(1, (Number.isFinite(videoBox.height) ? videoBox.height : 1) * safeZoom);
  const dx = Number.isFinite(deltaX) ? (deltaX * safeSens) / spanX : 0;
  const dy = Number.isFinite(deltaY) ? (deltaY * safeSens) / spanY : 0;
  return {
    x: clampNormalized(current.x + dx),
    y: clampNormalized(current.y + dy),
  };
}

/** Converts browser wheel units to Windows deltas while preserving fractional trackpad motion. */
export function normalizeWheelDelta(
  deltaX: number,
  deltaY: number,
  deltaMode: number,
): { deltaX: number; deltaY: number } {
  const scale = deltaMode === 1 ? 40 : deltaMode === 2 ? 360 : 1.2;
  return {
    deltaX: Number.isFinite(deltaX * scale) ? deltaX * scale : 0,
    deltaY: Number.isFinite(deltaY * scale) ? deltaY * scale : 0,
  };
}

export interface AdaptiveQualityTarget {
  fps: number;
  bitrateKbps: number;
  maxWidth: number;
}

export interface AdaptiveQualitySample {
  rttMs: number | null;
  packetsLostDelta: number;
  videoFps: number;
}

export const ADAPTIVE_QUALITY_COOLDOWN_MS = 10_000;
export const ADAPTIVE_QUALITY_MAX_DOWNSHIFTS = 3;

export interface AdaptiveQualityState {
  level: number;
  badStreak: number;
  goodStreak: number;
  lastChangeAtMs: number;
  downshiftCount: number;
}

export interface AdaptiveQualityDecision {
  nextState: AdaptiveQualityState;
  changed: boolean;
  direction: 'down' | 'up' | 'none';
  target: AdaptiveQualityTarget;
  isDegraded: boolean;
}

/** Maps the remote protocol's cursor names to CSS cursor values. */
export function cursorShapeToCss(shape: CursorShapeKind): string {
  return shape === 'hidden' ? 'none' : shape.replace('_', '-');
}

/** Starts each session and manual quality selection at the user's full target. */
export function createAdaptiveQualityState(): AdaptiveQualityState {
  return { level: 0, badStreak: 0, goodStreak: 0, lastChangeAtMs: -Infinity, downshiftCount: 0 };
}

/** Derives a temporary stream target from the user's selected quality. */
export function computeAdaptiveTarget(userTarget: AdaptiveQualityTarget, level: number): AdaptiveQualityTarget {
  if (level <= 0) return { ...userTarget };
  const widthLimit = level === 1 ? 1920 : 1280;
  const fpsLimit = level === 1 ? Math.round(userTarget.fps * 0.7) : 24;
  return {
    fps: Math.max(15, Math.min(userTarget.fps, fpsLimit)),
    bitrateKbps: Math.max(800, Math.round(userTarget.bitrateKbps * (level === 1 ? 0.55 : 0.3))),
    maxWidth: userTarget.maxWidth === 0 ? widthLimit : Math.min(userTarget.maxWidth, widthLimit),
  };
}

/** Steps down after sustained packet loss or latency and recovers gradually on healthy samples. */
export function evaluateAdaptiveQuality(
  state: AdaptiveQualityState,
  sample: AdaptiveQualitySample,
  userTarget: AdaptiveQualityTarget,
  nowMs = Date.now(),
): AdaptiveQualityDecision {
  const inCooldown = Number.isFinite(state.lastChangeAtMs)
    && nowMs - state.lastChangeAtMs < ADAPTIVE_QUALITY_COOLDOWN_MS;
  const isBad = sample.packetsLostDelta >= 15 || (
    sample.rttMs != null && sample.rttMs >= 180 && sample.videoFps > 0
    && sample.videoFps < Math.max(12, userTarget.fps * 0.65)
  );
  // A quiet stream with no delivered frames supplies no recovery evidence.
  const noData = sample.videoFps === 0 && sample.packetsLostDelta === 0;
  const isGood = !noData && sample.packetsLostDelta <= 2 && (sample.rttMs == null || sample.rttMs < 110);
  const nextState = { ...state, badStreak: 0, goodStreak: noData ? state.goodStreak : 0 };
  let direction: AdaptiveQualityDecision['direction'] = 'none';

  if (isBad) {
    const nextBad = state.badStreak + 1;
    if (nextBad >= 3 && state.level < 2 && !inCooldown
      && state.downshiftCount < ADAPTIVE_QUALITY_MAX_DOWNSHIFTS) {
      nextState.level += 1;
      nextState.lastChangeAtMs = nowMs;
      nextState.downshiftCount += 1;
      direction = 'down';
    } else {
      nextState.badStreak = Math.min(nextBad, 3);
    }
  } else if (isGood && state.level > 0) {
    const nextGood = state.goodStreak + 1;
    if (nextGood >= 10 && !inCooldown) {
      nextState.level -= 1;
      nextState.lastChangeAtMs = nowMs;
      direction = 'up';
    } else {
      nextState.goodStreak = Math.min(nextGood, 10);
    }
  }

  return {
    nextState,
    changed: direction !== 'none',
    direction,
    target: computeAdaptiveTarget(userTarget, nextState.level),
    isDegraded: nextState.level > 0,
  };
}
