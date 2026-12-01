@echo off
rem ============================================================
rem  Twilight of Pantheons - one-click dev launcher
rem  All text is ASCII on purpose: cmd.exe decodes .bat with the
rem  system code page (GBK on zh-CN), so non-ASCII text garbles.
rem  Chinese documentation lives in README.md.
rem ============================================================
setlocal enabledelayedexpansion
cd /d "%~dp0"

rem  With an argument, run that menu item directly (good for scripts/CI).
rem  Without one, show the menu (good for double-click).
if not "%~1"=="" (
  set "SEL=%~1"
  goto DISPATCH
)

:MENU
cls
echo.
echo  ============================================================
echo   Twilight of Pantheons / dev launcher
echo  ============================================================
echo   [1]  Launch prototype (default)
echo   [2]  Launch prototype (demo levels)
echo   [3]  Capture screenshots  (submenu)
echo   [4]  Run all tests
echo   [5]  Clippy / all targets
echo   [6]  Format check
echo   [7]  Validate RON config (python)
echo   [8]  Battle sim - 8 archetypes x 1000 runs
echo   [9]  Open screenshots folder
echo   [0]  Exit
echo  ============================================================
echo.
set "SEL="
set /p "SEL=Select [0-9]: "

:DISPATCH
if "%SEL%"=="1" goto LAUNCH
if "%SEL%"=="2" goto LAUNCH_DEMO
if "%SEL%"=="3" goto CAPTURE_MENU
if "%SEL%"=="4" goto TEST
if "%SEL%"=="5" goto CLIPPY
if "%SEL%"=="6" goto FMT
if "%SEL%"=="7" goto VALIDATE
if "%SEL%"=="8" goto SIM
if "%SEL%"=="9" goto FOLDER
if "%SEL%"=="0" goto END
echo  Invalid selection.
timeout /t 2 >nul
goto MENU

rem ------------------------------------------------------------
:CLEAR_ENV
set "TOG_DEMO_LEVELS="
set "TOG_CAPTURE="
set "TOG_CAPTURE_DELAY="
set "TOG_AUTOBATTLE="
set "TOG_AUTOFLOW="
set "TOG_SHOP="
set "TOG_DEMO_HAND="
goto :eof

:NEED_CARGO
where cargo >nul 2>nul
if errorlevel 1 (
  echo  [ERROR] cargo not found in PATH. Install Rust from https://rustup.rs
  pause
  goto MENU
)
goto :eof

rem ------------------------------------------------------------
:LAUNCH
call :CLEAR_ENV
call :NEED_CARGO
echo.
echo  Launching prototype...
cargo run
echo.
echo  Prototype exited with code !ERRORLEVEL!.
pause
goto MENU

:LAUNCH_DEMO
call :CLEAR_ENV
call :NEED_CARGO
set "TOG_DEMO_LEVELS=1"
echo.
echo  Launching prototype with demo levels...
cargo run
echo.
echo  Prototype exited with code !ERRORLEVEL!.
pause
goto MENU

rem ------------------------------------------------------------
:CAPTURE_MENU
cls
echo.
echo  ------------------------------------------------------------
echo   Screenshot presets  (written to screenshots/)
echo  ------------------------------------------------------------
echo   [1]  ui_ready.png    board + HUD + hand
echo   [2]  ui_shop.png     shop open, 5 cards in hand
echo   [3]  ui_hand8.png    8 cards, folded hand
echo   [4]  ui_battle.png   crossing the river
echo   [5]  ui_round2.png   auto flow into next round
echo   [6]  deploy_start.png  fresh run: 3 gods, 2 cards
echo   [0]  Back
echo  ------------------------------------------------------------
echo.
set "SEL="
set /p "SEL=Select [0-5]: "

if "%SEL%"=="0" goto MENU
if "%SEL%"=="1" goto CAP_READY
if "%SEL%"=="2" goto CAP_SHOP
if "%SEL%"=="3" goto CAP_HAND8
if "%SEL%"=="4" goto CAP_BATTLE
if "%SEL%"=="5" goto CAP_ROUND2
if "%SEL%"=="6" goto CAP_DEPLOY
echo  Invalid selection.
timeout /t 2 >nul
goto CAPTURE_MENU

:CAP_READY
call :CLEAR_ENV
call :NEED_CARGO
set "TOG_DEMO_LEVELS=1"
set "TOG_CAPTURE=screenshots/ui_ready.png"
set "TOG_CAPTURE_DELAY=3.0"
goto DO_CAPTURE

:CAP_SHOP
call :CLEAR_ENV
call :NEED_CARGO
set "TOG_SHOP=1"
set "TOG_DEMO_HAND=5"
set "TOG_CAPTURE=screenshots/ui_shop.png"
set "TOG_CAPTURE_DELAY=3.0"
goto DO_CAPTURE

:CAP_HAND8
call :CLEAR_ENV
call :NEED_CARGO
set "TOG_DEMO_HAND=8"
set "TOG_CAPTURE=screenshots/ui_hand8.png"
set "TOG_CAPTURE_DELAY=3.0"
goto DO_CAPTURE

:CAP_BATTLE
call :CLEAR_ENV
call :NEED_CARGO
set "TOG_DEMO_LEVELS=1"
set "TOG_AUTOBATTLE=1"
set "TOG_CAPTURE=screenshots/ui_battle.png"
set "TOG_CAPTURE_DELAY=1.4"
goto DO_CAPTURE

:CAP_ROUND2
call :CLEAR_ENV
call :NEED_CARGO
set "TOG_DEMO_LEVELS=1"
set "TOG_AUTOBATTLE=1"
set "TOG_AUTOFLOW=1"
set "TOG_CAPTURE=screenshots/ui_round2.png"
set "TOG_CAPTURE_DELAY=7"
goto DO_CAPTURE

:CAP_DEPLOY
call :CLEAR_ENV
call :NEED_CARGO
set "TOG_CAPTURE=screenshots/deploy_start.png"
set "TOG_CAPTURE_DELAY=3.0"
goto DO_CAPTURE

:DO_CAPTURE
if not exist screenshots mkdir screenshots
echo.
echo  Capturing !TOG_CAPTURE! ...
cargo run
echo.
echo  Capture exited with code !ERRORLEVEL!.
pause
goto CAPTURE_MENU

rem ------------------------------------------------------------
:TEST
call :NEED_CARGO
echo.
cargo test --workspace
echo.
echo  Tests exited with code !ERRORLEVEL!.
pause
goto MENU

:CLIPPY
call :NEED_CARGO
echo.
cargo clippy --all-targets
echo.
echo  Clippy exited with code !ERRORLEVEL!.
pause
goto MENU

:FMT
call :NEED_CARGO
echo.
cargo fmt --all -- --check
echo.
echo  Format check exited with code !ERRORLEVEL!.
pause
goto MENU

:VALIDATE
where python >nul 2>nul
if errorlevel 1 (
  echo  [ERROR] python not found in PATH.
  pause
  goto MENU
)
echo.
python tools/verify_config.py
echo  verify_config exit code: !ERRORLEVEL!
python tools/verify_factions.py
echo.
echo  verify_factions exit code: !ERRORLEVEL!.
pause
goto MENU

:SIM
call :NEED_CARGO
echo.
echo  Running 1000-run battle sim (this takes ~40s)...
cargo run --release -p tog-sim
echo.
echo  Sim exited with code !ERRORLEVEL!.
pause
goto MENU

:FOLDER
if not exist screenshots mkdir screenshots
start "" explorer "%~dp0screenshots"
goto MENU

:END
endlocal
exit /b 0
