[CmdletBinding()]
param(
    [switch]$Demo,
    [int]$Port = 17873
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
Set-Location -LiteralPath $root

if ($Demo -and -not $PSBoundParameters.ContainsKey('Port')) { $Port = 17874 }
$desk = Join-Path $root 'Trellis\Trellis.exe'
if (-not (Test-Path -LiteralPath $desk) -or
    -not (Test-Path -LiteralPath (Join-Path $root 'Trellis\hubd.exe')) -or
    -not (Test-Path -LiteralPath (Join-Path $root 'Trellis\WebView2Loader.dll'))) {
    & (Join-Path $root 'scripts\build-desk.ps1')
}
$deskArgs = @('--port', "$Port")
if ($Demo) { $deskArgs += '--demo' }
Start-Process -FilePath $desk -ArgumentList $deskArgs -WorkingDirectory $root
