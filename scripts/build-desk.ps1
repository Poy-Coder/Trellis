[CmdletBinding()]
param(
    [string]$OutputDirectory = 'Trellis'
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

$previousBuildEnv = @{}
Push-Location -LiteralPath $root
try {
    # The optional per-checkout cache is shared with release.py.
    $setting = Join-Path $root '.tools\build-cache.txt'
    if (Test-Path -LiteralPath $setting -PathType Leaf) {
        $cache = ([string](Get-Content -LiteralPath $setting -Encoding UTF8 -Raw)).Trim()
        if ($cache -notmatch '^(?:[A-Za-z]:[\\/]|\\\\[^\\]+\\[^\\]+)' -or -not (Test-Path -LiteralPath $cache -PathType Container)) {
            throw 'Check the local cache folder in .tools\build-cache.txt'
        }
        $cache = (Resolve-Path -LiteralPath $cache).ProviderPath
        if ($cache -eq $root -or $cache.StartsWith($root + '\', [StringComparison]::OrdinalIgnoreCase)) {
            throw 'The cache must be outside the Trellis checkout.'
        }
        $buildDirs = @{ TEMP='Temp'; TMP='Temp'; TMPDIR='Temp'; CARGO_HOME='cargo' }
        foreach ($name in $buildDirs.Keys) {
            $previousBuildEnv[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
            $path = [IO.Directory]::CreateDirectory((Join-Path $cache $buildDirs[$name])).FullName
            [Environment]::SetEnvironmentVariable($name, $path, 'Process')
        }
    }
    cargo run --release --locked -p xtask -- build $OutputDirectory
    if ($LASTEXITCODE -ne 0) { throw 'Native build failed' }
    Set-Content -LiteralPath (Join-Path $OutputDirectory '.trellis-native') -Value 'Rust' -Encoding ASCII
    Write-Host "Trellis is ready in $OutputDirectory"
} finally {
    foreach ($name in $previousBuildEnv.Keys) {
        if ($null -eq $previousBuildEnv[$name]) {
            Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue
        } else {
            [Environment]::SetEnvironmentVariable($name, $previousBuildEnv[$name], 'Process')
        }
    }
    Pop-Location
}
