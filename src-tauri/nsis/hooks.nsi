; Zapret UI NSIS hooks: offer to stop and remove zapret / WinDivert services on uninstall.

!macro NSIS_HOOK_PREUNINSTALL
  MessageBox MB_YESNO|MB_ICONQUESTION "Stop and remove the zapret service and WinDivert driver services?" IDYES zapret_ui_remove IDNO zapret_ui_skip
  zapret_ui_remove:
    nsExec::ExecToLog 'sc stop zapret'
    nsExec::ExecToLog 'sc delete zapret'
    nsExec::ExecToLog 'net stop WinDivert'
    nsExec::ExecToLog 'sc delete WinDivert'
    nsExec::ExecToLog 'net stop WinDivert14'
    nsExec::ExecToLog 'sc delete WinDivert14'
    nsExec::ExecToLog 'taskkill /F /IM winws.exe'
    nsExec::ExecToLog 'taskkill /F /IM winws2.exe'
  zapret_ui_skip:
!macroend
