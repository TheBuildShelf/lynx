@echo off
setlocal
cd /d "%~dp0"
echo === Marten installer builder ===

where cargo >nul 2>nul || (
  echo Rust not found. Installing via winget...
  winget install -e --id Rustlang.Rustup --accept-source-agreements --accept-package-agreements || goto :fail
  echo Rust installed. Close this window and run build-installer.bat again.
  pause & exit /b 0
)

set "ISCC=%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe"
if not exist "%ISCC%" set "ISCC=%LOCALAPPDATA%\Programs\Inno Setup 6\ISCC.exe"
if not exist "%ISCC%" (
  echo Installing Inno Setup...
  winget install -e --id JRSoftware.InnoSetup --accept-source-agreements --accept-package-agreements || goto :fail
  set "ISCC=%ProgramFiles(x86)%\Inno Setup 6\ISCC.exe"
  if not exist "%ISCC%" set "ISCC=%LOCALAPPDATA%\Programs\Inno Setup 6\ISCC.exe"
)

if not exist ffmpeg\ffmpeg.exe (
  echo Downloading FFmpeg...
  powershell -NoProfile -Command "$ProgressPreference='SilentlyContinue'; Invoke-WebRequest https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl.zip -OutFile ff.zip; Expand-Archive ff.zip -DestinationPath ffx -Force; New-Item -ItemType Directory -Force ffmpeg | Out-Null; Copy-Item (Get-ChildItem ffx -Recurse -Filter ffmpeg.exe | Select-Object -First 1).FullName ffmpeg\ffmpeg.exe; Remove-Item ff.zip,ffx -Recurse -Force" || goto :fail
)

echo Building Marten (first build takes a few minutes)...
cargo build --release || goto :fail

echo Building installer...
"%ISCC%" installer.iss || goto :fail

echo.
echo DONE: installer\Marten-Setup.exe
explorer installer
pause & exit /b 0

:fail
echo.
echo Build failed - copy the messages above and send them to me.
pause & exit /b 1
