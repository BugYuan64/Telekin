/**
 * 移动端与触控屏专属物理级虚拟电脑全键盘组件（支持嵌入式面板模式与半透明悬浮底栏模式）。
 *
 * 职责：
 * - 提供标准 6 行 PC 物理键位（Esc、F1–F12、PrtSc/Ins/Del、数字与符号、QWERTY 字母区、
 *   粘滞 Ctrl/Alt/Shift/Win、AltGr、Home/End/PgUp/PgDn 与方向键），绕过 Android 输入法干扰直发 `KeyboardEvent.code`；
 * - 普通按键支持按住连发/长按（如 Backspace、方向键、WASD）与多指并发，卸载或失焦时自动释放全部在按按键；
 * - 粘滞修饰键（`ControlLeft`、`AltLeft`、`ShiftLeft`、`MetaLeft`）切换按住状态并高亮显示；
 * - 严格隔离触控与指针事件传播，防止按键操作穿透至远端桌面画面。
 */

import React, { useCallback, useEffect, useRef, useState } from 'react';

import { COPY } from '../../copy/zhCN';
import { triggerMobileHaptic } from '../../desktop/tauriBridge';

export interface MobilePcKeyboardProps {
  variant?: 'panel' | 'floating';
  stickyModifiers: ReadonlySet<string>;
  hapticEnabled?: boolean;
  onToggleStickyModifier: (code: string) => void;
  onKeyEvent: (code: string, pressed: boolean) => void;
  onReleaseInputs: () => void;
  onClose?: () => void;
}

export type PcKeyKind = 'char' | 'fn' | 'mod' | 'nav';
export type PcKeyWidth = 'normal' | 'wide' | 'space';

export interface PcKeyDefinition {
  code: string;
  label: string;
  ariaLabel?: string;
  kind?: PcKeyKind;
  width?: PcKeyWidth;
  sticky?: boolean;
}

/** 参与粘滞切换的左区修饰键集合。 */
export const STICKY_MODIFIER_CODES: ReadonlySet<string> = new Set([
  'ControlLeft',
  'AltLeft',
  'ShiftLeft',
  'MetaLeft',
]);

/** 标准 6 行虚拟电脑全键盘布局定义（所有 `code` 与被控端 `telekin-host` 物理键码表对齐）。 */
export const PC_KEYBOARD_ROWS: readonly (readonly PcKeyDefinition[])[] = [
  // Row 0: Function row
  [
    { code: 'Escape', label: 'Esc', ariaLabel: 'Escape', kind: 'fn' },
    { code: 'F1', label: 'F1', kind: 'fn' },
    { code: 'F2', label: 'F2', kind: 'fn' },
    { code: 'F3', label: 'F3', kind: 'fn' },
    { code: 'F4', label: 'F4', kind: 'fn' },
    { code: 'F5', label: 'F5', kind: 'fn' },
    { code: 'F6', label: 'F6', kind: 'fn' },
    { code: 'F7', label: 'F7', kind: 'fn' },
    { code: 'F8', label: 'F8', kind: 'fn' },
    { code: 'F9', label: 'F9', kind: 'fn' },
    { code: 'F10', label: 'F10', kind: 'fn' },
    { code: 'F11', label: 'F11', kind: 'fn' },
    { code: 'F12', label: 'F12', kind: 'fn' },
    { code: 'PrintScreen', label: 'PrtSc', ariaLabel: 'Print Screen', kind: 'fn' },
    { code: 'Insert', label: 'Ins', ariaLabel: 'Insert', kind: 'fn' },
    { code: 'Delete', label: 'Del', ariaLabel: 'Delete', kind: 'fn' },
  ],
  // Row 1: Number row
  [
    { code: 'Backquote', label: '`', ariaLabel: 'Backquote' },
    { code: 'Digit1', label: '1' },
    { code: 'Digit2', label: '2' },
    { code: 'Digit3', label: '3' },
    { code: 'Digit4', label: '4' },
    { code: 'Digit5', label: '5' },
    { code: 'Digit6', label: '6' },
    { code: 'Digit7', label: '7' },
    { code: 'Digit8', label: '8' },
    { code: 'Digit9', label: '9' },
    { code: 'Digit0', label: '0' },
    { code: 'Minus', label: '-', ariaLabel: 'Minus' },
    { code: 'Equal', label: '=', ariaLabel: 'Equal' },
    { code: 'Backspace', label: '⌫', ariaLabel: 'Backspace', kind: 'mod', width: 'wide' },
  ],
  // Row 2: QWERTY top row
  [
    { code: 'Tab', label: 'Tab', kind: 'mod', width: 'wide' },
    { code: 'KeyQ', label: 'Q' },
    { code: 'KeyW', label: 'W' },
    { code: 'KeyE', label: 'E' },
    { code: 'KeyR', label: 'R' },
    { code: 'KeyT', label: 'T' },
    { code: 'KeyY', label: 'Y' },
    { code: 'KeyU', label: 'U' },
    { code: 'KeyI', label: 'I' },
    { code: 'KeyO', label: 'O' },
    { code: 'KeyP', label: 'P' },
    { code: 'BracketLeft', label: '[', ariaLabel: 'Left Bracket' },
    { code: 'BracketRight', label: ']', ariaLabel: 'Right Bracket' },
    { code: 'Backslash', label: '\\', ariaLabel: 'Backslash' },
    { code: 'Home', label: 'Home', kind: 'fn' },
  ],
  // Row 3: Home row
  [
    { code: 'CapsLock', label: 'Caps', ariaLabel: 'Caps Lock', kind: 'mod', width: 'wide' },
    { code: 'KeyA', label: 'A' },
    { code: 'KeyS', label: 'S' },
    { code: 'KeyD', label: 'D' },
    { code: 'KeyF', label: 'F' },
    { code: 'KeyG', label: 'G' },
    { code: 'KeyH', label: 'H' },
    { code: 'KeyJ', label: 'J' },
    { code: 'KeyK', label: 'K' },
    { code: 'KeyL', label: 'L' },
    { code: 'Semicolon', label: ';', ariaLabel: 'Semicolon' },
    { code: 'Quote', label: "'", ariaLabel: 'Quote' },
    { code: 'Enter', label: 'Enter', kind: 'mod', width: 'wide' },
    { code: 'End', label: 'End', kind: 'fn' },
  ],
  // Row 4: Shift row
  [
    { code: 'ShiftLeft', label: 'Shift', kind: 'mod', width: 'wide', sticky: true },
    { code: 'KeyZ', label: 'Z' },
    { code: 'KeyX', label: 'X' },
    { code: 'KeyC', label: 'C' },
    { code: 'KeyV', label: 'V' },
    { code: 'KeyB', label: 'B' },
    { code: 'KeyN', label: 'N' },
    { code: 'KeyM', label: 'M' },
    { code: 'Comma', label: ',', ariaLabel: 'Comma' },
    { code: 'Period', label: '.', ariaLabel: 'Period' },
    { code: 'Slash', label: '/', ariaLabel: 'Slash' },
    { code: 'ArrowUp', label: '↑', ariaLabel: 'Arrow Up', kind: 'nav' },
    { code: 'PageUp', label: 'PgUp', ariaLabel: 'Page Up', kind: 'fn' },
  ],
  // Row 5: Bottom row
  [
    { code: 'ControlLeft', label: 'Ctrl', kind: 'mod', width: 'wide', sticky: true },
    { code: 'MetaLeft', label: 'Win', ariaLabel: 'Windows', kind: 'mod', sticky: true },
    { code: 'AltLeft', label: 'Alt', kind: 'mod', sticky: true },
    { code: 'Space', label: 'Space', width: 'space' },
    { code: 'AltRight', label: 'AltGr', ariaLabel: 'AltGr', kind: 'mod' },
    { code: 'ArrowLeft', label: '←', ariaLabel: 'Arrow Left', kind: 'nav' },
    { code: 'ArrowDown', label: '↓', ariaLabel: 'Arrow Down', kind: 'nav' },
    { code: 'ArrowRight', label: '→', ariaLabel: 'Arrow Right', kind: 'nav' },
    { code: 'PageDown', label: 'PgDn', ariaLabel: 'Page Down', kind: 'fn' },
  ],
] as const;

function buildKeyClassName(keyDef: PcKeyDefinition): string {
  const classes = ['pc-kb-key'];
  if (keyDef.kind === 'fn') classes.push('pc-kb-key-fn');
  else if (keyDef.kind === 'mod') classes.push('pc-kb-key-mod');
  else if (keyDef.kind === 'nav') classes.push('pc-kb-key-nav');

  if (keyDef.sticky) classes.push('pc-kb-key-sticky');
  if (keyDef.width === 'wide') classes.push('pc-kb-key-wide');
  else if (keyDef.width === 'space') classes.push('pc-kb-key-space');

  return classes.join(' ');
}

/** 物理级虚拟电脑全键盘（支持 `panel` 内嵌与 `floating` 半透明底部悬浮两种形态）。 */
export const MobilePcKeyboard: React.FC<MobilePcKeyboardProps> = ({
  variant = 'panel',
  stickyModifiers,
  hapticEnabled = true,
  onToggleStickyModifier,
  onKeyEvent,
  onReleaseInputs,
  onClose,
}) => {
  const [pressedKeys, setPressedKeys] = useState<ReadonlySet<string>>(() => new Set());

  // 追踪所有当前处于按下状态的非粘滞按键，保证卸载或窗口失焦时不会残留卡键。
  const activeKeysRef = useRef<Set<string>>(new Set());
  const capturedKeysRef = useRef<Set<string>>(new Set());
  const lastTouchTsRef = useRef(0);

  // 粘滞键去重状态：确保 touch/pointer/click 混合事件流下每次点击仅切换一次。
  const stickyActivePointerRef = useRef<Set<string>>(new Set());
  const stickyTouchHandledRef = useRef<Set<string>>(new Set());
  const stickySuppressNextClickRef = useRef<Set<string>>(new Set());

  const onKeyEventRef = useRef(onKeyEvent);
  onKeyEventRef.current = onKeyEvent;

  const hapticEnabledRef = useRef(hapticEnabled);
  hapticEnabledRef.current = hapticEnabled;

  const releaseAllActiveKeys = useCallback((emitEvents: boolean) => {
    const active = Array.from(activeKeysRef.current);
    if (active.length === 0) return;
    activeKeysRef.current.clear();
    capturedKeysRef.current.clear();
    setPressedKeys(new Set());
    if (emitEvents) {
      for (const code of active) {
        onKeyEventRef.current(code, false);
      }
    }
  }, []);

  useEffect(() => {
    if (typeof window === 'undefined') return undefined;
    const handleWindowBlur = () => {
      releaseAllActiveKeys(true);
    };
    window.addEventListener('blur', handleWindowBlur);
    return () => {
      window.removeEventListener('blur', handleWindowBlur);
    };
  }, [releaseAllActiveKeys]);

  // 组件卸载时兜底释放所有未抬起的非粘滞按键。
  useEffect(() => {
    return () => {
      const active = Array.from(activeKeysRef.current);
      activeKeysRef.current.clear();
      capturedKeysRef.current.clear();
      for (const code of active) {
        onKeyEventRef.current(code, false);
      }
    };
  }, []);

  const pressNonStickyKey = useCallback((code: string) => {
    if (activeKeysRef.current.has(code)) return;
    activeKeysRef.current.add(code);
    setPressedKeys(new Set(activeKeysRef.current));
    triggerMobileHaptic('tick', hapticEnabledRef.current);
    onKeyEventRef.current(code, true);
  }, []);

  const releaseNonStickyKey = useCallback((code: string) => {
    capturedKeysRef.current.delete(code);
    if (!activeKeysRef.current.delete(code)) return;
    setPressedKeys(new Set(activeKeysRef.current));
    onKeyEventRef.current(code, false);
  }, []);

  const triggerStickyModifier = useCallback(
    (code: string) => {
      triggerMobileHaptic('tick', hapticEnabledRef.current);
      onToggleStickyModifier(code);
    },
    [onToggleStickyModifier],
  );

  const handleReleaseButtonClick = () => {
    triggerMobileHaptic('tick', hapticEnabledRef.current);
    releaseAllActiveKeys(false);
    onReleaseInputs();
  };

  const handleCloseButtonClick = () => {
    triggerMobileHaptic('tick', hapticEnabledRef.current);
    releaseAllActiveKeys(true);
    onClose?.();
  };

  const handleHeaderActionTouchStart = (e: React.TouchEvent) => {
    e.stopPropagation();
    e.preventDefault();
    lastTouchTsRef.current = Date.now();
  };

  const handleHeaderActionTouchEnd = (action: () => void) => (e: React.TouchEvent) => {
    e.stopPropagation();
    e.preventDefault();
    lastTouchTsRef.current = Date.now();
    action();
  };

  const handleHeaderActionClick = (action: () => void) => (e: React.MouseEvent) => {
    e.stopPropagation();
    if (Date.now() - lastTouchTsRef.current < 400) return;
    action();
  };

  const stopContainerPropagation = (e: React.SyntheticEvent) => {
    e.stopPropagation();
  };

  const rootClassName = variant === 'floating' ? 'pc-kb pc-kb-floating' : 'pc-kb pc-kb-panel';

  return (
    <div
      className={rootClassName}
      data-variant={variant}
      data-testid="mobile-pc-keyboard"
      role="group"
      aria-label={COPY.remote.mobileDock.keyboardTabPcFull}
      onTouchStart={stopContainerPropagation}
      onTouchMove={stopContainerPropagation}
      onTouchEnd={stopContainerPropagation}
      onTouchCancel={stopContainerPropagation}
      onPointerDown={stopContainerPropagation}
      onPointerUp={stopContainerPropagation}
      onPointerCancel={stopContainerPropagation}
      onMouseDown={stopContainerPropagation}
      onMouseUp={stopContainerPropagation}
      onMouseMove={stopContainerPropagation}
      onContextMenu={(e) => e.preventDefault()}
    >
      {variant === 'floating' && (
        <div className="pc-kb-header">
          <span className="pc-kb-title">{COPY.remote.mobileDock.keyboardTabPcFull}</span>
          <div className="pc-kb-header-actions">
            <button
              type="button"
              className="pc-kb-header-btn"
              onTouchStart={handleHeaderActionTouchStart}
              onTouchEnd={handleHeaderActionTouchEnd(handleReleaseButtonClick)}
              onClick={handleHeaderActionClick(handleReleaseButtonClick)}
            >
              {COPY.remote.releaseKeys}
            </button>
            <button
              type="button"
              className="pc-kb-header-btn pc-kb-header-btn-close"
              data-testid="mobile-pc-keyboard-close"
              onTouchStart={handleHeaderActionTouchStart}
              onTouchEnd={handleHeaderActionTouchEnd(handleCloseButtonClick)}
              onClick={handleHeaderActionClick(handleCloseButtonClick)}
            >
              收起
            </button>
          </div>
        </div>
      )}

      <div className="pc-kb-rows">
        {PC_KEYBOARD_ROWS.map((row, rowIndex) => (
          <div
            key={rowIndex}
            className={rowIndex === 0 ? 'pc-kb-row pc-kb-row-fn' : 'pc-kb-row'}
          >
            {row.map((keyDef) => {
              const { code, label, ariaLabel } = keyDef;
              const isSticky = Boolean(keyDef.sticky && STICKY_MODIFIER_CODES.has(code));
              const keyClassName = buildKeyClassName(keyDef);

              if (isSticky) {
                const isActive = stickyModifiers.has(code);
                return (
                  <button
                    key={code}
                    type="button"
                    className={keyClassName}
                    data-code={code}
                    data-active={isActive ? 'true' : 'false'}
                    aria-pressed={isActive}
                    aria-label={ariaLabel ?? label}
                    onPointerDown={(e) => {
                      e.stopPropagation();
                      if (e.pointerType === 'mouse' && e.button !== 0) return;
                      if (stickyTouchHandledRef.current.has(code)) return;
                      stickyActivePointerRef.current.add(code);
                      if (e.pointerType !== 'touch') {
                        stickySuppressNextClickRef.current.add(code);
                      }
                      triggerStickyModifier(code);
                    }}
                    onPointerUp={(e) => {
                      e.stopPropagation();
                      stickyActivePointerRef.current.delete(code);
                    }}
                    onPointerCancel={(e) => {
                      e.stopPropagation();
                      stickyActivePointerRef.current.delete(code);
                      stickySuppressNextClickRef.current.delete(code);
                    }}
                    onTouchStart={(e) => {
                      e.stopPropagation();
                      e.preventDefault();
                      lastTouchTsRef.current = Date.now();
                      if (stickyActivePointerRef.current.has(code)) return;
                      stickyTouchHandledRef.current.add(code);
                      triggerStickyModifier(code);
                    }}
                    onTouchMove={(e) => {
                      e.stopPropagation();
                      e.preventDefault();
                    }}
                    onTouchEnd={(e) => {
                      e.stopPropagation();
                      e.preventDefault();
                      stickyTouchHandledRef.current.delete(code);
                      stickyActivePointerRef.current.delete(code);
                    }}
                    onTouchCancel={(e) => {
                      e.stopPropagation();
                      e.preventDefault();
                      stickyTouchHandledRef.current.delete(code);
                      stickyActivePointerRef.current.delete(code);
                    }}
                    onMouseLeave={() => {
                      stickySuppressNextClickRef.current.delete(code);
                    }}
                    onClick={(e) => {
                      e.stopPropagation();
                      if (stickySuppressNextClickRef.current.delete(code)) return;
                      triggerStickyModifier(code);
                    }}
                    onContextMenu={(e) => e.preventDefault()}
                  >
                    {label}
                  </button>
                );
              }

              const isPressed = pressedKeys.has(code);
              return (
                <button
                  key={code}
                  type="button"
                  className={keyClassName}
                  data-code={code}
                  data-pressed={isPressed ? 'true' : 'false'}
                  aria-label={ariaLabel ?? label}
                  onPointerDown={(e) => {
                    e.stopPropagation();
                    if (e.pointerType === 'mouse' && e.button !== 0) return;
                    try {
                      if (typeof e.currentTarget.setPointerCapture === 'function') {
                        e.currentTarget.setPointerCapture(e.pointerId);
                        capturedKeysRef.current.add(code);
                      }
                    } catch {
                      // 合成事件或不支持 pointer capture 的环境忽略捕获异常。
                    }
                    pressNonStickyKey(code);
                  }}
                  onPointerUp={(e) => {
                    e.stopPropagation();
                    releaseNonStickyKey(code);
                  }}
                  onPointerCancel={(e) => {
                    e.stopPropagation();
                    releaseNonStickyKey(code);
                  }}
                  onLostPointerCapture={() => {
                    releaseNonStickyKey(code);
                  }}
                  onTouchStart={(e) => {
                    e.stopPropagation();
                    e.preventDefault();
                    lastTouchTsRef.current = Date.now();
                    pressNonStickyKey(code);
                  }}
                  onTouchMove={(e) => {
                    e.stopPropagation();
                    e.preventDefault();
                  }}
                  onTouchEnd={(e) => {
                    e.stopPropagation();
                    e.preventDefault();
                    lastTouchTsRef.current = Date.now();
                    releaseNonStickyKey(code);
                  }}
                  onTouchCancel={(e) => {
                    e.stopPropagation();
                    e.preventDefault();
                    releaseNonStickyKey(code);
                  }}
                  onMouseDown={(e) => {
                    e.stopPropagation();
                    if (e.button !== 0) return;
                    if (Date.now() - lastTouchTsRef.current < 400) return;
                    pressNonStickyKey(code);
                  }}
                  onMouseUp={(e) => {
                    e.stopPropagation();
                    releaseNonStickyKey(code);
                  }}
                  onMouseLeave={() => {
                    if (!capturedKeysRef.current.has(code)) {
                      releaseNonStickyKey(code);
                    }
                  }}
                  onContextMenu={(e) => e.preventDefault()}
                >
                  {label}
                </button>
              );
            })}
          </div>
        ))}
      </div>
    </div>
  );
};
