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
const MAX_DECODE_QUEUE_SIZE = 3;
const KEYFRAME_REQUEST_COOLDOWN_MS = 1_500;
const FPS_WINDOW_MS = 1_000;
const FPS_IDLE_MS = 1_500;

/** 优先使用广色域画布，旧实现不支持该选项时回退。 */
function getDrawingContext(canvas: HTMLCanvasElement, hdr10: boolean): CanvasRenderingContext2D | null {
  const options: CanvasRenderingContext2DSettings = { desynchronized: true, alpha: false };
  if (hdr10) options.colorSpace = 'display-p3';
  for (const settings of [options, { alpha: false }]) {
    try {
      const context = canvas.getContext('2d', settings);
      if (context) return context;
    } catch {
      // Some WebViews throw instead of returning null for unsupported settings.
    }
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
  private lastKeyframeRequestAtMs = 0;
  private activeConfig: VideoDecoderConfig | null = null;
  private pendingFrame: VideoFrame | null = null;
  private rafId: number | null = null;
  private readonly recoveryAttempts: number[] = [];
  private readonly renderedFrameTimes: number[] = [];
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

    if (!frame.keyframe && this.waitingForKeyframe) {
      this.requestKeyframeThrottled();
      return;
    }

    if (decoder && decoder.decodeQueueSize > MAX_DECODE_QUEUE_SIZE && this.activeConfig) {
      try {
        decoder.reset();
        decoder.configure(this.activeConfig);
      } catch (error) {
        this.handleDecoderError(error instanceof Error ? error.message : String(error));
        return;
      }
      if (!frame.keyframe) {
        this.waitingForKeyframe = true;
        this.requestKeyframeThrottled();
        return;
      }
    }

    if (!frame.keyframe && (!decoder || frameDistance > 1)) {
      this.handleDecoderError('Encoded video frame missing or dropped');
      return;
    }

    if (!decoder) {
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
      this.handleDecoderError(error instanceof Error ? error.message : String(error));
    }
  }

  /** Counts successful canvas draws during the last second. */
  public getRenderedFps(): number {
    const now = performance.now();
    const lastFrameAt = this.renderedFrameTimes.at(-1);
    if (lastFrameAt === undefined || now - lastFrameAt > FPS_IDLE_MS) return 0;
    this.pruneRenderedFrameTimes(now);
    return this.renderedFrameTimes.length;
  }

  /** Clears stream-specific recovery and timing state for the next stream. */
  public reset(): void {
    this.closeDecoder();
    this.lastKeyframeRequestAtMs = 0;
    this.recoveryAttempts.length = 0;
    this.renderedFrameTimes.length = 0;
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
    if (this.rafId !== null && typeof cancelAnimationFrame === 'function') cancelAnimationFrame(this.rafId);
    this.rafId = null;
    this.pendingFrame?.close();
    this.pendingFrame = null;
    this.activeConfig = null;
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

    const hdr10 = frame.colorDepth === 'bit10_hdr10';
    const decoder = new VideoDecoder({
      output: (videoFrame) => {
        if (this.decoder !== decoder) {
          videoFrame.close();
          return;
        }
        this.pendingFrame?.close();
        this.pendingFrame = videoFrame;
        if (this.rafId !== null) return;
        const render = () => {
          if (this.decoder !== decoder) return;
          const latest = this.pendingFrame;
          this.pendingFrame = null;
          this.rafId = null;
          if (!latest) return;
          try {
            this.drawFrame(latest, hdr10);
          } finally {
            latest.close();
          }
        };
        if (typeof requestAnimationFrame === 'function') {
          this.rafId = requestAnimationFrame(render);
        } else {
          render();
        }
      },
      error: (error) => {
        if (this.decoder === decoder) this.handleDecoderError(error.message);
      },
    });
    this.decoder = decoder;
    decoder.configure(config);
    this.activeConfig = config;
    this.signature = signature;
    return decoder;
  }

  /** Retains output timestamps inside the rolling FPS window. */
  private pruneRenderedFrameTimes(now: number): void {
    while (this.renderedFrameTimes.length > 0 && now - this.renderedFrameTimes[0] >= FPS_WINDOW_MS) {
      this.renderedFrameTimes.shift();
    }
  }

  /** 绘制解码帧，并在首次输出或画布尺寸变化时报告尺寸。 */
  private drawFrame(frame: VideoFrame, hdr10: boolean): void {
    const canvas = this.canvas;
    if (!canvas) return;
    const width = frame.displayWidth;
    const height = frame.displayHeight;
    const sizeChanged = canvas.width !== width || canvas.height !== height;
    if (canvas.width !== width) canvas.width = width;
    if (canvas.height !== height) canvas.height = height;

    try {
      const context = getDrawingContext(canvas, hdr10);
      if (!context) return;
      context.drawImage(frame, 0, 0);
    } catch (error) {
      this.callbacks.onError?.(error instanceof Error ? error.message : String(error));
      return;
    }
    const now = performance.now();
    this.renderedFrameTimes.push(now);
    this.pruneRenderedFrameTimes(now);
    const notifyDimensions = !this.hasDrawnToCanvas || sizeChanged;
    this.hasDrawnToCanvas = true;
    if (notifyDimensions) this.callbacks.onDimensions?.(width, height);
    this.callbacks.onDecodedFrame?.();
  }

  /** Limits both encoder rebuild requests and the number of recoveries after distinct decoder failures. */
  private handleDecoderError(reason: string): void {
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
    this.requestKeyframeThrottled();
  }

  /** Requests a keyframe at most once per interval, including while waiting for one. */
  private requestKeyframeThrottled(): void {
    const now = Date.now();
    if (this.lastKeyframeRequestAtMs && now - this.lastKeyframeRequestAtMs < KEYFRAME_REQUEST_COOLDOWN_MS) return;
    this.lastKeyframeRequestAtMs = now;
    this.callbacks.onNeedKeyframe?.();
  }
}
