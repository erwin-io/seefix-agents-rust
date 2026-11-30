@echo off
cd /d "%~dp0"
echo Development diagnostics only. Not a production replacement.
set SEEFIX_RUST_DEVELOPMENT_ONLY=1
cargo run --release --locked
exit /b %errorlevel%
