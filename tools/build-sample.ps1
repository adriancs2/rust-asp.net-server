# Builds the Web Forms sample with MSBuild. The project folder is the web root, so the build is live at once.
param([string]$Configuration = 'Debug')
$ErrorActionPreference = 'Stop'
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$msbuild = & $vswhere -latest -prerelease -products * -requires Microsoft.Component.MSBuild -find 'MSBuild\**\Bin\MSBuild.exe' | Select-Object -First 1
if (-not $msbuild) { throw 'MSBuild was not found.' }
& (Join-Path $PSScriptRoot 'sync-sample-project.ps1')
& $msbuild (Join-Path $PSScriptRoot '..\sample\Full-Classic-ASP.NET-WebForms\ClassASPNET.csproj') /nologo /v:minimal /p:Configuration=$Configuration
exit $LASTEXITCODE
