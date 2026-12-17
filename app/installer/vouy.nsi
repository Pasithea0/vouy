!ifndef VERSION
  !define VERSION "0.1.0"
!endif

Unicode true
Name "Vouy"
OutFile "..\dist\VouySetup.exe"
InstallDir "$LOCALAPPDATA\Programs\Vouy"
RequestExecutionLevel user
SetCompressor /SOLID lzma
Icon "..\assets\icon\vouy.ico"
UninstallIcon "..\assets\icon\vouy.ico"
BrandingText "Vouy by Woozlit"
Caption "Vouy"
XPStyle on
ShowInstDetails nevershow
AutoCloseWindow true

Page instfiles

Section "Vouy"
  SetOutPath "$INSTDIR"
  File "..\dist\Vouy.exe"
  SetOutPath "$INSTDIR\Licenses"
  File "..\..\LICENSE"
  File "..\..\LICENSES\*.txt"
  File "..\assets\licenses\*.txt"
  SetOutPath "$INSTDIR"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortCut "$SMPROGRAMS\Vouy.lnk" "$INSTDIR\Vouy.exe"
  CreateShortCut "$DESKTOP\Vouy.lnk" "$INSTDIR\Vouy.exe"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Vouy" "DisplayName" "Vouy"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Vouy" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Vouy" "Publisher" "Woozlit"
  WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Vouy" "UninstallString" "$INSTDIR\Uninstall.exe"
  Exec "$INSTDIR\Vouy.exe"
SectionEnd

Section "Uninstall"
  Delete "$INSTDIR\Vouy.exe"
  Delete "$INSTDIR\Licenses\LICENSE"
  Delete "$INSTDIR\Licenses\AGPL-3.0-or-later.txt"
  Delete "$INSTDIR\Licenses\Apache-2.0.txt"
  Delete "$INSTDIR\Licenses\geist-OFL.txt"
  Delete "$INSTDIR\Licenses\hugeicons-MIT.txt"
  Delete "$INSTDIR\Licenses\lobehub-icons-MIT.txt"
  Delete "$INSTDIR\Licenses\simple-icons-CC0.txt"
  RMDir "$INSTDIR\Licenses"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Vouy.lnk"
  Delete "$DESKTOP\Vouy.lnk"
  DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\Vouy"
SectionEnd
