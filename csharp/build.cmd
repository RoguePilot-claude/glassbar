@echo off
rem Builds Glassbar.exe with the C# compiler that ships with Windows (.NET Framework 4.x).
cd /d "%~dp0"
"%WINDIR%\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /target:winexe /optimize+ /platform:anycpu ^
  /win32manifest:app.manifest /out:Glassbar.exe /r:System.Windows.Forms.dll /r:System.Drawing.dll Glassbar.cs
