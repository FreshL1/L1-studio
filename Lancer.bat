@echo off
title L1 Weapon Studio
cd /d "%~dp0"
echo "%~dp0" | findstr /i ".zip" >nul
if not errorlevel 1 goto inzip
if not exist "%~dp0engine\forge.py" goto inzip
set PYTHONIOENCODING=utf-8
set PY=
if exist "%~dp0python_path.txt" set /p PY=<"%~dp0python_path.txt"
if defined PY if not exist "%PY%" set PY=
if not defined PY for /d %%D in ("%LOCALAPPDATA%\Programs\Python\Python3*") do if exist "%%D\python.exe" set "PY=%%D\python.exe"
if not defined PY (
  echo Python n'est pas installe. Lance d'abord Installer.bat.
  pause
  exit /b 1
)
"%PY%" studio.py
if errorlevel 1 (
  echo.
  echo L'appli s'est arretee avec une erreur. Si c'est la premiere fois, lance Installer.bat.
  pause
)
exit /b 0

:inzip
echo.
echo L'appli est lancee depuis l'interieur du .zip : Windows n'a pas extrait les autres fichiers.
echo  1. Ferme cette fenetre.
echo  2. Clic droit sur L1_Weapon_Studio.zip ^> "Extraire tout..." ^> Extraire.
echo  3. Ouvre le dossier extrait et lance Installer.bat (premiere fois) puis Lancer.bat.
pause
exit /b 1
