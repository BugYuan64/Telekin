; Telekin NSIS 卸载清理钩子。
; 仅在不处于更新/覆盖安装（$UpdateMode <> 1）时删除绑定数据，避免升级导致重绑；
; perMachine 卸载下 SetShellVarContext 可能是 all，这里显式切到 current 清理卸载账户的 LocalAppData。
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    RMDir /r "$INSTDIR\TelekinData"
    SetShellVarContext current
    RMDir /r "$APPDATA\Telekin"
    RMDir /r "$LOCALAPPDATA\Telekin"
    SetShellVarContext all
  ${EndIf}
  RMDir /REBOOTOK "$INSTDIR"
!macroend
