# -*- mode: python ; coding: utf-8 -*-
# Construit L1 Weapon Studio en un seul .exe. Lance _build\Construire_exe.bat (ne lance pas ce fichier directement).
import os
root = os.path.abspath(os.path.join(os.getcwd()))
block_cipher = None
datas = [('ui', 'ui'), ('fonts', 'fonts'), ('icone.ico', '.'), ('engine', 'engine'), ('config.json', '.'), ('LISEZMOI.txt', '.')]
a = Analysis(['studio.py'], pathex=[root], binaries=[], datas=datas,
             hiddenimports=['numpy', 'PIL', 'PIL.Image', 'fontTools', 'fontTools.ttLib', 'fontTools.pens.basePen'],
             hookspath=[], runtime_hooks=[], excludes=['tkinter', 'matplotlib', 'scipy'],
             win_no_prefer_redirects=False, win_private_assemblies=False, cipher=block_cipher)
pyz = PYZ(a.pure, a.zipped_data, cipher=block_cipher)
exe = EXE(pyz, a.scripts, a.binaries, a.zipfiles, a.datas, [],
          name='L1 Weapon Studio', debug=False, bootloader_ignore_signals=False,
          strip=False, upx=True, runtime_tmpdir=None, console=False,
          icon=os.path.join('_build', 'icone.ico') if os.path.exists(os.path.join('_build','icone.ico')) else None)
