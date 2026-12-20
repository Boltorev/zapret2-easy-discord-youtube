@echo off
rem Zapret2 Easy launcher.
rem Plain text script: antivirus software does not treat it as suspicious,
rem unlike self-extracting EXE files.
cd /d "%~dp0"

if not exist "%~dp0core\Gui.ps1" (
    echo.
    echo core\Gui.ps1 not found. Please extract the whole archive, not single files.
    echo.
    pause
    exit /b 1
)

start "" powershell.exe -NoProfile -ExecutionPolicy Bypass -STA -WindowStyle Hidden -File "%~dp0core\Gui.ps1" %*
exit /b 0
