# Compila (incremental) e abre o Luna Code.
# Uso: luna            compila se preciso e abre o app
#      luna -NoBuild   so abre (usa o ultimo build)
#      luna -Force     encerra app/daemon em execucao antes (necessario para recompilar)
#      luna -Release   usa o perfil release
param(
    [switch]$NoBuild,
    [switch]$Force,
    [switch]$Release
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot

# Isola a instancia de desenvolvimento (endpoint, banco e preferencias) da versao instalada.
$env:LUNA_DEV = '1'
if (-not $env:LUNA_ENDPOINT_SUFFIX) {
    $env:LUNA_ENDPOINT_SUFFIX = 'dev'
}

# Se o primeiro argumento for um subcomando da CLI (`computer`, `plugin`, `notify`, etc.),
# encaminha direto para `luna.exe` sem tentar abrir/reiniciar a janela da GUI (mesmo se `-Force` for passado).
$cliSubcommands = @('computer', 'mcp', 'plugin', 'notify', 'visual', 'terminal', 'workspace', 'status', 'shutdown', 'daemon', 'run', '--version', '-V', '--help', '-h')
if ($args.Count -gt 0 -and ($cliSubcommands -contains [string]$args[0])) {
    $cliDebug = Join-Path $repo 'target\debug\luna.exe'
    $cliRelease = Join-Path $repo 'target\release\luna.exe'
    $cliExe = if (Test-Path $cliDebug) { $cliDebug } elseif (Test-Path $cliRelease) { $cliRelease } else { $null }
    if (-not $cliExe) {
        Write-Host 'luna.exe nao encontrado. Rode `cargo build -p luna-cli` primeiro.' -ForegroundColor Red
        exit 1
    }
    & $cliExe @args
    exit $LASTEXITCODE
}

$profileDir = if ($Release) { 'release' } else { 'debug' }
$app = Join-Path $repo "target\$profileDir\luna-app.exe"

$running = Get-Process -Name 'luna-app', 'luna' -ErrorAction SilentlyContinue | Where-Object {
    $_.Path -and $_.Path.StartsWith($repo, [System.StringComparison]::OrdinalIgnoreCase)
}
if ($running) {
    if (-not $Force) {
        Write-Host 'Luna [DEV] ja esta em execucao neste repositorio. Feche o app ou rode: luna -Force' -ForegroundColor Yellow
        exit 1
    }
    # O Windows trava o executavel em uso, e um daemon antigo pode ter outra versao de protocolo.
    $running | Stop-Process -Force
    Start-Sleep -Milliseconds 500
}

if (-not $NoBuild) {
    $buildArgs = @('build', '-p', 'luna-cli', '-p', 'luna-ui')
    if ($Release) { $buildArgs += '--release' }
    Push-Location $repo
    try {
        & cargo @buildArgs
        if ($LASTEXITCODE -ne 0) { Write-Host 'Falha na compilacao.' -ForegroundColor Red; exit $LASTEXITCODE }
    } finally {
        Pop-Location
    }
}

if (-not (Test-Path $app)) {
    Write-Host "Nao encontrei $app. Rode sem -NoBuild." -ForegroundColor Red
    exit 1
}

# O app inicia o daemon (luna.exe) sozinho, procurando-o ao lado do proprio executavel.
Start-Process -FilePath $app -WorkingDirectory $repo
Write-Host 'Luna Code aberto.'
