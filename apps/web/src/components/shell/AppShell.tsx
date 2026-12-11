/**
 * 应用共享工作台外壳与可折叠侧边栏组件。
 *
 * 职责：
 * - 托管页面导航（远程控屏 / 我的设备 / 连接与外观）与顶部移动端适配栏；
 * - 展示当前登录邮箱账号并提供退出登录入口；
 * - 管理桌面侧栏的展开、收起图标栏与完全隐藏状态，并持久化桌面折叠偏好；
 * - 窄屏下独立使用滑出抽屉状态，不覆盖用户的桌面侧栏偏好；
 * - 保证侧栏折叠/展开前后所有图标高度与纵坐标不变，完全隐藏时提供外部恢复按钮。
 */

import React, { useEffect, useLayoutEffect, useRef, useState } from 'react';
import {
  ChevronLeft,
  ChevronRight,
  EyeOff,
  LogOut,
  Menu,
  Monitor,
  Moon,
  PanelLeftOpen,
  Server,
  Settings,
  Sun,
  X,
} from 'lucide-react';

import { COPY } from '../../copy/zhCN';
import type { UserProfile } from '../../protocol/messages';
import type { SignalingStatus } from '../../rtc/signalingClient';
import type { ThemeMode } from '../../theme/themeStore';

export type NavTab = 'session' | 'devices' | 'settings';
export type DesktopSidebarMode = 'expanded' | 'collapsed' | 'hidden';

const SIDEBAR_STORAGE_KEY = 'telekin.sidebar.desktop.v1';
// Keep in sync with the sidebar drawer breakpoint in global.css.
const SIDEBAR_MOBILE_QUERY = '(max-width: 899px)';

interface AppShellProps {
  user: UserProfile;
  activeTab: NavTab;
  onSelectTab: (tab: NavTab) => void;
  signalingStatus: SignalingStatus;
  onlineHostCount: number;
  hasActiveSession: boolean;
  themeMode: ThemeMode;
  onToggleThemeMode: () => void;
  onLogout: () => void;
  children: React.ReactNode;
}

/** 读取桌面侧栏偏好，存储不可用或值无效时默认展开。 */
function loadDesktopSidebarMode(): DesktopSidebarMode {
  try {
    const raw = window.localStorage.getItem(SIDEBAR_STORAGE_KEY);
    if (raw === 'expanded' || raw === 'collapsed' || raw === 'hidden') {
      return raw;
    }
  } catch {
    // 忽略不可用存储
  }
  return 'expanded';
}

/** 尽力保存桌面侧栏偏好，存储失败时继续使用内存状态。 */
function saveDesktopSidebarMode(mode: DesktopSidebarMode): void {
  try {
    window.localStorage.setItem(SIDEBAR_STORAGE_KEY, mode);
  } catch {
    // 忽略存储写入异常
  }
}

/** 呈现工作台导航与页面内容，分别管理桌面侧栏偏好和移动抽屉状态。 */
export const AppShell: React.FC<AppShellProps> = ({
  user,
  activeTab,
  onSelectTab,
  signalingStatus,
  onlineHostCount,
  hasActiveSession,
  themeMode,
  onToggleThemeMode,
  onLogout,
  children,
}) => {
  const [desktopMode, setDesktopMode] = useState<DesktopSidebarMode>(loadDesktopSidebarMode);
  const [mobileOpen, setMobileOpen] = useState(false);
  const sidebarRef = useRef<HTMLElement>(null);

  /** Removes offscreen sidebar controls from keyboard navigation, including on resize. */
  useLayoutEffect(() => {
    const asideEl = sidebarRef.current;
    if (!asideEl) return;
    const mobileQuery = window.matchMedia(SIDEBAR_MOBILE_QUERY);
    const syncSidebarInert = () => {
      const isHiddenOffscreen = mobileQuery.matches ? !mobileOpen : desktopMode === 'hidden';
      asideEl.inert = isHiddenOffscreen;
    };
    syncSidebarInert();
    mobileQuery.addEventListener('change', syncSidebarInert);
    return () => mobileQuery.removeEventListener('change', syncSidebarInert);
  }, [desktopMode, mobileOpen]);

  /** 同步更新并持久化桌面侧栏布局。 */
  const updateDesktopMode = (next: DesktopSidebarMode) => {
    setDesktopMode(next);
    saveDesktopSidebarMode(next);
  };

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape' && mobileOpen) {
        setMobileOpen(false);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [mobileOpen]);

  const statusTone =
    signalingStatus === 'connected'
      ? 'ok'
      : signalingStatus === 'disconnected'
        ? 'danger'
        : 'warn';

  /** 通知父级切换页面并收起移动导航。 */
  const handleNavClick = (tab: NavTab) => {
    onSelectTab(tab);
    setMobileOpen(false);
  };

  /** 在展开和固定宽度图标栏之间切换。 */
  const toggleCollapse = () => {
    updateDesktopMode(desktopMode === 'collapsed' ? 'expanded' : 'collapsed');
  };

  /** 完全隐藏桌面侧栏，同时提供恢复入口。 */
  const hideSidebar = () => {
    updateDesktopMode('hidden');
  };

  /** 从隐藏状态恢复为展开侧栏。 */
  const restoreSidebar = () => {
    updateDesktopMode('expanded');
  };

  const isExpanded = desktopMode === 'expanded';
  const themeToggleLabel =
    themeMode === 'dark' ? COPY.nav.quickThemeToLight : COPY.nav.quickThemeToDark;

  const avatarInitial = (user.display_name || user.email || 'T').trim().charAt(0).toUpperCase();

  return (
    <div className="app-shell">
      {mobileOpen && (
        <div
          className="mobile-backdrop"
          onClick={() => setMobileOpen(false)}
          aria-hidden="true"
        />
      )}

      <aside
        ref={sidebarRef}
        className="sidebar"
        data-mode={desktopMode}
        data-mobile-open={mobileOpen ? 'true' : 'false'}
        aria-label={COPY.brand.name}
      >
        <div className="sidebar-header">
          <div className="sidebar-brand-mark" aria-hidden="true">
            <Monitor size={20} />
          </div>
          <div className="sidebar-brand-copy">
            <div className="sidebar-brand-name">{COPY.brand.name}</div>
            <div className="sidebar-brand-sub">{COPY.brand.subtitle}</div>
          </div>
        </div>

        <nav className="sidebar-nav" aria-label={COPY.nav.mainNavAria}>
          <div className="sidebar-group-title">{COPY.nav.groupWorkspace}</div>

          <button
            type="button"
            className="sidebar-nav-item"
            data-active={activeTab === 'session' ? 'true' : 'false'}
            onClick={() => handleNavClick('session')}
            title={COPY.nav.session}
            aria-label={COPY.nav.session}
            aria-current={activeTab === 'session' ? 'page' : undefined}
          >
            <span className="sidebar-icon-slot">
              <Monitor size={19} />
              {hasActiveSession && <span className="sidebar-badge-dot" aria-hidden="true" />}
            </span>
            <span className="sidebar-label">{COPY.nav.session}</span>
          </button>

          <button
            type="button"
            className="sidebar-nav-item"
            data-active={activeTab === 'devices' ? 'true' : 'false'}
            onClick={() => handleNavClick('devices')}
            title={COPY.nav.devices}
            aria-label={COPY.nav.devices}
            aria-current={activeTab === 'devices' ? 'page' : undefined}
          >
            <span className="sidebar-icon-slot">
              <Server size={19} />
            </span>
            <span className="sidebar-label">
              {COPY.nav.devices} ({onlineHostCount})
            </span>
          </button>

          <div className="sidebar-group-spacer" aria-hidden="true" />
          <div className="sidebar-group-title">{COPY.nav.groupSystem}</div>

          <button
            type="button"
            className="sidebar-nav-item"
            data-active={activeTab === 'settings' ? 'true' : 'false'}
            onClick={() => handleNavClick('settings')}
            title={COPY.nav.settings}
            aria-label={COPY.nav.settings}
            aria-current={activeTab === 'settings' ? 'page' : undefined}
          >
            <span className="sidebar-icon-slot">
              <Settings size={19} />
            </span>
            <span className="sidebar-label">{COPY.nav.settings}</span>
          </button>
        </nav>

        <div className="sidebar-footer">
          <div className="sidebar-status-row" title={user.email}>
            <span className="sidebar-icon-slot">
              <span className="sidebar-avatar" aria-hidden="true">
                {avatarInitial}
              </span>
            </span>
            <span className="sidebar-label mono" style={{ fontSize: 12 }}>
              {user.email}
            </span>
          </div>

          <div className="sidebar-status-row" title={COPY.signalingStatus[signalingStatus]}>
            <span className="sidebar-icon-slot">
              <span
                className="status-dot"
                data-tone={statusTone}
                data-pulse={signalingStatus === 'connected' ? 'true' : undefined}
              />
            </span>
            <span className="sidebar-label">{COPY.signalingStatus[signalingStatus]}</span>
          </div>

          <button
            type="button"
            className="sidebar-footer-btn"
            onClick={onToggleThemeMode}
            title={themeToggleLabel}
            aria-label={themeToggleLabel}
            data-testid="sidebar-theme-toggle"
          >
            <span className="sidebar-icon-slot">
              {themeMode === 'dark' ? <Sun size={18} /> : <Moon size={18} />}
            </span>
            <span className="sidebar-label">{themeToggleLabel}</span>
          </button>

          <button
            type="button"
            className="sidebar-footer-btn sidebar-desktop-only"
            onClick={toggleCollapse}
            aria-expanded={isExpanded}
            aria-label={isExpanded ? COPY.nav.collapseSidebar : COPY.nav.expandSidebar}
            title={isExpanded ? COPY.nav.collapseSidebar : COPY.nav.expandSidebar}
            data-testid="sidebar-collapse-toggle"
          >
            <span className="sidebar-icon-slot">
              {isExpanded ? <ChevronLeft size={18} /> : <ChevronRight size={18} />}
            </span>
            <span className="sidebar-label">
              {isExpanded ? COPY.nav.collapseSidebar : COPY.nav.expandSidebar}
            </span>
          </button>

          <button
            type="button"
            className="sidebar-footer-btn sidebar-desktop-only"
            onClick={hideSidebar}
            aria-label={COPY.nav.hideSidebar}
            title={COPY.nav.hideSidebar}
            data-testid="sidebar-hide-btn"
          >
            <span className="sidebar-icon-slot">
              <EyeOff size={18} />
            </span>
            <span className="sidebar-label">{COPY.nav.hideSidebar}</span>
          </button>

          <button
            type="button"
            className="sidebar-footer-btn"
            onClick={onLogout}
            aria-label={COPY.auth.logout}
            title={COPY.auth.logout}
            data-testid="sidebar-logout-btn"
          >
            <span className="sidebar-icon-slot">
              <LogOut size={18} />
            </span>
            <span className="sidebar-label">{COPY.auth.logout}</span>
          </button>
        </div>
      </aside>

      {desktopMode === 'hidden' && (
        <button
          type="button"
          className="sidebar-restore-fab"
          onClick={restoreSidebar}
          aria-label={COPY.nav.restoreSidebar}
          aria-expanded={false}
          data-testid="sidebar-restore-btn"
        >
          <PanelLeftOpen size={17} />
          <span>{COPY.nav.restoreSidebar}</span>
        </button>
      )}

      <div className="main-stage" data-sidebar-hidden={desktopMode === 'hidden' ? 'true' : 'false'}>
        <header className="mobile-topbar">
          <button
            type="button"
            className="btn btn-icon"
            onClick={() => setMobileOpen((prev) => !prev)}
            aria-expanded={mobileOpen}
            aria-label={mobileOpen ? COPY.nav.closeMobileMenu : COPY.nav.openMobileMenu}
            data-testid="mobile-menu-toggle"
          >
            {mobileOpen ? <X size={18} /> : <Menu size={18} />}
          </button>

          <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
            <span className="status-dot" data-tone={statusTone} />
            <strong>{COPY.brand.name}</strong>
          </div>

          <button
            type="button"
            className="btn btn-icon"
            onClick={onToggleThemeMode}
            aria-label={themeToggleLabel}
          >
            {themeMode === 'dark' ? <Sun size={17} /> : <Moon size={17} />}
          </button>
        </header>

        <main
          className={
            activeTab === 'session' ? 'page-scroll remote-full-bleed' : 'page-scroll'
          }
        >
          {children}
        </main>
      </div>
    </div>
  );
};
