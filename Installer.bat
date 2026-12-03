@echo off
title L1 Weapon Studio - Installation
cd /d "%~dp0"
echo "%~dp0" | findstr /i ".zip" >nul
if not errorlevel 1 goto inzip
if not exist "%~dp0engine\forge.py" goto inzip
call :findpy
if defined PY goto havepy
echo Python n'est pas installe. Installation automatique de Python 3.12...
where winget >nul 2>nul
if errorlevel 1 goto manual
winget install -e --id Python.Python.3.12 --scope user --accept-package-agreements --accept-source-agreements
call :findpy
if not defined PY goto manual
:havepy
echo Python trouve : %PY%
echo Installation des composants (numpy, pillow, fonttools)...
"%PY%" -m pip install --upgrade pip
"%PY%" -m pip install -r requirements.txt
if errorlevel 1 goto err
> "%~dp0python_path.txt" echo %PY%
echo Creation du raccourci sur le bureau...
powershell -NoProfile -ExecutionPolicy Bypass -Command "$s=(New-Object -ComObject WScript.Shell).CreateShortcut([Environment]::GetFolderPath('Desktop')+'\L1 Weapon Studio.lnk');$s.TargetPath='%~dp0Lancer.bat';$s.WorkingDirectory='%~dp0';$s.IconLocation='%~dp0icone.ico';$s.WindowStyle=7;$s.Description='L1 Weapon Studio';$s.Save()"
echo.
echo Installation terminee ! Lance l'appli avec le raccourci "L1 Weapon Studio" sur ton bureau.
pause
exit /b 0

:manual
echo.
echo Impossible d'installer Python automatiquement.
echo Installe-le depuis la page qui va s'ouvrir (bouton "Download Python"),
echo en cochant bien "Add python.exe to PATH", puis relance Installer.bat.
start https://www.python.org/downloads/
pause
exit /b 1

:err
echo.
echo L'installation des composants a echoue. Verifie ta connexion internet et relance Installer.bat.
pause
exit /b 1

:findpy
rem Cherche un vrai Python (ignore le faux raccourci du Microsoft Store)
set PY=
for /d %%D in ("%LOCALAPPDATA%\Programs\Python\Python3*") do if exist "%%D\python.exe" set "PY=%%D\python.exe"
if defined PY exit /b 0
for /d %%D in ("%ProgramFiles%\Python3*") do if exist "%%D\python.exe" set "PY=%%D\python.exe"
if defined PY exit /b 0
for /f "delims=" %%P in ('py -3 -c "import sys;print(sys.executable)" 2^>nul') do set "PY=%%P"
if defined PY exit /b 0
for /f "delims=" %%P in ('python -c "import sys;print(sys.executable)" 2^>nul') do set "PY=%%P"
exit /b 0

:inzip
echo.
echo L'appli est lancee depuis l'interieur du .zip : Windows n'a pas extrait les autres fichiers.
echo  1. Ferme cette fenetre.
echo  2. Clic droit sur L1_Weapon_Studio.zip ^> "Extraire tout..." ^> Extraire.
echo  3. Ouvre le dossier extrait et lance Installer.bat (premiere fois) puis Lancer.bat.
pause
exit /b 1
