@echo off
rem ============================================================
rem  Water Margin 108 - one-click dev launcher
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
echo   [A]  Attribute snapshot (6 prototypes x level x party size)
echo   [F]  First run - clean manual start (27 waves / 3 acts)
echo   [I]  Dev mode - inspector panel on (F1 toggles)
echo   [P]  Party dissection (same PV split across n units)
echo   [0]  Exit
echo  ============================================================
echo.
set "SEL="
set /p "SEL=Select [0-9 / A / F / I / P]: "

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
if /i "%SEL%"=="A" goto CURVE
if /i "%SEL%"=="F" goto FIRST_RUN
if /i "%SEL%"=="I" goto DEV_MODE
if /i "%SEL%"=="P" goto UNITS
if "%SEL%"=="0" goto END
echo  Invalid selection.
timeout /t 2 >nul
goto MENU

rem ------------------------------------------------------------
:CLEAR_ENV
rem  ALL TOG_* switches live here, not just the ones a preset sets.
rem  The first run must be reproducible from a shell that was used for
rem  automated runs; leftover AUTO_* / DEMO_PILOT switches silently turn
rem  a manual test into a different game. Keep this list in sync with
rem  crates/tog-game/src/flags.rs and the other std::env::var call sites.
set "TOG_AUTOBATTLE="
set "TOG_AUTOFLOW="
set "TOG_AUTOPLAY="
set "TOG_AUTO_RESTART="
set "TOG_AUTO_DEPLOY="
set "TOG_AUTO_DEPLOY_MAX="
set "TOG_AUTO_EQUIP="
set "TOG_AUTO_TALENT="
set "TOG_AUTO_FORGE="
set "TOG_GEAR_ALL="
set "TOG_CAPTURE="
set "TOG_CAPTURE_DELAY="
set "TOG_CONFIG_DIR="
set "TOG_DEBUG_INPUT="
set "TOG_DEMO_HAND="
set "TOG_DEMO_LEVELS="
set "TOG_DEMO_PILOT="
set "TOG_DEMO_PILOT_LV="
set "TOG_EXPORT_PARTY="
set "TOG_INSPECTOR="
set "TOG_MENU_PAGE="
set "TOG_SHOP="
set "TOG_SIM_INPUT="
set "TOG_UI_DEBUG="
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
rem  Developer mode. Two conditions, both required:
rem    1. --features inspector  -> the panel is compiled in at all
rem    2. no demo/capture/unattended switch -> flags::dev_session
rem  Both hold here because CLEAR_ENV wiped the environment first,
rem  so the panel opens on start. Any of those switches set would
rem  make dev_session false and the panel would not mount at all.
rem  To force it inside a demo/capture run: set TOG_INSPECTOR=1.
rem ------------------------------------------------------------
:DEV_MODE
call :CLEAR_ENV
call :NEED_CARGO
echo.
echo  Launching dev mode (inspector panel open, F1 toggles)...
cargo run --features inspector
echo.
echo  Dev mode exited with code !ERRORLEVEL!.
pause
goto MENU

rem ------------------------------------------------------------
rem  First-run acceptance: default 27-wave run, no dev switches.
rem  Manual checklist: prologue, act 1 deploy, act 2 merge,
rem  act 3 let go; three decisions (D1-D3) live in prep windows.
rem ------------------------------------------------------------
:FIRST_RUN
call :CLEAR_ENV
call :NEED_CARGO
echo.
echo  First run: clean state, 27 waves / 3 acts, manual controls.
echo  Watch: prologue - act1 deploy - act2 merge - act3 let go.
echo  D1/D2/D3 happen inside prep windows, not on the room gates.
echo  Keys: Space fight, B shop, F reroll, A buy, G gear, R restart.
cargo run
echo.
echo  First run exited with code !ERRORLEVEL!.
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
echo   [7]  start_fresh.png   real start: empty board, 3 cards
echo   [8]  start_battle.png  after clicking the Battle button
echo   [9]  start_retry.png   lost a wave, retrying (flame 2/3)
echo   [a]  settle_reward.png post-battle bill (win)
echo   [b]  settle_map.png   map: pick the next station
echo   [c]  battle_tint.png  hit glow tinted by attacker
echo   [d]  gear_panel.png  hero panel with 3 equipped items
echo   [e]  menu_main.png   home menu (4 items; Load is greyed)
echo   [f]  menu_settings.png  settings page
echo   [0]  Back
echo  ------------------------------------------------------------
echo.
set "SEL="
set /p "SEL=Select [0-9a-f]: "

if "%SEL%"=="0" goto MENU
if "%SEL%"=="1" goto CAP_READY
if "%SEL%"=="2" goto CAP_SHOP
if "%SEL%"=="3" goto CAP_HAND8
if "%SEL%"=="4" goto CAP_BATTLE
if "%SEL%"=="5" goto CAP_ROUND2
if "%SEL%"=="6" goto CAP_DEPLOY
if "%SEL%"=="7" goto CAP_START
if "%SEL%"=="8" goto CAP_START_BATTLE
if "%SEL%"=="9" goto CAP_START_RETRY
if /i "%SEL%"=="a" goto CAP_REWARD
if /i "%SEL%"=="b" goto CAP_MAP
if /i "%SEL%"=="c" goto CAP_TINT
if /i "%SEL%"=="d" goto CAP_GEAR
if /i "%SEL%"=="e" goto CAP_MENU_MAIN
if /i "%SEL%"=="f" goto CAP_MENU_SETTINGS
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

rem Real starting state of the playable build: Lv1, 0 faith, empty board.
:CAP_START
call :CLEAR_ENV
call :NEED_CARGO
set "TOG_CAPTURE=screenshots/start_fresh.png"
set "TOG_CAPTURE_DELAY=3.0"
goto DO_CAPTURE

rem The script plays 3 cards, merges, then clicks the Battle button.
rem Delay 5.0s lands mid-fight; 8.0s onward is already the post-battle screen.
:CAP_START_BATTLE
call :CLEAR_ENV
call :NEED_CARGO
set "TOG_SIM_INPUT=battle"
set "TOG_CAPTURE=screenshots/start_battle.png"
set "TOG_CAPTURE_DELAY=5.0"
goto DO_CAPTURE

rem Deploy only ONE god so the BOSS wave is lost, then retry it.
rem At 85s the retry fight is running: enemy 301 -> 255, flame 2/3.
:CAP_START_RETRY
call :CLEAR_ENV
call :NEED_CARGO
set "TOG_AUTO_DEPLOY=1"
set "TOG_AUTO_DEPLOY_MAX=1"
set "TOG_AUTOPLAY=1"
set "TOG_AUTOFLOW=1"
set "TOG_CAPTURE=screenshots/start_retry.png"
set "TOG_CAPTURE_DELAY=85"
goto DO_CAPTURE

rem The post-battle bill. No TOG_AUTOFLOW: the reward screen is a terminal
rem state on that path, so any delay past the first fight lands on it.
:CAP_REWARD
call :CLEAR_ENV
call :NEED_CARGO
set "TOG_AUTO_DEPLOY=1"
set "TOG_AUTOPLAY=1"
set "TOG_AUTO_EQUIP=3"
set "TOG_AUTO_TALENT=1"
set "TOG_CAPTURE=screenshots/settle_reward.png"
set "TOG_CAPTURE_DELAY=20"
goto DO_CAPTURE

rem The map. AUTOFLOW is on, and MAP_DWELL widens the 0.8s window to 20s so
rem the delay only has to land after the third wave of station 1.
:CAP_MAP
call :CLEAR_ENV
call :NEED_CARGO
set "TOG_AUTO_DEPLOY=1"
set "TOG_AUTOPLAY=1"
set "TOG_AUTOFLOW=1"
set "TOG_AUTO_EQUIP=3"
set "TOG_AUTO_TALENT=1"
set "TOG_MAP_DWELL=20"
set "TOG_CAPTURE=screenshots/settle_map.png"
set "TOG_CAPTURE_DELAY=40"
goto DO_CAPTURE

rem Attacker-tinted hit glow. No VFX_HOLD: the sphere lives 0.15-0.24s and
rem the point of the shot is the REAL size, so we time it into the fight.
:CAP_TINT
call :CLEAR_ENV
call :NEED_CARGO
set "TOG_AUTO_DEPLOY=1"
set "TOG_AUTOPLAY=1"
set "TOG_AUTO_EQUIP=3"
set "TOG_CAPTURE=screenshots/battle_tint.png"
set "TOG_CAPTURE_DELAY=6.9"
goto DO_CAPTURE

rem The hero attribute panel with all three gear rows filled. prime_gear sets
rem the board up (2 gods, the first one wearing 3 items), the script pins the
rem hero and then holds still for ~300 frames before the drag/unequip half.
rem 2.5s lands inside that hold; later and the first row is already moved away.
:CAP_GEAR
call :CLEAR_ENV
call :NEED_CARGO
set "TOG_SIM_INPUT=gear"
set "TOG_CAPTURE=screenshots/gear_panel.png"
set "TOG_CAPTURE_DELAY=2.5"
goto DO_CAPTURE

rem Home menu. No AUTOPLAY: the menu stays for the whole run, so the delay
rem only has to clear the 1s auto-press window that is not active here.
:CAP_MENU_MAIN
call :CLEAR_ENV
call :NEED_CARGO
set "TOG_CAPTURE=screenshots/menu_main.png"
set "TOG_CAPTURE_DELAY=2.5"
goto DO_CAPTURE

rem Settings page. MENU_PAGE lands straight on it: this sandbox cannot click,
rem and "does the settings page lay out right" is a question only a shot answers.
:CAP_MENU_SETTINGS
call :CLEAR_ENV
call :NEED_CARGO
set "TOG_MENU_PAGE=settings"
set "TOG_CAPTURE=screenshots/menu_settings.png"
set "TOG_CAPTURE_DELAY=2.5"
goto DO_CAPTURE

:DO_CAPTURE
if not exist screenshots mkdir screenshotsecho.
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

:CURVE
call :NEED_CARGO
echo.
echo  Attribute snapshot: are stats conserved when the same PV is split
echo  across more units? Does any prototype hit the mitigation cap?
cargo run --release -p tog-sim -- curve
echo.
echo  Sim exited with code !ERRORLEVEL!.
pause
goto MENU

:UNITS
call :NEED_CARGO
echo.
echo  Party dissection: three tables (same prototype x n / swap composition /
echo  swap seating). Answers why "fewer units" could out-fight "more units".
cargo run --release -p tog-sim -- units
echo.
echo  Sim exited with code !ERRORLEVEL!.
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
