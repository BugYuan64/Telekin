/** 探测浏览器视频解码与显示能力，供媒体配置协商使用。 */
import type { ChromaSubsampling, ColorDepth, VideoCodec } from '../protocol/messages';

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
