@echo off
cd /d "%~dp0"
cargo test --locked
if errorlevel 1 exit /b %errorlevel%
cargo build --release --locked
if errorlevel 1 exit /b %errorlevel%
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0scripts\smoke_windows.ps1"
exit /b %errorlevel%
