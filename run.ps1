[CmdletBinding()]
param(
    [switch]$Demo,
    [int]$Port = 17873
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location -LiteralPath $root

if ($Demo) {
    if (-not $PSBoundParameters.ContainsKey('Port')) { $Port = 17874 }
    # Let Cargo check source freshness. A desktop installed by an older
    # branch may already occupy Trellis\ and must remain untouched.
    $buildRoot = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'target' }
    $programs = [IO.Path]::GetFullPath((Join-Path $buildRoot 'v2-demo'))
    $desk = Join-Path $programs 'Trellis.exe'
    $hub = Join-Path $programs 'hubd.exe'
    $running = Get-Process -Name Trellis -ErrorAction SilentlyContinue
    if ($running -and $running.Path -ne $desk) {
        throw 'Exit the other Trellis desktop from its tray menu before opening the demo.'
    }
    if (-not $running) {
        if (Get-Process -Name hubd -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $hub }) {
            throw 'The demo Hub is still exiting. Try again in a moment.'
        }
        cargo run --release --locked -p xtask -- build $programs
        if ($LASTEXITCODE -ne 0) { throw 'Demo build failed. The installed desktop has not been changed.' }
    }
} else {
    $desk = Join-Path $root 'Trellis\Trellis.exe'
    if (-not (Test-Path -LiteralPath $desk) -or
        -not (Test-Path -LiteralPath (Join-Path $root 'Trellis\hubd.exe')) -or
        -not (Test-Path -LiteralPath (Join-Path $root 'Trellis\.trellis-native'))) {
        & (Join-Path $root 'scripts\build-desk.ps1')
    }
}
$deskArgs = @('--port', "$Port")
if ($Demo) { $deskArgs += '--demo' }
if ($Demo -and $env:TRELLIS_DEMO_SHOTS) {
    $process = Start-Process -FilePath $desk -ArgumentList $deskArgs -WorkingDirectory $root -WindowStyle Hidden -PassThru -Wait
    if ($process.ExitCode -ne 0) { throw "Demo failed with exit code $($process.ExitCode)" }
} else {
    Start-Process -FilePath $desk -ArgumentList $deskArgs -WorkingDirectory $root
}
