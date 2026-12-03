@echo off
chcp 65001 >nul
title L1 Weapon Studio - Construire le .exe
cd /d "%~dp0.."
echo Ce script transforme L1 Weapon Studio en un seul fichier .exe,
echo que tes clients lancent sans installer Python.
echo.
call :findpy
if not defined PY (
  echo Python manque. Lance d'abord Installer.bat.
  pause & exit /b 1
)
echo Installation des outils (pyinstaller)...
"%PY%" -m pip install --upgrade pip pyinstaller numpy pillow fonttools
echo.
echo Construction (ca prend 1-3 minutes)...
"%PY%" -m PyInstaller --noconfirm --clean "_build\l1studio.spec"
if errorlevel 1 ( echo Echec de la construction. & pause & exit /b 1 )
echo.
echo ============================================================
echo  Termine ! Ton .exe est dans :  dist\L1 Weapon Studio.exe
echo  Pour le vendre : mets CE .exe + un dossier "fonts" vide a
echo  cote si besoin. Le client double-clique, c'est tout.
echo  (Le dossier "exports" se cree a cote de l'.exe.)
echo ============================================================
start "" explorer "dist"
pause
exit /b 0

:findpy
set PY=
for /d %%D in ("%LOCALAPPDATA%\Programs\Python\Python3*") do if exist "%%D\python.exe" set "PY=%%D\python.exe"
if defined PY exit /b 0
for /f "delims=" %%P in ('py -3 -c "import sys;print(sys.executable)" 2^>nul') do set "PY=%%P"
if not defined PY for /f "delims=" %%P in ('python -c "import sys;print(sys.executable)" 2^>nul') do set "PY=%%P"
exit /b 0
