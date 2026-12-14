/** 探测浏览器视频解码与显示能力，供媒体配置协商使用。 */
import type { ChromaSubsampling, ColorDepth, VideoCodec } from '../protocol/messages';

export type ClientPlatformHint = 'android_webview' | 'mobile_web' | 'desktop';

export interface ClientMediaCapabilities {
  webCodecsAvailable: boolean;
  h264_420: boolean;
  h264_444: boolean;
  h265_8bit: boolean;
  h265_hdr10: boolean;
  av1_8bit: boolean;
  av1_10bit: boolean;
  displayHdr: boolean;
  displayP3: boolean;
  platformHint?: ClientPlatformHint;
  recommendedMaxFps?: number;
}

/** 识别客户端运行环境（Android WebView、移动端浏览器或桌面端），供编码与帧率推荐参考。 */
export function detectClientPlatformHint(
  userAgent?: string,
): ClientPlatformHint {
  const ua =
    typeof userAgent === 'string'
      ? userAgent
      : typeof navigator !== 'undefined' && typeof navigator.userAgent === 'string'
        ? navigator.userAgent
        : '';
  if (/;\s*wv\b/i.test(ua) || (/Android/i.test(ua) && /\bVersion\//i.test(ua))) {
    return 'android_webview';
  }
  if (/Android|iPhone|iPad|iPod|Mobile/i.test(ua)) {
    return 'mobile_web';
  }
  return 'desktop';
}

/** 将协议中的视频配置转换为 WebCodecs 编解码器标识。 */
export function getWebCodecsCodecString(
  codec: VideoCodec,
  chroma: ChromaSubsampling,
  colorDepth: ColorDepth,
): string {
  switch (codec) {
    case 'h264':
      return chroma === 'yuv444' ? 'avc1.f40033' : 'avc1.42e01f';
    case 'h265':
      return colorDepth === 'bit10_hdr10' ? 'hvc1.2.4.L150.B0' : 'hvc1.1.6.L120.B0';
    case 'av1':
      return colorDepth === 'bit10_hdr10' ? 'av01.0.12M.10' : 'av01.0.08M.08';
  }
}

/** 基础 H.264 可走 WebRTC，其余配置按 WebCodecs 探测结果判断。 */
export function isProfileSupportedByClient(
  caps: ClientMediaCapabilities,
  codec: VideoCodec,
  chroma: ChromaSubsampling,
  colorDepth: ColorDepth,
): boolean {
  if (codec === 'h264' && chroma === 'yuv420' && colorDepth === 'bit8') {
    return caps.h264_420;
  }
  if (!caps.webCodecsAvailable) return false;

  switch (codec) {
    case 'h264':
      return chroma === 'yuv444' && colorDepth === 'bit8' && caps.h264_444;
    case 'h265':
      return colorDepth === 'bit10_hdr10' ? caps.h265_hdr10 : caps.h265_8bit;
    case 'av1':
      return colorDepth === 'bit10_hdr10' ? caps.av1_10bit : caps.av1_8bit;
  }
}

/** 当目标视频配置不受客户端支持时返回明确的中文原因说明；支持时返回 `null`。 */
export function getUnsupportedProfileReason(
  caps: ClientMediaCapabilities,
  codec: VideoCodec,
  chroma: ChromaSubsampling,
  colorDepth: ColorDepth,
): string | null {
  if (isProfileSupportedByClient(caps, codec, chroma, colorDepth)) {
    return null;
  }
  if (codec === 'h264' && chroma === 'yuv420' && colorDepth === 'bit8') {
    return '当前设备暂不支持 H.264 4:2:0 基础解码。';
  }
  if (!caps.webCodecsAvailable) {
    const envLabel =
      caps.platformHint === 'android_webview'
        ? '当前 Android WebView'
        : '当前浏览器或 Android WebView';
    return `${envLabel} 缺少 WebCodecs API 支持，建议使用 H.264 4:2:0（WebRTC 硬件通道）。`;
  }
  if (chroma === 'yuv444' && (codec !== 'h264' || !caps.h264_444)) {
    return '当前 GPU / WebView 解码器不支持 4:4:4 色度采样，建议切换为 4:2:0。';
  }
  if (colorDepth === 'bit10_hdr10') {
    const codecLabel = codec === 'h265' ? 'H.265' : codec === 'av1' ? 'AV1' : 'H.264';
    return `当前设备解码器不支持 ${codecLabel} 10-bit HDR10 解码，建议切回 SDR 8-bit。`;
  }
  if (codec === 'h265') {
    return '当前设备解码器不支持 H.265 / HEVC 解码，建议切回 H.264 4:2:0。';
  }
  if (codec === 'av1') {
    return '当前设备解码器不支持 AV1 解码，建议切回 H.264 4:2:0。';
  }
  return '当前设备解码器不支持所选视频配置，建议切回 H.264 4:2:0。';
}

/** 硬件探测失败或不支持时，允许浏览器选择软件解码。 */
async function probeProfile(codec: string): Promise<boolean> {
  for (const hardwareAcceleration of ['prefer-hardware', 'no-preference'] as const) {
    try {
      const support = await VideoDecoder.isConfigSupported({ codec, hardwareAcceleration });
      if (support.supported) return true;
    } catch {
      // 浏览器可能拒绝该配置，继续尝试下一种解码偏好。
    }
  }
  return false;
}

/** 在缺少浏览器媒体查询接口时按普通显示器处理。 */
function matchesDisplay(query: string): boolean {
  if (typeof window === 'undefined') return false;
  try {
    return window.matchMedia?.(query)?.matches ?? false;
  } catch {
    return false;
  }
}

/** 并行探测扩展配置，并始终保留 WebRTC 的 H.264 基础能力。 */
export async function probeClientMediaCapabilities(): Promise<ClientMediaCapabilities> {
  const webCodecsAvailable = typeof VideoDecoder !== 'undefined';
  const hasClientEnvironment =
    typeof window !== 'undefined' ||
    webCodecsAvailable ||
    (typeof navigator !== 'undefined' &&
      typeof navigator.userAgent === 'string' &&
      navigator.userAgent.length > 0 &&
      !/^Node\.js/i.test(navigator.userAgent));
  const platformHint = hasClientEnvironment ? detectClientPlatformHint() : undefined;
  const caps: ClientMediaCapabilities = {
    webCodecsAvailable,
    h264_420: true,
    h264_444: false,
    h265_8bit: false,
    h265_hdr10: false,
    av1_8bit: false,
    av1_10bit: false,
    displayHdr: matchesDisplay('(dynamic-range: high)'),
    displayP3: matchesDisplay('(color-gamut: p3)'),
    ...(platformHint !== undefined
      ? {
          platformHint,
          recommendedMaxFps: platformHint === 'desktop' ? 120 : 60,
        }
      : {}),
  };
  if (!webCodecsAvailable) return caps;

  [caps.h264_444, caps.h265_8bit, caps.h265_hdr10, caps.av1_8bit, caps.av1_10bit] =
    await Promise.all([
      probeProfile(getWebCodecsCodecString('h264', 'yuv444', 'bit8')),
      probeProfile(getWebCodecsCodecString('h265', 'yuv420', 'bit8')),
      probeProfile(getWebCodecsCodecString('h265', 'yuv420', 'bit10_hdr10')),
      probeProfile(getWebCodecsCodecString('av1', 'yuv420', 'bit8')),
      probeProfile(getWebCodecsCodecString('av1', 'yuv420', 'bit10_hdr10')),
    ]);
  return caps;
}
