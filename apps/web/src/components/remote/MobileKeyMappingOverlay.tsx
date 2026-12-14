/**
 * 移动端远程桌面按键映射浮层（运行态多点并发操控 + 可视化拖拽布局编辑器）。
 *
 * 职责：
 * - 运行态（`enabled && !editMode`）：空白区域 `pointer-events: none` 透传画布触控，
 *   各控件独立跟踪 `Touch.identifier`（并兼容桌面鼠标事件）实现摇杆、按键、技能轮盘并发操作；
 * - 严格防卡键机制：引用计数追踪全部按住的键码与鼠标按键，失焦、切换模式、切方案或卸载时自动全量释放；
 * - 编辑态（`editMode`）：顶部编辑栏、画布直接拖拽定位、控件属性弹窗及内联 JSON 导出/导入校验面板。
 */

import React, { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Check, Copy, Disc, Download, Gamepad2, Plus, RotateCcw, Trash2, Upload, X } from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import { triggerMobileHaptic } from '../../desktop/tauriBridge';
import type { MouseButtonKind } from '../../protocol/messages';
import {
  COMMON_BINDABLE_KEYS,
  computeJoystickActiveKeys,
  computeWheelSectorIndex,
  createNewButtonControl,
  createNewJoystickControl,
  createNewWheelControl,
  exportKeyMappingProfileJson,
  formatKeyCodeLabel,
  importKeyMappingProfileJson,
  type KeyMappingButtonAction,
  type KeyMappingButtonControl,
  type KeyMappingControl,
  type KeyMappingJoystickControl,
  type KeyMappingProfile,
  type KeyMappingWheelControl,
  type KeyMappingWheelSlot,
} from './MobileKeyMapping';

const DOCK_COPY = COPY.remote.mobileDock;
const MAX_CONTROLS = 32;
const EDIT_COORD_MIN = 0.06;
const EDIT_COORD_MAX = 0.94;
const WHEEL_CANCEL_RADIUS_PX = 24;
const TOUCH_MOUSE_GUARD_MS = 500;

const MOUSE_BUTTON_OPTIONS: ReadonlyArray<{ value: MouseButtonKind; label: string }> = [
  { value: 'left', label: '鼠标左键' },
  { value: 'right', label: '鼠标右键' },
  { value: 'middle', label: '鼠标中键' },
  { value: 'back', label: '鼠标后退' },
  { value: 'forward', label: '鼠标前进' },
];

const SHORTCUT_MODIFIERS: ReadonlyArray<{ code: string; label: string }> = [
  { code: 'ControlLeft', label: 'Ctrl' },
  { code: 'AltLeft', label: 'Alt' },
  { code: 'ShiftLeft', label: 'Shift' },
  { code: 'MetaLeft', label: 'Win' },
];

const SHORTCUT_MODIFIER_SET = new Set<string>(SHORTCUT_MODIFIERS.map((item) => item.code));

export interface MobileKeyMappingOverlayProps {
  enabled: boolean;
  editMode: boolean;
  profile: KeyMappingProfile;
  opacity: number;
  hapticEnabled: boolean;
  onKeyEvent: (code: string, pressed: boolean) => void;
  onShortcut: (codes: string[]) => void;
  onMouseButtonChange: (button: MouseButtonKind, pressed: boolean) => void;
  onRunMacro?: (macroId: string) => void;
  onUpdateProfile: (next: KeyMappingProfile) => void;
  onOpacityChange: (opacity: number) => void;
  onExitEditMode: () => void;
  onRestoreDefaults: () => void;
  onImportProfile?: (profile: KeyMappingProfile) => void;
}

interface ButtonRuntime {
  source: 'touch' | 'mouse';
  touchId?: number;
  control: KeyMappingButtonControl;
}

interface JoystickRuntime {
  source: 'touch' | 'mouse';
  touchId?: number;
  centerX: number;
  centerY: number;
  radius: number;
  activeKeys: string[];
  control: KeyMappingJoystickControl;
}

interface WheelRuntime {
  source: 'touch' | 'mouse';
  touchId?: number;
  centerX: number;
  centerY: number;
  activeSectorIndex: number;
  control: KeyMappingWheelControl;
}

interface JoystickVisualState {
  knobX: number;
  knobY: number;
  activeKeys: string[];
}

interface WheelVisualState {
  activeSectorIndex: number;
}

interface EditDragState {
  controlId: string;
  source: 'touch' | 'mouse';
  touchId?: number;
  startClientX: number;
  startClientY: number;
  startX: number;
  startY: number;
  stageWidth: number;
  stageHeight: number;
}

function clampEditCoord(value: number): number {
  if (!Number.isFinite(value)) return 0.5;
  const clamped = Math.min(EDIT_COORD_MAX, Math.max(EDIT_COORD_MIN, value));
  return Math.round(clamped * 10000) / 10000;
}

function clampOpacity(value: number): number {
  if (!Number.isFinite(value)) return 0.72;
  return Math.min(0.95, Math.max(0.25, value));
}

function findTouchById(list: React.TouchList, id: number): React.Touch | null {
  for (let index = 0; index < list.length; index += 1) {
    const touch = list.item(index);
    if (touch && touch.identifier === id) return touch;
  }
  return null;
}

function formatActionSummary(action: KeyMappingButtonAction): string {
  switch (action.type) {
    case 'key':
      return `${formatKeyCodeLabel(action.code)}${action.hold ? '·按住' : ''}`;
    case 'shortcut':
      return action.codes.map(formatKeyCodeLabel).join('+');
    case 'mouse': {
      const short =
        action.button === 'left'
          ? 'LMB'
          : action.button === 'right'
            ? 'RMB'
            : action.button === 'middle'
              ? 'MMB'
              : action.button.toUpperCase();
      return `${short}${action.hold ? '·按住' : ''}`;
    }
    case 'macro':
      return `宏:${action.macroId}`;
  }
}

function buildWheelWedgePath(
  cx: number,
  cy: number,
  innerR: number,
  outerR: number,
  sectorIndex: number,
  slotCount: number,
): string {
  if (slotCount <= 0 || sectorIndex < 0 || sectorIndex >= slotCount) return '';
  const span = (Math.PI * 2) / slotCount;
  const centerAngle = -Math.PI / 2 + sectorIndex * span;
  const startAngle = centerAngle - span / 2;
  const endAngle = centerAngle + span / 2;
  const largeArc = span > Math.PI ? 1 : 0;

  const ox1 = cx + Math.cos(startAngle) * outerR;
  const oy1 = cy + Math.sin(startAngle) * outerR;
  const ox2 = cx + Math.cos(endAngle) * outerR;
  const oy2 = cy + Math.sin(endAngle) * outerR;
  const ix1 = cx + Math.cos(endAngle) * innerR;
  const iy1 = cy + Math.sin(endAngle) * innerR;
  const ix2 = cx + Math.cos(startAngle) * innerR;
  const iy2 = cy + Math.sin(startAngle) * innerR;

  return [
    `M ${ox1.toFixed(2)} ${oy1.toFixed(2)}`,
    `A ${outerR} ${outerR} 0 ${largeArc} 1 ${ox2.toFixed(2)} ${oy2.toFixed(2)}`,
    `L ${ix1.toFixed(2)} ${iy1.toFixed(2)}`,
    `A ${innerR} ${innerR} 0 ${largeArc} 0 ${ix2.toFixed(2)} ${iy2.toFixed(2)}`,
    'Z',
  ].join(' ');
}

function splitShortcutCodes(codes: readonly string[]): { modifiers: string[]; primaryKey: string } {
  const modifiers: string[] = [];
  let primaryKey = 'KeyC';
  for (const code of codes) {
    if (SHORTCUT_MODIFIER_SET.has(code)) {
      if (!modifiers.includes(code)) modifiers.push(code);
    } else {
      primaryKey = code;
    }
  }
  return { modifiers, primaryKey };
}

/** 移动端横屏自定义按键映射浮层组件（支持多点运行态与可视化布局编辑态）。 */
export const MobileKeyMappingOverlay: React.FC<MobileKeyMappingOverlayProps> = ({
  enabled,
  editMode,
  profile,
  opacity,
  hapticEnabled,
  onKeyEvent,
  onShortcut,
  onMouseButtonChange,
  onRunMacro,
  onUpdateProfile,
  onOpacityChange,
  onExitEditMode,
  onRestoreDefaults,
  onImportProfile,
}) => {
  const overlayRef = useRef<HTMLDivElement | null>(null);

  // 最新回调引用，确保清理函数与 window 监听始终调用最新版本且避免无谓释放按键。
  const callbacksRef = useRef({
    onKeyEvent,
    onShortcut,
    onMouseButtonChange,
    onRunMacro,
    onUpdateProfile,
    hapticEnabled,
  });
  callbacksRef.current = {
    onKeyEvent,
    onShortcut,
    onMouseButtonChange,
    onRunMacro,
    onUpdateProfile,
    hapticEnabled,
  };

  const profileRef = useRef(profile);
  profileRef.current = profile;

  // 引用计数防卡键追踪：keyCode/mouseButton -> 持有它的 controlId 集合。
  const heldKeysRef = useRef<Map<string, Set<string>>>(new Map());
  const heldMouseRef = useRef<Map<MouseButtonKind, Set<string>>>(new Map());

  // 各控件当前运行态指针追踪（按 controlId 独立，支持多指并发）。
  const buttonRuntimeRef = useRef<Map<string, ButtonRuntime>>(new Map());
  const joystickRuntimeRef = useRef<Map<string, JoystickRuntime>>(new Map());
  const wheelRuntimeRef = useRef<Map<string, WheelRuntime>>(new Map());
  const editDragRef = useRef<EditDragState | null>(null);
  const lastTouchTimestampRef = useRef<number>(0);

  // 视觉渲染状态
  const [pressedControlIds, setPressedControlIds] = useState<Readonly<Record<string, boolean>>>({});
  const [joystickVisuals, setJoystickVisuals] = useState<Readonly<Record<string, JoystickVisualState>>>({});
  const [wheelVisuals, setWheelVisuals] = useState<Readonly<Record<string, WheelVisualState>>>({});

  // 编辑态 UI 状态
  const [selectedControlId, setSelectedControlId] = useState<string | null>(null);
  const [jsonPanelMode, setJsonPanelMode] = useState<'export' | 'import' | null>(null);
  const [importJsonText, setImportJsonText] = useState('');
  const [jsonError, setJsonError] = useState<string | null>(null);
  const [jsonNotice, setJsonNotice] = useState<string | null>(null);

  const effectiveOpacity = clampOpacity(opacity);

  const isSynthesizedMouseEvent = useCallback(() => {
    return Date.now() - lastTouchTimestampRef.current < TOUCH_MOUSE_GUARD_MS;
  }, []);

  const pressKeyForControl = useCallback((controlId: string, code: string) => {
    const trimmed = code.trim();
    if (!trimmed) return;
    let holders = heldKeysRef.current.get(trimmed);
    if (!holders) {
      holders = new Set<string>();
      heldKeysRef.current.set(trimmed, holders);
    }
    if (holders.has(controlId)) return;
    const wasEmpty = holders.size === 0;
    holders.add(controlId);
    if (wasEmpty) {
      callbacksRef.current.onKeyEvent(trimmed, true);
    }
  }, []);

  const releaseKeyForControl = useCallback((controlId: string, code: string) => {
    const trimmed = code.trim();
    if (!trimmed) return;
    const holders = heldKeysRef.current.get(trimmed);
    if (!holders || !holders.has(controlId)) return;
    holders.delete(controlId);
    if (holders.size === 0) {
      heldKeysRef.current.delete(trimmed);
      callbacksRef.current.onKeyEvent(trimmed, false);
    }
  }, []);

  const releaseAllKeysForControl = useCallback((controlId: string) => {
    for (const [code, holders] of Array.from(heldKeysRef.current.entries())) {
      if (!holders.has(controlId)) continue;
      holders.delete(controlId);
      if (holders.size === 0) {
        heldKeysRef.current.delete(code);
        callbacksRef.current.onKeyEvent(code, false);
      }
    }
  }, []);

  const pressMouseForControl = useCallback((controlId: string, button: MouseButtonKind) => {
    let holders = heldMouseRef.current.get(button);
    if (!holders) {
      holders = new Set<string>();
      heldMouseRef.current.set(button, holders);
    }
    if (holders.has(controlId)) return;
    const wasEmpty = holders.size === 0;
    holders.add(controlId);
    if (wasEmpty) {
      callbacksRef.current.onMouseButtonChange(button, true);
    }
  }, []);

  const releaseMouseForControl = useCallback((controlId: string, button: MouseButtonKind) => {
    const holders = heldMouseRef.current.get(button);
    if (!holders || !holders.has(controlId)) return;
    holders.delete(controlId);
    if (holders.size === 0) {
      heldMouseRef.current.delete(button);
      callbacksRef.current.onMouseButtonChange(button, false);
    }
  }, []);

  /** 立即释放所有被当前浮层按住的键盘按键与鼠标按键，并清空活跃视觉态。 */
  const releaseAllHeld = useCallback(() => {
    if (heldKeysRef.current.size > 0) {
      for (const code of Array.from(heldKeysRef.current.keys())) {
        callbacksRef.current.onKeyEvent(code, false);
      }
      heldKeysRef.current.clear();
    }
    if (heldMouseRef.current.size > 0) {
      for (const button of Array.from(heldMouseRef.current.keys())) {
        callbacksRef.current.onMouseButtonChange(button, false);
      }
      heldMouseRef.current.clear();
    }
    buttonRuntimeRef.current.clear();
    joystickRuntimeRef.current.clear();
    wheelRuntimeRef.current.clear();
    setPressedControlIds({});
    setJoystickVisuals({});
    setWheelVisuals({});
  }, []);

  // 安全保障：禁用、切入编辑态、切换方案或卸载时自动全量释放按住的键。
  useEffect(() => {
    if (!enabled || editMode) {
      releaseAllHeld();
    }
  }, [enabled, editMode, releaseAllHeld]);

  useEffect(() => {
    releaseAllHeld();
  }, [profile.id, releaseAllHeld]);

  useEffect(() => {
    return () => {
      releaseAllHeld();
    };
  }, [releaseAllHeld]);

  // 浏览器失焦或切后台时兜底释放按键，避免系统切屏卡键。
  useEffect(() => {
    if (!enabled || editMode) return undefined;
    const handleBlur = () => releaseAllHeld();
    const handleVisibility = () => {
      if (document.visibilityState === 'hidden') releaseAllHeld();
    };
    window.addEventListener('blur', handleBlur);
    document.addEventListener('visibilitychange', handleVisibility);
    return () => {
      window.removeEventListener('blur', handleBlur);
      document.removeEventListener('visibilitychange', handleVisibility);
    };
  }, [enabled, editMode, releaseAllHeld]);

  // ---- 运行态：按钮交互 ----
  const startButtonPlay = useCallback(
    (control: KeyMappingButtonControl, source: 'touch' | 'mouse', touchId?: number) => {
      if (buttonRuntimeRef.current.has(control.id)) return;
      buttonRuntimeRef.current.set(control.id, { source, touchId, control });
      setPressedControlIds((prev) => ({ ...prev, [control.id]: true }));
      triggerMobileHaptic('click', callbacksRef.current.hapticEnabled);

      const { action } = control;
      if (action.type === 'key') {
        if (action.hold) {
          pressKeyForControl(control.id, action.code);
        } else {
          callbacksRef.current.onShortcut([action.code]);
        }
      } else if (action.type === 'shortcut') {
        callbacksRef.current.onShortcut(action.codes);
      } else if (action.type === 'mouse') {
        if (action.hold) {
          pressMouseForControl(control.id, action.button);
        } else {
          callbacksRef.current.onMouseButtonChange(action.button, true);
          callbacksRef.current.onMouseButtonChange(action.button, false);
        }
      } else if (action.type === 'macro') {
        callbacksRef.current.onRunMacro?.(action.macroId);
      }
    },
    [pressKeyForControl, pressMouseForControl],
  );

  const endButtonPlay = useCallback(
    (controlId: string) => {
      const runtime = buttonRuntimeRef.current.get(controlId);
      if (!runtime) return;
      buttonRuntimeRef.current.delete(controlId);
      setPressedControlIds((prev) => {
        if (!prev[controlId]) return prev;
        const next = { ...prev };
        delete next[controlId];
        return next;
      });
      const { action } = runtime.control;
      if (action.type === 'key' && action.hold) {
        releaseKeyForControl(controlId, action.code);
      } else if (action.type === 'mouse' && action.hold) {
        releaseMouseForControl(controlId, action.button);
      }
    },
    [releaseKeyForControl, releaseMouseForControl],
  );

  // ---- 运行态：摇杆交互 ----
  const updateJoystickFromPoint = useCallback(
    (runtime: JoystickRuntime, clientX: number, clientY: number) => {
      const dx = clientX - runtime.centerX;
      const dy = clientY - runtime.centerY;
      const maxTravel = Math.max(12, runtime.radius * 0.68);
      const dist = Math.hypot(dx, dy);
      const scale = dist > maxTravel && dist > 0 ? maxTravel / dist : 1;
      const knobX = Math.round(dx * scale * 10) / 10;
      const knobY = Math.round(dy * scale * 10) / 10;

      const nextKeys = computeJoystickActiveKeys(
        dx,
        dy,
        runtime.radius,
        runtime.control.deadzone,
        runtime.control,
      );

      const prevKeys = runtime.activeKeys;
      let changed = prevKeys.length !== nextKeys.length;
      if (!changed) {
        for (let i = 0; i < prevKeys.length; i += 1) {
          if (prevKeys[i] !== nextKeys[i]) {
            changed = true;
            break;
          }
        }
      }

      if (changed) {
        for (const oldCode of prevKeys) {
          if (!nextKeys.includes(oldCode)) {
            releaseKeyForControl(runtime.control.id, oldCode);
          }
        }
        for (const newCode of nextKeys) {
          if (!prevKeys.includes(newCode)) {
            pressKeyForControl(runtime.control.id, newCode);
          }
        }
        runtime.activeKeys = nextKeys;
        if (nextKeys.length > 0) {
          triggerMobileHaptic('tick', callbacksRef.current.hapticEnabled);
        }
      }

      setJoystickVisuals((prev) => ({
        ...prev,
        [runtime.control.id]: { knobX, knobY, activeKeys: nextKeys },
      }));
    },
    [pressKeyForControl, releaseKeyForControl],
  );

  const startJoystickPlay = useCallback(
    (
      control: KeyMappingJoystickControl,
      source: 'touch' | 'mouse',
      clientX: number,
      clientY: number,
      rect: DOMRect,
      touchId?: number,
    ) => {
      if (joystickRuntimeRef.current.has(control.id)) return;
      const runtime: JoystickRuntime = {
        source,
        touchId,
        centerX: rect.left + rect.width / 2,
        centerY: rect.top + rect.height / 2,
        radius: Math.max(1, rect.width / 2),
        activeKeys: [],
        control,
      };
      joystickRuntimeRef.current.set(control.id, runtime);
      updateJoystickFromPoint(runtime, clientX, clientY);
    },
    [updateJoystickFromPoint],
  );

  const endJoystickPlay = useCallback(
    (controlId: string) => {
      const runtime = joystickRuntimeRef.current.get(controlId);
      if (!runtime) return;
      joystickRuntimeRef.current.delete(controlId);
      releaseAllKeysForControl(controlId);
      setJoystickVisuals((prev) => {
        if (!prev[controlId]) return prev;
        const next = { ...prev };
        delete next[controlId];
        return next;
      });
    },
    [releaseAllKeysForControl],
  );

  // ---- 运行态：径向技能轮盘交互 ----
  const updateWheelFromPoint = useCallback((runtime: WheelRuntime, clientX: number, clientY: number) => {
    const dx = clientX - runtime.centerX;
    const dy = clientY - runtime.centerY;
    const nextSector = computeWheelSectorIndex(
      dx,
      dy,
      runtime.control.slots.length,
      WHEEL_CANCEL_RADIUS_PX,
    );
    if (nextSector !== runtime.activeSectorIndex) {
      runtime.activeSectorIndex = nextSector;
      if (nextSector >= 0) {
        triggerMobileHaptic('tick', callbacksRef.current.hapticEnabled);
      }
      setWheelVisuals((prev) => ({
        ...prev,
        [runtime.control.id]: { activeSectorIndex: nextSector },
      }));
    }
  }, []);

  const startWheelPlay = useCallback(
    (
      control: KeyMappingWheelControl,
      source: 'touch' | 'mouse',
      clientX: number,
      clientY: number,
      rect: DOMRect,
      touchId?: number,
    ) => {
      if (wheelRuntimeRef.current.has(control.id)) return;
      const runtime: WheelRuntime = {
        source,
        touchId,
        centerX: rect.left + rect.width / 2,
        centerY: rect.top + rect.height / 2,
        activeSectorIndex: -1,
        control,
      };
      wheelRuntimeRef.current.set(control.id, runtime);
      setWheelVisuals((prev) => ({
        ...prev,
        [control.id]: { activeSectorIndex: -1 },
      }));
      updateWheelFromPoint(runtime, clientX, clientY);
    },
    [updateWheelFromPoint],
  );

  const endWheelPlay = useCallback((controlId: string, cancelled: boolean) => {
    const runtime = wheelRuntimeRef.current.get(controlId);
    if (!runtime) return;
    wheelRuntimeRef.current.delete(controlId);
    setWheelVisuals((prev) => {
      if (!prev[controlId]) return prev;
      const next = { ...prev };
      delete next[controlId];
      return next;
    });
    if (!cancelled && runtime.activeSectorIndex >= 0) {
      const slot = runtime.control.slots[runtime.activeSectorIndex];
      if (slot && slot.codes.length > 0) {
        callbacksRef.current.onShortcut(slot.codes);
        triggerMobileHaptic('click', callbacksRef.current.hapticEnabled);
      }
    }
  }, []);

  // 方案切换或控件被删时清理无效选中项、JSON 面板状态与已移除控件的残留按压态。
  useEffect(() => {
    const validIds = new Set(profile.controls.map((c) => c.id));
    for (const controlId of Array.from(buttonRuntimeRef.current.keys())) {
      if (!validIds.has(controlId)) endButtonPlay(controlId);
    }
    for (const controlId of Array.from(joystickRuntimeRef.current.keys())) {
      if (!validIds.has(controlId)) endJoystickPlay(controlId);
    }
    for (const controlId of Array.from(wheelRuntimeRef.current.keys())) {
      if (!validIds.has(controlId)) endWheelPlay(controlId, true);
    }

    if (!editMode) {
      setSelectedControlId(null);
      setJsonPanelMode(null);
      setJsonError(null);
      setJsonNotice(null);
      editDragRef.current = null;
      return;
    }
    if (selectedControlId && !validIds.has(selectedControlId)) {
      setSelectedControlId(null);
    }
  }, [editMode, endButtonPlay, endJoystickPlay, endWheelPlay, profile.controls, selectedControlId]);

  // ---- 桌面端鼠标拖拽支持（运行态摇杆/轮盘/按键松开 + 编辑态拖拽） ----
  useEffect(() => {
    if (!enabled && !editMode) return undefined;

    const handleWindowMouseMove = (event: MouseEvent) => {
      if (editDragRef.current && editDragRef.current.source === 'mouse') {
        const drag = editDragRef.current;
        const nextX = clampEditCoord(drag.startX + (event.clientX - drag.startClientX) / drag.stageWidth);
        const nextY = clampEditCoord(drag.startY + (event.clientY - drag.startClientY) / drag.stageHeight);
        const currentProfile = profileRef.current;
        callbacksRef.current.onUpdateProfile({
          ...currentProfile,
          controls: currentProfile.controls.map((item) =>
            item.id === drag.controlId ? { ...item, x: nextX, y: nextY } : item,
          ),
        });
        return;
      }

      for (const runtime of joystickRuntimeRef.current.values()) {
        if (runtime.source === 'mouse') {
          updateJoystickFromPoint(runtime, event.clientX, event.clientY);
        }
      }
      for (const runtime of wheelRuntimeRef.current.values()) {
        if (runtime.source === 'mouse') {
          updateWheelFromPoint(runtime, event.clientX, event.clientY);
        }
      }
    };

    const handleWindowMouseUp = () => {
      if (editDragRef.current && editDragRef.current.source === 'mouse') {
        editDragRef.current = null;
      }
      for (const [controlId, runtime] of Array.from(buttonRuntimeRef.current.entries())) {
        if (runtime.source === 'mouse') endButtonPlay(controlId);
      }
      for (const [controlId, runtime] of Array.from(joystickRuntimeRef.current.entries())) {
        if (runtime.source === 'mouse') endJoystickPlay(controlId);
      }
      for (const [controlId, runtime] of Array.from(wheelRuntimeRef.current.entries())) {
        if (runtime.source === 'mouse') endWheelPlay(controlId, false);
      }
    };

    window.addEventListener('mousemove', handleWindowMouseMove);
    window.addEventListener('mouseup', handleWindowMouseUp);
    return () => {
      window.removeEventListener('mousemove', handleWindowMouseMove);
      window.removeEventListener('mouseup', handleWindowMouseUp);
    };
  }, [enabled, editMode, endButtonPlay, endJoystickPlay, endWheelPlay, updateJoystickFromPoint, updateWheelFromPoint]);

  // ---- 编辑态控件更新与拖拽 ----
  const updateControl = useCallback(
    (controlId: string, updater: (control: KeyMappingControl) => KeyMappingControl) => {
      onUpdateProfile({
        ...profile,
        controls: profile.controls.map((item) => (item.id === controlId ? updater(item) : item)),
      });
    },
    [onUpdateProfile, profile],
  );

  const removeControl = useCallback(
    (controlId: string) => {
      onUpdateProfile({
        ...profile,
        controls: profile.controls.filter((item) => item.id !== controlId),
      });
      setSelectedControlId((prev) => (prev === controlId ? null : prev));
    },
    [onUpdateProfile, profile],
  );

  const startEditDrag = useCallback(
    (
      control: KeyMappingControl,
      source: 'touch' | 'mouse',
      clientX: number,
      clientY: number,
      touchId?: number,
    ) => {
      setSelectedControlId(control.id);
      const stageRect = overlayRef.current?.getBoundingClientRect();
      if (!stageRect || stageRect.width <= 0 || stageRect.height <= 0) return;
      editDragRef.current = {
        controlId: control.id,
        source,
        touchId,
        startClientX: clientX,
        startClientY: clientY,
        startX: control.x,
        startY: control.y,
        stageWidth: stageRect.width,
        stageHeight: stageRect.height,
      };
    },
    [],
  );

  const moveEditTouchDrag = useCallback((event: React.TouchEvent) => {
    const drag = editDragRef.current;
    if (!drag || drag.source !== 'touch' || drag.touchId === undefined) return;
    const touch = findTouchById(event.changedTouches, drag.touchId);
    if (!touch) return;
    const nextX = clampEditCoord(drag.startX + (touch.clientX - drag.startClientX) / drag.stageWidth);
    const nextY = clampEditCoord(drag.startY + (touch.clientY - drag.startClientY) / drag.stageHeight);
    const currentProfile = profileRef.current;
    callbacksRef.current.onUpdateProfile({
      ...currentProfile,
      controls: currentProfile.controls.map((item) =>
        item.id === drag.controlId ? { ...item, x: nextX, y: nextY } : item,
      ),
    });
  }, []);

  const endEditTouchDrag = useCallback((event: React.TouchEvent) => {
    const drag = editDragRef.current;
    if (!drag || drag.source !== 'touch' || drag.touchId === undefined) return;
    if (findTouchById(event.changedTouches, drag.touchId)) {
      editDragRef.current = null;
    }
  }, []);

  const handleAddControl = useCallback(
    (kind: 'button' | 'joystick' | 'wheel') => {
      if (profile.controls.length >= MAX_CONTROLS) return;
      const nextControl =
        kind === 'button'
          ? createNewButtonControl(profile.controls.length)
          : kind === 'joystick'
            ? createNewJoystickControl(profile.controls.length)
            : createNewWheelControl(profile.controls.length);
      onUpdateProfile({
        ...profile,
        controls: [...profile.controls, nextControl],
      });
      setSelectedControlId(nextControl.id);
      triggerMobileHaptic('tick', hapticEnabled);
    },
    [hapticEnabled, onUpdateProfile, profile],
  );

  const exportedJson = useMemo(() => {
    if (jsonPanelMode !== 'export') return '';
    return exportKeyMappingProfileJson({ ...profile, opacity: effectiveOpacity });
  }, [effectiveOpacity, jsonPanelMode, profile]);

  const handleCopyExportJson = useCallback(async () => {
    setJsonError(null);
    try {
      if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(exportedJson);
        setJsonNotice('已复制到剪贴板');
      } else {
        setJsonNotice('当前环境不支持自动复制，请长按文本框手动复制');
      }
    } catch {
      setJsonNotice('剪贴板写入受限，请手动全选文本框内容复制');
    }
  }, [exportedJson]);

  const handleConfirmImportJson = useCallback(() => {
    const res = importKeyMappingProfileJson(importJsonText);
    if (!res.ok) {
      setJsonError(res.error);
      setJsonNotice(null);
      return;
    }
    setJsonError(null);
    setJsonNotice(`已导入方案「${res.profile.name}」`);
    if (onImportProfile) {
      onImportProfile(res.profile);
    } else {
      onUpdateProfile(res.profile);
    }
    onOpacityChange(res.profile.opacity);
    setSelectedControlId(null);
    setJsonPanelMode(null);
    setImportJsonText('');
  }, [importJsonText, onImportProfile, onOpacityChange, onUpdateProfile]);

  const selectedControl = useMemo(
    () => (editMode && selectedControlId ? profile.controls.find((c) => c.id === selectedControlId) ?? null : null),
    [editMode, profile.controls, selectedControlId],
  );

  if (!enabled && !editMode) return null;

  const stopPanelPropagation = (e: React.SyntheticEvent) => {
    e.stopPropagation();
  };

  return (
    <div
      ref={overlayRef}
      className="km-overlay"
      data-testid="mobile-keymapping-overlay"
      data-mode={editMode ? 'edit' : 'play'}
      style={{
        position: 'absolute',
        inset: 0,
        pointerEvents: editMode ? 'auto' : 'none',
        zIndex: 14,
        userSelect: 'none',
        WebkitUserSelect: 'none',
        touchAction: 'none',
        backgroundColor: editMode ? 'rgba(8, 13, 22, 0.28)' : 'transparent',
      }}
      onMouseDown={(e) => {
        if (editMode && e.target === overlayRef.current) {
          setSelectedControlId(null);
        }
      }}
      onTouchStart={(e) => {
        if (editMode && e.target === overlayRef.current) {
          setSelectedControlId(null);
        }
      }}
      onContextMenu={(e) => e.preventDefault()}
    >
      {/* 渲染方案中的全部控件（虚拟按键 / 虚拟摇杆 / 径向技能轮盘） */}
      {profile.controls.map((control) => {
        const isSelected = editMode && selectedControlId === control.id;
        const basePositionStyle: React.CSSProperties = {
          position: 'absolute',
          left: `${control.x * 100}%`,
          top: `${control.y * 100}%`,
          width: `${control.size}px`,
          height: `${control.size}px`,
          transform: 'translate(-50%, -50%)',
          opacity: effectiveOpacity,
          pointerEvents: 'auto',
          touchAction: 'none',
          userSelect: 'none',
          WebkitUserSelect: 'none',
          cursor: editMode ? 'grab' : 'pointer',
        };

        if (control.kind === 'button') {
          const isPressed = !editMode && Boolean(pressedControlIds[control.id]);
          const subLabel = formatActionSummary(control.action);
          return (
            <button
              key={control.id}
              type="button"
              className="km-control km-btn"
              data-testid={`keymapping-control-${control.id}`}
              data-kind="button"
              data-pressed={isPressed ? 'true' : 'false'}
              data-selected={isSelected ? 'true' : 'false'}
              aria-label={control.label}
              style={{
                ...basePositionStyle,
                display: 'flex',
                flexDirection: 'column',
                alignItems: 'center',
                justifyContent: 'center',
                gap: '2px',
                padding: '4px',
                borderRadius: '50%',
                border: isSelected
                  ? '2px solid var(--accent-primary, #38bdf8)'
                  : isPressed
                    ? '2px solid var(--accent-primary, #38bdf8)'
                    : '1.5px solid rgba(226, 237, 247, 0.34)',
                backgroundColor: isPressed
                  ? 'rgba(56, 189, 248, 0.42)'
                  : 'rgba(15, 23, 36, 0.72)',
                color: 'var(--text-primary, #e6edf7)',
                boxShadow: isSelected
                  ? '0 0 0 3px rgba(56, 189, 248, 0.32), 0 6px 18px rgba(0, 0, 0, 0.4)'
                  : isPressed
                    ? '0 0 18px rgba(56, 189, 248, 0.48)'
                    : '0 4px 14px rgba(0, 0, 0, 0.38)',
                backdropFilter: 'blur(6px)',
              }}
              onTouchStart={(e) => {
                lastTouchTimestampRef.current = Date.now();
                e.stopPropagation();
                e.preventDefault();
                const touch = e.changedTouches.item(0);
                if (!touch) return;
                if (editMode) {
                  startEditDrag(control, 'touch', touch.clientX, touch.clientY, touch.identifier);
                } else {
                  startButtonPlay(control, 'touch', touch.identifier);
                }
              }}
              onTouchMove={(e) => {
                if (!editMode) return;
                e.stopPropagation();
                e.preventDefault();
                moveEditTouchDrag(e);
              }}
              onTouchEnd={(e) => {
                lastTouchTimestampRef.current = Date.now();
                e.stopPropagation();
                e.preventDefault();
                if (editMode) {
                  endEditTouchDrag(e);
                  return;
                }
                const runtime = buttonRuntimeRef.current.get(control.id);
                if (runtime?.source === 'touch' && runtime.touchId !== undefined) {
                  if (findTouchById(e.changedTouches, runtime.touchId)) {
                    endButtonPlay(control.id);
                  }
                }
              }}
              onTouchCancel={(e) => {
                lastTouchTimestampRef.current = Date.now();
                e.stopPropagation();
                e.preventDefault();
                if (editMode) {
                  endEditTouchDrag(e);
                  return;
                }
                const runtime = buttonRuntimeRef.current.get(control.id);
                if (runtime?.source === 'touch' && runtime.touchId !== undefined) {
                  if (findTouchById(e.changedTouches, runtime.touchId)) {
                    endButtonPlay(control.id);
                  }
                }
              }}
              onMouseDown={(e) => {
                if (isSynthesizedMouseEvent() || e.button !== 0) return;
                e.stopPropagation();
                if (editMode) {
                  startEditDrag(control, 'mouse', e.clientX, e.clientY);
                } else {
                  startButtonPlay(control, 'mouse');
                }
              }}
              onMouseUp={(e) => {
                if (isSynthesizedMouseEvent()) return;
                e.stopPropagation();
                if (!editMode) {
                  endButtonPlay(control.id);
                }
              }}
              onContextMenu={(e) => e.preventDefault()}
            >
              <span
                className="km-btn-label"
                style={{
                  fontSize: control.size < 48 ? '11px' : '13px',
                  fontWeight: 700,
                  lineHeight: 1.1,
                  maxWidth: '90%',
                  overflow: 'hidden',
                  textOverflow: 'ellipsis',
                  whiteSpace: 'nowrap',
                }}
              >
                {control.label}
              </span>
              <span
                className="km-btn-sub"
                style={{
                  fontSize: '9px',
                  lineHeight: 1,
                  color: 'rgba(226, 237, 247, 0.72)',
                  maxWidth: '92%',
                  overflow: 'hidden',
                  textOverflow: 'ellipsis',
                  whiteSpace: 'nowrap',
                }}
              >
                {subLabel}
              </span>
            </button>
          );
        }

        if (control.kind === 'joystick') {
          const visual = joystickVisuals[control.id];
          const knobX = !editMode && visual ? visual.knobX : 0;
          const knobY = !editMode && visual ? visual.knobY : 0;
          const activeKeys = !editMode && visual ? visual.activeKeys : [];
          const knobSize = Math.max(28, Math.round(control.size * 0.4));
          const isActive = activeKeys.length > 0;

          const dirBadges: ReadonlyArray<{
            dir: 'up' | 'down' | 'left' | 'right';
            code: string;
            style: React.CSSProperties;
          }> = [
            { dir: 'up', code: control.upCode, style: { top: '6px', left: '50%', transform: 'translateX(-50%)' } },
            { dir: 'down', code: control.downCode, style: { bottom: '6px', left: '50%', transform: 'translateX(-50%)' } },
            { dir: 'left', code: control.leftCode, style: { left: '7px', top: '50%', transform: 'translateY(-50%)' } },
            { dir: 'right', code: control.rightCode, style: { right: '7px', top: '50%', transform: 'translateY(-50%)' } },
          ];

          return (
            <div
              key={control.id}
              role="application"
              aria-label={control.label}
              className="km-control km-joystick"
              data-testid={`keymapping-control-${control.id}`}
              data-kind="joystick"
              data-active={isActive ? 'true' : 'false'}
              data-selected={isSelected ? 'true' : 'false'}
              style={{
                ...basePositionStyle,
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'center',
                borderRadius: '50%',
                border: isSelected
                  ? '2px solid var(--accent-primary, #38bdf8)'
                  : isActive
                    ? '2px solid rgba(56, 189, 248, 0.85)'
                    : '1.5px solid rgba(226, 237, 247, 0.3)',
                backgroundColor: 'rgba(12, 19, 30, 0.62)',
                boxShadow: isSelected
                  ? '0 0 0 3px rgba(56, 189, 248, 0.32), 0 8px 22px rgba(0, 0, 0, 0.45)'
                  : 'inset 0 0 18px rgba(0, 0, 0, 0.38), 0 6px 18px rgba(0, 0, 0, 0.35)',
                backdropFilter: 'blur(6px)',
              }}
              onTouchStart={(e) => {
                lastTouchTimestampRef.current = Date.now();
                e.stopPropagation();
                e.preventDefault();
                const touch = e.changedTouches.item(0);
                if (!touch) return;
                if (editMode) {
                  startEditDrag(control, 'touch', touch.clientX, touch.clientY, touch.identifier);
                } else {
                  startJoystickPlay(
                    control,
                    'touch',
                    touch.clientX,
                    touch.clientY,
                    e.currentTarget.getBoundingClientRect(),
                    touch.identifier,
                  );
                }
              }}
              onTouchMove={(e) => {
                e.stopPropagation();
                e.preventDefault();
                if (editMode) {
                  moveEditTouchDrag(e);
                  return;
                }
                const runtime = joystickRuntimeRef.current.get(control.id);
                if (!runtime || runtime.source !== 'touch' || runtime.touchId === undefined) return;
                const touch = findTouchById(e.changedTouches, runtime.touchId);
                if (touch) {
                  updateJoystickFromPoint(runtime, touch.clientX, touch.clientY);
                }
              }}
              onTouchEnd={(e) => {
                lastTouchTimestampRef.current = Date.now();
                e.stopPropagation();
                e.preventDefault();
                if (editMode) {
                  endEditTouchDrag(e);
                  return;
                }
                const runtime = joystickRuntimeRef.current.get(control.id);
                if (runtime?.source === 'touch' && runtime.touchId !== undefined) {
                  if (findTouchById(e.changedTouches, runtime.touchId)) {
                    endJoystickPlay(control.id);
                  }
                }
              }}
              onTouchCancel={(e) => {
                lastTouchTimestampRef.current = Date.now();
                e.stopPropagation();
                e.preventDefault();
                if (editMode) {
                  endEditTouchDrag(e);
                  return;
                }
                const runtime = joystickRuntimeRef.current.get(control.id);
                if (runtime?.source === 'touch' && runtime.touchId !== undefined) {
                  if (findTouchById(e.changedTouches, runtime.touchId)) {
                    endJoystickPlay(control.id);
                  }
                }
              }}
              onMouseDown={(e) => {
                if (isSynthesizedMouseEvent() || e.button !== 0) return;
                e.stopPropagation();
                if (editMode) {
                  startEditDrag(control, 'mouse', e.clientX, e.clientY);
                } else {
                  startJoystickPlay(
                    control,
                    'mouse',
                    e.clientX,
                    e.clientY,
                    e.currentTarget.getBoundingClientRect(),
                  );
                }
              }}
              onContextMenu={(e) => e.preventDefault()}
            >
              {/* 内环参考线 */}
              <div
                className="km-joystick-ring"
                style={{
                  position: 'absolute',
                  inset: '14%',
                  borderRadius: '50%',
                  border: '1px dashed rgba(226, 237, 247, 0.2)',
                  pointerEvents: 'none',
                }}
              />
              {/* 四向键码徽章 */}
              {dirBadges.map((badge) => {
                const badgeActive = activeKeys.includes(badge.code);
                return (
                  <span
                    key={badge.dir}
                    className="km-joystick-dir"
                    data-dir={badge.dir}
                    data-active={badgeActive ? 'true' : 'false'}
                    style={{
                      position: 'absolute',
                      ...badge.style,
                      fontSize: '10px',
                      fontWeight: 700,
                      lineHeight: 1,
                      color: badgeActive
                        ? 'var(--accent-primary, #38bdf8)'
                        : 'rgba(226, 237, 247, 0.65)',
                      textShadow: badgeActive ? '0 0 8px rgba(56, 189, 248, 0.85)' : 'none',
                      pointerEvents: 'none',
                    }}
                  >
                    {formatKeyCodeLabel(badge.code)}
                  </span>
                );
              })}
              {/* 可移动摇杆帽 */}
              <div
                className="km-joystick-knob"
                style={{
                  width: `${knobSize}px`,
                  height: `${knobSize}px`,
                  borderRadius: '50%',
                  transform: `translate(${knobX}px, ${knobY}px)`,
                  border: isActive
                    ? '2px solid var(--accent-primary, #38bdf8)'
                    : '1.5px solid rgba(226, 237, 247, 0.45)',
                  background: isActive
                    ? 'radial-gradient(circle at 35% 35%, rgba(56, 189, 248, 0.85), rgba(14, 116, 144, 0.78))'
                    : 'radial-gradient(circle at 35% 35%, rgba(226, 237, 247, 0.34), rgba(30, 41, 59, 0.86))',
                  boxShadow: isActive
                    ? '0 0 16px rgba(56, 189, 248, 0.5)'
                    : '0 4px 10px rgba(0, 0, 0, 0.45)',
                  pointerEvents: 'none',
                }}
              />
            </div>
          );
        }

        // 径向技能轮盘控件
        const wheelState = !editMode ? wheelVisuals[control.id] : undefined;
        const isWheelOpen = Boolean(wheelState);
        const activeSectorIndex = wheelState?.activeSectorIndex ?? -1;
        const ringRadius = Math.max(78, Math.round(control.size * 1.32));
        const ringDiameter = ringRadius * 2;
        const itemRadius = Math.round(ringRadius * 0.66);
        const slotCount = control.slots.length;
        const activeSlot = activeSectorIndex >= 0 ? control.slots[activeSectorIndex] : null;

        return (
          <div
            key={control.id}
            role="button"
            tabIndex={0}
            aria-label={control.label}
            className="km-control km-wheel"
            data-testid={`keymapping-control-${control.id}`}
            data-kind="wheel"
            data-open={isWheelOpen ? 'true' : 'false'}
            data-selected={isSelected ? 'true' : 'false'}
            style={{
              ...basePositionStyle,
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'center',
              zIndex: isWheelOpen ? 20 : 1,
            }}
            onTouchStart={(e) => {
              lastTouchTimestampRef.current = Date.now();
              e.stopPropagation();
              e.preventDefault();
              const touch = e.changedTouches.item(0);
              if (!touch) return;
              if (editMode) {
                startEditDrag(control, 'touch', touch.clientX, touch.clientY, touch.identifier);
              } else {
                startWheelPlay(
                  control,
                  'touch',
                  touch.clientX,
                  touch.clientY,
                  e.currentTarget.getBoundingClientRect(),
                  touch.identifier,
                );
              }
            }}
            onTouchMove={(e) => {
              e.stopPropagation();
              e.preventDefault();
              if (editMode) {
                moveEditTouchDrag(e);
                return;
              }
              const runtime = wheelRuntimeRef.current.get(control.id);
              if (!runtime || runtime.source !== 'touch' || runtime.touchId === undefined) return;
              const touch = findTouchById(e.changedTouches, runtime.touchId);
              if (touch) {
                updateWheelFromPoint(runtime, touch.clientX, touch.clientY);
              }
            }}
            onTouchEnd={(e) => {
              lastTouchTimestampRef.current = Date.now();
              e.stopPropagation();
              e.preventDefault();
              if (editMode) {
                endEditTouchDrag(e);
                return;
              }
              const runtime = wheelRuntimeRef.current.get(control.id);
              if (runtime?.source === 'touch' && runtime.touchId !== undefined) {
                if (findTouchById(e.changedTouches, runtime.touchId)) {
                  endWheelPlay(control.id, false);
                }
              }
            }}
            onTouchCancel={(e) => {
              lastTouchTimestampRef.current = Date.now();
              e.stopPropagation();
              e.preventDefault();
              if (editMode) {
                endEditTouchDrag(e);
                return;
              }
              const runtime = wheelRuntimeRef.current.get(control.id);
              if (runtime?.source === 'touch' && runtime.touchId !== undefined) {
                if (findTouchById(e.changedTouches, runtime.touchId)) {
                  endWheelPlay(control.id, true);
                }
              }
            }}
            onMouseDown={(e) => {
              if (isSynthesizedMouseEvent() || e.button !== 0) return;
              e.stopPropagation();
              if (editMode) {
                startEditDrag(control, 'mouse', e.clientX, e.clientY);
              } else {
                startWheelPlay(
                  control,
                  'mouse',
                  e.clientX,
                  e.clientY,
                  e.currentTarget.getBoundingClientRect(),
                );
              }
            }}
            onContextMenu={(e) => e.preventDefault()}
          >
            {/* 静止/按住状态中心轮盘枢纽 */}
            <div
              className="km-wheel-hub"
              style={{
                width: '100%',
                height: '100%',
                borderRadius: '50%',
                display: 'flex',
                flexDirection: 'column',
                alignItems: 'center',
                justifyContent: 'center',
                gap: '2px',
                border: isSelected
                  ? '2px solid var(--accent-primary, #38bdf8)'
                  : isWheelOpen
                    ? '2px solid var(--accent-primary, #38bdf8)'
                    : '1.5px solid rgba(56, 189, 248, 0.55)',
                background: isWheelOpen
                  ? 'radial-gradient(circle, rgba(56, 189, 248, 0.34), rgba(15, 23, 36, 0.86))'
                  : 'radial-gradient(circle, rgba(56, 189, 248, 0.18), rgba(15, 23, 36, 0.78))',
                color: 'var(--text-primary, #e6edf7)',
                boxShadow: isSelected
                  ? '0 0 0 3px rgba(56, 189, 248, 0.35), 0 6px 18px rgba(0, 0, 0, 0.45)'
                  : '0 0 18px rgba(56, 189, 248, 0.25), 0 4px 14px rgba(0, 0, 0, 0.4)',
                backdropFilter: 'blur(6px)',
                pointerEvents: 'none',
              }}
            >
              <Disc size={14} aria-hidden="true" style={{ color: 'var(--accent-primary, #38bdf8)' }} />
              <span
                className="km-wheel-label"
                style={{
                  fontSize: '11px',
                  fontWeight: 700,
                  lineHeight: 1.1,
                  maxWidth: '86%',
                  overflow: 'hidden',
                  textOverflow: 'ellipsis',
                  whiteSpace: 'nowrap',
                }}
              >
                {control.label}
              </span>
            </div>

            {/* 按住展开的径向扇区环 */}
            {isWheelOpen && (
              <div
                className="km-wheel-ring"
                data-testid={`keymapping-wheel-ring-${control.id}`}
                style={{
                  position: 'absolute',
                  left: '50%',
                  top: '50%',
                  width: `${ringDiameter}px`,
                  height: `${ringDiameter}px`,
                  transform: 'translate(-50%, -50%)',
                  borderRadius: '50%',
                  pointerEvents: 'none',
                }}
              >
                <svg
                  className="km-wheel-svg"
                  width={ringDiameter}
                  height={ringDiameter}
                  viewBox={`0 0 ${ringDiameter} ${ringDiameter}`}
                  aria-hidden="true"
                  style={{ position: 'absolute', inset: 0, overflow: 'visible' }}
                >
                  <circle
                    cx={ringRadius}
                    cy={ringRadius}
                    r={ringRadius - 2}
                    fill="rgba(10, 16, 26, 0.86)"
                    stroke="rgba(56, 189, 248, 0.42)"
                    strokeWidth={1.5}
                  />
                  {/* 扇区分割线 */}
                  {slotCount >= 2 &&
                    control.slots.map((slot, index) => {
                      const span = (Math.PI * 2) / slotCount;
                      const boundaryAngle = -Math.PI / 2 + index * span - span / 2;
                      const x1 = ringRadius + Math.cos(boundaryAngle) * WHEEL_CANCEL_RADIUS_PX;
                      const y1 = ringRadius + Math.sin(boundaryAngle) * WHEEL_CANCEL_RADIUS_PX;
                      const x2 = ringRadius + Math.cos(boundaryAngle) * (ringRadius - 2);
                      const y2 = ringRadius + Math.sin(boundaryAngle) * (ringRadius - 2);
                      return (
                        <line
                          key={slot.id}
                          x1={x1}
                          y1={y1}
                          x2={x2}
                          y2={y2}
                          stroke="rgba(226, 237, 247, 0.16)"
                          strokeWidth={1}
                        />
                      );
                    })}
                  {/* 当前高亮扇区 */}
                  {activeSectorIndex >= 0 && (
                    <path
                      d={buildWheelWedgePath(
                        ringRadius,
                        ringRadius,
                        WHEEL_CANCEL_RADIUS_PX,
                        ringRadius - 2,
                        activeSectorIndex,
                        slotCount,
                      )}
                      fill="rgba(56, 189, 248, 0.36)"
                      stroke="rgba(56, 189, 248, 0.9)"
                      strokeWidth={1.5}
                    />
                  )}
                  {/* 中心取消区圆环 */}
                  <circle
                    cx={ringRadius}
                    cy={ringRadius}
                    r={WHEEL_CANCEL_RADIUS_PX}
                    fill={activeSectorIndex < 0 ? 'rgba(248, 113, 113, 0.24)' : 'rgba(15, 23, 36, 0.92)'}
                    stroke={activeSectorIndex < 0 ? 'rgba(248, 113, 113, 0.72)' : 'rgba(226, 237, 247, 0.28)'}
                    strokeWidth={1.25}
                  />
                </svg>

                {/* 中心取消/确认提示 */}
                <div
                  className="km-wheel-center"
                  style={{
                    position: 'absolute',
                    left: '50%',
                    top: '50%',
                    transform: 'translate(-50%, -50%)',
                    width: `${WHEEL_CANCEL_RADIUS_PX * 2}px`,
                    height: `${WHEEL_CANCEL_RADIUS_PX * 2}px`,
                    display: 'flex',
                    alignItems: 'center',
                    justifyContent: 'center',
                    fontSize: '10px',
                    fontWeight: 700,
                    color: activeSlot ? 'var(--accent-primary, #38bdf8)' : 'rgba(248, 113, 113, 0.92)',
                    textAlign: 'center',
                  }}
                >
                  {activeSlot ? activeSlot.label : '取消'}
                </div>

                {/* 环形排布的各槽位标签 */}
                {control.slots.map((slot, index) => {
                  const angle = -Math.PI / 2 + (index * Math.PI * 2) / Math.max(1, slotCount);
                  const px = ringRadius + Math.cos(angle) * itemRadius;
                  const py = ringRadius + Math.sin(angle) * itemRadius;
                  const isSectorActive = activeSectorIndex === index;
                  const codesText = slot.codes.map(formatKeyCodeLabel).join('+');
                  return (
                    <div
                      key={slot.id}
                      className="km-wheel-sector"
                      data-active={isSectorActive ? 'true' : 'false'}
                      style={{
                        position: 'absolute',
                        left: `${px}px`,
                        top: `${py}px`,
                        transform: `translate(-50%, -50%) scale(${isSectorActive ? 1.12 : 1})`,
                        display: 'flex',
                        flexDirection: 'column',
                        alignItems: 'center',
                        justifyContent: 'center',
                        minWidth: '34px',
                        padding: '3px 6px',
                        borderRadius: '999px',
                        backgroundColor: isSectorActive
                          ? 'rgba(56, 189, 248, 0.88)'
                          : 'rgba(15, 23, 36, 0.72)',
                        border: isSectorActive
                          ? '1px solid #ffffff'
                          : '1px solid rgba(226, 237, 247, 0.24)',
                        color: isSectorActive ? '#09101d' : '#e6edf7',
                        boxShadow: isSectorActive ? '0 0 14px rgba(56, 189, 248, 0.7)' : 'none',
                        transition: 'transform 90ms ease, background-color 90ms ease',
                      }}
                    >
                      <span
                        className="km-wheel-sector-label"
                        style={{ fontSize: '11px', fontWeight: 700, lineHeight: 1.1, whiteSpace: 'nowrap' }}
                      >
                        {slot.label}
                      </span>
                      {codesText !== slot.label && (
                        <span
                          className="km-wheel-sector-code"
                          style={{ fontSize: '9px', lineHeight: 1, opacity: 0.8, whiteSpace: 'nowrap' }}
                        >
                          {codesText}
                        </span>
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        );
      })}

      {/* 编辑态顶部工具栏 */}
      {editMode && (
        <div
          className="km-edit-toolbar"
          data-testid="keymapping-edit-toolbar"
          onMouseDown={stopPanelPropagation}
          onTouchStart={stopPanelPropagation}
          style={{
            position: 'absolute',
            top: '6px',
            left: '8px',
            right: '8px',
            zIndex: 30,
            display: 'flex',
            flexWrap: 'nowrap',
            overflowX: 'auto',
            alignItems: 'center',
            justifyContent: 'space-between',
            gap: '4px',
            padding: '4px 6px',
            borderRadius: '10px',
            border: '1px solid rgba(226, 237, 247, 0.2)',
            backgroundColor: 'rgba(15, 23, 36, 0.94)',
            color: 'var(--text-primary, #e6edf7)',
            boxShadow: '0 8px 26px rgba(0, 0, 0, 0.45)',
            backdropFilter: 'blur(10px)',
            pointerEvents: 'auto',
          }}
        >
          <div className="km-edit-toolbar-group" style={{ display: 'inline-flex', alignItems: 'center', gap: '4px', flexShrink: 0 }}>
            <button
              type="button"
              className="km-edit-btn"
              disabled={profile.controls.length >= MAX_CONTROLS}
              onClick={() => handleAddControl('button')}
              style={toolbarButtonStyle(false)}
            >
              <Plus size={13} aria-hidden="true" />
              {DOCK_COPY.keyMappingAddButton}
            </button>
            <button
              type="button"
              className="km-edit-btn"
              disabled={profile.controls.length >= MAX_CONTROLS}
              onClick={() => handleAddControl('joystick')}
              style={toolbarButtonStyle(false)}
            >
              <Gamepad2 size={13} aria-hidden="true" />
              {DOCK_COPY.keyMappingAddJoystick}
            </button>
            <button
              type="button"
              className="km-edit-btn"
              disabled={profile.controls.length >= MAX_CONTROLS}
              onClick={() => handleAddControl('wheel')}
              style={toolbarButtonStyle(false)}
            >
              <Disc size={13} aria-hidden="true" />
              {DOCK_COPY.keyMappingAddWheel}
            </button>
          </div>

          <label
            className="km-edit-opacity"
            style={{
              display: 'inline-flex',
              alignItems: 'center',
              gap: '5px',
              flexShrink: 0,
              whiteSpace: 'nowrap',
              fontSize: '10.5px',
              color: 'rgba(226, 237, 247, 0.85)',
              padding: '0 2px',
            }}
          >
            <span>{DOCK_COPY.keyMappingOpacityLabel}</span>
            <input
              type="range"
              min={0.25}
              max={0.95}
              step={0.01}
              value={effectiveOpacity}
              onChange={(e) => {
                const nextOpacity = clampOpacity(Number(e.target.value));
                onOpacityChange(nextOpacity);
                onUpdateProfile({ ...profile, opacity: nextOpacity });
              }}
              style={{ width: '52px', accentColor: 'var(--accent-primary, #38bdf8)' }}
            />
            <span style={{ minWidth: '28px', textAlign: 'right', fontVariantNumeric: 'tabular-nums' }}>
              {Math.round(effectiveOpacity * 100)}%
            </span>
          </label>

          <div className="km-edit-toolbar-group" style={{ display: 'inline-flex', alignItems: 'center', gap: '4px', flexShrink: 0 }}>
            <button
              type="button"
              className="km-edit-btn"
              onClick={() => {
                setJsonError(null);
                setJsonNotice(null);
                setJsonPanelMode((prev) => (prev === 'export' ? null : 'export'));
              }}
              style={toolbarButtonStyle(false)}
            >
              <Download size={13} aria-hidden="true" />
              {DOCK_COPY.keyMappingExportJson}
            </button>
            <button
              type="button"
              className="km-edit-btn"
              onClick={() => {
                setJsonError(null);
                setJsonNotice(null);
                setJsonPanelMode((prev) => (prev === 'import' ? null : 'import'));
              }}
              style={toolbarButtonStyle(false)}
            >
              <Upload size={13} aria-hidden="true" />
              {DOCK_COPY.keyMappingImportJson}
            </button>
            <button
              type="button"
              className="km-edit-btn"
              onClick={() => {
                setSelectedControlId(null);
                setJsonPanelMode(null);
                onRestoreDefaults();
              }}
              style={toolbarButtonStyle(false)}
            >
              <RotateCcw size={13} aria-hidden="true" />
              {DOCK_COPY.keyMappingRestoreDefaults}
            </button>
            <button
              type="button"
              className="km-edit-btn km-edit-btn-primary"
              data-testid="keymapping-edit-save"
              onClick={onExitEditMode}
              style={toolbarButtonStyle(true)}
            >
              <Check size={13} aria-hidden="true" />
              {DOCK_COPY.keyMappingSaveLayout}
            </button>
          </div>
        </div>
      )}

      {/* 编辑态：选中控件的属性弹窗 */}
      {editMode && selectedControl && (
        <div
          className="km-inspector"
          data-testid="keymapping-control-inspector"
          onMouseDown={stopPanelPropagation}
          onTouchStart={stopPanelPropagation}
          style={{
            position: 'absolute',
            top: '50px',
            bottom: '8px',
            ...(selectedControl.x < 0.5 ? { right: '10px' } : { left: '10px' }),
            zIndex: 32,
            width: 'min(284px, calc(100% - 20px))',
            overflowY: 'auto',
            display: 'flex',
            flexDirection: 'column',
            gap: '8px',
            padding: '9px 11px',
            borderRadius: '12px',
            border: '1px solid rgba(56, 189, 248, 0.35)',
            backgroundColor: 'rgba(15, 23, 36, 0.95)',
            color: 'var(--text-primary, #e6edf7)',
            boxShadow: '0 10px 28px rgba(0, 0, 0, 0.5)',
            backdropFilter: 'blur(10px)',
            pointerEvents: 'auto',
            fontSize: '12px',
          }}
        >
          <div
            className="km-inspector-header"
            style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: '8px' }}
          >
            <span className="km-inspector-title" style={{ fontWeight: 700, fontSize: '12.5px' }}>
              {selectedControl.kind === 'button'
                ? '按键属性'
                : selectedControl.kind === 'joystick'
                  ? '摇杆属性'
                  : '技能轮盘属性'}
            </span>
            <button
              type="button"
              className="km-edit-btn"
              aria-label={DOCK_COPY.closePanel}
              onClick={() => setSelectedControlId(null)}
              style={{ ...toolbarButtonStyle(false), padding: '3px 6px' }}
            >
              <X size={13} aria-hidden="true" />
            </button>
          </div>

          <div className="km-inspector-body" style={{ display: 'flex', flexDirection: 'column', gap: '8px' }}>
            {/* 通用属性：标签与尺寸 */}
            <label className="km-inspector-field" style={inspectorFieldStyle}>
              <span>名称</span>
              <input
                type="text"
                className="km-inspector-input"
                maxLength={24}
                value={selectedControl.label}
                onChange={(e) => {
                  const val = e.target.value;
                  updateControl(selectedControl.id, (c) => ({ ...c, label: val }));
                }}
                onBlur={(e) => {
                  if (!e.target.value.trim()) {
                    const fallback =
                      selectedControl.kind === 'button'
                        ? '按键'
                        : selectedControl.kind === 'joystick'
                          ? 'WASD'
                          : '轮盘';
                    updateControl(selectedControl.id, (c) => ({ ...c, label: fallback }));
                  }
                }}
                style={inspectorInputStyle}
              />
            </label>

            <label className="km-inspector-field" style={inspectorFieldStyle}>
              <span>尺寸 ({selectedControl.size}px)</span>
              <input
                type="range"
                min={38}
                max={180}
                step={2}
                value={selectedControl.size}
                onChange={(e) => {
                  const size = Math.min(180, Math.max(38, Math.round(Number(e.target.value))));
                  updateControl(selectedControl.id, (c) => ({ ...c, size }));
                }}
                style={{ width: '100%', accentColor: 'var(--accent-primary, #38bdf8)' }}
              />
            </label>

            {/* 按钮专属配置 */}
            {selectedControl.kind === 'button' && (
              <ButtonInspectorSection
                control={selectedControl}
                onChange={(nextAction) =>
                  updateControl(selectedControl.id, (c) =>
                    c.kind === 'button' ? { ...c, action: nextAction } : c,
                  )
                }
              />
            )}

            {/* 摇杆专属配置 */}
            {selectedControl.kind === 'joystick' && (
              <JoystickInspectorSection
                control={selectedControl}
                onChange={(patch) =>
                  updateControl(selectedControl.id, (c) =>
                    c.kind === 'joystick' ? { ...c, ...patch } : c,
                  )
                }
              />
            )}

            {/* 轮盘专属配置 */}
            {selectedControl.kind === 'wheel' && (
              <WheelInspectorSection
                control={selectedControl}
                onChange={(slots) =>
                  updateControl(selectedControl.id, (c) => (c.kind === 'wheel' ? { ...c, slots } : c))
                }
              />
            )}
          </div>

          <div
            className="km-inspector-footer"
            style={{
              display: 'flex',
              justifyContent: 'flex-end',
              paddingTop: '4px',
              borderTop: '1px solid rgba(226, 237, 247, 0.12)',
            }}
          >
            <button
              type="button"
              className="km-edit-btn km-edit-btn-danger"
              onClick={() => removeControl(selectedControl.id)}
              style={{
                ...toolbarButtonStyle(false),
                color: '#fca5a5',
                borderColor: 'rgba(248, 113, 113, 0.42)',
                backgroundColor: 'rgba(248, 113, 113, 0.14)',
              }}
            >
              <Trash2 size={13} aria-hidden="true" />
              删除控件
            </button>
          </div>
        </div>
      )}

      {/* 编辑态：内联 JSON 导出/导入面板 */}
      {editMode && jsonPanelMode && (
        <div
          className="km-json-panel"
          data-testid="keymapping-json-panel"
          onMouseDown={stopPanelPropagation}
          onTouchStart={stopPanelPropagation}
          style={{
            position: 'absolute',
            top: '50%',
            left: '50%',
            transform: 'translate(-50%, -50%)',
            zIndex: 35,
            width: 'min(460px, calc(100% - 28px))',
            maxHeight: 'calc(100% - 96px)',
            display: 'flex',
            flexDirection: 'column',
            gap: '8px',
            padding: '12px 14px',
            borderRadius: '14px',
            border: '1px solid rgba(56, 189, 248, 0.4)',
            backgroundColor: 'rgba(13, 19, 30, 0.97)',
            color: 'var(--text-primary, #e6edf7)',
            boxShadow: '0 14px 36px rgba(0, 0, 0, 0.6)',
            backdropFilter: 'blur(12px)',
            pointerEvents: 'auto',
          }}
        >
          <div
            className="km-json-header"
            style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: '8px' }}
          >
            <strong style={{ fontSize: '13px' }}>
              {jsonPanelMode === 'export' ? '导出当前键位方案 JSON' : '导入键位方案 JSON'}
            </strong>
            <button
              type="button"
              className="km-edit-btn"
              aria-label={DOCK_COPY.closePanel}
              onClick={() => {
                setJsonPanelMode(null);
                setJsonError(null);
                setJsonNotice(null);
              }}
              style={{ ...toolbarButtonStyle(false), padding: '3px 6px' }}
            >
              <X size={14} aria-hidden="true" />
            </button>
          </div>

          <textarea
            className="km-json-textarea"
            readOnly={jsonPanelMode === 'export'}
            value={jsonPanelMode === 'export' ? exportedJson : importJsonText}
            onChange={(e) => {
              if (jsonPanelMode === 'import') {
                setImportJsonText(e.target.value);
                if (jsonError) setJsonError(null);
              }
            }}
            placeholder={
              jsonPanelMode === 'import'
                ? '在此粘贴导出的键位 JSON（支持 { "schemaVersion": 1, "profile": ... } 或裸方案对象）…'
                : undefined
            }
            rows={8}
            style={{
              width: '100%',
              minHeight: '140px',
              resize: 'vertical',
              padding: '8px 10px',
              borderRadius: '8px',
              border: '1px solid rgba(226, 237, 247, 0.2)',
              backgroundColor: 'rgba(6, 10, 18, 0.86)',
              color: '#e6edf7',
              fontFamily: 'var(--font-mono, ui-monospace, monospace)',
              fontSize: '11.5px',
              lineHeight: 1.45,
            }}
          />

          {jsonError && (
            <div className="km-json-error" role="alert" style={{ fontSize: '12px', color: '#f87171' }}>
              {jsonError}
            </div>
          )}
          {jsonNotice && (
            <div className="km-json-notice" style={{ fontSize: '12px', color: '#38bdf8' }}>
              {jsonNotice}
            </div>
          )}

          <div
            className="km-json-actions"
            style={{ display: 'flex', justifyContent: 'flex-end', gap: '8px' }}
          >
            <button
              type="button"
              className="km-edit-btn"
              onClick={() => {
                setJsonPanelMode(null);
                setJsonError(null);
                setJsonNotice(null);
              }}
              style={toolbarButtonStyle(false)}
            >
              {DOCK_COPY.closePanel}
            </button>
            {jsonPanelMode === 'export' ? (
              <button
                type="button"
                className="km-edit-btn km-edit-btn-primary"
                onClick={() => void handleCopyExportJson()}
                style={toolbarButtonStyle(true)}
              >
                <Copy size={13} aria-hidden="true" />
                复制 JSON
              </button>
            ) : (
              <button
                type="button"
                className="km-edit-btn km-edit-btn-primary"
                onClick={handleConfirmImportJson}
                style={toolbarButtonStyle(true)}
              >
                <Check size={13} aria-hidden="true" />
                确认导入
              </button>
            )}
          </div>
        </div>
      )}
    </div>
  );
};

/* ==================== 编辑态控件属性子面板 ==================== */

function KeyCodeSelect({
  value,
  onChange,
  ariaLabel,
}: {
  value: string;
  onChange: (code: string) => void;
  ariaLabel?: string;
}) {
  const hasOption = COMMON_BINDABLE_KEYS.some((item) => item.code === value);
  return (
    <select
      className="km-inspector-select"
      aria-label={ariaLabel}
      value={value}
      onChange={(e) => onChange(e.target.value)}
      style={inspectorInputStyle}
    >
      {!hasOption && value && <option value={value}>{formatKeyCodeLabel(value)} ({value})</option>}
      {COMMON_BINDABLE_KEYS.map((item) => (
        <option key={item.code} value={item.code}>
          {item.label} ({item.code})
        </option>
      ))}
    </select>
  );
}

function ButtonInspectorSection({
  control,
  onChange,
}: {
  control: KeyMappingButtonControl;
  onChange: (action: KeyMappingButtonAction) => void;
}) {
  const { action } = control;

  const handleActionTypeChange = (nextType: KeyMappingButtonAction['type']) => {
    if (nextType === action.type) return;
    if (nextType === 'key') {
      onChange({ type: 'key', code: 'Space', hold: false });
    } else if (nextType === 'shortcut') {
      onChange({ type: 'shortcut', codes: ['ControlLeft', 'KeyC'] });
    } else if (nextType === 'mouse') {
      onChange({ type: 'mouse', button: 'left', hold: true });
    } else {
      onChange({ type: 'macro', macroId: 'macro-1' });
    }
  };

  return (
    <>
      <label className="km-inspector-field" style={inspectorFieldStyle}>
        <span>触发动作类型</span>
        <select
          className="km-inspector-select"
          value={action.type}
          onChange={(e) => handleActionTypeChange(e.target.value as KeyMappingButtonAction['type'])}
          style={inspectorInputStyle}
        >
          <option value="key">单键 (Key)</option>
          <option value="shortcut">组合快捷键 (Shortcut)</option>
          <option value="mouse">鼠标按键 (Mouse)</option>
          <option value="macro">宏命令 (Macro)</option>
        </select>
      </label>

      {action.type === 'key' && (
        <>
          <label className="km-inspector-field" style={inspectorFieldStyle}>
            <span>绑定键码</span>
            <KeyCodeSelect
              value={action.code}
              onChange={(code) => onChange({ ...action, code })}
              ariaLabel="绑定键码"
            />
          </label>
          <label
            className="km-inspector-row"
            style={{ display: 'inline-flex', alignItems: 'center', gap: '6px', cursor: 'pointer' }}
          >
            <input
              type="checkbox"
              checked={action.hold}
              onChange={(e) => onChange({ ...action, hold: e.target.checked })}
              style={{ accentColor: 'var(--accent-primary, #38bdf8)' }}
            />
            <span>按住持续按下（松开释放）</span>
          </label>
        </>
      )}

      {action.type === 'shortcut' && (() => {
        const { modifiers, primaryKey } = splitShortcutCodes(action.codes);
        const toggleModifier = (modCode: string) => {
          const nextMods = modifiers.includes(modCode)
            ? modifiers.filter((m) => m !== modCode)
            : [...modifiers, modCode];
          onChange({ type: 'shortcut', codes: [...nextMods, primaryKey] });
        };
        return (
          <>
            <div className="km-inspector-field" style={inspectorFieldStyle}>
              <span>修饰键</span>
              <div className="km-inspector-row" style={{ display: 'flex', flexWrap: 'wrap', gap: '6px' }}>
                {SHORTCUT_MODIFIERS.map((mod) => {
                  const active = modifiers.includes(mod.code);
                  return (
                    <button
                      key={mod.code}
                      type="button"
                      className="km-edit-btn"
                      onClick={() => toggleModifier(mod.code)}
                      style={toolbarButtonStyle(active)}
                    >
                      {mod.label}
                    </button>
                  );
                })}
              </div>
            </div>
            <label className="km-inspector-field" style={inspectorFieldStyle}>
              <span>主键</span>
              <KeyCodeSelect
                value={primaryKey}
                onChange={(code) => onChange({ type: 'shortcut', codes: [...modifiers, code] })}
                ariaLabel="快捷键主键"
              />
            </label>
          </>
        );
      })()}

      {action.type === 'mouse' && (
        <>
          <label className="km-inspector-field" style={inspectorFieldStyle}>
            <span>鼠标按键</span>
            <select
              className="km-inspector-select"
              value={action.button}
              onChange={(e) => onChange({ ...action, button: e.target.value as MouseButtonKind })}
              style={inspectorInputStyle}
            >
              {MOUSE_BUTTON_OPTIONS.map((opt) => (
                <option key={opt.value} value={opt.value}>
                  {opt.label}
                </option>
              ))}
            </select>
          </label>
          <label
            className="km-inspector-row"
            style={{ display: 'inline-flex', alignItems: 'center', gap: '6px', cursor: 'pointer' }}
          >
            <input
              type="checkbox"
              checked={action.hold}
              onChange={(e) => onChange({ ...action, hold: e.target.checked })}
              style={{ accentColor: 'var(--accent-primary, #38bdf8)' }}
            />
            <span>按住持续按下（松开释放）</span>
          </label>
        </>
      )}

      {action.type === 'macro' && (
        <label className="km-inspector-field" style={inspectorFieldStyle}>
          <span>宏 ID</span>
          <input
            type="text"
            className="km-inspector-input"
            maxLength={64}
            value={action.macroId}
            onChange={(e) => onChange({ type: 'macro', macroId: e.target.value })}
            onBlur={(e) => {
              const trimmed = e.target.value.trim();
              onChange({ type: 'macro', macroId: trimmed || 'macro-1' });
            }}
            style={inspectorInputStyle}
          />
        </label>
      )}
    </>
  );
}

function JoystickInspectorSection({
  control,
  onChange,
}: {
  control: KeyMappingJoystickControl;
  onChange: (patch: Partial<KeyMappingJoystickControl>) => void;
}) {
  const isWasd =
    control.upCode === 'KeyW' &&
    control.downCode === 'KeyS' &&
    control.leftCode === 'KeyA' &&
    control.rightCode === 'KeyD';
  const isArrows =
    control.upCode === 'ArrowUp' &&
    control.downCode === 'ArrowDown' &&
    control.leftCode === 'ArrowLeft' &&
    control.rightCode === 'ArrowRight';

  return (
    <>
      <div className="km-inspector-field" style={inspectorFieldStyle}>
        <span>方向键预设</span>
        <div className="km-inspector-row" style={{ display: 'flex', gap: '6px' }}>
          <button
            type="button"
            className="km-edit-btn"
            onClick={() =>
              onChange({
                label: 'WASD',
                upCode: 'KeyW',
                downCode: 'KeyS',
                leftCode: 'KeyA',
                rightCode: 'KeyD',
              })
            }
            style={toolbarButtonStyle(isWasd)}
          >
            WASD
          </button>
          <button
            type="button"
            className="km-edit-btn"
            onClick={() =>
              onChange({
                label: '方向键',
                upCode: 'ArrowUp',
                downCode: 'ArrowDown',
                leftCode: 'ArrowLeft',
                rightCode: 'ArrowRight',
              })
            }
            style={toolbarButtonStyle(isArrows)}
          >
            方向键 (↑↓←→)
          </button>
        </div>
      </div>

      <label className="km-inspector-field" style={inspectorFieldStyle}>
        <span>中心死区 ({Math.round(control.deadzone * 100)}%)</span>
        <input
          type="range"
          min={0.05}
          max={0.6}
          step={0.05}
          value={control.deadzone}
          onChange={(e) => onChange({ deadzone: Number(e.target.value) })}
          style={{ width: '100%', accentColor: 'var(--accent-primary, #38bdf8)' }}
        />
      </label>
    </>
  );
}

function WheelInspectorSection({
  control,
  onChange,
}: {
  control: KeyMappingWheelControl;
  onChange: (slots: KeyMappingWheelSlot[]) => void;
}) {
  const handleSlotLabelChange = (slotId: string, label: string) => {
    onChange(control.slots.map((s) => (s.id === slotId ? { ...s, label } : s)));
  };

  const handleSlotLabelBlur = (slotId: string, fallbackIndex: number) => {
    onChange(
      control.slots.map((s) =>
        s.id === slotId && !s.label.trim() ? { ...s, label: String(fallbackIndex + 1) } : s,
      ),
    );
  };

  const handleSlotKeyChange = (slotId: string, value: string) => {
    const codes = value.includes('+') ? value.split('+').filter(Boolean) : [value];
    onChange(control.slots.map((s) => (s.id === slotId ? { ...s, codes } : s)));
  };

  const handleRemoveSlot = (slotId: string) => {
    if (control.slots.length <= 2) return;
    onChange(control.slots.filter((s) => s.id !== slotId));
  };

  const handleAddSlot = () => {
    if (control.slots.length >= 8) return;
    const nextIndex = control.slots.length + 1;
    const nextDigit = Math.min(9, nextIndex);
    onChange([
      ...control.slots,
      {
        id: `slot-${nextIndex}-${Math.random().toString(36).slice(2, 5)}`,
        label: String(nextIndex),
        codes: [`Digit${nextDigit}`],
      },
    ]);
  };

  return (
    <div className="km-inspector-field" style={inspectorFieldStyle}>
      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: '6px' }}>
        <span>轮盘槽位 ({control.slots.length}/8)</span>
        <button
          type="button"
          className="km-edit-btn"
          disabled={control.slots.length >= 8}
          onClick={handleAddSlot}
          style={{ ...toolbarButtonStyle(false), padding: '2px 7px' }}
        >
          <Plus size={12} aria-hidden="true" />
          添加槽位
        </button>
      </div>
      <div className="km-inspector-slots" style={{ display: 'flex', flexDirection: 'column', gap: '5px' }}>
        {control.slots.map((slot, index) => {
          const joined = slot.codes.join('+');
          const isSingleCommon =
            slot.codes.length === 1 && COMMON_BINDABLE_KEYS.some((item) => item.code === slot.codes[0]);
          return (
            <div
              key={slot.id}
              className="km-inspector-slot-row"
              style={{ display: 'flex', alignItems: 'center', gap: '5px' }}
            >
              <input
                type="text"
                className="km-inspector-input"
                maxLength={16}
                value={slot.label}
                aria-label="槽位名称"
                onChange={(e) => handleSlotLabelChange(slot.id, e.target.value)}
                onBlur={() => handleSlotLabelBlur(slot.id, index)}
                style={{ ...inspectorInputStyle, width: '74px', flex: '0 0 74px' }}
              />
              <select
                className="km-inspector-select"
                aria-label="槽位键码"
                value={joined}
                onChange={(e) => handleSlotKeyChange(slot.id, e.target.value)}
                style={{ ...inspectorInputStyle, flex: 1, minWidth: 0 }}
              >
                {!isSingleCommon && (
                  <option value={joined}>{slot.codes.map(formatKeyCodeLabel).join('+')}</option>
                )}
                {COMMON_BINDABLE_KEYS.map((item) => (
                  <option key={item.code} value={item.code}>
                    {item.label} ({item.code})
                  </option>
                ))}
              </select>
              <button
                type="button"
                className="km-edit-btn"
                aria-label="删除槽位"
                disabled={control.slots.length <= 2}
                onClick={() => handleRemoveSlot(slot.id)}
                style={{ ...toolbarButtonStyle(false), padding: '4px 6px' }}
              >
                <X size={12} aria-hidden="true" />
              </button>
            </div>
          );
        })}
      </div>
      <span style={{ fontSize: '10.5px', color: 'rgba(226, 237, 247, 0.65)' }}>
        {DOCK_COPY.keyMappingWheelHint}
      </span>
    </div>
  );
}

/* ==================== 基础内联样式辅助（未加载 global.css 时也保持清晰可用） ==================== */

function toolbarButtonStyle(primary: boolean): React.CSSProperties {
  return {
    display: 'inline-flex',
    alignItems: 'center',
    justifyContent: 'center',
    gap: '3px',
    padding: '3px 7px',
    borderRadius: '7px',
    border: primary ? '1px solid var(--accent-primary, #38bdf8)' : '1px solid rgba(226, 237, 247, 0.2)',
    backgroundColor: primary ? 'var(--accent-primary, #38bdf8)' : 'rgba(27, 38, 54, 0.85)',
    color: primary ? '#09101d' : 'var(--text-primary, #e6edf7)',
    fontSize: '11px',
    fontWeight: 600,
    cursor: 'pointer',
    whiteSpace: 'nowrap',
    flexShrink: 0,
  };
}

const inspectorFieldStyle: React.CSSProperties = {
  display: 'flex',
  flexDirection: 'column',
  gap: '4px',
  fontSize: '11.5px',
  color: 'rgba(226, 237, 247, 0.88)',
};

const inspectorInputStyle: React.CSSProperties = {
  width: '100%',
  padding: '5px 7px',
  borderRadius: '7px',
  border: '1px solid rgba(226, 237, 247, 0.2)',
  backgroundColor: 'rgba(9, 14, 24, 0.85)',
  color: 'var(--text-primary, #e6edf7)',
  fontSize: '11.5px',
};
