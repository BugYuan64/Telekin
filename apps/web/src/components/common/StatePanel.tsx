/**
 * 统一的状态展示面板组件（loading / empty / error），覆盖连接进度、等待被控端同意、空状态与故障恢复。
 *
 * 职责：
 * - 提供一致的加载雷达、空态/错误图标、步骤条与操作按钮槽位；
 * - 通过 ARIA 角色与语义类名支持无障碍朗读及亮/暗双主题令牌联动。
 */

import type React from 'react';
import { AlertCircle, Check, ChevronRight, Inbox } from 'lucide-react';

export interface StatePanelStep {
  label: string;
  state: 'done' | 'active' | 'pending';
}

export interface StatePanelProps {
  kind: 'loading' | 'empty' | 'error';
  title: string;
  description?: string;
  steps?: readonly StatePanelStep[];
  actions?: React.ReactNode;
  testId?: string;
}

const STEP_TONES: Record<StatePanelStep['state'], 'ok' | 'accent' | undefined> = {
  done: 'ok',
  active: 'accent',
  pending: undefined,
};

/** 渲染加载、空状态或错误提示卡片，并可选展示连接步骤条与操作按钮组。 */
export function StatePanel({
  kind,
  title,
  description,
  steps,
  actions,
  testId,
}: StatePanelProps) {
  return (
    <section
      className="state-panel"
      data-kind={kind}
      data-testid={testId}
      role={kind === 'error' ? 'alert' : 'status'}
      aria-live={kind === 'error' ? 'assertive' : 'polite'}
      aria-busy={kind === 'loading' || undefined}
    >
      <div className="state-panel-visual" aria-hidden="true">
        {kind === 'loading' ? (
          <div className="waiting-radar" />
        ) : kind === 'error' ? (
          <span className="state-panel-icon" data-tone="danger">
            <AlertCircle size={28} />
          </span>
        ) : (
          <span className="state-panel-icon">
            <Inbox size={28} />
          </span>
        )}
      </div>

      <h3 className="state-panel-title">{title}</h3>

      {description && <p className="state-panel-desc">{description}</p>}

      {steps && steps.length > 0 && (
        <ol className="state-panel-steps">
          {steps.map((step, index) => (
            <li
              key={`${step.label}-${index}`}
              className="state-panel-step"
              data-step-state={step.state}
              aria-current={step.state === 'active' ? 'step' : undefined}
            >
              <span className="pill state-panel-step-pill" data-tone={STEP_TONES[step.state]}>
                {step.state === 'done' && <Check size={12} aria-hidden="true" />}
                <span>{step.label}</span>
              </span>
              {index < steps.length - 1 && (
                <ChevronRight
                  size={13}
                  className="state-panel-step-sep"
                  aria-hidden="true"
                />
              )}
            </li>
          ))}
        </ol>
      )}

      {actions && <div className="state-panel-actions">{actions}</div>}
    </section>
  );
}
