/** 通过 WebCodecs 解码已组装的视频帧，并输出到调用方提供的画布。 */
import { getWebCodecsCodecString } from './MediaCodecProbe';
import type { AssembledMediaFrame } from './MediaFrameAssembler';

export interface WebCodecsRendererCallbacks {
  onDimensions?: (width: number, height: number) => void;
  onDecodedFrame?: () => void;
  onNeedKeyframe?: () => void;
  onError?: (reason: string) => void;
}

const MAX_RECOVERY_ATTEMPTS = 3;
const RECOVERY_WINDOW_MS = 10_000;
const KEYFRAME_REQUEST_INTERVAL_MS = 1_500;
const FPS_WINDOW_MS = 1_000;
const FPS_IDLE_MS = 1_500;

/** 优先使用广色域画布，旧实现不支持该选项时回退。 */
function getDrawingContext(canvas: HTMLCanvasElement): CanvasRenderingContext2D | null {
  try {
    const context = canvas.getContext('2d', { colorSpace: 'display-p3' });
    if (context) return context;
  } catch {
    // 旧实现可能直接拒绝 colorSpace 参数。
  }
  return canvas.getContext('2d');
}

/** 管理解码器配置、关键帧同步和画布输出。 */
export class WebCodecsRenderer {
  private canvas: HTMLCanvasElement | null = null;
  private decoder: VideoDecoder | null = null;
  private signature: string | null = null;
  private waitingForKeyframe = true;
  private lastSubmittedFrameId: number | null = null;
  private lastKeyframeRequestAt = -Infinity;
  private readonly recoveryAttempts: number[] = [];
  private readonly decodedFrameTimes: number[] = [];
  private hasDrawnToCanvas = false;
  private disposed = false;

  constructor(private readonly callbacks: WebCodecsRendererCallbacks = {}) {}

  /** 挂载或解绑画布，独立于解码器配置。 */
  public attachCanvas(canvas: HTMLCanvasElement | null): void {
    if (this.disposed || this.canvas === canvas) return;
    this.canvas = canvas;
    this.hasDrawnToCanvas = false;
  }

  /** Submits frames in order and resynchronizes at an independent keyframe after a drop. */
  public pushFrame(frame: AssembledMediaFrame): void {
    if (this.disposed || typeof VideoDecoder === 'undefined' || typeof EncodedVideoChunk === 'undefined') {
      return;
    }
    const signature = `${frame.codec}:${frame.chroma}:${frame.colorDepth}:${frame.width}x${frame.height}`;
    let decoder = this.signature === signature && this.decoder?.state === 'configured' ? this.decoder : null;
    const frameDistance = this.lastSubmittedFrameId === null ? 1 : (frame.frameId - this.lastSubmittedFrameId) | 0;
    if (decoder && frameDistance <= 0) return;

    if (!frame.keyframe) {
      if (this.waitingForKeyframe) {
        this.requestKeyframe(performance.now());
        return;
      }
      if (!decoder || frameDistance > 1 || decoder.decodeQueueSize > 3) {
        this.recover('Encoded video frame missing or dropped');
        return;
      }
    }

    if (!decoder || (frame.keyframe && decoder.decodeQueueSize > 3)) {
      try {
        decoder = this.configureDecoder(frame, signature);
      } catch (error) {
        this.closeDecoder();
        this.callbacks.onError?.(error instanceof Error ? error.message : String(error));
        return;
      }
    }

    try {
      decoder.decode(new EncodedVideoChunk({
        type: frame.keyframe ? 'key' : 'delta',
        timestamp: frame.timestampUs,
        data: frame.data,
      }));
      this.lastSubmittedFrameId = frame.frameId;
      this.waitingForKeyframe = false;
    } catch (error) {
      this.recover(error instanceof Error ? error.message : String(error));
    }
  }

  /** Counts delivered decoder outputs during the last second. */
  public getRenderedFps(): number {
    const now = performance.now();
    const lastFrameAt = this.decodedFrameTimes.at(-1);
    if (lastFrameAt === undefined || now - lastFrameAt > FPS_IDLE_MS) return 0;
    this.pruneDecodedFrameTimes(now);
    return this.decodedFrameTimes.length;
  }

  /** Clears stream-specific recovery and timing state for the next stream. */
  public reset(): void {
    this.closeDecoder();
    this.recoveryAttempts.length = 0;
    this.decodedFrameTimes.length = 0;
    this.hasDrawnToCanvas = false;
  }

  /** 释放解码器和画布引用，后续输入直接忽略。 */
  public dispose(): void {
    this.disposed = true;
    this.canvas = null;
    this.reset();
  }

  /** Discards queued frames so a replacement decoder starts at a clean keyframe. */
  private closeDecoder(): void {
    const decoder = this.decoder;
    this.decoder = null;
    this.signature = null;
    this.lastSubmittedFrameId = null;
    this.waitingForKeyframe = true;
    if (decoder && decoder.state !== 'closed') decoder.close();
  }

  /** Annex-B 解码使用帧内参数集，且不传容器格式的 description。 */
  private configureDecoder(frame: AssembledMediaFrame, signature: string): VideoDecoder {
    this.closeDecoder();
    const config: VideoDecoderConfig = {
      codec: getWebCodecsCodecString(frame.codec, frame.chroma, frame.colorDepth),
      codedWidth: frame.width,
      codedHeight: frame.height,
      optimizeForLatency: true,
    };

    const decoder = new VideoDecoder({
      output: (videoFrame) => {
        try {
          if (this.decoder !== decoder) return;
          const now = performance.now();
          this.decodedFrameTimes.push(now);
          this.pruneDecodedFrameTimes(now);
          this.drawFrame(videoFrame);
        } finally {
          videoFrame.close();
        }
      },
      error: (error) => {
        if (this.decoder === decoder) this.recover(error.message);
      },
    });
    this.decoder = decoder;
    decoder.configure(config);
    this.signature = signature;
    return decoder;
  }

  /** Retains output timestamps inside the rolling FPS window. */
  private pruneDecodedFrameTimes(now: number): void {
    while (this.decodedFrameTimes.length > 0 && now - this.decodedFrameTimes[0] >= FPS_WINDOW_MS) {
      this.decodedFrameTimes.shift();
    }
  }

  /** 绘制解码帧，并在首次输出或画布尺寸变化时报告尺寸。 */
  private drawFrame(frame: VideoFrame): void {
    const canvas = this.canvas;
    if (!canvas) return;
    const width = frame.displayWidth;
    const height = frame.displayHeight;
    const sizeChanged = canvas.width !== width || canvas.height !== height;
    if (canvas.width !== width) canvas.width = width;
    if (canvas.height !== height) canvas.height = height;

    try {
      const context = getDrawingContext(canvas);
      if (!context) return;
      context.drawImage(frame, 0, 0);
    } catch (error) {
      this.callbacks.onError?.(error instanceof Error ? error.message : String(error));
      return;
    }
    const notifyDimensions = !this.hasDrawnToCanvas || sizeChanged;
    this.hasDrawnToCanvas = true;
    if (notifyDimensions) this.callbacks.onDimensions?.(width, height);
    this.callbacks.onDecodedFrame?.();
  }

  /** Limits both encoder rebuild requests and the number of recoveries after distinct decoder failures. */
  private recover(reason: string): void {
    this.closeDecoder();
    const now = performance.now();
    while (this.recoveryAttempts.length > 0 && now - this.recoveryAttempts[0] >= RECOVERY_WINDOW_MS) {
      this.recoveryAttempts.shift();
    }
    this.recoveryAttempts.push(now);
    if (this.recoveryAttempts.length >= MAX_RECOVERY_ATTEMPTS) {
      this.callbacks.onError?.(reason);
      return;
    }
    this.requestKeyframe(now);
  }

  /** Requests a keyframe at most once per interval, including while waiting for one. */
  private requestKeyframe(now: number): void {
    if (now - this.lastKeyframeRequestAt < KEYFRAME_REQUEST_INTERVAL_MS) return;
    this.lastKeyframeRequestAt = now;
    this.callbacks.onNeedKeyframe?.();
  }
}
