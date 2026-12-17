param(
    [switch]$Demo,
    [int]$Port = 17873,
    [string]$Page = 'dashboard',
    [switch]$Classic
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location -LiteralPath $root

if ($Demo -and -not $PSBoundParameters.ContainsKey('Port')) { $Port = 17874 }
if (-not $Classic -and -not $PSBoundParameters.ContainsKey('Page')) {
    $desk = Join-Path $root 'Trellis\Trellis.exe'
    if (-not (Test-Path -LiteralPath $desk) -or
        -not (Test-Path -LiteralPath (Join-Path $root 'Trellis\hubd.exe')) -or
        -not (Test-Path -LiteralPath (Join-Path $root 'Trellis\WebView2Loader.dll'))) {
        & (Join-Path $root 'scripts\build-desk.ps1')
    }
    $deskArgs = @('--port', "$Port")
    if ($Demo) { $deskArgs += '--demo' }
    Start-Process -FilePath $desk -ArgumentList $deskArgs -WorkingDirectory $root
    return
}

$classicFiles = & (Join-Path $root 'scripts\build-desk.ps1') -Classic
$hubExe = $classicFiles['hubd']
$uiExe = $classicFiles['hub-ui']
if (-not $hubExe -or -not $uiExe) { throw 'Missing Classic build outputs' }

function Test-Hub {
    try {
        $health = Invoke-RestMethod -Uri "http://127.0.0.1:$Port/api/health" -TimeoutSec 2 -ErrorAction Stop
        return [bool]$health.ok -and ($health.demo -eq [bool]$Demo)
    } catch {
        return $false
    }
}

if (-not (Test-Hub)) {
    $dataDir = Join-Path $root 'data'
    $logDir = Join-Path $dataDir 'logs'
    New-Item -ItemType Directory -Force -Path $logDir | Out-Null
    $arguments = @('--port', "$Port", '--data-dir', ('"' + $dataDir + '"'))
    if ($Demo) {
        $arguments += '--demo'
    }
    $hub = Start-Process -FilePath $hubExe -ArgumentList $arguments -WorkingDirectory $root `
        -RedirectStandardOutput (Join-Path $logDir 'hubd.out.log') `
        -RedirectStandardError (Join-Path $logDir 'hubd.err.log') `
        -PassThru -WindowStyle Hidden
    $ready = $false
    for ($i = 0; $i -lt 25; $i++) {
        Start-Sleep -Milliseconds 200
        if (Test-Hub) {
            $ready = $true
            break
        }
    }
    if (-not $ready) {
        throw "hubd did not become ready on port $Port (pid $($hub.Id)). See data/logs/hubd.err.log."
    }
    Write-Host "hubd started (pid $($hub.Id), port $Port$(if ($Demo) { ', demo data' }))."
} else {
    Write-Host "hubd is already running on port $Port."
}

Start-Process -FilePath $uiExe -ArgumentList @('--hub', "http://127.0.0.1:$Port", '--page', $Page) -WorkingDirectory $root
Write-Host 'Trellis UI launched.'
