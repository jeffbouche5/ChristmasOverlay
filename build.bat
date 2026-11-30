@echo off
setlocal
echo ================================================================
echo   Compilation de Noel Overlay v1.3 (Roulement toutes fenetres)
echo ================================================================
taskkill /F /IM noel_overlay.exe >nul 2>nul
where cargo >nul 2>nul
if errorlevel 1 (
    echo.
    echo [ERREUR] Rust / Cargo n'est pas installe sur ce PC.
    echo Installe-le depuis https://rustup.rs/ puis relance build.bat
    echo.
    pause
    exit /b 1
)
echo Compilation en mode Release (optimisee)...
cargo build --release
if errorlevel 1 (
    echo.
    echo [ERREUR] La compilation a echoue.
    pause
    exit /b 1
)
copy /Y target\release\noel_overlay.exe noel_overlay.exe >nul
echo.
echo [OK] Binaire pret : noel_overlay.exe
echo Lancement...
start "" noel_overlay.exe
endlocal
