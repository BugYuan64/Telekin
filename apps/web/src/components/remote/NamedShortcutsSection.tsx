/**
 * 跨端共享的「命名快捷键与多步宏」交互管理组件（移动端键盘抽屉与桌面端快捷键抽屉共用）。
 *
 * 职责：
 * - 展示并一键触发已保存的命名快捷键与多步宏；
 * - 支持新建、编辑、删除前二次确认（`确定要删除快捷键「xxx」？`）与还原默认确认（`确定要还原默认快捷键与宏？`）；
 * - 宏执行期间显示进度状态并提供即时「停止宏」按钮。
 */

import React, { useState } from 'react';
import { Pencil, Play, Plus, RotateCcw, Square, Trash2, Zap } from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import {
  formatKeyCodesSummary,
  parseKeyCodesExpression,
  type MacroStep,
  type NamedRemoteShortcut,
} from './MobileMacros';

const DOCK_COPY = COPY.remote.mobileDock;

export interface NamedShortcutsSectionProps {
  shortcuts: readonly NamedRemoteShortcut[];
  runningMacroName?: string | null;
  onTriggerShortcut: (item: NamedRemoteShortcut) => void;
  onStopMacro?: () => void;
  onUpsertShortcut?: (draft: NamedRemoteShortcut) => { ok: true } | { ok: false; error: string };
  onDeleteShortcut?: (id: string) => void;
  onRestoreDefaults?: () => void;
  compact?: boolean;
}

interface EditorDraft {
  id: string | null;
  name: string;
  kind: 'shortcut' | 'macro';
  comboExpr: string;
  stepsText: string;
}

/** 将多步宏序列化为多行简易编辑语法：`shortcut: Ctrl+A | 80` / `text: hello | 50` / `key: Enter | 0`。 */
function serializeMacroStepsToLines(steps: readonly MacroStep[] | undefined): string {
  if (!steps || steps.length === 0) return 'Ctrl+A | 80\nCtrl+C | 0';
  return steps
    .map((step) => {
      if (step.kind === 'text') return `text:${step.text} | ${step.delayMs}`;
      if (step.kind === 'key') return `${formatKeyCodesSummary([step.code])} | ${step.delayMs}`;
      return `${formatKeyCodesSummary(step.codes)} | ${step.delayMs}`;
    })
    .join('\n');
}

/** 解析多行宏文本为 `MacroStep[]`，非法行返回错误文案。 */
function parseMacroLines(raw: string): { ok: true; steps: MacroStep[] } | { ok: false; error: string } {
  const lines = raw
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.length > 0);
  if (lines.length === 0) {
    return { ok: false, error: '请至少填写一步宏动作（每行一步，格式：按键组合 | 延迟毫秒）' };
  }

  const steps: MacroStep[] = [];
  for (let i = 0; i < lines.length; i += 1) {
    const [exprPart, delayPart] = lines[i].split('|').map((part) => part.trim());
    const parsedDelay = delayPart !== undefined && delayPart !== '' ? Number(delayPart) : 80;
    const delayMs = Number.isFinite(parsedDelay) ? Math.min(2000, Math.max(0, Math.round(parsedDelay))) : 80;

    if (/^text\s*:/i.test(exprPart)) {
      const text = exprPart.replace(/^text\s*:/i, '').trim();
      if (!text) {
        return { ok: false, error: `第 ${i + 1} 行文本步骤内容不能为空` };
      }
      steps.push({ kind: 'text', text, delayMs });
      continue;
    }

    const codes = parseKeyCodesExpression(exprPart);
    if (codes.length === 0) {
      return { ok: false, error: `第 ${i + 1} 行无法识别按键表达式「${exprPart}」` };
    }
    if (codes.length === 1) {
      steps.push({ kind: 'key', code: codes[0], delayMs });
    } else {
      steps.push({ kind: 'shortcut', codes, delayMs });
    }
  }

  return { ok: true, steps };
}

function summarizeShortcut(item: NamedRemoteShortcut): string {
  if (item.kind === 'macro') {
    return `${item.steps?.length ?? 0} 步宏`;
  }
  return formatKeyCodesSummary(item.codes ?? []);
}

export const NamedShortcutsSection: React.FC<NamedShortcutsSectionProps> = ({
  shortcuts,
  runningMacroName = null,
  onTriggerShortcut,
  onStopMacro,
  onUpsertShortcut,
  onDeleteShortcut,
  onRestoreDefaults,
  compact = false,
}) => {
  const [editor, setEditor] = useState<EditorDraft | null>(null);
  const [editorError, setEditorError] = useState<string | null>(null);
  const [confirmDeleteItem, setConfirmDeleteItem] = useState<NamedRemoteShortcut | null>(null);
  const [confirmRestore, setConfirmRestore] = useState(false);

  const canManage = Boolean(onUpsertShortcut && onDeleteShortcut);

  const openCreate = () => {
    setConfirmDeleteItem(null);
    setConfirmRestore(false);
    setEditorError(null);
    setEditor({
      id: null,
      name: '',
      kind: 'shortcut',
      comboExpr: 'Ctrl+S',
      stepsText: 'Ctrl+A | 80\nCtrl+C | 0',
    });
  };

  const openEdit = (item: NamedRemoteShortcut) => {
    setConfirmDeleteItem(null);
    setConfirmRestore(false);
    setEditorError(null);
    setEditor({
      id: item.id,
      name: item.name,
      kind: item.kind,
      comboExpr: formatKeyCodesSummary(item.codes ?? []),
      stepsText: serializeMacroStepsToLines(item.steps),
    });
  };

  const handleSaveEditor = (e: React.FormEvent) => {
    e.preventDefault();
    if (!editor || !onUpsertShortcut) return;
    const trimmedName = editor.name.trim();
    if (!trimmedName) {
      setEditorError('请输入快捷键名称');
      return;
    }

    const id = editor.id ?? `custom-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
    let draft: NamedRemoteShortcut;

    if (editor.kind === 'shortcut') {
      const codes = parseKeyCodesExpression(editor.comboExpr);
      if (codes.length === 0) {
        setEditorError('无法识别按键组合，请使用如 Ctrl+Shift+S、Alt+F4、Win+D 或 F5');
        return;
      }
      draft = { id, name: trimmedName, kind: 'shortcut', codes };
    } else {
      const parsed = parseMacroLines(editor.stepsText);
      if (!parsed.ok) {
        setEditorError(parsed.error);
        return;
      }
      draft = { id, name: trimmedName, kind: 'macro', steps: parsed.steps };
    }

    const res = onUpsertShortcut(draft);
    if (!res.ok) {
      setEditorError(res.error);
      return;
    }
    setEditor(null);
    setEditorError(null);
  };

  return (
    <div className="named-shortcuts-section" data-testid="named-shortcuts-section">
      <div className="named-shortcuts-header">
        <span className={compact ? 'mobile-panel-label' : 'field-label'} style={{ marginBottom: 0 }}>
          {DOCK_COPY.namedShortcutsTitle}
        </span>
        {canManage && (
          <div className="named-shortcuts-header-actions">
            <button
              type="button"
              className="btn btn-sm"
              data-testid="named-shortcut-add-btn"
              onClick={openCreate}
            >
              <Plus size={13} aria-hidden="true" />
              <span>{DOCK_COPY.namedShortcutAdd}</span>
            </button>
            {onRestoreDefaults && (
              <button
                type="button"
                className="btn btn-sm btn-ghost"
                data-testid="named-shortcut-restore-btn"
                title={DOCK_COPY.namedShortcutRestore}
                onClick={() => {
                  setEditor(null);
                  setConfirmDeleteItem(null);
                  setConfirmRestore(true);
                }}
              >
                <RotateCcw size={13} aria-hidden="true" />
                <span>{DOCK_COPY.namedShortcutRestore}</span>
              </button>
            )}
          </div>
        )}
      </div>

      {runningMacroName && (
        <div className="alert-banner named-macro-running" data-tone="ok" role="status" data-testid="macro-running-banner">
          <span>
            <Zap size={13} aria-hidden="true" style={{ marginRight: 5, verticalAlign: -2 }} />
            {DOCK_COPY.namedShortcutRunning(runningMacroName)}
          </span>
          {onStopMacro && (
            <button
              type="button"
              className="btn btn-sm btn-danger"
              data-testid="stop-macro-btn"
              onClick={onStopMacro}
            >
              <Square size={12} aria-hidden="true" />
              <span>{DOCK_COPY.namedShortcutStopMacro}</span>
            </button>
          )}
        </div>
      )}

      {confirmDeleteItem && (
        <div className="named-confirm-box" role="alertdialog" data-testid="named-shortcut-confirm-delete">
          <span>{DOCK_COPY.namedShortcutConfirmDelete(confirmDeleteItem.name)}</span>
          <div className="named-confirm-actions">
            <button
              type="button"
              className="btn btn-sm btn-danger"
              data-testid="named-shortcut-confirm-delete-ok"
              onClick={() => {
                onDeleteShortcut?.(confirmDeleteItem.id);
                setConfirmDeleteItem(null);
              }}
            >
              确认删除
            </button>
            <button
              type="button"
              className="btn btn-sm"
              onClick={() => setConfirmDeleteItem(null)}
            >
              {COPY.devices.cancelAction}
            </button>
          </div>
        </div>
      )}

      {confirmRestore && (
        <div className="named-confirm-box" role="alertdialog" data-testid="named-shortcut-confirm-restore">
          <span>{DOCK_COPY.namedShortcutConfirmRestore}</span>
          <div className="named-confirm-actions">
            <button
              type="button"
              className="btn btn-sm btn-primary"
              data-testid="named-shortcut-confirm-restore-ok"
              onClick={() => {
                onRestoreDefaults?.();
                setConfirmRestore(false);
              }}
            >
              确认还原
            </button>
            <button
              type="button"
              className="btn btn-sm"
              onClick={() => setConfirmRestore(false)}
            >
              {COPY.devices.cancelAction}
            </button>
          </div>
        </div>
      )}

      {editor && (
        <form className="named-shortcut-editor" onSubmit={handleSaveEditor} data-testid="named-shortcut-editor">
          <div className="segmented" style={{ width: '100%' }}>
            <button
              type="button"
              className="segmented-btn"
              style={{ flex: 1 }}
              data-selected={editor.kind === 'shortcut' ? 'true' : 'false'}
              onClick={() => setEditor({ ...editor, kind: 'shortcut' })}
            >
              组合快捷键
            </button>
            <button
              type="button"
              className="segmented-btn"
              style={{ flex: 1 }}
              data-selected={editor.kind === 'macro' ? 'true' : 'false'}
              onClick={() => setEditor({ ...editor, kind: 'macro' })}
            >
              多步宏按键
            </button>
          </div>

          <label className="named-editor-field">
            <span>{DOCK_COPY.namedShortcutNameLabel}</span>
            <input
              type="text"
              className="input"
              maxLength={32}
              value={editor.name}
              placeholder={DOCK_COPY.namedShortcutNamePlaceholder}
              data-testid="named-shortcut-name-input"
              onChange={(e) => setEditor({ ...editor, name: e.target.value })}
            />
          </label>

          {editor.kind === 'shortcut' ? (
            <label className="named-editor-field">
              <span>按键组合（如 Ctrl+Shift+S / Alt+F4 / Win+D）</span>
              <input
                type="text"
                className="input mono"
                value={editor.comboExpr}
                placeholder="Ctrl+Shift+S"
                data-testid="named-shortcut-combo-input"
                onChange={(e) => setEditor({ ...editor, comboExpr: e.target.value })}
              />
            </label>
          ) : (
            <label className="named-editor-field">
              <span>宏步骤（每行一步：`按键组合 | 间隔ms` 或 `text:文本 | 间隔ms`）</span>
              <textarea
                className="textarea mono"
                rows={3}
                value={editor.stepsText}
                data-testid="named-shortcut-steps-input"
                onChange={(e) => setEditor({ ...editor, stepsText: e.target.value })}
              />
            </label>
          )}

          {editorError && (
            <div className="alert-banner" data-tone="danger" role="alert" data-testid="named-shortcut-error">
              <span>{editorError}</span>
            </div>
          )}

          <div className="named-confirm-actions">
            <button type="submit" className="btn btn-sm btn-primary" data-testid="named-shortcut-save-btn">
              保存
            </button>
            <button
              type="button"
              className="btn btn-sm"
              onClick={() => {
                setEditor(null);
                setEditorError(null);
              }}
            >
              {COPY.devices.cancelAction}
            </button>
          </div>
        </form>
      )}

      <div className="named-shortcuts-list">
        {shortcuts.map((item) => (
          <div key={item.id} className="named-shortcut-chip" data-kind={item.kind} data-testid={`named-shortcut-${item.id}`}>
            <button
              type="button"
              className="named-shortcut-run"
              onClick={() => onTriggerShortcut(item)}
            >
              {item.kind === 'macro'
                ? <Zap size={12} aria-hidden="true" />
                : <Play size={11} aria-hidden="true" />}
              <span className="named-shortcut-name">{item.name}</span>
              <span className="named-shortcut-meta mono">{summarizeShortcut(item)}</span>
            </button>
            {canManage && (
              <div className="named-shortcut-actions">
                <button
                  type="button"
                  className="named-shortcut-icon-btn"
                  aria-label={`编辑 ${item.name}`}
                  data-testid={`named-shortcut-edit-${item.id}`}
                  onClick={() => openEdit(item)}
                >
                  <Pencil size={12} aria-hidden="true" />
                </button>
                <button
                  type="button"
                  className="named-shortcut-icon-btn"
                  aria-label={`删除 ${item.name}`}
                  data-testid={`named-shortcut-delete-${item.id}`}
                  onClick={() => {
                    setEditor(null);
                    setConfirmRestore(false);
                    setConfirmDeleteItem(item);
                  }}
                >
                  <Trash2 size={12} aria-hidden="true" />
                </button>
              </div>
            )}
          </div>
        ))}
      </div>
    </div>
  );
};
