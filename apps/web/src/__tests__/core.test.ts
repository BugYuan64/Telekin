/** 覆盖网页端主题、协议配置与远程视口的核心逻辑。 */

import { describe, expect, it, vi } from 'vitest';

import { computeContainedVideoRect } from '../components/remote/RemoteViewport';
import { COPY } from '../copy/zhCN';
import {
  ERROR_CODES,
  clampNormalized,
  createDefaultLocalHostSettings,
  loadLocalHostSettings,
  resolveApiBaseUrl,
  resolveSignalingWsUrl,
  saveLocalHostSettings,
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
