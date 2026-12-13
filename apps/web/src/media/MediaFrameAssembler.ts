/** 解析媒体通道的 24 字节小端帧头，并重组乱序视频分片。 */
import type { ChromaSubsampling, ColorDepth, VideoCodec } from '../protocol/messages';

export const MEDIA_FRAME_HEADER_LEN = 24;
export const MAX_PENDING_MEDIA_BYTES = 8 * 1024 * 1024;
export const MEDIA_FLAG_KEYFRAME = 0x01;
export const MEDIA_FLAG_YUV444 = 0x02;
export const MEDIA_FLAG_HDR10 = 0x04;

const MEDIA_CODECS: readonly VideoCodec[] = ['h264', 'h265', 'av1'];
const MAX_PENDING_FRAMES = 6;
export const PENDING_FRAME_TIMEOUT_MS = 150;

function nowTimestampMs(): number {
  return typeof performance !== 'undefined' ? performance.now() : Date.now();
}

export interface DecodedMediaChunkHeader {
  codec: VideoCodec;
  keyframe: boolean;
  chroma: ChromaSubsampling;
  colorDepth: ColorDepth;
  frameId: number;
  chunkIndex: number;
  chunkCount: number;
  timestampUs: number;
  width: number;
  height: number;
}

export interface AssembledMediaFrame {
  codec: VideoCodec;
  keyframe: boolean;
  chroma: ChromaSubsampling;
  colorDepth: ColorDepth;
  frameId: number;
  timestampUs: number;
  width: number;
  height: number;
  data: Uint8Array;
}

interface PendingFrame {
  createdAtMs: number;
  header: DecodedMediaChunkHeader;
  chunks: Map<number, Uint8Array>;
  byteLength: number;
}

/** 校验分片头，并返回原始负载的视图。 */
export function parseMediaChunkHeader(input: ArrayBuffer | Uint8Array): {
  header: DecodedMediaChunkHeader;
  payload: Uint8Array;
} | null {
  const bytes = input instanceof Uint8Array ? input : new Uint8Array(input);
  if (bytes.byteLength < MEDIA_FRAME_HEADER_LEN || bytes[0] !== 0x54 || bytes[1] !== 0x4b) {
    return null;
  }
  const codec = MEDIA_CODECS[bytes[2]];
  if (!codec) return null;

  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const chunkIndex = view.getUint16(8, true);
  const chunkCount = view.getUint16(10, true);
  if (chunkCount === 0 || chunkIndex >= chunkCount) return null;

  const flags = bytes[3];
  return {
    header: {
      codec,
      keyframe: (flags & MEDIA_FLAG_KEYFRAME) !== 0,
      chroma: (flags & MEDIA_FLAG_YUV444) !== 0 ? 'yuv444' : 'yuv420',
      colorDepth: (flags & MEDIA_FLAG_HDR10) !== 0 ? 'bit10_hdr10' : 'bit8',
      frameId: view.getUint32(4, true),
      chunkIndex,
      chunkCount,
      timestampUs: Number(view.getBigUint64(12, true)),
      width: view.getUint16(20, true),
      height: view.getUint16(22, true),
    },
    payload: bytes.subarray(MEDIA_FRAME_HEADER_LEN),
  };
}

/** 同一帧的各个分片必须携带一致的编码和尺寸信息。 */
function headersMatch(a: DecodedMediaChunkHeader, b: DecodedMediaChunkHeader): boolean {
  return a.chunkCount === b.chunkCount && a.timestampUs === b.timestampUs &&
    a.codec === b.codec && a.keyframe === b.keyframe && a.chroma === b.chroma &&
    a.colorDepth === b.colorDepth && a.width === b.width && a.height === b.height;
}

/** 缓存有限数量的在途帧，避免丢包造成不完整帧堆积。 */
export class MediaFrameAssembler {
  private readonly pendingFrames = new Map<number, PendingFrame>();
  private totalPendingBytes = 0;
  private latestCompletedFrameId: number | null = null;

  /** 接收单个分片，仅在帧完整时返回编码数据。 */
  public pushChunk(input: ArrayBuffer | Uint8Array, nowMs = nowTimestampMs()): AssembledMediaFrame | null {
    for (const [id, entry] of this.pendingFrames) {
      if (nowMs - entry.createdAtMs > PENDING_FRAME_TIMEOUT_MS) this.removePendingFrame(id);
    }
    const parsed = parseMediaChunkHeader(input);
    if (!parsed) return null;
    const { header, payload } = parsed;
    const { frameId, chunkIndex, chunkCount } = header;
    if (this.isStale(frameId)) return null;
    if (chunkCount === 1) return this.completeFrame(header, payload);
    if (payload.byteLength > MAX_PENDING_MEDIA_BYTES) return null;

    let pending = this.pendingFrames.get(frameId);
    if (pending && (!headersMatch(pending.header, header) || pending.chunks.has(chunkIndex))) return null;

    while (this.totalPendingBytes + payload.byteLength > MAX_PENDING_MEDIA_BYTES) {
      if (this.evictOldestFrame() === frameId) pending = undefined;
    }
    if (!pending) {
      if (this.pendingFrames.size >= MAX_PENDING_FRAMES) this.evictOldestFrame();
      pending = { createdAtMs: nowMs, header, chunks: new Map(), byteLength: 0 };
      this.pendingFrames.set(frameId, pending);
    }

    pending.chunks.set(chunkIndex, payload);
    pending.byteLength += payload.byteLength;
    this.totalPendingBytes += payload.byteLength;
    if (pending.chunks.size !== chunkCount) return null;

    const data = new Uint8Array(pending.byteLength);
    let offset = 0;
    for (let index = 0; index < chunkCount; index += 1) {
      // 分片索引合法、互不重复且数量已齐，按索引依次复制。
      const chunk = pending.chunks.get(index)!;
      data.set(chunk, offset);
      offset += chunk.byteLength;
    }
    return this.completeFrame(header, data);
  }

  /** 清空在途分片与完成帧游标，供会话结束或重建时调用。 */
  public reset(): void {
    this.pendingFrames.clear();
    this.totalPendingBytes = 0;
    this.latestCompletedFrameId = null;
  }

  /** Evicts the earliest frame in sequence, including across uint32 rollover. */
  private evictOldestFrame(): number | undefined {
    let oldest: number | undefined;
    for (const frameId of this.pendingFrames.keys()) {
      if (oldest === undefined || ((frameId - oldest) | 0) < 0) oldest = frameId;
    }
    if (oldest !== undefined) this.removePendingFrame(oldest);
    return oldest;
  }

  /** Releases a pending frame and its share of the byte budget. */
  private removePendingFrame(frameId: number): void {
    const pending = this.pendingFrames.get(frameId);
    if (!pending) return;
    this.totalPendingBytes -= pending.byteLength;
    this.pendingFrames.delete(frameId);
  }

  /** 按有符号差值比较 uint32 帧号，兼容连续帧号回绕。 */
  private isStale(frameId: number): boolean {
    return this.latestCompletedFrameId !== null && ((this.latestCompletedFrameId - frameId) | 0) > 2;
  }

  /** 更新最新完成的帧号并清除已超出乱序窗口的分片。 */
  private completeFrame(header: DecodedMediaChunkHeader, data: Uint8Array): AssembledMediaFrame {
    const { chunkIndex: _chunkIndex, chunkCount: _chunkCount, ...frame } = header;
    this.removePendingFrame(frame.frameId);
    if (this.latestCompletedFrameId === null || ((frame.frameId - this.latestCompletedFrameId) | 0) > 0) {
      this.latestCompletedFrameId = frame.frameId;
      for (const frameId of this.pendingFrames.keys()) {
        if (this.isStale(frameId)) this.removePendingFrame(frameId);
      }
    }
    return { ...frame, data };
  }
}
