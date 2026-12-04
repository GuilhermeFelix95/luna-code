[CmdletBinding()]
param(
    [switch]$SkipBuild,
    [string]$Version
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Set-Location $RepoRoot

if (-not $Version) {
    $toml = Get-Content (Join-Path $RepoRoot "Cargo.toml") -Raw
    if ($toml -match 'version\s*=\s*"([^"]+)"') {
        $Version = $Matches[1]
    } else {
        $Version = "0.1.0"
    }
}

if (-not $SkipBuild) {
    Write-Host "Compilando binarios release (luna-cli e luna-ui)..." -ForegroundColor Cyan
    cargo build --release -p luna-cli -p luna-ui
    if ($LASTEXITCODE -ne 0) {
        throw "Falha no build release."
    }
}

$ReleaseDir = Join-Path $RepoRoot "target\release"
$LunaCli = Join-Path $ReleaseDir "luna.exe"
$LunaApp = Join-Path $ReleaseDir "luna-app.exe"
if (-not (Test-Path $LunaCli) -or -not (Test-Path $LunaApp)) {
    throw "Binarios release nao encontrados em $ReleaseDir"
}

$DistRoot = Join-Path $RepoRoot "dist"
$StageName = "luna-code-v$Version-windows-x64"
$StageDir = Join-Path $DistRoot $StageName
if (Test-Path $StageDir) {
    Remove-Item -Recurse -Force $StageDir
}
New-Item -ItemType Directory -Path $StageDir -Force | Out-Null

Copy-Item $LunaCli $StageDir
Copy-Item $LunaApp $StageDir
foreach ($doc in @("LICENSE", "NOTICE", "README.md", "CHANGELOG.md")) {
    $p = Join-Path $RepoRoot $doc
    if (Test-Path $p) {
        Copy-Item $p $StageDir
    }
}

$ZipPath = Join-Path $DistRoot "$StageName.zip"
if (Test-Path $ZipPath) {
    Remove-Item -Force $ZipPath
}
Compress-Archive -Path (Join-Path $StageDir "*") -DestinationPath $ZipPath -CompressionLevel Optimal
Write-Host "Pacote ZIP gerado: $ZipPath" -ForegroundColor Green

$IsccCandidates = @(
    (Get-Command iscc.exe -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -ErrorAction SilentlyContinue),
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
    "${env:ProgramFiles}\Inno Setup 6\ISCC.exe"
) | Where-Object { $_ -and (Test-Path $_) }

$Iscc = $IsccCandidates | Select-Object -First 1
if ($Iscc) {
    $IssPath = Join-Path $PSScriptRoot "installer.iss"
    Write-Host "Gerando instalador com Inno Setup ($Iscc)..." -ForegroundColor Cyan
    & $Iscc "/DMyAppVersion=$Version" "/DMyStageDir=$StageDir" "/DMyOutputDir=$DistRoot" $IssPath
    if ($LASTEXITCODE -ne 0) {
        throw "Falha ao gerar instalador Inno Setup."
    }
    Write-Host "Instalador gerado em $DistRoot" -ForegroundColor Green
} else {
    Write-Host "Inno Setup (ISCC.exe) nao encontrado; apenas o pacote ZIP foi gerado." -ForegroundColor Yellow
}
