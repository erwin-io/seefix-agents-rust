@echo off
cd /d "%~dp0"
cargo test --locked
if errorlevel 1 exit /b %errorlevel%
cargo build --release --locked
exit /b %errorlevel%
