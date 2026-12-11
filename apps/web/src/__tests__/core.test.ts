/** 覆盖网页端主题、协议配置与远程视口的核心逻辑。 */

import { describe, expect, it, vi } from 'vitest';

import {
  QUALITY_PRESETS,
  clampPanOffset,
  computeAdaptiveTarget,
  computeMatchedDisplayMode,
  computeScaledVideoRect,
  computeTransformedPointToNormalized,
  createAdaptiveQualityState,
  cursorShapeToCss,
  evaluateAdaptiveQuality,
  normalizeWheelDelta,
} from '../components/remote/RemoteInputMath';
import { computeContainedVideoRect } from '../components/remote/RemoteViewport';
import { COPY } from '../copy/zhCN';
import {
  getWebCodecsCodecString,
  isProfileSupportedByClient,
  probeClientMediaCapabilities,
  type ClientMediaCapabilities,
} from '../media/MediaCodecProbe';
import {
  MAX_PENDING_MEDIA_BYTES,
  MEDIA_FRAME_HEADER_LEN,
  MEDIA_FLAG_KEYFRAME,
  MEDIA_FLAG_YUV444,
  MEDIA_FLAG_HDR10,
  MediaFrameAssembler,
  parseMediaChunkHeader,
} from '../media/MediaFrameAssembler';
import {
  CONTROL_CHANNEL_LABEL,
  ERROR_CODES,
  clampNormalized,
  createDefaultLocalHostSettings,
  createDefaultRemoteInputPreferences,
  loadLocalHostSettings,
  loadRemoteInputPreferences,
  resolveApiBaseUrl,
  resolveSignalingWsUrl,
  saveLocalHostSettings,
  saveRemoteInputPreferences,
  type ControlOwnershipState,
  type CursorShapeKind,
  type HostFeatureState,
  type RemoteInputPreferences,
} from '../protocol/messages';
import { RemoteSessionController } from '../rtc/remoteSession';
import {
  DEFAULT_THEMES,
  DERIVED_THEME_VARS,
  computeContrastColor,
  computeDerivedThemeVars,
  THEME_STORAGE_KEY,
  loadThemeState,
  sanitizeThemeTokens,
} from '../theme/themeStore';

describe('themeStore', () => {
  it.each([
    ['#38bdf8', '#09101d'],
    ['#facc15', '#09101d'],
    ['#1d4ed8', '#ffffff'],
    ['#1e1b4b', '#ffffff'],
    ['invalid', '#09101d'],
  ])('chooses a contrast color for %s', (accent, expected) => {
    expect(computeContrastColor(accent)).toBe(expected);
  });

  // WCAG 2.1 reference contrasts for the midtone are 6.116:1 with dark ink and 3.112:1 with white.
  it.each([
    ['#929292', '#09101d'],
    ['#1e3a8a', '#ffffff'],
    ['#38bdf8', '#09101d'],
  ])('chooses the foreground with higher WCAG contrast on %s', (accent, expected) => {
    expect(computeContrastColor(accent)).toBe(expected);
  });

  it.each(['light', 'dark'] as const)('derives all four CSS variables for %s mode', (mode) => {
    const vars = computeDerivedThemeVars(mode, DEFAULT_THEMES[mode]);
    expect(Object.keys(vars).sort()).toEqual(Object.values(DERIVED_THEME_VARS).sort());
    for (const value of Object.values(vars)) {
      expect(value.trim()).not.toBe('');
    }
  });

  it('falls back safely on invalid storage or corrupted hex values', () => {
    const brokenStorage = {
      getItem: () => '{not valid json',
    };
    const state = loadThemeState(brokenStorage);
    expect(state.mode).toBe('dark');
    expect(state.themes.dark).toEqual(DEFAULT_THEMES.dark);
    expect(state.themes.light).toEqual(DEFAULT_THEMES.light);

    const sanitized = sanitizeThemeTokens('light', {
      accentPrimary: '#ff00aa',
      bgCanvas: 'javascript:alert(1)',
    });
    expect(sanitized.accentPrimary).toBe('#ff00aa');
    expect(sanitized.bgCanvas).toBe(DEFAULT_THEMES.light.bgCanvas);
  });

  it('preserves independent light and dark overrides on load', () => {
    const store = new Map<string, string>();
    store.set(
      THEME_STORAGE_KEY,
      JSON.stringify({
        mode: 'light',
        themes: {
          light: { ...DEFAULT_THEMES.light, accentPrimary: '#112233' },
          dark: { ...DEFAULT_THEMES.dark, accentPrimary: '#445566' },
        },
      }),
    );
    const loaded = loadThemeState({ getItem: (k) => store.get(k) ?? null });
    expect(loaded.mode).toBe('light');
    expect(loaded.themes.light.accentPrimary).toBe('#112233');
    expect(loaded.themes.dark.accentPrimary).toBe('#445566');
  });
});

describe('protocol configuration', () => {
  it.each(ERROR_CODES)('provides non-empty localized copy for %s', (code) => {
    expect(COPY.errors[code]?.trim()).toMatch(/\S/);
  });

  it('trims and respects explicitly configured signaling URLs', () => {
    expect(resolveSignalingWsUrl('  wss://remote.example.com/custom/ws  ')).toBe(
      'wss://remote.example.com/custom/ws',
    );
  });

  it('uses the same-origin signaling endpoint when the configured URL is blank', () => {
    const expected = typeof window === 'undefined'
      ? 'ws://127.0.0.1:9000/ws'
      : `${window.location.protocol === 'https:' ? 'wss:' : 'ws:'}//${window.location.host}/ws`;
    expect(resolveSignalingWsUrl('')).toBe(expected);
    expect(resolveSignalingWsUrl('  \t')).toBe(expected);
  });

  it('derives REST API base URL cleanly from signaling WebSocket URL', () => {
    expect(resolveApiBaseUrl('wss://remote.example.com/ws')).toBe('https://remote.example.com');
    expect(resolveApiBaseUrl('ws://127.0.0.1:9000/ws')).toBe('http://127.0.0.1:9000');
  });
});

describe('native signaling configuration', () => {
  it('requires a configured server on Tauri and resolves explicit addresses', () => {
    vi.stubGlobal('window', { __TAURI_INTERNALS__: {}, location: new URL('http://tauri.localhost') });
    try {
      expect(resolveSignalingWsUrl('  ')).toBe('');
      expect(resolveApiBaseUrl('  ')).toBe('');
      expect(resolveSignalingWsUrl('  wss://example.com:8443/custom/ws  ')).toBe('wss://example.com:8443/custom/ws');
      expect(resolveApiBaseUrl('  wss://example.com:8443/custom/ws  ')).toBe('https://example.com:8443');
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

describe('local host settings', () => {
  it('round-trips the host preferences under the versioned storage key', () => {
    const values = new Map<string, string>();
    const storage = {
      getItem: (key: string) => values.get(key) ?? null,
      setItem: (key: string, value: string) => { values.set(key, value); },
    };
    const settings = {
      hostId: 'studio-pc',
      displayName: 'Studio PC',
      fps: 60,
      bitrateKbps: 8000,
      maxWidth: 0,
      monitorIndex: 1,
      encoder: 'qsv',
      audioEnabled: false,
      clipboardEnabled: false,
      ffmpegPath: 'ffmpeg.exe',
      minimizeToTray: false,
    } as const;
    saveLocalHostSettings(settings, storage);
    expect(values.has('telekin.localHost.v1')).toBe(true);
    expect(loadLocalHostSettings(storage)).toEqual(settings);
  });

  it('falls back for corrupt or unavailable storage and invalid individual fields', () => {
    const defaults = createDefaultLocalHostSettings();
    expect(loadLocalHostSettings({ getItem: () => '{invalid' })).toEqual(defaults);
    expect(loadLocalHostSettings({ getItem: () => { throw new Error('storage disabled'); } })).toEqual(defaults);
    expect(loadLocalHostSettings({
      getItem: () => JSON.stringify({ hostId: 'studio-pc', encoder: 'unsupported', fps: -1, minimizeToTray: 'false' }),
    })).toEqual({ ...defaults, hostId: 'studio-pc' });
  });

  it('provides localized copy for the host panel controls, states, and alerts', () => {
    const keys: Array<keyof typeof COPY.localHost> = [
      'sectionTitle', 'sectionDesc', 'statusStopped', 'statusConnecting', 'statusOnline',
      'statusControlling', 'statusError', 'startAction', 'startingAction', 'stopAction', 'stoppingAction',
      'reprobeAction', 'advancedToggle', 'advancedClose', 'displayNameLabel', 'hostIdLabel',
      'encoderLabel', 'encoderAuto', 'encoderAmf', 'encoderNvenc', 'encoderQsv', 'encoderMf',
      'encoderX264', 'fpsLabel', 'bitrateLabel', 'maxWidthLabel', 'ffmpegPathLabel',
      'ffmpegPathPlaceholder', 'audioToggle', 'clipboardToggle', 'trayToggle', 'ffmpegReadyPrefix',
      'ffmpegMissingTitle', 'ffmpegMissingHint', 'controlledByPrefix', 'monitorsCountSuffix',
      'startFailedFallback', 'stopFailedFallback', 'serverUrlMissing',
    ];
    for (const key of keys) expect(COPY.localHost[key]).toMatch(/\S/);
  });
});

describe('viewport coordinate mapping', () => {
  it('computes letterbox rect accurately for wider and taller containers', () => {
    // 16:9 视频放在更宽容器内 -> 左右黑边
    const pillar = computeContainedVideoRect(1000, 450, 1920, 1080);
    expect(Math.round(pillar.width)).toBe(800);
    expect(Math.round(pillar.height)).toBe(450);
    expect(Math.round(pillar.left)).toBe(100);
    expect(pillar.top).toBe(0);

    // 16:9 视频放在竖屏手机容器内 -> 上下黑边
    const letter = computeContainedVideoRect(400, 800, 1920, 1080);
    expect(Math.round(letter.width)).toBe(400);
    expect(Math.round(letter.height)).toBe(225);
    expect(letter.left).toBe(0);
    expect(Math.round(letter.top)).toBe(288);
  });

  it('clamps out-of-bounds and NaN normalized values safely', () => {
    expect(clampNormalized(-0.2)).toBe(0);
    expect(clampNormalized(1.8)).toBe(1);
    expect(clampNormalized(Number.NaN)).toBe(0);
    expect(clampNormalized(0.35)).toBe(0.35);
  });
});

describe('remote input math', () => {
  it.each([
    ['desktop', [1440, 900, 1], { width: 1440, height: 900, refreshHz: 60 }],
    ['HiDPI desktop at 120 Hz', [1440, 900, 2, 120], { width: 2880, height: 1800, refreshHz: 120 }],
    ['mobile landscape', [844, 390, 2], { width: 1688, height: 780, refreshHz: 60 }],
    ['mobile landscape below the minimum height', [844, 390, 1], { width: 844, height: 480, refreshHz: 60 }],
    ['odd pixel dimensions', [1365, 767, 1], { width: 1364, height: 766, refreshHz: 60 }],
  ] as const)('matches the client display mode for %s', (_label, args, expected) => {
    const [width, height, dpr, preferredHz] = args;
    expect(computeMatchedDisplayMode(width, height, dpr, preferredHz)).toStrictEqual(expected);
  });
  it.each([
    ['fit', { left: 0, top: 100, width: 400, height: 200 }],
    ['fill', { left: -200, top: 0, width: 800, height: 400 }],
    ['native', { left: -400, top: -100, width: 1200, height: 600 }],
  ] as const)('centers the video rectangle in %s mode', (mode, expected) => {
    expect(computeScaledVideoRect(400, 400, 1200, 600, mode)).toEqual(expected);
  });

  it('centers smaller native video at its original dimensions', () => {
    expect(computeScaledVideoRect(400, 400, 200, 100, 'native')).toEqual({
      left: 100, top: 150, width: 200, height: 100,
    });
  });

  it('clears pan at unit zoom', () => {
    expect(clampPanOffset(125, -90, 400, 300, 1)).toEqual({ x: 0, y: 0 });
  });

  it('preserves valid pan and bounds both axes at double zoom', () => {
    expect(clampPanOffset(100, -75, 400, 300, 2)).toEqual({ x: 100, y: -75 });
    expect(clampPanOffset(-300, 180, 400, 300, 2)).toEqual({ x: -200, y: 150 });
    expect(clampPanOffset(300, -180, 400, 300, 2)).toEqual({ x: 200, y: -150 });
  });

  it('falls back safely for NaN pan and zoom', () => {
    expect(clampPanOffset(NaN, -75, 400, 300, 2)).toEqual({ x: 0, y: -75 });
    expect(clampPanOffset(100, NaN, 400, 300, 2)).toEqual({ x: 100, y: 0 });
    expect(clampPanOffset(100, -75, 400, 300, NaN)).toEqual({ x: 0, y: 0 });
  });

  it.each([
    ['center', 340, 375, { x: 0.5, y: 0.5 }],
    ['top-left edge', -60, 175, { x: 0, y: 0 }],
    ['bottom-right edge', 740, 575, { x: 1, y: 1 }],
    ['interior point', 140, 475, { x: 0.25, y: 0.75 }],
  ] as const)('maps the %s after zoom and pan in a letterboxed viewport', (_, x, y, expected) => {
    const stage = { left: 100, top: 200, width: 400, height: 400 };
    expect(computeTransformedPointToNormalized(x, y, stage, 800, 400, 'fit', 2, 40, -25))
      .toEqual(expected);
  });

  it.each([
    ['pixel', 0, { deltaX: 3, deltaY: -6 }],
    ['line', 1, { deltaX: 100, deltaY: -200 }],
    ['page', 2, { deltaX: 900, deltaY: -1800 }],
  ] as const)('normalizes %s wheel deltas on both axes', (_, mode, expected) => {
    expect(normalizeWheelDelta(2.5, -5, mode)).toEqual(expected);
  });

  it('handles NaN wheel input without losing the other axis', () => {
    expect(normalizeWheelDelta(NaN, -5, 1)).toEqual({ deltaX: 0, deltaY: -200 });
    expect(normalizeWheelDelta(2.5, NaN, 2)).toEqual({ deltaX: 900, deltaY: 0 });
    expect(normalizeWheelDelta(2.5, -5, NaN)).toEqual({ deltaX: 3, deltaY: -6 });
  });

  it('lists quality presets in increasing quality order within protocol limits', () => {
    expect(QUALITY_PRESETS.map(({ id }) => id)).toEqual(['smooth', 'balanced', 'ultra', 'nativeHighFps']);
    for (const { fps, bitrateKbps } of QUALITY_PRESETS) {
      expect(Number.isInteger(fps)).toBe(true);
      expect(fps).toBeGreaterThanOrEqual(5);
      expect(fps).toBeLessThanOrEqual(120);
      expect(Number.isInteger(bitrateKbps)).toBe(true);
      expect(bitrateKbps).toBeGreaterThanOrEqual(300);
      expect(bitrateKbps).toBeLessThanOrEqual(50_000);
    }
  });
});

describe('remote cursor shape mapping', () => {
  // The exhaustive table also requires a mapping for any new protocol cursor kind.
  const expectedCursors = {
    default: 'default',
    text: 'text',
    pointer: 'pointer',
    move: 'move',
    wait: 'wait',
    progress: 'progress',
    crosshair: 'crosshair',
    ew_resize: 'ew-resize',
    ns_resize: 'ns-resize',
    nwse_resize: 'nwse-resize',
    nesw_resize: 'nesw-resize',
    not_allowed: 'not-allowed',
    hidden: 'none',
  } satisfies Record<CursorShapeKind, string>;

  it.each(Object.keys(expectedCursors) as CursorShapeKind[])('maps %s to its CSS cursor', (shape) => {
    expect(cursorShapeToCss(shape)).toBe(expectedCursors[shape]);
  });
});

describe('weak-network adaptive quality', () => {
  const userTarget = { fps: 60, bitrateKbps: 15_000, maxWidth: 2560 };
  const lossyTick = { packetsLostDelta: 20, rttMs: 40, videoFps: 60 };
  const slowTick = { packetsLostDelta: 0, rttMs: 220, videoFps: 18 };
  const cleanTick = { packetsLostDelta: 0, rttMs: 40, videoFps: 60 };

  it('waits for two consecutive bad ticks before reducing the stream target', () => {
    const first = evaluateAdaptiveQuality(createAdaptiveQualityState(), lossyTick, userTarget);
    expect(first).toMatchObject({ changed: false, nextState: { level: 0 }, isDegraded: false });
    expect(first.target).toEqual(userTarget);

    const second = evaluateAdaptiveQuality(first.nextState, lossyTick, userTarget);
    expect(second).toMatchObject({ changed: true, direction: 'down', nextState: { level: 1 }, isDegraded: true });
    expect(second.target.fps).toBeLessThan(userTarget.fps);
    expect(second.target.bitrateKbps).toBeLessThan(userTarget.bitrateKbps);
    expect(second.target.maxWidth).toBeLessThanOrEqual(1920);
  });

  it('caps degradation at level two after sustained high latency and low video FPS', () => {
    let decision = evaluateAdaptiveQuality(createAdaptiveQualityState(), lossyTick, userTarget);
    decision = evaluateAdaptiveQuality(decision.nextState, lossyTick, userTarget);
    decision = evaluateAdaptiveQuality(decision.nextState, slowTick, userTarget);
    expect(decision).toMatchObject({ changed: false, nextState: { level: 1 } });

    decision = evaluateAdaptiveQuality(decision.nextState, slowTick, userTarget);
    expect(decision).toMatchObject({ changed: true, direction: 'down', nextState: { level: 2 }, isDegraded: true });
    expect(decision.target.maxWidth).toBeLessThanOrEqual(1280);
    expect(decision.target.fps).toBeLessThanOrEqual(24);
    const cappedTarget = decision.target;

    for (const sample of [slowTick, lossyTick, slowTick]) {
      decision = evaluateAdaptiveQuality(decision.nextState, sample, userTarget);
      expect(decision).toMatchObject({ changed: false, nextState: { level: 2 }, isDegraded: true });
      expect(decision.target).toEqual(cappedTarget);
    }
  });

  it('recovers one level for each run of twelve clean ticks', () => {
    let state = { ...createAdaptiveQualityState(), level: 2 };
    for (const level of [2, 1]) {
      for (let tick = 1; tick <= 11; tick += 1) {
        const decision = evaluateAdaptiveQuality(state, cleanTick, userTarget);
        expect(decision).toMatchObject({ changed: false, nextState: { level }, isDegraded: true });
        state = decision.nextState;
      }

      const recoveredLevel = level - 1;
      const decision = evaluateAdaptiveQuality(state, cleanTick, userTarget);
      expect(decision).toMatchObject({
        changed: true,
        direction: 'up',
        nextState: { level: recoveredLevel },
        isDegraded: recoveredLevel > 0,
      });
      expect(decision.target).toEqual(computeAdaptiveTarget(userTarget, recoveredLevel));
      if (recoveredLevel === 0) expect(decision.target).toEqual(userTarget);
      state = decision.nextState;
    }
  });

  it('stays degraded for fifteen ticks while video is stalled on a healthy connection', () => {
    const stalledTick = { videoFps: 0, packetsLostDelta: 0, rttMs: 30 };
    let state = { ...createAdaptiveQualityState(), level: 1 };

    for (let tick = 1; tick <= 15; tick += 1) {
      const decision = evaluateAdaptiveQuality(state, stalledTick, userTarget);
      expect(decision, `stalled tick ${tick}`).toMatchObject({
        changed: false,
        nextState: { level: 1 },
      });
      state = decision.nextState;
    }
  });

  it('applies width caps to an unrestricted target and respects a narrower user limit', () => {
    const nativeTarget = { ...userTarget, maxWidth: 0 };
    expect(computeAdaptiveTarget(nativeTarget, 0)).toEqual(nativeTarget);
    expect(computeAdaptiveTarget(nativeTarget, 1).maxWidth).toBe(1920);
    expect(computeAdaptiveTarget(nativeTarget, 2).maxWidth).toBe(1280);
    expect(computeAdaptiveTarget({ ...userTarget, maxWidth: 960 }, 2).maxWidth).toBe(960);
  });
});

describe('remote input preferences persistence', () => {
  it('round-trips valid preferences through the versioned storage key', () => {
    const values = new Map<string, string>();
    const storage: Pick<Storage, 'getItem' | 'setItem'> = {
      getItem: (key) => values.get(key) ?? null,
      setItem: (key, value) => { values.set(key, value); },
    };
    const preferences: RemoteInputPreferences = {
      pointerSensitivity: 1.75,
      wheelSpeed: 0.65,
      naturalScroll: true,
      hideLocalCursor: true,
      adaptiveQuality: false,
      fullscreenEdgeReveal: false,
    };

    saveRemoteInputPreferences(preferences, storage);
    expect(values.has('telekin.remoteInput.v1')).toBe(true);
    expect(loadRemoteInputPreferences(storage)).toEqual(preferences);
  });

  it.each([
    { pointerSensitivity: 0.1, wheelSpeed: -2, expected: 0.4 },
    { pointerSensitivity: 9, wheelSpeed: 5, expected: 3.0 },
  ])('clamps stored multipliers to $expected', ({ pointerSensitivity, wheelSpeed, expected }) => {
    const storage = { getItem: () => JSON.stringify({ pointerSensitivity, wheelSpeed }) };
    expect(loadRemoteInputPreferences(storage)).toEqual({
      ...createDefaultRemoteInputPreferences(),
      pointerSensitivity: expected,
      wheelSpeed: expected,
    });
  });

  it.each(['{invalid', 'null', 'false', '42', '"preferences"', '[]'])(
    'loads defaults for stored payload %s',
    (raw) => {
      expect(loadRemoteInputPreferences({ getItem: () => raw })).toEqual(createDefaultRemoteInputPreferences());
    },
  );
});

/** 按 Rust media_frame.rs 的 24 字节小端格式生成测试分片。 */
function buildMediaChunk(
  payload: Uint8Array,
  {
    codecId = 0,
    flags = 0,
    frameId = 0x0102_0304,
    chunkIndex = 0,
    chunkCount = 1,
    timestampUs = 0x1_1234_5678,
    width = 1920,
    height = 1080,
  } = {},
): ArrayBuffer {
  const packet = new ArrayBuffer(MEDIA_FRAME_HEADER_LEN + payload.byteLength);
  const header = new DataView(packet);
  header.setUint8(0, 0x54); // T
  header.setUint8(1, 0x4b); // K
  header.setUint8(2, codecId);
  header.setUint8(3, flags);
  header.setUint32(4, frameId, true);
  header.setUint16(8, chunkIndex, true);
  header.setUint16(10, chunkCount, true);
  header.setBigUint64(12, BigInt(timestampUs), true);
  header.setUint16(20, width, true);
  header.setUint16(22, height, true);
  new Uint8Array(packet).set(payload, MEDIA_FRAME_HEADER_LEN);
  return packet;
}

describe('stage 3 binary media frame assembler', () => {
  it('parses and immediately assembles a single-chunk H.264 4:4:4 keyframe', () => {
    expect(MEDIA_FRAME_HEADER_LEN).toBe(24);
    expect([MEDIA_FLAG_KEYFRAME, MEDIA_FLAG_YUV444, MEDIA_FLAG_HDR10]).toEqual([0x01, 0x02, 0x04]);

    const payload = Uint8Array.of(0, 0, 1, 0x65, 0x9a);
    const packet = buildMediaChunk(payload, { flags: MEDIA_FLAG_KEYFRAME | MEDIA_FLAG_YUV444 });
    const padded = new Uint8Array(packet.byteLength + 4);
    padded.set(new Uint8Array(packet), 2);

    const metadata = {
      codec: 'h264',
      chroma: 'yuv444',
      colorDepth: 'bit8',
      keyframe: true,
      frameId: 0x0102_0304,
      timestampUs: 0x1_1234_5678,
      width: 1920,
      height: 1080,
    };
    expect(parseMediaChunkHeader(padded.subarray(2, 2 + packet.byteLength))).toEqual({
      header: { ...metadata, chunkIndex: 0, chunkCount: 1 },
      payload,
    });
    expect(new MediaFrameAssembler().pushChunk(packet)).toMatchObject({ ...metadata, data: payload });
  });

  it('reassembles a 3840×2160 H.265 HDR10 frame received in chunk order 2, 0, 1', () => {
    const assembler = new MediaFrameAssembler();
    const payload = Uint8Array.from({ length: 31_500 }, (_, index) => index % 251);
    const chunks = [0, 1, 2].map((chunkIndex) => buildMediaChunk(
      payload.subarray(chunkIndex * 14_000, (chunkIndex + 1) * 14_000),
      { codecId: 1, flags: MEDIA_FLAG_HDR10, chunkIndex, chunkCount: 3, width: 3840, height: 2160 },
    ));

    expect(assembler.pushChunk(chunks[2])).toBeNull();
    expect(assembler.pushChunk(chunks[0])).toBeNull();
    const frame = assembler.pushChunk(chunks[1]);
    expect(frame).toMatchObject({
      codec: 'h265',
      chroma: 'yuv420',
      colorDepth: 'bit10_hdr10',
      keyframe: false,
      frameId: 0x0102_0304,
      timestampUs: 0x1_1234_5678,
      width: 3840,
      height: 2160,
    });
    expect(frame?.data).toEqual(payload);
  });

  it.each([
    ['invalid magic', 0, 0x58],
    ['unknown codec ID', 2, 3],
    ['chunk index equal to chunk count', 8, 1],
    ['zero chunk count', 10, 0],
  ] as const)('rejects a packet with %s', (_reason, byteOffset, value) => {
    const packet = new Uint8Array(buildMediaChunk(Uint8Array.of(0xff)));
    packet[byteOffset] = value;

    expect(parseMediaChunkHeader(packet)).toBeNull();
    expect(new MediaFrameAssembler().pushChunk(packet)).toBeNull();
  });

  it('rejects a packet shorter than the 24-byte header', () => {
    const packet = buildMediaChunk(Uint8Array.of(0xff)).slice(0, 23);

    expect(parseMediaChunkHeader(packet)).toBeNull();
    expect(new MediaFrameAssembler().pushChunk(packet)).toBeNull();
  });

  it('rejects stale single-chunk frames and accepts frames at the reordering boundary', () => {
    const assembler = new MediaFrameAssembler();
    const payload = Uint8Array.of(0xff);

    expect(assembler.pushChunk(buildMediaChunk(payload, { frameId: 10 })))
      .toMatchObject({ frameId: 10, data: payload });
    expect(assembler.pushChunk(buildMediaChunk(payload, { frameId: 7 }))).toBeNull();
    expect(assembler.pushChunk(buildMediaChunk(payload, { frameId: 8 })))
      .toMatchObject({ frameId: 8, data: payload });
  });

  it('evicts the oldest incomplete frame when pending payloads exceed the byte cap', () => {
    const assembler = new MediaFrameAssembler();
    const oldest = { frameId: 20, chunkCount: 2 };
    const newest = { frameId: 21, chunkCount: 2 };
    // Two incomplete frames exceed the byte cap while staying under the frame-count cap.
    const largePayload = new Uint8Array(Math.floor(MAX_PENDING_MEDIA_BYTES / 2) + 1);
    const tail = Uint8Array.of(0xa1);

    expect(assembler.pushChunk(buildMediaChunk(largePayload, oldest))).toBeNull();
    expect(assembler.pushChunk(buildMediaChunk(largePayload, newest))).toBeNull();

    const retained = assembler.pushChunk(buildMediaChunk(tail, { ...newest, chunkIndex: 1 }));
    expect(retained?.frameId).toBe(newest.frameId);
    expect(retained?.data.byteLength).toBe(largePayload.byteLength + tail.byteLength);
    expect(retained?.data.at(-1)).toBe(tail[0]);
    // The older frame is still within the reordering window, so this probes byte-cap eviction.
    expect(assembler.pushChunk(buildMediaChunk(tail, { ...oldest, chunkIndex: 1 }))).toBeNull();

    // Completing and evicting frames must free enough budget for another large frame.
    const next = { frameId: 22, chunkCount: 2 };
    expect(assembler.pushChunk(buildMediaChunk(largePayload, next))).toBeNull();
    const recovered = assembler.pushChunk(buildMediaChunk(tail, { ...next, chunkIndex: 1 }));
    expect(recovered?.frameId).toBe(next.frameId);
    expect(recovered?.data.byteLength).toBe(largePayload.byteLength + tail.byteLength);
    expect(recovered?.data.at(-1)).toBe(tail[0]);
  });

  it('evicts stale incomplete frames and preserves nearby frames as newer frames complete', () => {
    const assembler = new MediaFrameAssembler();
    const stale = { frameId: 10, chunkCount: 2 };
    const nearby = { frameId: 11, chunkCount: 2 };

    expect(assembler.pushChunk(buildMediaChunk(Uint8Array.of(0xc0), nearby))).toBeNull();
    expect(assembler.pushChunk(buildMediaChunk(Uint8Array.of(0xa0), stale))).toBeNull();
    expect(assembler.pushChunk(buildMediaChunk(Uint8Array.of(0xd0), { frameId: 13 })))
      .toMatchObject({ frameId: 13, data: Uint8Array.of(0xd0) });
    expect(assembler.pushChunk(buildMediaChunk(Uint8Array.of(0xa1), { ...stale, chunkIndex: 1 })))
      .toBeNull();

    // Frame 11 still fits within the four pending slots after frame 10 is evicted.
    for (const frameId of [14, 15, 16]) {
      expect(assembler.pushChunk(buildMediaChunk(Uint8Array.of(frameId), { frameId, chunkCount: 2 })))
        .toBeNull();
    }
    expect(assembler.pushChunk(buildMediaChunk(Uint8Array.of(0xc1), { ...nearby, chunkIndex: 1 })))
      .toMatchObject({ frameId: 11, data: Uint8Array.of(0xc0, 0xc1) });
  });
});

describe('stage 3 client codec capability probing', () => {
  const baselineCapabilities: ClientMediaCapabilities = {
    webCodecsAvailable: false,
    h264_420: true,
    h264_444: false,
    h265_8bit: false,
    h265_hdr10: false,
    av1_8bit: false,
    av1_10bit: false,
    displayHdr: false,
    displayP3: false,
  };
  const advancedProfiles = [
    ['h264', 'yuv444', 'bit8', 'h264_444'],
    ['h265', 'yuv420', 'bit8', 'h265_8bit'],
    ['h265', 'yuv420', 'bit10_hdr10', 'h265_hdr10'],
    ['av1', 'yuv420', 'bit8', 'av1_8bit'],
    ['av1', 'yuv420', 'bit10_hdr10', 'av1_10bit'],
  ] as const satisfies ReadonlyArray<[
    ...Parameters<typeof getWebCodecsCodecString>,
    keyof ClientMediaCapabilities,
  ]>;

  it.each([
    ['h264', 'yuv444', 'bit8', 'avc1.f40033'],
    ['h264', 'yuv420', 'bit8', 'avc1.42e01f'],
    ['h265', 'yuv420', 'bit10_hdr10', 'hvc1.2.4.L150.B0'],
    ['h265', 'yuv420', 'bit8', 'hvc1.1.6.L120.B0'],
    ['av1', 'yuv420', 'bit10_hdr10', 'av01.0.12M.10'],
    ['av1', 'yuv420', 'bit8', 'av01.0.08M.08'],
  ] as const)('uses the expected WebCodecs string for %s %s %s', (codec, chroma, depth, expected) => {
    expect(getWebCodecsCodecString(codec, chroma, depth)).toBe(expected);
  });

  it.each([false, true])('keeps baseline H.264 available with WebCodecs availability set to %s', (webCodecsAvailable) => {
    expect(isProfileSupportedByClient({ ...baselineCapabilities, webCodecsAvailable }, 'h264', 'yuv420', 'bit8'))
      .toBe(true);
  });

  it.each(advancedProfiles)('blocks %s %s %s without WebCodecs', (codec, chroma, depth, flag) => {
    const caps = { ...baselineCapabilities, [flag]: true };
    expect(isProfileSupportedByClient(caps, codec, chroma, depth)).toBe(false);
  });

  it.each(advancedProfiles)('gates %s %s %s on %s', (codec, chroma, depth, flag) => {
    const caps = { ...baselineCapabilities, webCodecsAvailable: true };
    expect(isProfileSupportedByClient(caps, codec, chroma, depth)).toBe(false);
    expect(isProfileSupportedByClient({ ...caps, [flag]: true }, codec, chroma, depth)).toBe(true);
  });

  it.each(['yuv420', 'yuv444'] as const)('rejects H.264 HDR10 with %s even when H.264 is available', (chroma) => {
    const caps = { ...baselineCapabilities, webCodecsAvailable: true, h264_444: true };
    expect(isProfileSupportedByClient(caps, 'h264', chroma, 'bit10_hdr10')).toBe(false);
  });

  it('resolves to baseline capabilities in Node without WebCodecs', async () => {
    await expect(probeClientMediaCapabilities()).resolves.toEqual(baselineCapabilities);
  });
});

/** Runs one controller against synchronous WebRTC stubs and restores browser globals after the test. */
function withRemoteSession(
  run: (
    controller: RemoteSessionController,
    channels: Map<string, ReturnType<typeof createDataChannel>>,
    closePeer: ReturnType<typeof vi.fn>,
  ) => void,
): void {
  function createDataChannel() {
    const channel = {
      readyState: 'open' as RTCDataChannelState,
      onmessage: null as ((event: Pick<MessageEvent<string>, 'data'>) => void) | null,
      send: vi.fn<(data: string) => void>(),
      close: vi.fn(() => { channel.readyState = 'closed'; }),
    };
    return channel;
  }

  const channels = new Map<string, ReturnType<typeof createDataChannel>>();
  const closePeer = vi.fn();
  class PeerConnectionStub {
    addTransceiver = vi.fn();
    close = closePeer;

    createDataChannel(label: string) {
      const channel = createDataChannel();
      channels.set(label, channel);
      return channel;
    }
  }

  try {
    vi.stubGlobal('MediaStream', class MediaStreamStub {});
    vi.stubGlobal('RTCPeerConnection', PeerConnectionStub);
    const controller = new RemoteSessionController('test-session', [], {
      onSendOffer: vi.fn(),
      onSendIceCandidate: vi.fn(),
      onMediaStream: vi.fn(),
      onStats: vi.fn(),
      onClipboardFromHost: vi.fn(),
      onDataChannelReady: vi.fn(),
      onConnectionClosed: vi.fn(),
    });
    try {
      run(controller, channels, closePeer);
    } finally {
      controller.dispose();
    }
  } finally {
    vi.unstubAllGlobals();
  }
}

describe('remote session controller lifecycle', () => {
  it('sends the key release on the open control channel before closing the connection', () => {
    withRemoteSession((controller, channels, closePeer) => {
      const control = channels.get(CONTROL_CHANNEL_LABEL)!;
      control.send.mockImplementation(() => { expect(control.readyState).toBe('open'); });

      controller.dispose();

      expect(control.send.mock.calls).toStrictEqual([['{"type":"release_all_keys"}']]);
      const [releaseOrder] = control.send.mock.invocationCallOrder;
      for (const channel of channels.values()) {
        expect(channel.close).toHaveBeenCalledOnce();
        expect(releaseOrder).toBeLessThan(channel.close.mock.invocationCallOrder[0]);
      }
      expect(closePeer).toHaveBeenCalledOnce();
      expect(releaseOrder).toBeLessThan(closePeer.mock.invocationCallOrder[0]);
    });
  });

  it('immediately replays cached feature and ownership state to late listeners', () => {
    withRemoteSession((controller, channels) => {
      const control = channels.get(CONTROL_CHANNEL_LABEL)!;
      const featureState: HostFeatureState = {
        privilege_level: 'elevated_admin',
        can_send_sas: true,
        privacy_screen: 'off',
        virtual_display_driver: 'test-driver',
        virtual_monitor_count: 1,
        active_codec: 'h264',
        active_chroma: 'yuv420',
        active_color_depth: 'bit8',
        active_transport: 'webrtc_rtp',
        supported_codecs: ['h264', 'h265'],
        supports_yuv444: false,
        supports_hdr10: true,
      };
      const ownership: ControlOwnershipState = {
        mode: 'agent',
        epoch: 7,
        agent_paused: false,
        active_actor: 'test-agent',
      };
      control.onmessage!({ data: JSON.stringify({ type: 'host_feature_state', ...featureState }) });
      control.onmessage!({ data: JSON.stringify({ type: 'control_ownership_changed', ...ownership }) });

      const featureListener = vi.fn();
      controller.setFeatureStateListener(featureListener);
      expect(featureListener.mock.calls).toStrictEqual([[featureState]]);

      const ownershipListener = vi.fn();
      controller.setOwnershipListener(ownershipListener);
      expect(ownershipListener.mock.calls).toStrictEqual([[ownership]]);
    });
  });
});

describe('remote workspace copy', () => {
  it('provides a localized message when copying a device command fails', () => {
    expect(COPY.devices.copyCommandFailed).toMatch(/\S/);
  });

  const remoteControlKeys = [
    'matchClientResolution', 'privilegeAdminBadge', 'imeCaptureToggle', 'imeCaptureActiveHint',
    'fullscreenFallbackNotice', 'humanTakeoverAction', 'agentControllingBanner', 'humanTakeoverDone',
  ] satisfies Array<keyof typeof COPY.remote>;

  it.each(remoteControlKeys)('provides localized remote text for %s', (key) => {
    expect(COPY.remote[key]).toMatch(/\S/);
  });
  it('provides localized labels and hints for the upgraded controls', () => {
    const keys: Array<keyof typeof COPY.remote> = [
      'pointerLockEnter', 'pointerLockActive', 'pointerLockHint', 'pointerLockUnsupported',
      'viewScaleGroupAria', 'viewScaleFit', 'viewScaleFill', 'viewScaleNative',
      'zoomReset', 'zoomIn', 'zoomOut', 'hudCollapse', 'hudExpand', 'monitorQuickPrefix',
      'presetGroupAria', 'presetSmooth', 'presetBalanced', 'presetUltra', 'presetNativeHighFps',
      'stickyModifiersAria', 'stickyActiveSuffix', 'shortcutTaskManager', 'shortcutLockScreen',
      'shortcutTaskView', 'shortcutCloseWindow', 'shortcutUndo', 'shortcutSelectAll',
      'shortcutRefresh', 'fpsOption90', 'fpsOption120', 'resolution4k',
    ];
    for (const key of keys) expect(COPY.remote[key], key).toMatch(/\S/);
  });

  const wave2Keys = [
    'syncLockKeys', 'syncLockKeysDone', 'resetInput', 'inputSettingsTitle',
    'pointerSensitivityLabel', 'wheelSpeedLabel', 'naturalScrollToggle', 'hideLocalCursorToggle',
    'adaptiveQualityToggle', 'fullscreenEdgeRevealToggle', 'adaptiveQualityActive',
    'adaptiveQualityRecovered', 'floatingBallAria', 'floatingBallTitle',
  ] satisfies Array<keyof typeof COPY.remote>;

  it.each(wave2Keys)('provides localized text for %s', (key) => {
    expect(COPY.remote[key]).toMatch(/\S/);
  });

  const stage3RemoteKeys = [
    'sendSas', 'sendSasNeedService', 'privacyScreenOn', 'privacyScreenOff', 'privacyScreenBadge',
    'codecSectionTitle', 'codecLabel', 'codecH264', 'codecH265', 'codecAv1',
    'chromaLabel', 'chroma420', 'chroma444', 'colorDepthLabel', 'colorDepth8', 'colorDepth10Hdr',
    'transportWebRtc', 'transportWebCodecs', 'webCodecsFallbackNotice', 'virtualDisplayTitle',
    'virtualDisplayDetectedPrefix', 'virtualDisplayNoneHint', 'displayModePresetLabel',
    'applyDisplayMode', 'restoreDisplayMode', 'refreshDisplayTopology', 'privilegeSystemBadge',
    'privilegeStandardBadge',
  ] satisfies Array<keyof typeof COPY.remote>;

  it.each(stage3RemoteKeys)('provides Stage 3 remote text for %s', (key) => {
    expect(COPY.remote[key]).toMatch(/\S/);
  });

  const stage3LocalHostKeys = [
    'privilegeLabel', 'privilegeStandard', 'privilegeAdmin', 'privilegeSystem',
    'serviceInstallAction', 'serviceUninstallAction', 'serviceStatusPrefix', 'vddDriverPrefix',
    'vddNotDetected', 'codecsPrefix',
  ] satisfies Array<keyof typeof COPY.localHost>;

  it.each(stage3LocalHostKeys)('provides Stage 3 local host text for %s', (key) => {
    expect(COPY.localHost[key]).toMatch(/\S/);
  });
});
