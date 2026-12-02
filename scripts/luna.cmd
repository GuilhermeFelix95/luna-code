@echo off
rem Atalho: chama scripts\luna.ps1 sem depender da politica de execucao do PowerShell.
rem Parametros: -NoBuild, -Force, -Release
powershell -NoProfile -ExecutionPolicy Bypass -File "%~dp0luna.ps1" %*
