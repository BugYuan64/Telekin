; Telekin NSIS 卸载清理钩子。
; 状态数据默认随程序目录保存在 TelekinData；同时清理旧版 %APPDATA%\Telekin
; 与 Program Files 只读安装场景的 %LOCALAPPDATA%\Telekin 兜底目录，
; 确保卸载/删除程序后重新安装不会复用旧的主机身份与绑定手机列表。
!macro NSIS_HOOK_POSTUNINSTALL
  RMDir /r "$INSTDIR\TelekinData"
  RMDir /r "$APPDATA\Telekin"
  RMDir /r "$LOCALAPPDATA\Telekin"
!macroend
