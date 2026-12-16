/** 覆盖 v0.8.0 移动端多点触控、沉浸鼠标手势、模式互斥、按键映射、命名宏与电脑全键盘的核心测试。 */

import { createElement, type ComponentProps } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, describe, expect, it, vi } from 'vitest';

import {
  BUILTIN_KEY_MAPPING_PROFILES,
  KEY_MAPPING_SCHEMA_VERSION,
  computeJoystickActiveKeys,
  computeWheelSectorIndex,
  createDefaultKeyMappingProfiles,
  exportKeyMappingProfileJson,
  importKeyMappingProfileJson,
  loadKeyMappingProfiles,
  restoreDefaultKeyMappingProfiles,
  sanitizeKeyMappingProfile,
  saveKeyMappingProfiles,
} from '../components/remote/MobileKeyMapping';
import { MobileKeyMappingOverlay } from '../components/remote/MobileKeyMappingOverlay';
import {
  DEFAULT_NAMED_SHORTCUTS,
  deleteNamedShortcut,
  executeNamedShortcut,
  formatKeyCodesSummary,
  loadNamedShortcuts,
  parseKeyCodesExpression,
  restoreDefaultNamedShortcuts,
  saveNamedShortcuts,
  upsertNamedShortcut,
  type NamedRemoteShortcut,
} from '../components/remote/MobileMacros';
import { MobilePcKeyboard } from '../components/remote/MobilePcKeyboard';
import { MobileRemotePanels, MobileTelemetryPill } from '../components/remote/MobileRemoteControls';
import {
  InertialScrollController,
  buildNormalizedTouchPoints,
  computeAdaptivePointerDelta,
  shouldStartTapDrag,
  stepInertialScroll,
  updateScrollVelocity,
} from '../components/remote/MobileTouchGestures';
import { RemoteDrawers, type RemoteDrawersProps } from '../components/remote/RemoteDrawers';
import { RemoteViewport } from '../components/remote/RemoteViewport';
import { COPY } from '../copy/zhCN';
import { getNativeAndroidDeviceTierInfo, triggerMobileHaptic } from '../desktop/tauriBridge';
import {
  detectClientPlatformHint,
  getUnsupportedProfileReason,
  type ClientMediaCapabilities,
} from '../media/MediaCodecProbe';
import {
  CONTROL_CHANNEL_LABEL,
  MAX_TOUCH_POINTS,
  MOBILE_CELLULAR_DEFAULT_STREAM_CONFIG,
  MOBILE_WIFI_DEFAULT_STREAM_CONFIG,
  POINTER_CHANNEL_LABEL,
  createDefaultClientSettings,
  createDefaultMobileControlPrefs,
  createDefaultRemoteInputPreferences,
  detectMobileNetworkKind,
  loadMobileControlPrefs,
  migrateClientSettingsV1ToV2,
  resolveDefaultStreamConfig,
  saveMobileControlPrefs,
} from '../protocol/messages';
import { resolveClampedStreamDisplay } from '../components/remote/RemoteInputMath';
import { RemoteSessionController } from '../rtc/remoteSession';

function createMemoryStorage() {
  const store = new Map<string, string>();
  return {
    getItem: (key: string) => store.get(key) ?? null,
    setItem: (key: string, value: string) => {
      store.set(key, value);
    },
    removeItem: (key: string) => {
      store.delete(key);
    },
    clear: () => {
      store.clear();
    },
  };
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe('v0.8.0 MobileControlPrefs persistence & legacy touchMode migration', () => {
  it('loads defaults and migrates legacy tablet_touch and direct touchMode cleanly to trackpad', () => {
    const storage = createMemoryStorage();
    const defaults = loadMobileControlPrefs(storage);
    expect(defaults).toEqual(createDefaultMobileControlPrefs());

    // Legacy tablet_touch persists from older versions -> safely migrates to trackpad while keeping keyMappingEnabled.
    storage.setItem(
      'telekin.mobileControl.v1',
      JSON.stringify({
        touchMode: 'tablet_touch',
        keyMappingEnabled: true,
        keyMappingOpacity: 2.5,
        adaptivePointerCurve: false,
        inertialScroll: false,
      }),
    );

    const loaded = loadMobileControlPrefs(storage);
    expect(loaded.touchMode).toBe('trackpad');
    expect(loaded.keyMappingEnabled).toBe(true);
    expect(loaded.keyMappingOpacity).toBe(0.95);
    expect(loaded.adaptivePointerCurve).toBe(false);
    expect(loaded.inertialScroll).toBe(false);

    // Legacy direct touchMode also migrates cleanly to trackpad.
    storage.setItem(
      'telekin.mobileControl.v1',
      JSON.stringify({
        touchMode: 'direct',
        keyMappingEnabled: false,
      }),
    );
    expect(loadMobileControlPrefs(storage).touchMode).toBe('trackpad');

    saveMobileControlPrefs({ ...loaded, touchMode: 'immersive', keyMappingEnabled: true }, storage);
    const reloaded = loadMobileControlPrefs(storage);
    expect(reloaded.touchMode).toBe('immersive');
    expect(reloaded.keyMappingEnabled).toBe(true);
  });
});

describe('v0.8.0 MobileTouchGestures (adaptive curve, inertial scroll, tap-drag, multi-touch normalization)', () => {
  it('applies precision damping on slow movement, linear 1:1 on normal, and acceleration on fast flicks', () => {
    const slow = computeAdaptivePointerDelta(1, 0, 20, true); // 0.05 px/ms
    expect(slow.gain).toBeGreaterThanOrEqual(0.62);
    expect(slow.gain).toBeLessThan(1.0);
    expect(slow.dx).toBeCloseTo(slow.gain, 6);

    const normal = computeAdaptivePointerDelta(8, 0, 16, true); // 0.5 px/ms
    expect(normal.gain).toBe(1);
    expect(normal.dx).toBe(8);

    const fast = computeAdaptivePointerDelta(40, 0, 16, true); // 2.5 px/ms
    expect(fast.gain).toBeCloseTo(1.85, 2);
    expect(fast.dx).toBeCloseTo(40 * fast.gain, 5);

    const disabled = computeAdaptivePointerDelta(1, 0, 20, false);
    expect(disabled).toEqual({ dx: 1, dy: 0, gain: 1 });

    const invalid = computeAdaptivePointerDelta(Number.NaN, 5, 16, true);
    expect(invalid).toEqual({ dx: 0, dy: 5, gain: 1 });
  });

  it('tracks EMA scroll velocity and decays smoothly to rest with InertialScrollController', () => {
    let vel = { vx: 0, vy: 0 };
    vel = updateScrollVelocity(vel, 0, 24, 16);
    expect(vel.vy).toBeGreaterThan(0);

    const step1 = stepInertialScroll({ vx: 0, vy: 1.0 }, 16, 0.9, 0.05);
    expect(step1.active).toBe(true);
    expect(step1.deltaY).toBeCloseTo(16, 5);
    expect(step1.nextVelocity.vy).toBeCloseTo(0.9, 5);

    const stopped = stepInertialScroll({ vx: 0, vy: 0.02 }, 16, 0.9, 0.05);
    expect(stopped.active).toBe(false);
    expect(stopped.deltaY).toBe(0);

    // Exercise rAF driver cleanly with stubbed animation frames.
    const callbacks = new Map<number, FrameRequestCallback>();
    let nextId = 1;
    vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => {
      const id = nextId++;
      callbacks.set(id, cb);
      return id;
    });
    vi.stubGlobal('cancelAnimationFrame', (id: number) => {
      callbacks.delete(id);
    });

    const wheelEvents: Array<[number, number]> = [];
    const controller = new InertialScrollController((dx, dy) => wheelEvents.push([dx, dy]));
    controller.feed(0, 32, 100);
    controller.feed(0, 32, 116);
    controller.release(true);
    expect(controller.isActive()).toBe(true);

    const firstCb = [...callbacks.values()][0];
    callbacks.clear();
    firstCb(132);
    expect(wheelEvents.length).toBe(1);
    expect(wheelEvents[0][1]).toBeGreaterThan(0);

    controller.cancel();
    expect(controller.isActive()).toBe(false);
  });

  it('recognizes tap-and-hold drag within time & distance thresholds', () => {
    const memory = { lastTapAtMs: 1000, lastTapPoint: { x: 200, y: 150 } };
    expect(shouldStartTapDrag(memory, { x: 212, y: 158 }, 1180)).toBe(true);
    expect(shouldStartTapDrag(memory, { x: 260, y: 150 }, 1180)).toBe(false);
    expect(shouldStartTapDrag(memory, { x: 205, y: 152 }, 1400)).toBe(false);
    expect(shouldStartTapDrag(null, { x: 200, y: 150 }, 1100)).toBe(false);
  });

  it('builds deduplicated normalized multi-touch frames capped at MAX_TOUCH_POINTS', () => {
    const samples = Array.from({ length: 14 }, (_, idx) => ({
      identifier: idx === 1 ? 0 : idx, // duplicate id 0
      clientX: idx * 10,
      clientY: idx * 5,
      force: idx === 0 ? 1.5 : 0.4,
      radiusX: 250,
      radiusY: 12,
    }));
    const points = buildNormalizedTouchPoints(samples, (cx, cy) => ({ x: cx / 100, y: cy / 100 }));
    expect(points.length).toBe(MAX_TOUCH_POINTS);
    expect(points[0]).toEqual({ id: 0, x: 0, y: 0, pressure: 1, radius_x: 200, radius_y: 12 });
    expect(new Set(points.map((p) => p.id)).size).toBe(MAX_TOUCH_POINTS);
  });

  it('filters invalid touch samples, clamps out-of-range coordinates/radii, and guards stale or disabled inertial release', () => {
    const normalized = buildNormalizedTouchPoints(
      [
        { identifier: Number.NaN, clientX: 10, clientY: 10 },
        { identifier: 2.9, clientX: -50, clientY: 250, force: 0, radiusX: -4, radiusY: 999 },
        { identifier: 3, clientX: Number.POSITIVE_INFINITY, clientY: 20 },
      ],
      (cx, cy) => ({ x: cx / 100, y: cy / 100 }),
    );
    expect(normalized).toEqual([{ id: 2, x: 0, y: 1, radius_x: 0, radius_y: 200 }]);

    // Reject negative elapsed timestamps and non-finite coordinates for tap-drag.
    const memory = { lastTapAtMs: 1000, lastTapPoint: { x: 100, y: 100 } };
    expect(shouldStartTapDrag(memory, { x: 100, y: 100 }, 999)).toBe(false);
    expect(shouldStartTapDrag(memory, { x: Number.NaN, y: 100 }, 1100)).toBe(false);
    expect(shouldStartTapDrag(memory, { x: 128, y: 100 }, 1280)).toBe(true);

    // InertialScrollController stays inactive when disabled or when velocity is below threshold after stale feed reset.
    const onWheel = vi.fn();
    const controller = new InertialScrollController(onWheel);
    controller.feed(0, 40, 100);
    controller.release(false);
    expect(controller.isActive()).toBe(false);

    controller.feed(0, 40, 100);
    controller.feed(0, 0.1, 400); // > 120ms stale gap resets previous velocity
    controller.release(true);
    expect(controller.isActive()).toBe(false);
    expect(onWheel).not.toHaveBeenCalled();
  });
});

describe('v0.8.0 RemoteSessionController multi-touch channel routing', () => {
  it('routes touch_move over unreliable pointer channel and down/up/cancel over reliable control channel', () => {
    const sent = new Map<string, string[]>();
    class FakeDataChannel {
      public readonly label: string;
      public readyState: RTCDataChannelState = 'open';
      public bufferedAmount = 0;
      public binaryType = 'arraybuffer';
      public onopen: (() => void) | null = null;
      public onmessage: ((ev: MessageEvent) => void) | null = null;
      public onbufferedamountlow: (() => void) | null = null;
      constructor(label: string) {
        this.label = label;
        sent.set(label, []);
      }
      send(data: string | ArrayBuffer | ArrayBufferView) {
        if (typeof data === 'string') sent.get(this.label)?.push(data);
      }
      close() {
        this.readyState = 'closed';
      }
    }
    class FakePeerConnection {
      public connectionState: RTCPeerConnectionState = 'connected';
      public iceConnectionState: RTCIceConnectionState = 'connected';
      public onicecandidate: ((ev: RTCPeerConnectionIceEvent) => void) | null = null;
      public ontrack: ((ev: RTCTrackEvent) => void) | null = null;
      public onconnectionstatechange: (() => void) | null = null;
      public oniceconnectionstatechange: (() => void) | null = null;
      addTransceiver() {
        return {};
      }
      createDataChannel(label: string) {
        return new FakeDataChannel(label);
      }
      close() {}
    }
    vi.stubGlobal('MediaStream', class {});
    vi.stubGlobal('RTCPeerConnection', FakePeerConnection);

    const controller = new RemoteSessionController('sess-touch', [], {
      onSendOffer: () => {},
      onSendIceCandidate: () => {},
      onMediaStream: () => {},
      onStats: () => {},
      onClipboardFromHost: () => {},
      onDataChannelReady: () => {},
      onConnectionClosed: () => {},
    });

    const p1 = { id: 1, x: 0.2, y: 0.3, pressure: 0.8 };
    const p2 = { id: 2, x: 0.8, y: 0.7 };
    expect(controller.sendTouchEvent('down', [p1, p2])).toBe(true);
    controller.sendTouchMove([p1, p2]);
    expect(controller.sendTouchEvent('move', [p1])).toBe(true);
    expect(controller.sendTouchEvent('up', [p2])).toBe(true);
    expect(controller.sendTouchEvent('cancel', [])).toBe(true);

    const pointerMsgs = (sent.get(POINTER_CHANNEL_LABEL) ?? []).map((raw) => JSON.parse(raw));
    const controlMsgs = (sent.get(CONTROL_CHANNEL_LABEL) ?? []).map((raw) => JSON.parse(raw));

    expect(pointerMsgs).toHaveLength(2);
    expect(pointerMsgs[0].type).toBe('touch_move');
    expect(pointerMsgs[0].points).toHaveLength(2);
    expect(pointerMsgs[1].seq).toBeGreaterThan(pointerMsgs[0].seq);

    expect(controlMsgs.map((m) => [m.type, m.phase])).toEqual([
      ['touch_event', 'down'],
      ['touch_event', 'up'],
      ['touch_event', 'cancel'],
    ]);
    expect(controlMsgs[2].points).toEqual([]);
    controller.dispose();
  });
});

describe('v0.8.0 MediaCodecProbe platform hint & capability gate reasons', () => {
  it('classifies Android WebView, mobile web, and desktop user agents and explains unsupported profiles', () => {
    expect(
      detectClientPlatformHint(
        'Mozilla/5.0 (Linux; Android 15; Pixel 9 Build/TEST; wv) AppleWebKit/537.36 Chrome/130.0 Mobile Safari/537.36',
      ),
    ).toBe('android_webview');
    expect(
      detectClientPlatformHint('Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) Mobile/15E148'),
    ).toBe('mobile_web');
    expect(detectClientPlatformHint('Mozilla/5.0 (Windows NT 10.0; Win64; x64) Chrome/132.0.0.0')).toBe('desktop');

    const noWebCodecs: ClientMediaCapabilities = {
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
    expect(getUnsupportedProfileReason(noWebCodecs, 'h264', 'yuv420', 'bit8')).toBeNull();
    expect(getUnsupportedProfileReason(noWebCodecs, 'h265', 'yuv420', 'bit8')).toContain('WebCodecs');

    const partialCaps: ClientMediaCapabilities = { ...noWebCodecs, webCodecsAvailable: true };
    expect(getUnsupportedProfileReason(partialCaps, 'h264', 'yuv444', 'bit8')).toContain('4:4:4');
    expect(getUnsupportedProfileReason(partialCaps, 'h265', 'yuv420', 'bit10_hdr10')).toContain('HDR10');
    expect(getUnsupportedProfileReason(partialCaps, 'av1', 'yuv420', 'bit8')).toContain('AV1');
  });
});

describe('v0.8.0 MobileKeyMapping domain, joystick 8-way math, radial wheel & JSON I/O', () => {
  it('computes 8-way virtual joystick active keys with deadzone and radial wheel sectors', () => {
    const bindings = { upCode: 'KeyW', downCode: 'KeyS', leftCode: 'KeyA', rightCode: 'KeyD' };
    expect(computeJoystickActiveKeys(5, 5, 60, 0.2, bindings)).toEqual([]);
    expect(computeJoystickActiveKeys(0, -50, 60, 0.2, bindings)).toEqual(['KeyW']);
    expect(computeJoystickActiveKeys(50, -50, 60, 0.2, bindings)).toEqual(['KeyW', 'KeyD']);
    expect(computeJoystickActiveKeys(-50, 50, 60, 0.2, bindings)).toEqual(['KeyS', 'KeyA']);
    expect(computeJoystickActiveKeys(50, 0, 60, 0.2, bindings)).toEqual(['KeyD']);

    expect(computeWheelSectorIndex(0, 0, 4, 24)).toBe(-1); // center cancel
    expect(computeWheelSectorIndex(0, -40, 4, 24)).toBe(0); // top
    expect(computeWheelSectorIndex(40, 0, 4, 24)).toBe(1); // right
    expect(computeWheelSectorIndex(0, 40, 4, 24)).toBe(2); // bottom
    expect(computeWheelSectorIndex(-40, 0, 4, 24)).toBe(3); // left
  });

  it('persists, restores, exports, and validates imported JSON key mapping profiles', () => {
    expect(BUILTIN_KEY_MAPPING_PROFILES.length).toBe(3);
    const storage = createMemoryStorage();
    const defaults = loadKeyMappingProfiles(storage);
    expect(defaults.map((p) => p.id)).toEqual(createDefaultKeyMappingProfiles().map((p) => p.id));

    const exported = exportKeyMappingProfileJson(defaults[0]);
    const parsedEnvelope = JSON.parse(exported);
    expect(parsedEnvelope.schemaVersion).toBe(KEY_MAPPING_SCHEMA_VERSION);

    const imported = importKeyMappingProfileJson(exported);
    expect(imported.ok).toBe(true);
    if (imported.ok) {
      expect(imported.profile.controls.length).toBe(defaults[0].controls.length);
      saveKeyMappingProfiles([imported.profile], storage);
      expect(loadKeyMappingProfiles(storage)).toHaveLength(1);
    }

    const restored = restoreDefaultKeyMappingProfiles(storage);
    expect(restored).toHaveLength(3);

    expect(importKeyMappingProfileJson('{not json').ok).toBe(false);
    expect(importKeyMappingProfileJson(JSON.stringify({ id: 'bad', name: 'Empty', controls: [] })).ok).toBe(false);

    // Coordinate & opacity clamping during sanitization.
    const clamped = sanitizeKeyMappingProfile({
      id: 'custom-clamp',
      name: 'Clamp',
      opacity: 5,
      controls: [
        {
          kind: 'button',
          id: 'b1',
          label: 'Jump',
          x: -1,
          y: 2,
          size: 999,
          action: { type: 'key', code: 'Space', hold: true },
        },
      ],
    });
    expect(clamped).not.toBeNull();
    expect(clamped?.opacity).toBe(0.95);
    expect(clamped?.controls[0].x).toBe(0.05);
    expect(clamped?.controls[0].y).toBe(0.95);
    expect(clamped?.controls[0].size).toBe(180);
  });
});

describe('v0.8.0 MobileMacros named shortcuts, expression parsing & abortable macro runner', () => {
  it('parses and formats key expressions and supports CRUD + restore defaults', () => {
    expect(parseKeyCodesExpression('Ctrl+Shift+S')).toEqual(['ControlLeft', 'ShiftLeft', 'KeyS']);
    expect(parseKeyCodesExpression('Alt+F4')).toEqual(['AltLeft', 'F4']);
    expect(parseKeyCodesExpression('Win+D')).toEqual(['MetaLeft', 'KeyD']);
    expect(formatKeyCodesSummary(['ControlLeft', 'ShiftLeft', 'Escape'])).toBe('Ctrl+Shift+Esc');

    const storage = createMemoryStorage();
    const initial = loadNamedShortcuts(storage);
    expect(initial.length).toBe(DEFAULT_NAMED_SHORTCUTS.length);

    const custom: NamedRemoteShortcut = {
      id: 'custom-save',
      name: '一键保存',
      kind: 'shortcut',
      codes: ['ControlLeft', 'KeyS'],
    };
    const upserted = upsertNamedShortcut(initial, custom);
    expect(upserted.ok).toBe(true);
    if (upserted.ok) {
      saveNamedShortcuts(upserted.items, storage);
      expect(loadNamedShortcuts(storage).some((item) => item.id === 'custom-save')).toBe(true);
      const afterDelete = deleteNamedShortcut(upserted.items, 'custom-save');
      expect(afterDelete.some((item) => item.id === 'custom-save')).toBe(false);
    }

    const restored = restoreDefaultNamedShortcuts(storage);
    expect(restored.length).toBe(DEFAULT_NAMED_SHORTCUTS.length);
  });

  it('executes multi-step macros sequentially and calls releaseAllKeys on mid-run abort', async () => {
    const events: string[] = [];
    const macro: NamedRemoteShortcut = {
      id: 'macro-test',
      name: '测试宏',
      kind: 'macro',
      steps: [
        { kind: 'shortcut', codes: ['ControlLeft', 'KeyA'], delayMs: 20 },
        { kind: 'text', text: 'hello', delayMs: 20 },
        { kind: 'key', code: 'Enter', delayMs: 0 },
      ],
    };

    const done = await executeNamedShortcut(macro, {
      sendKeyEvent: (code, pressed) => events.push(`key:${code}:${pressed ? 'dn' : 'up'}`),
      sendShortcut: (codes) => events.push(`sc:${codes.join('+')}`),
      sendTextInput: (text) => events.push(`txt:${text}`),
      wait: async () => {},
    });
    expect(done).toEqual({ completed: true, stepsExecuted: 3 });
    expect(events).toEqual(['sc:ControlLeft+KeyA', 'txt:hello', 'key:Enter:dn', 'key:Enter:up']);

    // Abort mid-run during wait and confirm releaseAllKeys is invoked.
    const abortCtrl = new AbortController();
    let released = false;
    const aborted = await executeNamedShortcut(
      macro,
      {
        sendKeyEvent: () => {},
        sendShortcut: () => {},
        sendTextInput: () => {},
        releaseAllKeys: () => {
          released = true;
        },
        wait: async () => {
          abortCtrl.abort();
        },
      },
      abortCtrl.signal,
    );
    expect(aborted).toEqual({ completed: false, stepsExecuted: 1 });
    expect(released).toBe(true);
  });
});

describe('v0.8.0 Android bridge haptics & device tier helpers', () => {
  it('prefers native TelekinAndroid haptics and falls back to navigator.vibrate safely', () => {
    const nativeHaptic = vi.fn();
    vi.stubGlobal('window', {
      TelekinAndroid: {
        performHapticFeedback: nativeHaptic,
        getDeviceTierInfo: () => JSON.stringify({ sdkInt: 35, isTablet: true, maxTouchPoints: 10 }),
      },
    });
    expect(triggerMobileHaptic('heavy', true)).toBe(true);
    expect(nativeHaptic).toHaveBeenCalledWith('heavy');
    expect(triggerMobileHaptic('click', false)).toBe(false);
    expect(getNativeAndroidDeviceTierInfo()).toEqual({ sdkInt: 35, isTablet: true, maxTouchPoints: 10 });

    const vibrate = vi.fn(() => true);
    vi.stubGlobal('window', {});
    vi.stubGlobal('navigator', { vibrate });
    expect(triggerMobileHaptic('tick', true)).toBe(true);
    expect(vibrate).toHaveBeenCalledWith(10);
  });
});

describe('v0.8.0 UI component rendering (mobile telemetry, 2 touch modes, conflict banner, keymapping, PC keyboard)', () => {
  const sampleHost = {
    host_id: 'win-box',
    display_name: 'Workstation',
    online: true,
    monitors: [{ index: 0, name: 'Primary', width: 2560, height: 1440, left: 0, top: 0, primary: true }],
    capabilities: { video_codecs: ['H264'], audio: true, clipboard: true, max_fps: 60 },
    bound_at_ms: 1,
    last_seen_ms: 2,
    active_session: true,
  };

  it('renders mobile telemetry pill and 5-button mobile right dock including key mapping shortcut', () => {
    const props: ComponentProps<typeof RemoteViewport> = {
      host: sampleHost,
      sessionState: 'connected',
      sessionController: null,
      mediaStream: null,
      stats: {
        connectionState: 'connected',
        iceState: 'connected',
        icePath: 'host',
        rttMs: 18,
        videoFps: 60,
        videoWidth: 1920,
        videoHeight: 1080,
        bitrateKbps: 6000,
        packetsLost: 0,
        packetsLostDelta: 0,
        hostTelemetry: null,
      },
      remoteClipboardText: '',
      remoteClipboardNotice: null,
      defaultStreamConfig: { fps: 60, bitrate_kbps: 6000, max_width: 1920 },
      errorMessage: null,
      autoLandscape: true,
      mobileController: true,
      onGoDevices: () => {},
      onDisconnect: () => {},
    };
    const html = renderToStaticMarkup(createElement(RemoteViewport, props));
    expect(html).toContain('data-testid="mobile-telemetry-pill"');
    expect(html).toContain('18ms');
    expect(html).toContain('60 FPS');
    expect(html).toContain('data-testid="mobile-dock-keymapping"');

    const pillHtml = renderToStaticMarkup(
      createElement(MobileTelemetryPill, {
        visible: true,
        sessionState: 'connected',
        stats: props.stats,
        touchMode: 'immersive',
        keyMappingEnabled: false,
        onOpenOps: () => {},
      }),
    );
    expect(pillHtml).toContain(COPY.remote.mobileDock.touchModeImmersive);
  });

  it('renders MobileRemotePanels with only immersive & trackpad modes, conflict banner, key mapping card, and named shortcuts', () => {
    const opsHtml = renderToStaticMarkup(
      createElement(MobileRemotePanels, {
        activePanel: 'ops',
        onClose: () => {},
        host: sampleHost,
        sessionState: 'connected',
        stats: null,
        monitorIndex: 0,
        activePreset: 'balanced',
        touchMode: 'trackpad',
        onTouchModeChange: () => {},
        showFloatingMouse: true,
        onToggleFloatingMouse: () => {},
        showTelemetryPill: true,
        onToggleTelemetryPill: () => {},
        adaptivePointerCurve: true,
        onToggleAdaptivePointerCurve: () => {},
        inertialScroll: true,
        onToggleInertialScroll: () => {},
        hapticFeedback: true,
        onToggleHapticFeedback: () => {},
        modeConflictNotice: {
          message: COPY.remote.secondScreenModeConflictKeyMap,
          resolutionLabel: COPY.remote.secondScreenExitAndEnableKeyMap,
          onResolve: () => {},
        },
        keyMappingEnabled: false,
        onToggleKeyMapping: () => {},
        keyMappingProfiles: BUILTIN_KEY_MAPPING_PROFILES,
        activeKeyMappingProfileId: 'preset-fps-action',
        onSelectKeyMappingProfile: () => {},
        keyMappingOpacity: 0.72,
        onKeyMappingOpacityChange: () => {},
        onOpenKeyMappingEditor: () => {},
        audioMuted: false,
        onAudioToggle: () => {},
        privacyActive: false,
        inputPrefs: createDefaultRemoteInputPreferences(),
        onInputPrefChange: () => {},
        onMonitorSelect: () => {},
        onPresetSelect: () => {},
        onRequestKeyframe: () => {},
        onOpenDrawer: () => {},
        onGoDevices: () => {},
        onDisconnect: () => {},
        stickyModifiers: new Set<string>(),
        onToggleStickyModifier: () => {},
        onSendShortcut: () => {},
        onSendSas: () => {},
        onReleaseInputs: () => {},
        mobileTextDraft: '',
        onMobileTextDraftChange: () => {},
        onDirectTextSubmit: () => {},
        onMobilePasteText: () => {},
      }),
    );
    expect(opsHtml).toContain('data-testid="mobile-touch-mode-immersive"');
    expect(opsHtml).toContain('data-testid="mobile-touch-mode-trackpad"');
    expect(opsHtml).not.toContain('data-testid="mobile-touch-mode-direct"');
    expect(opsHtml).not.toContain('data-testid="mobile-touch-mode-tablet_touch"');
    expect(opsHtml).not.toContain('data-testid="mobile-multitouch-status"');
    expect(opsHtml).toContain('data-testid="mobile-mode-conflict-banner"');
    expect(opsHtml).toContain('data-testid="mobile-mode-conflict-resolve"');
    expect(opsHtml).toContain('data-testid="mobile-keymapping-card"');
    expect(opsHtml).toContain('data-testid="mobile-adaptive-curve-toggle"');
    expect(opsHtml).toContain('data-testid="mobile-inertial-scroll-toggle"');

    const kbHtml = renderToStaticMarkup(
      createElement(MobileRemotePanels, {
        activePanel: 'keyboard',
        onClose: () => {},
        host: sampleHost,
        sessionState: 'connected',
        stats: null,
        monitorIndex: 0,
        activePreset: 'balanced',
        touchMode: 'immersive',
        onTouchModeChange: () => {},
        showFloatingMouse: true,
        onToggleFloatingMouse: () => {},
        audioMuted: false,
        onAudioToggle: () => {},
        privacyActive: false,
        inputPrefs: createDefaultRemoteInputPreferences(),
        onInputPrefChange: () => {},
        onMonitorSelect: () => {},
        onPresetSelect: () => {},
        onRequestKeyframe: () => {},
        onOpenDrawer: () => {},
        onGoDevices: () => {},
        onDisconnect: () => {},
        stickyModifiers: new Set(['ControlLeft']),
        onToggleStickyModifier: () => {},
        onSendShortcut: () => {},
        onSendSas: () => {},
        onReleaseInputs: () => {},
        mobileTextDraft: '',
        onMobileTextDraftChange: () => {},
        onDirectTextSubmit: () => {},
        onMobilePasteText: () => {},
        namedShortcuts: DEFAULT_NAMED_SHORTCUTS,
        onTriggerNamedShortcut: () => {},
        onUpsertNamedShortcut: () => ({ ok: true as const }),
        onDeleteNamedShortcut: () => {},
        onRestoreNamedShortcuts: () => {},
        onOpenFloatingPcKeyboard: () => {},
      }),
    );
    expect(kbHtml).toContain('data-testid="mobile-kb-tab-shortcuts"');
    expect(kbHtml).toContain('data-testid="mobile-kb-tab-pc"');
    expect(kbHtml).toContain('data-testid="mobile-kb-dock-floating"');
    expect(kbHtml).toContain('data-testid="named-shortcuts-section"');
    expect(kbHtml).toContain('全选并复制（宏）');
  });

  it('renders MobileKeyMappingOverlay in play and edit modes and MobilePcKeyboard in floating variant', () => {
    const profile = BUILTIN_KEY_MAPPING_PROFILES[0];
    const playHtml = renderToStaticMarkup(
      createElement(MobileKeyMappingOverlay, {
        enabled: true,
        editMode: false,
        profile,
        opacity: 0.72,
        hapticEnabled: true,
        onKeyEvent: () => {},
        onShortcut: () => {},
        onMouseButtonChange: () => {},
        onUpdateProfile: () => {},
        onOpacityChange: () => {},
        onExitEditMode: () => {},
        onRestoreDefaults: () => {},
      }),
    );
    expect(playHtml).toContain('data-testid="mobile-keymapping-overlay"');
    expect(playHtml).toContain(`data-testid="keymapping-control-${profile.controls[0].id}"`);
    expect(playHtml).not.toContain('data-testid="keymapping-edit-toolbar"');

    const editHtml = renderToStaticMarkup(
      createElement(MobileKeyMappingOverlay, {
        enabled: true,
        editMode: true,
        profile,
        opacity: 0.72,
        hapticEnabled: true,
        onKeyEvent: () => {},
        onShortcut: () => {},
        onMouseButtonChange: () => {},
        onUpdateProfile: () => {},
        onOpacityChange: () => {},
        onExitEditMode: () => {},
        onRestoreDefaults: () => {},
      }),
    );
    expect(editHtml).toContain('data-testid="keymapping-edit-toolbar"');
    expect(editHtml).toContain('data-testid="keymapping-edit-save"');

    const pcKbHtml = renderToStaticMarkup(
      createElement(MobilePcKeyboard, {
        variant: 'floating',
        stickyModifiers: new Set(['ControlLeft']),
        onToggleStickyModifier: () => {},
        onKeyEvent: () => {},
        onReleaseInputs: () => {},
        onClose: () => {},
      }),
    );
    expect(pcKbHtml).toContain('data-testid="mobile-pc-keyboard"');
    expect(pcKbHtml).toContain('data-testid="mobile-pc-keyboard-close"');
    expect(pcKbHtml).toContain('data-code="F12"');
    expect(pcKbHtml).toContain('data-code="ControlLeft"');
    expect(pcKbHtml).toContain('data-active="true"');
  });

  it('renders capability gate notice in QualityDrawer and shared named shortcuts in ShortcutsDrawer', () => {
    const baseDrawerProps: Omit<RemoteDrawersProps, 'activeDrawer'> = {
      clipboard: {
        remoteClipboardNotice: null,
        clipboardStatus: null,
        clipboardDraft: '',
        setClipboardDraft: () => {},
        handlePushClipboard: () => {},
        handleCopyLocal: () => {},
        handleReadLocalAndPush: () => {},
      },
      quality: {
        host: sampleHost,
        fps: 60,
        setFps: () => {},
        bitrateKbps: 6000,
        setBitrateKbps: () => {},
        maxWidth: 1920,
        setMaxWidth: () => {},
        monitorIndex: 0,
        setMonitorDraft: () => {},
        audioVolume: 0.8,
        setAudioVolume: () => {},
        useWebCodecsCanvas: false,
        codec: 'h265',
        setCodec: () => {},
        chroma: 'yuv420',
        setChroma: () => {},
        colorDepth: 'bit10_hdr10',
        setColorDepth: () => {},
        clientMediaCaps: {
          webCodecsAvailable: false,
          h264_420: true,
          h264_444: false,
          h265_8bit: false,
          h265_hdr10: false,
          av1_8bit: false,
          av1_10bit: false,
          displayHdr: false,
          displayP3: false,
        },
        displayMode: '1920x1080@60',
        setDisplayMode: () => {},
        sendDisplayCommand: () => {},
        onMatchClientResolution: () => {},
        inputPrefs: createDefaultRemoteInputPreferences(),
        onInputPrefChange: () => {},
        handleApplyQuality: () => {},
      },
      shortcuts: {
        sendShortcut: () => {},
        releaseInputs: () => {},
        handleSyncLockKeys: () => {},
        handleResetInput: () => {},
        handleSendSas: () => {},
        privacyActive: false,
        togglePrivacy: () => {},
        featureNotice: null,
        mobileTextDraft: '',
        setMobileTextDraft: () => {},
        handleDirectText: () => {},
        handleMobilePasteText: () => {},
        namedShortcuts: DEFAULT_NAMED_SHORTCUTS,
        onTriggerNamedShortcut: () => {},
        onUpsertNamedShortcut: () => ({ ok: true as const }),
        onDeleteNamedShortcut: () => {},
        onRestoreNamedShortcuts: () => {},
      },
      files: {
        connected: true,
        items: [],
        conflictPolicy: 'rename',
        onConflictPolicyChange: () => {},
        onSendFiles: () => {},
        onCancelTransfer: () => {},
        onClearFinished: () => {},
      },
      agent: {
        connected: true,
        ownershipState: null,
        agentTask: null,
        recentTasks: [],
        monitorIndex: 0,
        onHumanTakeover: () => {},
        onStart: () => true,
        onCancel: () => true,
        onSetExternalAllowed: () => true,
      },
    };

    const qualityHtml = renderToStaticMarkup(
      createElement(RemoteDrawers, { ...baseDrawerProps, activeDrawer: 'quality' }),
    );
    expect(qualityHtml).toContain('data-testid="codec-capability-gate-notice"');

    const shortcutsHtml = renderToStaticMarkup(
      createElement(RemoteDrawers, { ...baseDrawerProps, activeDrawer: 'shortcuts' }),
    );
    expect(shortcutsHtml).toContain('data-testid="named-shortcuts-section"');
  });

  it('resolves mobile Wi-Fi/cellular/unknown defaults and renders decoupled mobile quality controls & 4K30 clamp echo', () => {
    const defaults = createDefaultClientSettings();
    expect(detectMobileNetworkKind({ type: 'wifi' })).toBe('wifi');
    expect(detectMobileNetworkKind({ type: 'cellular' })).toBe('cellular');
    expect(detectMobileNetworkKind(undefined)).toBe('unknown');

    expect(resolveDefaultStreamConfig(defaults, true, 'wifi')).toEqual(MOBILE_WIFI_DEFAULT_STREAM_CONFIG);
    expect(resolveDefaultStreamConfig(defaults, true, 'cellular')).toEqual(MOBILE_CELLULAR_DEFAULT_STREAM_CONFIG);
    expect(resolveDefaultStreamConfig(defaults, true, 'unknown')).toEqual({
      quality_tier: 'hd',
      fps: 30,
      bitrate_kbps: 4500,
      max_width: 1920,
    });

    // Mobile v1 default (60/3000/1280) migrates cleanly by network kind
    const migratedWifi = migrateClientSettingsV1ToV2(
      { defaultFps: 60, defaultBitrateKbps: 3000, defaultMaxWidth: 1280 },
      { isMobileClient: true, mobileNetworkKind: 'wifi' },
    );
    expect(migratedWifi).toMatchObject({
      streamConfigVersion: 2,
      streamConfigCustomized: false,
      defaultQualityTier: 'hd',
      defaultFps: 60,
      defaultBitrateKbps: 7300,
      defaultMaxWidth: 1920,
    });

    const clamp4k30 = resolveClampedStreamDisplay(
      { qualityTier: 'native', fps: 60, maxWidth: 0 },
      { deviceMaxWidth: 3840, deviceMaxFps: 30 },
    );
    expect(clamp4k30.effectiveFps).toBe(30);
    expect(clamp4k30.fpsClamped).toBe(true);
    expect(clamp4k30.clampNotice).toBe('本机 4K 仅支持 30fps，已限制');

    const opsHtml = renderToStaticMarkup(
      createElement(MobileRemotePanels, {
        activePanel: 'ops',
        onClose: () => {},
        host: sampleHost,
        sessionState: 'connected',
        stats: null,
        monitorIndex: 0,
        activePreset: 'native',
        activeTier: 'native',
        fps: 60,
        bitrateKbps: 26000,
        manualBitrateEnabled: false,
        allowHighFps: false,
        clampNotice: clamp4k30.clampNotice,
        migrationNotice: COPY.remote.streamConfigUpgradeNotice30,
        onDismissMigrationNotice: () => {},
        touchMode: 'trackpad',
        onTouchModeChange: () => {},
        showFloatingMouse: true,
        onToggleFloatingMouse: () => {},
        audioMuted: false,
        onAudioToggle: () => {},
        privacyActive: false,
        inputPrefs: createDefaultRemoteInputPreferences(),
        onInputPrefChange: () => {},
        onMonitorSelect: () => {},
        onTierSelect: () => {},
        onFpsChange: () => {},
        onPresetSelect: () => {},
        onRequestKeyframe: () => {},
        onOpenDrawer: () => {},
        onGoDevices: () => {},
        onDisconnect: () => {},
        stickyModifiers: new Set<string>(),
        onToggleStickyModifier: () => {},
        onSendShortcut: () => {},
        onSendSas: () => {},
        onReleaseInputs: () => {},
        mobileTextDraft: '',
        onMobileTextDraftChange: () => {},
        onDirectTextSubmit: () => {},
        onMobilePasteText: () => {},
      }),
    );

    expect(opsHtml).toContain('data-testid="mobile-quality-summary"');
    expect(opsHtml).toContain('原画 · 60fps · 26.0 Mbps');
    expect(opsHtml).toContain('data-testid="preset-smooth"');
    expect(opsHtml).toContain('data-testid="preset-hd"');
    expect(opsHtml).toContain('data-testid="preset-qhd"');
    expect(opsHtml).toContain('data-testid="preset-native"');
    expect(opsHtml).toContain('data-testid="mobile-fps-slider"');
    expect(opsHtml).toContain('自动 · 26.0 Mbps（随帧率缩放）');
    expect(opsHtml).toContain('data-testid="mobile-clamp-notice"');
    expect(opsHtml).toContain('本机 4K 仅支持 30fps，已限制');
    expect(opsHtml).toContain('data-testid="mobile-migration-notice"');
  });
});
