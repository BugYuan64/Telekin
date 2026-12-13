/** 覆盖网页端主题、协议配置与远程视口的核心逻辑。 */

import { createElement, useState, type ComponentProps } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, describe, expect, it, vi } from 'vitest';

import {
  ADAPTIVE_QUALITY_COOLDOWN_MS,
  ADAPTIVE_QUALITY_MAX_DOWNSHIFTS,
  QUALITY_PRESETS,
  clampPanOffset,
  computeAdaptiveTarget,
  computeMatchedDisplayMode,
  computeScaledVideoRect,
  computeTrackpadCursorStep,
  computeTransformedPointToNormalized,
  createAdaptiveQualityState,
  cursorShapeToCss,
  evaluateAdaptiveQuality,
  normalizeWheelDelta,
} from '../components/remote/RemoteInputMath';
import * as agentComponents from '../components/remote/RemoteAgentDrawer';
import { RemoteAgentDrawer, RemoteAgentTakeoverBanner } from '../components/remote/RemoteAgentDrawer';
import { RemoteViewport, computeContainedVideoRect } from '../components/remote/RemoteViewport';
import { COPY } from '../copy/zhCN';
import {
  getWebCodecsCodecString,
  isProfileSupportedByClient,
  probeClientMediaCapabilities,
  type ClientMediaCapabilities,
} from '../media/MediaCodecProbe';
import {
  PENDING_FRAME_TIMEOUT_MS,
  MAX_PENDING_MEDIA_BYTES,
  MEDIA_FRAME_HEADER_LEN,
  MEDIA_FLAG_KEYFRAME,
  MEDIA_FLAG_YUV444,
  MEDIA_FLAG_HDR10,
  MediaFrameAssembler,
  parseMediaChunkHeader,
} from '../media/MediaFrameAssembler';
import { WebCodecsRenderer } from '../media/WebCodecsRenderer';
import { AuthView } from '../components/auth/AuthView';
import { DevicesView, type DevicesViewProps } from '../components/devices/DevicesView';
import { LocalHostPanel } from '../components/devices/LocalHostPanel';
import { AppShell, type AppShellProps } from '../components/shell/AppShell';
import { SettingsView } from '../components/settings/SettingsView';
import {
  CONTROL_CHANNEL_LABEL,
  DEFAULT_SIGNALING_WS_URL,
  ERROR_CODES,
  clampNormalized,
  createDefaultClientSettings,
  createDefaultLocalHostSettings,
  createDefaultRemoteInputPreferences,
  getOrCreateClientDeviceInfo,
  isAgentOwnershipMode,
  loadLocalHostSettings,
  loadRemoteInputPreferences,
  resolveApiBaseUrl,
  resolveSignalingWsUrl,
  saveLocalHostSettings,
  saveRemoteInputPreferences,
  type AgentReportSnapshot,
  type AgentTaskReport,
  type BuiltinAgentTaskRequest,
  type ClientDeviceSummary,
  type ControlMessage,
  type ControlOwnershipMode,
  type ControlOwnershipState,
  type CursorShapeKind,
  type HostFeatureState,
  type HostSummary,
  type RemoteInputPreferences,
} from '../protocol/messages';
import {
  AuthApiError, confirmPasswordReset, loginAccount, registerAccount, requestPasswordReset, requestRegisterCode,
} from '../rtc/authApi';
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

// AuthView starts on login. Render its register state with the server renderer used by this suite.
vi.mock('react', async (importOriginal) => {
  const react = await importOriginal<typeof import('react')>();
  return { ...react, useState: vi.fn(react.useState) };
});

const accountUser = {
  user_id: 'user-1', email: 'user@example.test', display_name: 'Telekin User', created_at_ms: 1,
};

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

  it('uses the built-in default VPS signaling endpoint when the configured URL is blank', () => {
    expect(resolveSignalingWsUrl('')).toBe(DEFAULT_SIGNALING_WS_URL);
    expect(resolveSignalingWsUrl('  \t')).toBe(DEFAULT_SIGNALING_WS_URL);
    expect(resolveApiBaseUrl('')).toBe('https://remote.wsnbb.shop');
  });

  it('derives REST API base URL cleanly from signaling WebSocket URL', () => {
    expect(resolveApiBaseUrl('wss://remote.example.com/ws')).toBe('https://remote.example.com');
    expect(resolveApiBaseUrl('ws://127.0.0.1:9000/ws')).toBe('http://127.0.0.1:9000');
  });
});

describe('native signaling configuration & login/settings boundary', () => {
  it('defaults to the built-in VPS server on Tauri and still allows custom overrides', () => {
    vi.stubGlobal('window', { __TAURI_INTERNALS__: {}, location: new URL('http://tauri.localhost') });
    try {
      expect(resolveSignalingWsUrl('  ')).toBe(DEFAULT_SIGNALING_WS_URL);
      expect(resolveApiBaseUrl('  ')).toBe('https://remote.wsnbb.shop');
      expect(resolveSignalingWsUrl('  wss://example.com:8443/custom/ws  ')).toBe('wss://example.com:8443/custom/ws');
      expect(resolveApiBaseUrl('  wss://example.com:8443/custom/ws  ')).toBe('https://example.com:8443');
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('hides signaling server input on login view and exposes it in settings view', () => {
    const authMarkup = renderToStaticMarkup(
      createElement(AuthView, {
        signalingUrl: DEFAULT_SIGNALING_WS_URL,
        clientName: 'Test Client',
        themeMode: 'dark',
        onToggleThemeMode: () => {},
        onAuthenticated: () => {},
      }),
    );
    expect(authMarkup).not.toContain('auth-server-url');
    expect(authMarkup).toContain('auth-forgot-password-btn');

    const settingsMarkup = renderToStaticMarkup(
      createElement(SettingsView, {
        settings: createDefaultClientSettings(),
        onSaveSettings: () => {},
        themeState: { mode: 'dark', themes: DEFAULT_THEMES },
        onSwitchActiveTheme: () => {},
        onUpdateThemeToken: () => {},
        onResetTheme: () => {},
      }),
    );
    expect(settingsMarkup).toContain('set-signaling-url');
    expect(settingsMarkup).toContain(DEFAULT_SIGNALING_WS_URL);
  });

  it('renders the registration verification controls without a signaling server field', () => {
    vi.mocked(useState).mockReturnValueOnce(['register', vi.fn()]);
    const markup = renderToStaticMarkup(createElement(AuthView, {
      signalingUrl: DEFAULT_SIGNALING_WS_URL,
      clientName: 'Test Client',
      themeMode: 'dark',
      onToggleThemeMode: vi.fn(),
      onAuthenticated: vi.fn(),
    }));
    expect(markup).toMatch(/aria-selected="true"[^>]*data-testid="auth-tab-register"/);
    expect(markup).toContain('data-testid="auth-register-code-input"');
    expect(markup).toContain('data-testid="auth-send-register-code-btn"');
    expect(markup).not.toContain('auth-server-url');
  });

  it('sends the registration email and includes the verification code and device when registering', async () => {
    const apiBase = 'https://example.test';
    const device = {
      device_id: 'dev-android', display_name: 'iQOO Neo10 Pro+', os: 'android', device_kind: 'mobile', linked_host_id: null,
    } as const;
    const fetchMock = vi.fn()
      .mockResolvedValueOnce(Response.json({ cooldown_secs: 60, expires_in_secs: 600 }))
      .mockResolvedValueOnce(Response.json({ access_token: 'test-access-token', user: accountUser }));
    vi.stubGlobal('fetch', fetchMock);
    try {
      await expect(requestRegisterCode(apiBase, ` ${accountUser.email} `)).resolves.toEqual({ cooldownSecs: 60, expiresInSecs: 600 });
      await expect(registerAccount(apiBase, {
        email: ` ${accountUser.email} `, password: 'Password123', displayName: ' Test User ', code: ' 012345 ', device,
      })).resolves.toEqual({ accessToken: 'test-access-token', user: accountUser });
      expect(fetchMock.mock.calls.map(([url, request]) => [url, request.method, JSON.parse(request.body)])).toEqual([
        [`${apiBase}/api/auth/register/code`, 'POST', { email: accountUser.email }],
        [`${apiBase}/api/auth/register`, 'POST', {
          email: accountUser.email, password: 'Password123', display_name: 'Test User', code: '012345', device,
        }],
      ]);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('aborts hung auth requests on timeout and surfaces the target host', async () => {
    const fetchMock = vi.fn(
      (_input: unknown, init?: RequestInit) =>
        new Promise<Response>((_resolve, reject) => {
          init?.signal?.addEventListener('abort', () => {
            reject(new DOMException('Aborted', 'AbortError'));
          });
        }),
    );
    vi.stubGlobal('fetch', fetchMock);
    try {
      await expect(
        loginAccount(
          'https://remote.wsnbb.shop',
          { email: 'a@example.com', password: 'Password123' },
          30,
        ),
      ).rejects.toMatchObject({
        name: 'Error',
        code: 'network',
        message: expect.stringContaining('https://remote.wsnbb.shop'),
      } satisfies Partial<AuthApiError>);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it('calls password reset request and confirm endpoints with trimmed payloads', async () => {
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ ok: true, cooldown_secs: 60, expires_in_secs: 600 }), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        }),
      )
      .mockResolvedValueOnce(
        new Response(JSON.stringify({ ok: true }), {
          status: 200,
          headers: { 'Content-Type': 'application/json' },
        }),
      );
    vi.stubGlobal('fetch', fetchMock);
    try {
      const req = await requestPasswordReset('https://remote.wsnbb.shop', '  user@example.com  ');
      expect(req).toEqual({ cooldownSecs: 60, expiresInSecs: 600 });
      await confirmPasswordReset('https://remote.wsnbb.shop', {
        email: '  user@example.com ',
        code: ' 123456 ',
        newPassword: 'NewPassword123',
      });
      expect(fetchMock).toHaveBeenNthCalledWith(
        1,
        'https://remote.wsnbb.shop/api/auth/password-reset/request',
        expect.objectContaining({ method: 'POST' }),
      );
      expect(fetchMock).toHaveBeenNthCalledWith(
        2,
        'https://remote.wsnbb.shop/api/auth/password-reset/confirm',
        expect.objectContaining({ method: 'POST' }),
      );
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

describe('local host settings', () => {
  it.each([true, false])('round-trips host preferences with autoHostOnLogin=%s', (autoHostOnLogin) => {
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
      autoHostOnLogin,
    } as const;
    saveLocalHostSettings(settings, storage);
    expect(values.has('telekin.localHost.v1')).toBe(true);
    expect(loadLocalHostSettings(storage)).toEqual(settings);
  });

  it('falls back for corrupt or unavailable storage and invalid individual fields', () => {
    const defaults = createDefaultLocalHostSettings();
    expect(defaults.autoHostOnLogin).toBe(true);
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
      'ffmpegPathPlaceholder', 'autoHostToggle', 'audioToggle', 'clipboardToggle', 'trayToggle', 'ffmpegReadyPrefix',
      'ffmpegMissingTitle', 'ffmpegMissingHint', 'controlledByPrefix', 'monitorsCountSuffix',
      'startFailedFallback', 'stopFailedFallback', 'serverUrlMissing',
    ];
    for (const key of keys) expect(COPY.localHost[key]).toMatch(/\S/);
  });
});

describe('client device identity', () => {
  it('persists a generated device ID and classifies Android mobile and Windows desktop', async () => {
    // Independent module instances model a page reload and avoid reusing the in-memory ID.
    const values = new Map<string, string>();
    const storage = {
      getItem: (key: string) => values.get(key) ?? null,
      setItem: (key: string, value: string) => { values.set(key, value); },
    };
    vi.stubGlobal('window', { localStorage: storage });
    vi.stubGlobal('screen', { width: 412, height: 915 });
    vi.stubGlobal('navigator', { userAgent: 'Mozilla/5.0 (Linux; Android 15; iQOO Neo10 Pro+ Build/TEST) Mobile' });
    try {
      const android = getOrCreateClientDeviceInfo({ platformOs: 'web', isTauri: false });
      expect(android).toMatchObject({ os: 'android', device_kind: 'mobile', display_name: 'iQOO Neo10 Pro+' });
      expect(android.device_id).toMatch(/^dev-[a-f0-9]{12}$/);
      expect(values.get('telekin.deviceId.v1')).toBe(android.device_id);

      vi.resetModules();
      const reloaded = await import('../protocol/messages');
      vi.stubGlobal('navigator', { userAgent: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64)' });
      const windows = reloaded.getOrCreateClientDeviceInfo({
        platformOs: 'windows', isTauri: true, customName: 'BJY', linkedHostId: 'bjy-pc',
      });
      expect(windows).toEqual({
        device_id: android.device_id, display_name: 'BJY', os: 'windows', device_kind: 'desktop', linked_host_id: 'bjy-pc',
      });
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

const bjyHost: HostSummary = {
  host_id: 'bjy-pc', display_name: 'BJY', online: true, monitors: [],
  capabilities: { video_codecs: ['h264'], audio: true, clipboard: true, max_fps: 60 },
  bound_at_ms: 1, last_seen_ms: 2, active_session: false,
};
const bjyClient: ClientDeviceSummary = {
  device_id: 'dev-bjy', display_name: 'BJY Windows Client', device_kind: 'desktop', os: 'windows',
  online: true, bound_at_ms: 1, last_seen_ms: 2, linked_host_id: bjyHost.host_id,
};
const androidPhone: ClientDeviceSummary = {
  device_id: 'dev-iqoo', display_name: 'iQOO Neo10 Pro+', device_kind: 'mobile', os: 'android',
  online: true, bound_at_ms: 1, last_seen_ms: 2,
};

function renderDevices(props: Partial<DevicesViewProps> = {}) {
  return renderToStaticMarkup(createElement(DevicesView, {
    user: accountUser, signalingWsUrl: DEFAULT_SIGNALING_WS_URL, hosts: [bjyHost], clientDevices: [bjyClient, androidPhone],
    currentDeviceId: bjyClient.device_id, localHostId: bjyHost.host_id, selfControllingHostId: null,
    accountActiveHostId: null, pendingSwitchHostId: null, signalingConnected: true, isConnecting: false, errorMessage: null,
    onRefresh: vi.fn(), onConnect: vi.fn(), onCancelSwitch: vi.fn(), onEnterSession: vi.fn(),
    onDisconnectActive: vi.fn(), onUnbind: vi.fn(), canHostDesktop: true,
    ...props,
  }));
}

describe('grouped device directory', () => {
  it('renders one local computer and the Android device in their own expanded groups', () => {
    const markup = renderDevices();
    const [computers, mobiles] = markup.split(COPY.devices.groupMobileTablet);
    expect(markup).toContain(`<h1>${COPY.devices.allDevicesTitle}</h1>`);
    expect(markup.match(/class="device-group-toggle" aria-expanded="true"/g)).toHaveLength(2);
    expect(computers).toContain(`${COPY.devices.groupComputers} <span class="device-group-count">1</span>`);
    expect(computers).toContain('data-testid="host-card-bjy-pc"');
    expect(computers).toContain('class="local-machine-tag">本机');
    expect(computers).toContain('data-testid="device-info-bjy-pc"');
    expect(computers).not.toContain('data-testid="connect-host-bjy-pc"');
    expect(markup).not.toContain('BJY Windows Client');
    expect(mobiles).toContain('<span class="device-group-count">1</span>');
    expect(mobiles).toContain('data-testid="client-device-card-dev-iqoo"');
    expect(mobiles).toContain('iQOO Neo10 Pro+');
    expect(mobiles).toContain('data-testid="device-info-dev-iqoo"');
    expect(markup).not.toContain('local-host-toggle-btn');
    expect(markup).not.toContain('class="surface-card bind-guide-panel"');
  });

  it('shows a synthetic local computer before its first connection and merges its linked client', () => {
    const markup = renderDevices({
      hosts: [], localHostId: null,
      localHostSettings: { ...createDefaultLocalHostSettings(), hostId: bjyHost.host_id, displayName: 'BJY' },
    });
    expect(markup).toContain('data-testid="host-card-bjy-pc"');
    expect(markup).toContain('data-testid="host-status-bjy-pc"');
    expect(markup).toContain(COPY.devices.pausedShort);
    expect(markup).toContain('class="local-machine-tag">本机');
    expect(markup).not.toContain('data-testid="client-device-card-dev-bjy"');
  });

  it('offers a connection from an Android device and marks the Android device as current', () => {
    const markup = renderDevices({ canHostDesktop: false, currentDeviceId: androidPhone.device_id, localHostId: null });
    const [computers, mobiles] = markup.split(COPY.devices.groupMobileTablet);
    expect(computers).toContain('data-testid="connect-host-bjy-pc"');
    expect(computers).not.toContain('class="local-machine-tag"');
    expect(mobiles).toContain('class="local-machine-tag">本机');
    expect(markup).not.toContain('data-testid="client-device-card-dev-bjy"');
  });

  it('keeps occupied and controlled hosts out of the connection actions', () => {
    const occupied = renderDevices({ canHostDesktop: false, hosts: [{ ...bjyHost, active_session: true }] });
    expect(occupied).toContain('data-testid="occupied-host-bjy-pc"');
    expect(occupied).not.toContain('data-testid="connect-host-bjy-pc"');
    const controlled = renderDevices({ canHostDesktop: false, selfControllingHostId: bjyHost.host_id });
    expect(controlled).toContain('data-testid="enter-host-bjy-pc"');
    expect(controlled).toContain('data-testid="disconnect-host-bjy-pc"');
    expect(controlled).not.toContain('data-testid="connect-host-bjy-pc"');
  });

  it('opens the local host parameters by default when embedded', () => {
    const markup = renderToStaticMarkup(createElement(LocalHostPanel, {
      embedded: true, settings: createDefaultLocalHostSettings(), onChangeSettings: vi.fn(),
    }));
    expect(markup).toContain('class="local-host-panel local-host-panel-embedded"');
    expect(markup).toContain('data-testid="local-host-config-toggle"');
    expect(markup).toContain(COPY.localHost.autoHostToggle);
  });
});

function renderShell(props: Partial<AppShellProps> = {}) {
  return renderToStaticMarkup(createElement(AppShell, {
    user: accountUser, activeTab: 'devices', onSelectTab: vi.fn(), signalingStatus: 'connected',
    onlineHostCount: 1, hasActiveSession: false, themeMode: 'dark', onToggleThemeMode: vi.fn(),
    onLogout: vi.fn(), children: 'Content', ...props,
  }));
}

describe('application navigation', () => {
  it('renders the slim rail and compact tabs with theme and account controls', () => {
    const markup = renderShell();
    expect(markup).toContain('class="app-rail mobile-topbar"');
    expect(markup).toContain('class="mobile-tab-bar"');
    expect(markup).toContain('data-immersive-session="false"');
    expect(markup).toContain('data-testid="sidebar-theme-toggle"');
    expect(markup).toContain('data-testid="sidebar-account-btn"');
    expect(markup).toContain('class="rail-count">1');
    expect(markup).not.toContain('data-testid="sidebar-logout-btn"');
  });

  it('sets the compact chrome visibility hook for immersive remote sessions', () => {
    const markup = renderShell({ activeTab: 'session', hasActiveSession: true, immersiveSession: true });
    expect(markup).toContain('data-immersive-session="true"');
    expect(markup).toContain('class="main-canvas-frame page-scroll remote-full-bleed"');
    expect(markup).toContain('class="nav-live-dot status-dot"');
    expect(markup).toContain('>Content</main>');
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

  it('requires three consecutive bad ticks before reducing the stream target', () => {
    let state = createAdaptiveQualityState();
    const samples = [lossyTick, lossyTick, cleanTick, lossyTick, lossyTick];
    for (const [index, sample] of samples.entries()) {
      const decision = evaluateAdaptiveQuality(state, sample, userTarget, index * 1000);
      expect(decision).toMatchObject({ changed: false, nextState: { level: 0 }, isDegraded: false });
      expect(decision.target).toEqual(userTarget);
      state = decision.nextState;
    }
    const decision = evaluateAdaptiveQuality(state, lossyTick, userTarget, 5000);
    expect(decision).toMatchObject({
      changed: true, direction: 'down', isDegraded: true,
      nextState: { level: 1, lastChangeAtMs: 5000, downshiftCount: 1 },
    });
    expect(decision.target.fps).toBeLessThan(userTarget.fps);
    expect(decision.target.bitrateKbps).toBeLessThan(userTarget.bitrateKbps);
    expect(decision.target.maxWidth).toBeLessThanOrEqual(1920);
  });

  it('blocks a second downshift until the cooldown expires and caps degradation at level two', () => {
    expect(ADAPTIVE_QUALITY_COOLDOWN_MS).toBe(10_000);
    let state = createAdaptiveQualityState();
    for (const nowMs of [0, 1000, 2000]) {
      state = evaluateAdaptiveQuality(state, slowTick, userTarget, nowMs).nextState;
    }
    for (const elapsed of [1000, 2000, 3000, 9999]) {
      const decision = evaluateAdaptiveQuality(state, slowTick, userTarget, 2000 + elapsed);
      expect(decision).toMatchObject({ changed: false, nextState: { level: 1 } });
      state = decision.nextState;
    }
    let decision = evaluateAdaptiveQuality(state, slowTick, userTarget, 12_000);
    expect(decision).toMatchObject({ changed: true, direction: 'down', nextState: { level: 2 }, isDegraded: true });
    expect(decision.target.maxWidth).toBeLessThanOrEqual(1280);
    expect(decision.target.fps).toBeLessThanOrEqual(24);
    const cappedTarget = decision.target;
    for (const nowMs of [22_000, 23_000, 24_000]) {
      decision = evaluateAdaptiveQuality(decision.nextState, lossyTick, userTarget, nowMs);
      expect(decision).toMatchObject({ changed: false, nextState: { level: 2 }, isDegraded: true });
      expect(decision.target).toEqual(cappedTarget);
    }
  });

  it('recovers one level per ten consecutive clean ticks after cooldown', () => {
    let state = { ...createAdaptiveQualityState(), level: 2, lastChangeAtMs: 0 };
    for (const level of [2, 1]) {
      const start = state.lastChangeAtMs + ADAPTIVE_QUALITY_COOLDOWN_MS;
      for (let tick = 0; tick < 9; tick += 1) {
        const decision = evaluateAdaptiveQuality(state, cleanTick, userTarget, start + tick * 1000);
        expect(decision).toMatchObject({ changed: false, nextState: { level }, isDegraded: true });
        state = decision.nextState;
      }
      const recoveredLevel = level - 1;
      const decision = evaluateAdaptiveQuality(state, cleanTick, userTarget, start + 9000);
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

  it('suppresses a fourth downshift even after recovering between each reduction', () => {
    expect(ADAPTIVE_QUALITY_MAX_DOWNSHIFTS).toBe(3);
    let state = createAdaptiveQualityState();
    let nowMs = 0;
    function advance(sample: typeof cleanTick, ticks: number) {
      nowMs += ADAPTIVE_QUALITY_COOLDOWN_MS;
      for (let i = 0; i < ticks; i += 1) {
        state = evaluateAdaptiveQuality(state, sample, userTarget, nowMs).nextState;
        nowMs += 1000;
      }
    }
    for (let count = 1; count <= 3; count += 1) {
      advance(lossyTick, 3);
      expect(state).toMatchObject({ level: 1, downshiftCount: count });
      advance(cleanTick, 10);
      expect(state).toMatchObject({ level: 0, downshiftCount: count });
    }
    advance(lossyTick, 4);
    expect(state).toMatchObject({ level: 0, downshiftCount: 3 });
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

  it('accepts the final chunk at 150ms but evicts incomplete frames after that boundary', () => {
    expect(PENDING_FRAME_TIMEOUT_MS).toBe(150);
    const head = buildMediaChunk(Uint8Array.of(1), { chunkCount: 2 });
    const tail = buildMediaChunk(Uint8Array.of(2), { chunkCount: 2, chunkIndex: 1 });
    const onTime = new MediaFrameAssembler();
    expect(onTime.pushChunk(head, 1000)).toBeNull();
    expect(onTime.pushChunk(tail, 1150)?.data).toEqual(Uint8Array.of(1, 2));
    const late = new MediaFrameAssembler();
    expect(late.pushChunk(head, 1000)).toBeNull();
    expect(late.pushChunk(tail, 1151)).toBeNull();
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
    peer: { ontrack: ((event: RTCTrackEvent) => void) | null },
  ) => void,
): void {
  function createDataChannel(options?: RTCDataChannelInit) {
    const channel = {
      options,
      readyState: 'open' as RTCDataChannelState,
      onopen: null as (() => void) | null,
      onmessage: null as ((event: Pick<MessageEvent<string | ArrayBuffer>, 'data'>) => void) | null,
      send: vi.fn<(data: string) => void>(),
      close: vi.fn(() => { channel.readyState = 'closed'; }),
    };
    return channel;
  }

  const channels = new Map<string, ReturnType<typeof createDataChannel>>();
  const closePeer = vi.fn();
  let peer!: PeerConnectionStub;
  class PeerConnectionStub {
    constructor() { peer = this; }
    ontrack: ((event: RTCTrackEvent) => void) | null = null;
    addTransceiver = vi.fn();
    close = closePeer;

    createDataChannel(label: string, options?: RTCDataChannelInit) {
      const channel = createDataChannel(options);
      channels.set(label, channel);
      return channel;
    }
  }

  try {
    vi.stubGlobal('MediaStream', class MediaStreamStub {
      getTracks() { return []; }
    });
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
      run(controller, channels, closePeer, peer);
    } finally {
      controller.dispose();
    }
  } finally {
    vi.unstubAllGlobals();
  }
}

describe('low-latency WebRTC input and media channels', () => {
  it('shares one sequence across pointer moves and reliable control clicks', () => {
    withRemoteSession((controller, channels) => {
      const pointer = channels.get('pointer')!;
      const control = channels.get('control')!;
      expect(control.options).toEqual({ ordered: true });
      controller.sendMouseMove(0.2, 0.4);
      controller.sendMouseMoveRelative(-5, 8);
      controller.sendMouseButton('left', true);
      controller.sendMouseMove(0.5, 0.5);
      expect(pointer.send.mock.calls.map(([data]) => JSON.parse(data))).toEqual([
        { type: 'mouse_move', seq: 1, x: 0.2, y: 0.4 },
        { type: 'mouse_move_relative', seq: 2, dx: -5, dy: 8 },
        { type: 'mouse_move', seq: 4, x: 0.5, y: 0.5 },
      ]);
      expect(control.send.mock.calls.map(([data]) => JSON.parse(data))).toEqual([
        { type: 'mouse_button', seq: 3, button: 'left', pressed: true },
      ]);
    });
  });

  it('forwards pointer cursor_state to both position and shape listeners', () => {
    withRemoteSession((controller, channels) => {
      const onState = vi.fn();
      const onShape = vi.fn();
      controller.setCursorStateListener(onState);
      controller.setCursorShapeListener(onShape);
      const state = { x: 0.4, y: 0.7, shape: 'text', visible: true };
      channels.get('pointer')!.onmessage!({ data: JSON.stringify({ type: 'cursor_state', ...state }) });
      expect(onState).toHaveBeenLastCalledWith(state);
      expect(onShape).toHaveBeenLastCalledWith('text');
    });
  });

  it('requests zero jitter buffer and playout delay when a track arrives', () => {
    withRemoteSession((_controller, _channels, _close, peer) => {
      const receiver = { jitterBufferTarget: 100, playoutDelayHint: 0.1 };
      peer.ontrack!({ receiver, streams: [new MediaStream()] } as unknown as RTCTrackEvent);
      expect(receiver).toEqual({ jitterBufferTarget: 0, playoutDelayHint: 0 });
    });
  });

  it('limits raw retransmits and delivers complete keyframes on an ordered reliable channel', () => {
    withRemoteSession((controller, channels) => {
      expect(channels.get('media_raw')!.options).toEqual({ ordered: false, maxRetransmits: 2 });
      const key = channels.get('media_key')!;
      expect(key.options).toEqual({ ordered: true });
      const onFrame = vi.fn();
      controller.setRawMediaFrameListener(onFrame);
      const header = { flags: MEDIA_FLAG_KEYFRAME, chunkCount: 2 };
      key.onmessage!({ data: buildMediaChunk(Uint8Array.of(0, 0), header) });
      expect(onFrame).not.toHaveBeenCalled();
      key.onmessage!({ data: buildMediaChunk(Uint8Array.of(1, 0x65), { ...header, chunkIndex: 1 }) });
      expect(onFrame).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({
        keyframe: true, data: Uint8Array.of(0, 0, 1, 0x65),
      }));
    });
  });
});

describe('low-latency WebCodecs rendering', () => {
  afterEach(() => vi.unstubAllGlobals());

  function setupRenderer() {
    const drawImage = vi.fn();
    const getContext = vi.fn(() => ({ drawImage }));
    const raf = vi.fn((_callback: FrameRequestCallback) => 42);
    const cancel = vi.fn();
    const onError = vi.fn();
    const onNeedKeyframe = vi.fn();
    let decoder!: DecoderStub;
    class DecoderStub {
      constructor(readonly init: VideoDecoderInit) { decoder = this; }
      state = 'configured';
      decodeQueueSize = 0;
      configure = vi.fn<(config: VideoDecoderConfig) => void>();
      decode = vi.fn();
      reset = vi.fn(() => { this.decodeQueueSize = 0; });
      close = vi.fn();
    }
    vi.stubGlobal('VideoDecoder', DecoderStub);
    vi.stubGlobal('EncodedVideoChunk', class {});
    vi.stubGlobal('requestAnimationFrame', raf);
    vi.stubGlobal('cancelAnimationFrame', cancel);
    const renderer = new WebCodecsRenderer({ onError, onNeedKeyframe });
    renderer.attachCanvas({ getContext } as unknown as HTMLCanvasElement);
    const frame = new MediaFrameAssembler().pushChunk(buildMediaChunk(
      Uint8Array.of(0, 0, 1, 0x65), { flags: MEDIA_FLAG_KEYFRAME, frameId: 1 },
    ))!;
    renderer.pushFrame(frame);
    function emitFrame() {
      const output = { displayWidth: 1920, displayHeight: 1080, close: vi.fn() };
      decoder.init.output(output as unknown as VideoFrame);
      return output;
    }
    return { renderer, decoder, frame, emitFrame, drawImage, getContext, raf, cancel, onError, onNeedKeyframe };
  }

  it('closes superseded outputs immediately and paints only the latest on a desynchronized canvas', () => {
    const { renderer, emitFrame, drawImage, getContext, raf, cancel, onError } = setupRenderer();
    const first = emitFrame();
    const latest = emitFrame();
    expect(first.close).toHaveBeenCalledOnce();
    expect(latest.close).not.toHaveBeenCalled();
    expect(raf).toHaveBeenCalledOnce();
    expect(drawImage).not.toHaveBeenCalled();
    raf.mock.calls[0][0](16);
    expect(getContext).toHaveBeenCalledWith('2d', { desynchronized: true, alpha: false });
    expect(drawImage).toHaveBeenCalledExactlyOnceWith(latest, 0, 0);
    expect(latest.close).toHaveBeenCalledOnce();
    expect(onError).not.toHaveBeenCalled();
    const pending = emitFrame();
    renderer.dispose();
    expect(cancel).toHaveBeenCalledWith(42);
    expect(pending.close).toHaveBeenCalledOnce();
  });

  it('reconfigures the same decoder above three queued frames and resumes at a keyframe', () => {
    const { renderer, decoder, frame, onError, onNeedKeyframe } = setupRenderer();
    decoder.decodeQueueSize = 3;
    renderer.pushFrame({ ...frame, frameId: 2, keyframe: false });
    expect(decoder.reset).not.toHaveBeenCalled();
    decoder.decodeQueueSize = 4;
    renderer.pushFrame({ ...frame, frameId: 3, keyframe: false });
    expect(decoder.reset).toHaveBeenCalledOnce();
    expect(decoder.configure).toHaveBeenCalledTimes(2);
    expect(decoder.configure).toHaveBeenLastCalledWith(decoder.configure.mock.calls[0][0]);
    expect(decoder.reset.mock.invocationCallOrder[0]).toBeLessThan(decoder.configure.mock.invocationCallOrder[1]);
    expect(onNeedKeyframe).toHaveBeenCalledOnce();
    expect(decoder.decode).toHaveBeenCalledTimes(2);
    renderer.pushFrame({ ...frame, frameId: 4 });
    expect(decoder.decode).toHaveBeenCalledTimes(3);
    expect(decoder.close).not.toHaveBeenCalled();
    expect(onError).not.toHaveBeenCalled();
    renderer.dispose();
  });
});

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
        mode: 'builtin_agent',
        epoch: 7,
        agent_paused: false,
        external_agent_allowed: true,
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
    'fullscreenFallbackNotice', 'humanTakeoverAction', 'humanTakeoverDone',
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

describe('agent ownership modes', () => {
  it.each([
    ['unowned', false], ['human', false], ['builtin_agent', true], ['external_agent', true],
    [null, false], [undefined, false],
  ] as const)('classifies %s', (mode, expected) => {
    expect(isAgentOwnershipMode(mode)).toBe(expected);
  });
});

function agentOwnership(mode: ControlOwnershipMode): ControlOwnershipState {
  return { mode, epoch: 7, agent_paused: false, external_agent_allowed: true, active_actor: 'test-owner' };
}

function agentReport(overrides: Partial<AgentTaskReport> = {}): AgentTaskReport {
  return {
    task_id: 'task-1', source: 'builtin_agent', actor: 'test-agent', goal: 'Inspect the settings window',
    status: 'running', started_at_ms: 100, updated_at_ms: 105, current_step: 3, max_steps: 8,
    progress_percent: 38, current_phase: 'Inspecting the window', ui_tree_actions: 2, vision_actions: 1,
    steps: [], ...overrides,
  };
}

function agentSnapshot(overrides: Partial<AgentReportSnapshot> = {}): AgentReportSnapshot {
  return { ownership: agentOwnership('builtin_agent'), active_task: agentReport(), recent_tasks: [], ...overrides };
}

describe('remote session agent messages', () => {
  it('requests a keyframe and agent snapshot on open and serializes every agent command', () => {
    withRemoteSession((controller, channels) => {
      const control = channels.get(CONTROL_CHANNEL_LABEL)!;
      const request: BuiltinAgentTaskRequest = {
        goal: 'Inspect settings', observe_mode: 'hybrid', max_steps: 7,
        monitor_index: 2, dry_run: true, api_base_url: 'https://api.example.com/v1', model: 'test-model',
      };
      control.readyState = 'connecting';
      expect(controller.startBuiltinAgent(request)).toBe(false);
      expect(control.send).not.toHaveBeenCalled();
      control.readyState = 'open';
      control.onopen!();
      expect(controller.startBuiltinAgent(request)).toBe(true);
      expect(controller.cancelBuiltinAgent('task-1')).toBe(true);
      expect(controller.cancelBuiltinAgent()).toBe(true);
      expect(controller.setExternalAgentAllowed(false)).toBe(true);
      expect(controller.setExternalAgentAllowed(true)).toBe(true);
      expect(controller.requestAgentSnapshot()).toBe(true);
      expect(control.send.mock.calls.map(([data]) => JSON.parse(data))).toStrictEqual([
        { type: 'request_keyframe' },
        { type: 'request_agent_snapshot' },
        { type: 'builtin_agent_start', request },
        { type: 'builtin_agent_cancel', task_id: 'task-1' },
        { type: 'builtin_agent_cancel' },
        { type: 'set_external_agent_allowed', allowed: false },
        { type: 'set_external_agent_allowed', allowed: true },
        { type: 'request_agent_snapshot' },
      ]);
    });
  });

  it('replays ownership and task progress, then merges the final report into history', () => {
    withRemoteSession((controller, channels) => {
      const control = channels.get(CONTROL_CHANNEL_LABEL)!;
      const receive = (message: ControlMessage) => control.onmessage!({ data: JSON.stringify(message) });
      const oldReport = agentReport({ task_id: 'task-0', status: 'completed', updated_at_ms: 99 });
      const initial = agentSnapshot({ recent_tasks: [oldReport] });
      const ownershipListener = vi.fn();
      controller.setOwnershipListener(ownershipListener);
      receive({ type: 'agent_report_snapshot', ...initial });
      expect(ownershipListener).toHaveBeenLastCalledWith(initial.ownership);

      const taskListener = vi.fn();
      const snapshotListener = vi.fn();
      controller.setAgentTaskListener(taskListener);
      controller.setAgentSnapshotListener(snapshotListener);
      expect(taskListener).toHaveBeenLastCalledWith(initial.active_task);
      expect(snapshotListener).toHaveBeenLastCalledWith(initial);

      const progress = agentReport({ current_step: 4, progress_percent: 50, updated_at_ms: 110 });
      receive({ type: 'agent_task_update', ...progress });
      expect(taskListener).toHaveBeenLastCalledWith(progress);
      expect(snapshotListener).toHaveBeenLastCalledWith({ ...initial, active_task: progress });

      const human = { ...agentOwnership('human'), epoch: 8, agent_paused: true };
      receive({ type: 'control_ownership_changed', ...human });
      const final = { ...progress, status: 'interrupted_by_human', updated_at_ms: 111, summary: 'Human took control.' } as const;
      receive({ type: 'agent_task_update', ...final });
      receive({ type: 'agent_task_update', ...final });
      expect(taskListener).toHaveBeenLastCalledWith(final);
      const replayTask = vi.fn();
      const replaySnapshot = vi.fn();
      controller.setAgentTaskListener(replayTask);
      controller.setAgentSnapshotListener(replaySnapshot);
      expect(replayTask).toHaveBeenCalledExactlyOnceWith(final);
      expect(replaySnapshot).toHaveBeenCalledExactlyOnceWith({
        ownership: human, active_task: null, recent_tasks: [final, oldReport],
      });
      controller.dispose();
      expect(control.onmessage).toBeNull();
      replayTask.mockClear();
      replaySnapshot.mockClear();
      controller.setAgentTaskListener(replayTask);
      controller.setAgentSnapshotListener(replaySnapshot);
      expect(replayTask).not.toHaveBeenCalled();
      expect(replaySnapshot).not.toHaveBeenCalled();
    });
  });

  it('replays an update before ownership arrives and preserves a different active task', () => {
    withRemoteSession((controller, channels) => {
      const control = channels.get(CONTROL_CHANNEL_LABEL)!;
      const receive = (message: ControlMessage) => control.onmessage!({ data: JSON.stringify(message) });
      const active = agentReport({ source: 'external_agent' });
      receive({ type: 'agent_task_update', ...active });
      const taskListener = vi.fn();
      controller.setAgentTaskListener(taskListener);
      expect(taskListener).toHaveBeenCalledExactlyOnceWith(active);

      const ownership = agentOwnership('external_agent');
      receive({ type: 'control_ownership_changed', ...ownership });
      const finished = agentReport({ task_id: 'task-0', status: 'cancelled', updated_at_ms: 106 });
      receive({ type: 'agent_task_update', ...finished });
      const snapshotListener = vi.fn();
      controller.setAgentSnapshotListener(snapshotListener);
      expect(snapshotListener).toHaveBeenCalledExactlyOnceWith({
        ownership, active_task: active, recent_tasks: [finished],
      });
    });
  });
});

const agentDrawerProps: ComponentProps<typeof RemoteAgentDrawer> = {
  connected: true,
  ownershipState: agentOwnership('human'),
  agentTask: null,
  recentTasks: [],
  monitorIndex: 0,
  onHumanTakeover: vi.fn(),
  onStart: vi.fn(),
  onCancel: vi.fn(),
  onSetExternalAllowed: vi.fn(),
};

function renderAgentDrawer(props: Partial<ComponentProps<typeof RemoteAgentDrawer>> = {}) {
  return renderToStaticMarkup(createElement(RemoteAgentDrawer, { ...agentDrawerProps, ...props }));
}

function openingTag(markup: string, testId: string) {
  return markup.match(new RegExp(`<[^>]+data-testid="${testId}"[^>]*>`))?.[0];
}

describe('remote AI assistant', () => {
  it.each([
    ['unowned', true, false], ['human', true, false], ['builtin_agent', true, true],
    ['external_agent', true, true], ['human', false, true],
  ] as const)('renders the start lock with %s ownership and connected=%s', (mode, connected, disabled) => {
    const html = renderAgentDrawer({ ownershipState: agentOwnership(mode), connected });
    expect(html).toContain(COPY.remote.agent.ownership[mode]);
    expect(openingTag(html, 'builtin-agent-start-btn')).toBeDefined();
    expect(openingTag(html, 'builtin-agent-start-btn')?.includes(' disabled')).toBe(disabled);
    expect(Boolean(openingTag(html, 'builtin-agent-cancel-btn'))).toBe(mode === 'builtin_agent');
    expect(Boolean(openingTag(html, 'drawer-human-takeover-btn'))).toBe(isAgentOwnershipMode(mode));
    if (isAgentOwnershipMode(mode)) expect(html).toContain(COPY.remote.agent.busy);
  });

  it('shows paused external permission and the action to resume it', () => {
    const html = renderAgentDrawer({ ownershipState: { ...agentOwnership('human'), agent_paused: true } });
    expect(html).toContain(COPY.remote.agent.externalPaused);
    expect(html).toContain(COPY.remote.agent.externalResume);
    expect(openingTag(html, 'external-agent-toggle-btn')).not.toContain(' disabled');
    expect(html).toContain('type="password"');
  });

  it.each(['builtin_agent', 'external_agent'] as const)('shows %s progress, channel counts and final summary', (source) => {
    const active = agentReport({ source, steps: [
      { step_index: 2, timestamp_ms: 103, channel: 'vision', action_kind: 'click', action_summary: 'Click the tab', status: 'injected', detail: '' },
      { step_index: 1, timestamp_ms: 102, channel: 'ui_tree', action_kind: 'observe_hybrid', action_summary: 'Inspect controls', status: 'observed', detail: '' },
    ] });
    const running = renderAgentDrawer({ agentTask: active });
    expect(running).toContain('data-testid="agent-progress-card"');
    expect(running).toContain('role="progressbar"');
    expect(running).toContain('aria-valuenow="38"');
    expect(running).toContain('3 / 8');
    expect(running).toContain(active.current_phase);
    expect(running).toContain(COPY.remote.agent.channels(2, 1));
    expect(running).toContain(COPY.remote.agent.source[source]);
    expect(running).toContain('data-testid="agent-step-list"');
    expect(running.indexOf('Inspect controls')).toBeLessThan(running.indexOf('Click the tab'));

    const summary = agentReport({ source, status: 'interrupted_by_human', summary: 'Opened the settings window.' });
    const history = agentReport({ task_id: 'task-0', status: 'completed', summary: 'Reviewed display settings.' });
    const finished = renderAgentDrawer({ recentTasks: [summary, history] });
    expect(finished).toContain('data-testid="agent-summary-card"');
    expect(finished).toContain(COPY.remote.agent.status.interrupted_by_human);
    expect(finished).toContain(summary.summary);
    expect(finished).toContain(history.summary);
  });
});

it.each(['builtin_agent', 'external_agent'] as const)('renders the %s takeover banner and routes takeover through the viewport', (mode) => {
  withRemoteSession((controller, channels) => {
    const banner = vi.spyOn(agentComponents, 'RemoteAgentTakeoverBanner');
    vi.stubGlobal('window', { innerWidth: 1440, innerHeight: 900, clearTimeout: vi.fn() });
    try {
      const viewport = renderToStaticMarkup(createElement(RemoteViewport, {
        host: null, sessionState: 'connected', sessionController: controller, mediaStream: null, stats: null,
        remoteClipboardText: '', remoteClipboardNotice: null, defaultStreamConfig: { fps: 30, bitrate_kbps: 4000 },
        errorMessage: null, onGoDevices: vi.fn(), onDisconnect: vi.fn(),
      }));
      expect(viewport).toContain(COPY.remote.agent.title);
      const viewportProps = banner.mock.calls[0][0];
      expect(viewport).not.toContain('data-testid="agent-takeover-banner"');
      const props = {
        ...viewportProps,
        ownershipState: { ...agentOwnership(mode), active_task_id: 'task-1' },
        agentTask: agentReport({ source: mode }),
      };
      const element = RemoteAgentTakeoverBanner(props)!;
      const html = renderToStaticMarkup(element);
      expect(html).toContain('data-testid="agent-takeover-banner"');
      expect(html).toContain(COPY.remote.agent.ownership[mode]);
      expect(html).toContain('38%');
      expect(html).toContain(props.agentTask.current_phase);
      const takeoverButton = element.props.children[1];
      expect(takeoverButton.props['data-testid']).toBe('human-takeover-btn');
      takeoverButton.props.onClick();
      expect(channels.get(CONTROL_CHANNEL_LABEL)!.send.mock.calls.map(([data]) => JSON.parse(data))).toStrictEqual([
        { type: 'request_human_takeover' }, { type: 'release_all_keys' },
      ]);
    } finally {
      banner.mockRestore();
    }
  });
});

describe('mobile landscape remote layout & 1:1 relative cursor', () => {
  it('moves the trackpad cursor 1:1 with touch pixel displacement across normal and zoomed views', () => {
    const videoBox = { width: 800, height: 450 };
    const start = { x: 0.5, y: 0.5 };

    // 1x zoom, sensitivity 1.0: moving finger (+80px, -45px) moves normalized cursor (+0.1, -0.1) => exact (+80px, -45px) on screen.
    const step1 = computeTrackpadCursorStep(start, 80, -45, videoBox, 1, 1);
    expect(step1.x).toBeCloseTo(0.6, 6);
    expect(step1.y).toBeCloseTo(0.4, 6);

    // 2x zoom, sensitivity 1.0: displayed span doubles, so (+80px, +45px) moves normalized cursor (+0.05, +0.05) => still exact 1:1 on screen.
    const stepZoomed = computeTrackpadCursorStep(start, 80, 45, videoBox, 2, 1);
    expect(stepZoomed.x).toBeCloseTo(0.55, 6);
    expect(stepZoomed.y).toBeCloseTo(0.55, 6);

    // Clamps cleanly within [0, 1].
    const clamped = computeTrackpadCursorStep({ x: 0.98, y: 0.02 }, 500, -500, videoBox, 1, 1);
    expect(clamped).toEqual({ x: 1, y: 0 });
  });

  it('renders mobile landscape dock, floating mouse buttons, scroll track and always-visible cursor only on mobile controllers', () => {
    const sampleHost = {
      host_id: 'bjy',
      display_name: 'BJY',
      online: true,
      monitors: [{ index: 0, name: 'Primary', width: 2560, height: 1600, left: 0, top: 0, primary: true }],
      capabilities: { video_codecs: ['H264'], audio: true, clipboard: true, max_fps: 60 },
      bound_at_ms: 1,
      last_seen_ms: 2,
      active_session: true,
    };
    const baseProps: ComponentProps<typeof RemoteViewport> = {
      host: sampleHost,
      sessionState: 'connected',
      sessionController: null,
      mediaStream: null,
      stats: null,
      remoteClipboardText: '',
      remoteClipboardNotice: null,
      defaultStreamConfig: { fps: 30, bitrate_kbps: 4000, max_width: 1920 },
      errorMessage: null,
      onGoDevices: () => {},
      onDisconnect: () => {},
    };

    const mobileHtml = renderToStaticMarkup(
      createElement(RemoteViewport, { ...baseProps, autoLandscape: true, mobileController: true }),
    );
    expect(mobileHtml).toContain('data-testid="mobile-remote-shell"');
    expect(mobileHtml).toContain('data-testid="mobile-right-dock"');
    expect(mobileHtml).toContain('data-testid="mobile-dock-ops"');
    expect(mobileHtml).toContain('data-testid="mobile-dock-keyboard"');
    expect(mobileHtml).toContain('data-testid="mobile-dock-desktop"');
    expect(mobileHtml).toContain('data-testid="mobile-dock-taskview"');
    expect(mobileHtml).toContain('操作');
    expect(mobileHtml).toContain('键盘');
    expect(mobileHtml).toContain('显示桌面');
    expect(mobileHtml).toContain('展示所有窗口');
    expect(mobileHtml).toContain('data-testid="mobile-mouse-left"');
    expect(mobileHtml).toContain('data-testid="mobile-mouse-right"');
    expect(mobileHtml).toContain('data-testid="mobile-mouse-middle"');
    expect(mobileHtml).toContain('data-testid="mobile-scroll-track"');
    const cursorTag = mobileHtml.match(/<[^>]*data-testid="mobile-virtual-cursor"[^>]*>/)?.[0];
    expect(cursorTag).toContain('data-cursor-shape="default"');
    expect(mobileHtml).not.toContain('data-testid="right-click-mode-btn"');

    const desktopHtml = renderToStaticMarkup(
      createElement(RemoteViewport, { ...baseProps, autoLandscape: false, mobileController: false }),
    );
    expect(desktopHtml).toContain('data-testid="preset-smooth"');
    expect(desktopHtml).toContain('data-testid="right-click-mode-btn"');
    expect(desktopHtml).not.toContain('data-testid="mobile-right-dock"');
    expect(desktopHtml).not.toContain('data-testid="mobile-mouse-overlay"');
  });
});
