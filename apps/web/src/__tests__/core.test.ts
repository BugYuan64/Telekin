/** 覆盖网页端主题、协议配置与远程视口的核心逻辑。 */

import { describe, expect, it, vi } from 'vitest';

import {
  QUALITY_PRESETS,
  clampPanOffset,
  computeAdaptiveTarget,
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
  type CursorShapeKind,
  type RemoteInputPreferences,
} from '../protocol/messages';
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

describe('remote workspace copy', () => {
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
});
