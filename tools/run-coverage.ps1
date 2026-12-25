# A to Z: builds the sample and the server, replays every scenario, compares with real ASP.NET, writes the report.
#   .\tools\run-coverage.ps1                 full run
#   .\tools\run-coverage.ps1 -Only grid      scenarios whose name contains "grid"
#   .\tools\run-coverage.ps1 -NoBuild        skips both builds
# When the reference host does not answer, the saved responses in tests\webforms\reference are used.
param(
    [string]$Reference = 'http://localhost:8091',
    [string]$Only = '',
    [switch]$NoBuild,
    [switch]$Jit
)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$site = Join-Path $root 'sample\Full-Classic-ASP.NET-WebForms'
$report = Join-Path $root 'reports\webforms-coverage.md'
Push-Location $root
try {
    if (-not $NoBuild) {
        if (Get-Command dotnet, msbuild -ErrorAction SilentlyContinue | Select-Object -First 1) {
            & (Join-Path $PSScriptRoot 'build-sample.ps1')
            if ($LASTEXITCODE) { throw 'The sample did not build.' }
        }
        # Cargo writes its progress to stderr, which 'Stop' would treat as a failure.
        $ErrorActionPreference = 'Continue'
        cargo build --release
        if ($LASTEXITCODE) { throw 'The server did not build.' }
    }
    $options = @($site, '5998', '--coverage', '--tests', (Join-Path $root 'tests\webforms'), '--report', $report, '--reference', $Reference)
    if ($Only) { $options += '--only', $Only }
    if ($Jit) { $options += '--jit' }
    $ErrorActionPreference = 'Continue'
    & (Join-Path $root 'target\release\rust-aspnet-server.exe') @options
    $code = $LASTEXITCODE
}
finally { Pop-Location }
exit $code
