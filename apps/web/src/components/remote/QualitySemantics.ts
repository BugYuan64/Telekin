/**
 * 画质/真彩/HDR 互斥校验、高级色深阶梯降级与虚拟屏分辨率适配建议纯函数模块。
 *
 * 对标 UU远程 §2.2 / §2.5 交互语义：
 * - 真彩 4:4:4 与 HDR10 参数组合即时互斥提醒及一键调整推荐参数；
 * - 弱网/解码受限时优先关闭真彩/HDR 回退标准画质（可撤销恢复），而非直接大幅掉分辨率；
 * - 被控屏与本机视口比例/尺寸偏差过大且装有虚拟屏驱动时，提示一键创建虚拟屏适配。
 */

import { COPY } from '../../copy/zhCN';
import type { ChromaSubsampling, ColorDepth, VideoCodec } from '../../protocol/messages';
import { computeMatchedDisplayMode } from './RemoteInputMath';

export interface QualityProfileInput {
  codec: VideoCodec;
  chroma: ChromaSubsampling;
  colorDepth: ColorDepth;
  bitrateKbps: number;
  maxWidth: number;
  fps: number;
}

export interface QualityCompatibilityIssue {
  id: 'hdr_needs_hevc_or_av1' | 'true_color_hdr_combo' | 'true_color_low_bitrate' | 'true_color_low_resolution';
  severity: 'warn' | 'info';
  message: string;
  recommendedPatch?: Partial<QualityProfileInput>;
}

/** 校验当前编码器、真彩 4:4:4、HDR10 与码率/分辨率档位之间的互斥或体验建议。 */
export function validateQualityProfileCompatibility(input: QualityProfileInput): QualityCompatibilityIssue[] {
  const issues: QualityCompatibilityIssue[] = [];

  if (input.colorDepth === 'bit10_hdr10' && input.codec === 'h264') {
    issues.push({
      id: 'hdr_needs_hevc_or_av1',
      severity: 'warn',
      message: 'HDR10 10-bit 需要 H.265 或 AV1 编码器，当前 H.264 无法承载标准 HDR10。',
      recommendedPatch: { codec: 'h265' },
    });
  }

  if (input.chroma === 'yuv444' && input.colorDepth === 'bit10_hdr10') {
    issues.push({
      id: 'true_color_hdr_combo',
      severity: 'warn',
      message: '真彩 4:4:4 与 HDR10 10-bit 同时开启时，多数显卡与浏览器不支持硬件解码，建议二选一。',
      recommendedPatch: { colorDepth: 'bit8' },
    });
  }

  if (input.chroma === 'yuv444' && input.bitrateKbps < 8000) {
    issues.push({
      id: 'true_color_low_bitrate',
      severity: 'info',
      message: '真彩 4:4:4 模式建议目标码率不低于 8000 kbps，当前码率偏低可能反而损失文字锐度。',
      recommendedPatch: { bitrateKbps: 12000 },
    });
  }

  if (input.chroma === 'yuv444' && input.maxWidth > 0 && input.maxWidth < 1920) {
    issues.push({
      id: 'true_color_low_resolution',
      severity: 'info',
      message: '真彩 4:4:4 在 720p 缩放档下收益有限，建议将分辨率上限设为 1080p 或原始分辨率。',
      recommendedPatch: { maxWidth: 1920 },
    });
  }

  return issues;
}

/** 将所有兼容性建议补丁合并到当前画质参数，生成一键可应用的推荐配置。 */
export function mergeRecommendedQualityPatch(
  input: QualityProfileInput,
  issues: readonly QualityCompatibilityIssue[],
): QualityProfileInput {
  let next: QualityProfileInput = { ...input };
  const hasTrueColorHdrCombo = issues.some((issue) => issue.id === 'true_color_hdr_combo');
  for (const issue of issues) {
    if (!issue.recommendedPatch) continue;
    // 若同时存在真彩+HDR 冲突，优先降回 SDR 8-bit，不强制把 H.264 切到 H.265。
    if (hasTrueColorHdrCombo && issue.id === 'hdr_needs_hevc_or_av1') continue;
    next = { ...next, ...issue.recommendedPatch };
  }
  return next;
}

export interface AdvancedStepDownResult {
  shouldStepDown: boolean;
  nextChroma: ChromaSubsampling;
  nextColorDepth: ColorDepth;
  reason: 'true_color' | 'hdr10' | 'both' | null;
  notice: string | null;
}

/**
 * 弱网或解码受限时，优先评估是否先关闭真彩 4:4:4 / HDR10 回退标准 8-bit 4:2:0。
 */
export function evaluateAdvancedProfileStepDown(
  chroma: ChromaSubsampling,
  colorDepth: ColorDepth,
  sample: { rttMs: number | null; packetsLostDelta: number; videoFps: number },
  targetFps: number,
): AdvancedStepDownResult {
  const isTrueColor = chroma === 'yuv444';
  const isHdr = colorDepth === 'bit10_hdr10';
  if (!isTrueColor && !isHdr) {
    return { shouldStepDown: false, nextChroma: chroma, nextColorDepth: colorDepth, reason: null, notice: null };
  }

  const strained =
    sample.packetsLostDelta >= 12 ||
    (sample.rttMs != null &&
      sample.rttMs >= 180 &&
      sample.videoFps > 0 &&
      sample.videoFps < Math.max(12, targetFps * 0.65));

  if (!strained) {
    return { shouldStepDown: false, nextChroma: chroma, nextColorDepth: colorDepth, reason: null, notice: null };
  }

  const reason: AdvancedStepDownResult['reason'] =
    isTrueColor && isHdr ? 'both' : isTrueColor ? 'true_color' : 'hdr10';
  const notice =
    reason === 'both'
      ? COPY.remote.qualityDegradedAdvancedBoth
      : reason === 'true_color'
        ? COPY.remote.qualityDegradedAdvancedTrueColor
        : COPY.remote.qualityDegradedAdvancedHdr;

  return {
    shouldStepDown: true,
    nextChroma: 'yuv420',
    nextColorDepth: 'bit8',
    reason,
    notice,
  };
}

export interface VirtualDisplayMismatchSuggestion {
  suggest: boolean;
  hostResolution: string;
  localResolution: string;
  recommendedMode: { width: number; height: number; refreshHz: number };
}

/**
 * 评估被控端当前显示器与本机视口的分辨率/宽高比差异；
 * 仅在主机装有虚拟屏驱动且差异显著（宽高比差 ≥ 18% 或远端宽度明显小于本机）时建议一键创建虚拟屏适配。
 */
export function evaluateVirtualDisplayMismatch(params: {
  hostWidth: number;
  hostHeight: number;
  viewportWidth: number;
  viewportHeight: number;
  dpr: number;
  hasVirtualDisplayDriver: boolean;
  preferredHz?: number;
}): VirtualDisplayMismatchSuggestion {
  const recommendedMode = computeMatchedDisplayMode(
    params.viewportWidth,
    params.viewportHeight,
    params.dpr,
    params.preferredHz,
  );
  const hostResolution = `${Math.max(0, Math.round(params.hostWidth))}×${Math.max(0, Math.round(params.hostHeight))}`;
  const localResolution = `${recommendedMode.width}×${recommendedMode.height}`;

  if (
    !params.hasVirtualDisplayDriver ||
    !Number.isFinite(params.hostWidth) ||
    !Number.isFinite(params.hostHeight) ||
    params.hostWidth < 320 ||
    params.hostHeight < 240 ||
    !Number.isFinite(params.viewportWidth) ||
    !Number.isFinite(params.viewportHeight) ||
    params.viewportWidth < 320 ||
    params.viewportHeight < 240
  ) {
    return { suggest: false, hostResolution, localResolution, recommendedMode };
  }

  const hostRatio = params.hostWidth / params.hostHeight;
  const localRatio = recommendedMode.width / recommendedMode.height;
  const ratioDiff = Math.abs(hostRatio - localRatio) / Math.max(hostRatio, localRatio);
  const hostTooSmall = params.hostWidth < recommendedMode.width * 0.72 && recommendedMode.width >= 1280;

  return {
    suggest: ratioDiff >= 0.18 || hostTooSmall,
    hostResolution,
    localResolution,
    recommendedMode,
  };
}
