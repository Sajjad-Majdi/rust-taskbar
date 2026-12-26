; Rust Taskbar setup: per-user (no admin for the bar itself), everything the bar needs in one go:
;   - the files (RustTaskbar.exe, rtb.exe, rtb-guard.exe the watchdog, licenses) in %LOCALAPPDATA%\Programs\Rust Taskbar
;   - its data folder (%LOCALAPPDATA%\RustTaskbar: settings, pins, folders, AI key)
;   - starting with Windows (HKCU Run, with --real-taskbar --win-key) and starting right after the setup
;   - Start menu shortcut "Rust Taskbar on-off": opens Rust Taskbar's Settings, whose first row is the one-click
;     on/off switch (off = the Windows taskbar comes back and autostart goes; on = the bar and autostart come back).
;     It works when the bar is off too (then only the Settings page opens).
;   - Everything (voidtools) for file search and recent files, only when it is missing (its own setup asks for admin)
;   - Apps & features entry; the uninstaller quits the bar, brings the Windows taskbar back fully, removes the
;     autostart, shortcuts and files (settings in %LOCALAPPDATA%\RustTaskbar are kept)
; An update over an older install: the running bar quits first (it restores the taskbar on the way out), files that are
; still in use are renamed and removed at the next restart, then the new bar starts.
; Built by tools\release.ps1 with: VERSION, STAGE, OUTFILE, ICON [, EVERYTHING] [, TEST].
; TEST: a separate test setup (own id, Run value and shortcuts) that starts the bar with a FAKE taskbar target, for
; tests on a hidden desktop. It never touches the real Windows taskbar.
Unicode true
SetCompressor /SOLID lzma
SetCompressorDictSize 32
RequestExecutionLevel user

!include "MUI2.nsh"
!include "FileFunc.nsh"

!ifndef VERSION
  !error "VERSION not defined"
!endif

!define APPNAME "Rust Taskbar"
!ifdef TEST
  !define APPID "com.sajjad.rusttaskbar.test"
  !define RUNNAME "RustTaskbarTest"
  !define LNK "Rust Taskbar (test)"
  !define ARGS '--fake-taskbar RtbFakeInstall --data "$INSTDIR\data" --run-name RustTaskbarTest'
  ; the test copy quits only itself (never the real bar) and has its own folder
  !define QUITARGS 'quit --wait --run-name RustTaskbarTest'
  !define CHECKARGS '--run-name RustTaskbarTest'
  !define RESTOREARGS 'restore-taskbar --fake RtbFakeInstall --data "$INSTDIR\data"'
  !define DIRNAME "Rust Taskbar (test)"
!else
  !define APPID "com.sajjad.rusttaskbar"
  !define RUNNAME "RustTaskbar"
  !define LNK "Rust Taskbar"
  !define ARGS "--real-taskbar --win-key"
  !define QUITARGS 'quit --wait'
  !define CHECKARGS ''
  !define RESTOREARGS 'restore-taskbar'
!endif
!define UNINST "Software\Microsoft\Windows\CurrentVersion\Uninstall\${APPID}"
!define RUNKEY "Software\Microsoft\Windows\CurrentVersion\Run"

Name "${APPNAME}"
Caption "${APPNAME} ${VERSION} Setup"
BrandingText "${APPNAME} ${VERSION}"
OutFile "${OUTFILE}"
!ifndef DIRNAME
  !define DIRNAME "${APPNAME}"
!endif
InstallDir "$LOCALAPPDATA\Programs\${DIRNAME}"
InstallDirRegKey HKCU "Software\${APPID}" "InstallDir"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${APPNAME}"
VIAddVersionKey "FileDescription" "${APPNAME} setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "CompanyName" "Sajjad Majdi"
VIAddVersionKey "LegalCopyright" "Sajjad Majdi"

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_ABORTWARNING
; never offer "Reboot now": a file still in use (the old .exe of a running copy) is deleted at the next restart by
; itself. With reboot support the finish page chose "Reboot now" and one click on Finish restarted the PC (a user
; ran a setup a second time by mistake, 2026-12-04).
!define MUI_FINISHPAGE_NOREBOOTSUPPORT
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; The same version already installed and the setup opened by hand (a double-click by mistake, when the user meant
; to open the app): start the bar instead of installing again. Silent runs always install.
Function .onInit
  IfSilent init_done
  ReadRegStr $R0 HKCU "${UNINST}" "DisplayVersion"
  StrCmp $R0 "${VERSION}" 0 init_done
  ReadRegStr $R1 HKCU "Software\${APPID}" "InstallDir"
  IfFileExists "$R1\RustTaskbar.exe" 0 init_done
  Exec '"$R1\RustTaskbar.exe" ${ARGS}'
  Abort
  init_done:
FunctionEnd

; the bar starts when the files are in place (/NORUN: not now, e.g. for a test that checks the files only)
Function .onInstSuccess
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "/NORUN" $R1
  IfErrors 0 run_done
  Sleep 500
  ; the new bar must come up within 20 s; if not, rtb puts the files this setup replaced (NAME.prev) back and starts
  ; the old bar (an update never leaves the PC without a working bar)
  IfFileExists "$INSTDIR\RustTaskbar.exe.prev" 0 plain_start
  Exec '"$INSTDIR\rtb.exe" start-checked --dir "$INSTDIR" --timeout 20 ${CHECKARGS} -- ${ARGS}'
  Goto run_done
  plain_start:
  Exec '"$INSTDIR\RustTaskbar.exe" ${ARGS}'
  run_done:
FunctionEnd

Section "${APPNAME}"
  SetOutPath "$INSTDIR"
  ; a running bar (this or an older version) quits first: it brings the Windows taskbar back on the way out
  IfFileExists "$INSTDIR\rtb.exe" 0 quit_done
  DetailPrint "Closing the running Rust Taskbar..."
  nsExec::Exec '"$INSTDIR\rtb.exe" ${QUITARGS}'
  Pop $0
  Sleep 300
  quit_done:
  ; a file still in use cannot be overwritten but can be renamed: the new files always land, the old ones go now
  ; or at the next restart
  ; the replaced file stays as NAME.prev until the next setup: `rtb start-checked` puts it back when the new
  ; version does not come up (a .prev still in use from the time before is deleted at the next restart)
  !macro PUT NAME
    Delete "$INSTDIR\${NAME}.old"
    Delete "$INSTDIR\${NAME}.bad"
    Delete /REBOOTOK "$INSTDIR\${NAME}.prev"
    IfFileExists "$INSTDIR\${NAME}.prev" 0 +2
    Rename "$INSTDIR\${NAME}.prev" "$INSTDIR\${NAME}.old"
    IfFileExists "$INSTDIR\${NAME}" 0 +2
    Rename "$INSTDIR\${NAME}" "$INSTDIR\${NAME}.prev"
    File "${STAGE}\${NAME}"
    Delete /REBOOTOK "$INSTDIR\${NAME}.old"
  !macroend
  SetOverwrite on
  !insertmacro PUT "RustTaskbar.exe"
  !insertmacro PUT "rtb.exe"
  !insertmacro PUT "rtb-guard.exe"
  File "${STAGE}\LICENSES.txt"
  WriteUninstaller "$INSTDIR\uninstall.exe"

!ifndef TEST
  ; its data folder (settings, pins, Start folders, encrypted AI key)
  CreateDirectory "$LOCALAPPDATA\RustTaskbar"
!else
  CreateDirectory "$INSTDIR\data"
!endif

  ; starts with Windows; the bar turns this into a sign-in task at its first start (faster than the Run key)
  WriteRegStr HKCU "${RUNKEY}" "${RUNNAME}" '"$INSTDIR\RustTaskbar.exe" ${ARGS}'
  DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run" "${RUNNAME}"
!ifndef TEST
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\Serialize" "StartupDelayInMSec" 0
  WriteRegDWORD HKCU "Software\Microsoft\Windows\CurrentVersion\Explorer\Serialize" "WaitForIdleState" 0
!endif

  ; Start menu: Settings with the on/off switch (0.4.0 had "Rust Taskbar" and "Quit Rust Taskbar": gone)
  Delete "$SMPROGRAMS\${LNK}.lnk"
  Delete "$SMPROGRAMS\Quit ${LNK}.lnk"
  CreateShortcut "$SMPROGRAMS\${LNK} on-off.lnk" "$INSTDIR\RustTaskbar.exe" '--settings ${ARGS}' "$INSTDIR\RustTaskbar.exe" 0

  WriteRegStr HKCU "Software\${APPID}" "InstallDir" "$INSTDIR"
  WriteRegStr HKCU "Software\${APPID}" "Version" "${VERSION}"
  WriteRegStr HKCU "${UNINST}" "DisplayName" "${LNK}"
  WriteRegStr HKCU "${UNINST}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINST}" "Publisher" "Sajjad Majdi"
  WriteRegStr HKCU "${UNINST}" "DisplayIcon" "$INSTDIR\RustTaskbar.exe"
  WriteRegStr HKCU "${UNINST}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINST}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegStr HKCU "${UNINST}" "InstallLocation" "$INSTDIR"
  WriteRegDWORD HKCU "${UNINST}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINST}" "NoRepair" 1
  ${GetSize} "$INSTDIR" "/S=0K" $0 $1 $2
  IntFmt $0 "0x%08X" $0
  WriteRegDWORD HKCU "${UNINST}" "EstimatedSize" "$0"
SectionEnd

!ifdef EVERYTHING
; Everything (voidtools, MIT) gives the Start menu its files.
; Installed only when no Everything is found. Its own setup asks for administrator rights (it installs a service).
Section "Everything search (voidtools)"
  ReadRegStr $R1 HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Everything" "UninstallString"
  StrCmp $R1 "" 0 ev_done
  SetRegView 64
  ReadRegStr $R1 HKLM "Software\Microsoft\Windows\CurrentVersion\Uninstall\Everything" "UninstallString"
  SetRegView 32
  StrCmp $R1 "" 0 ev_done
  IfFileExists "$PROGRAMFILES64\Everything\Everything.exe" ev_done
  IfFileExists "$PROGRAMFILES32\Everything\Everything.exe" ev_done
  IfFileExists "$LOCALAPPDATA\Programs\Everything\Everything.exe" ev_done
  InitPluginsDir
  File "/oname=$PLUGINSDIR\EverythingSetup.exe" "${EVERYTHING}"
  DetailPrint "Installing Everything search (voidtools)..."
  ; ShellExecute so Windows shows the UAC prompt (a plain Exec of an elevated setup fails)
  ExecShellWait "open" "$PLUGINSDIR\EverythingSetup.exe" "/S"
  IfFileExists "$PROGRAMFILES64\Everything\Everything.exe" 0 ev_done
  Exec '"$PROGRAMFILES64\Everything\Everything.exe" -startup'
  ev_done:
SectionEnd
!endif

Section "Uninstall"
  ; the bar quits through its own path (the taskbar comes back), then the emergency restore makes sure of it
  ; (it changes nothing when nothing is hidden)
  DetailPrint "Closing Rust Taskbar and bringing the Windows taskbar back..."
  nsExec::Exec '"$INSTDIR\rtb.exe" ${QUITARGS}'
  Pop $0
  Sleep 300
  nsExec::Exec '"$INSTDIR\rtb.exe" ${RESTOREARGS}'
  Pop $0
  ; the sign-in task the bar made from the Run value, then the value itself
  nsExec::Exec '"$INSTDIR\rtb.exe" autostart off --run-name ${RUNNAME}'
  Pop $0
  DeleteRegValue HKCU "${RUNKEY}" "${RUNNAME}"
  Delete /REBOOTOK "$INSTDIR\RustTaskbar.exe"
  Delete /REBOOTOK "$INSTDIR\rtb.exe"
  Delete /REBOOTOK "$INSTDIR\rtb-guard.exe"
  Delete "$INSTDIR\RustTaskbar.exe.old"
  Delete "$INSTDIR\rtb.exe.old"
  Delete "$INSTDIR\rtb-guard.exe.old"
  Delete /REBOOTOK "$INSTDIR\RustTaskbar.exe.prev"
  Delete /REBOOTOK "$INSTDIR\rtb.exe.prev"
  Delete /REBOOTOK "$INSTDIR\rtb-guard.exe.prev"
  Delete "$INSTDIR\RustTaskbar.exe.bad"
  Delete "$INSTDIR\rtb.exe.bad"
  Delete "$INSTDIR\rtb-guard.exe.bad"
  Delete "$INSTDIR\LICENSES.txt"
  Delete "$INSTDIR\uninstall.exe"
!ifdef TEST
  RMDir /r "$INSTDIR\data"
!endif
  RMDir /REBOOTOK "$INSTDIR"
  Delete "$SMPROGRAMS\${LNK} on-off.lnk"
  Delete "$SMPROGRAMS\${LNK}.lnk"
  Delete "$SMPROGRAMS\Quit ${LNK}.lnk"
  DeleteRegKey HKCU "Software\${APPID}"
  DeleteRegKey HKCU "${UNINST}"
  ; settings, pins and the AI key in %LOCALAPPDATA%\RustTaskbar are kept for a later install
SectionEnd
