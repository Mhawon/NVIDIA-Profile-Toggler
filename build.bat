@echo off
echo Running the PowerShell build script...
powershell.exe -ExecutionPolicy Bypass -File "%~dp0build.ps1"
echo Script finished.
pause
