[CmdletBinding()]
param(
    [switch]$RebuildWeb,
    [string]$OutputDirectory = 'Trellis'
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

# Cargo knows the active toolchain, target directory and build-script layout.
# Reading its messages also avoids selecting a DLL left behind by an older build.
function Invoke-TrellisBuild([string[]]$CargoArguments) {
    $files = @{}
    $originalEncoding = [Console]::OutputEncoding
    try {
        [Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
        cargo build --locked --message-format=json-render-diagnostics @CargoArguments | ForEach-Object {
            $message = ConvertFrom-Json -InputObject $_
            if ($message.reason -eq 'compiler-artifact' -and $message.executable) {
                $files[$message.target.name] = $message.executable
            } elseif ($message.reason -eq 'build-script-executed' -and
                      $message.package_id -like '*#webview2-com-sys@*') {
                $files['loader'] = Join-Path $message.out_dir 'x64\WebView2Loader.dll'
            }
        }
        if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
    } finally {
        [Console]::OutputEncoding = $originalEncoding
    }
    return $files
}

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
        $buildDirs = @{ TEMP='Temp'; TMP='Temp'; TMPDIR='Temp'; CARGO_HOME='cargo'; NPM_CONFIG_CACHE='npm'
                        ZIG_GLOBAL_CACHE_DIR='zig'; ZIG_LOCAL_CACHE_DIR='zig-local'; PIP_CACHE_DIR='pip' }
        foreach ($name in $buildDirs.Keys) {
            $previousBuildEnv[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
            $path = [IO.Directory]::CreateDirectory((Join-Path $cache $buildDirs[$name])).FullName
            [Environment]::SetEnvironmentVariable($name, $path, 'Process')
        }
    }
    if ($RebuildWeb -or -not (Test-Path -LiteralPath 'crates\desk\web\dist\app.js')) {
        Push-Location -LiteralPath 'crates\desk\web'
        try {
            npm.cmd ci --no-audit --no-fund
            if ($LASTEXITCODE -ne 0) { throw 'npm ci failed' }
            npm.cmd run build
            if ($LASTEXITCODE -ne 0) { throw 'Web build failed' }
        } finally { Pop-Location }
    }
    $built = Invoke-TrellisBuild @('--release', '-p', 'trellis', '-p', 'hubd')
    foreach ($key in @('hubd', 'trellis', 'loader')) {
        if (-not $built[$key] -or -not (Test-Path -LiteralPath $built[$key] -PathType Leaf)) {
            throw "Missing build output '$key'. Check the Windows x64 build target."
        }
    }
    $dest = (New-Item -ItemType Directory -Path $OutputDirectory -Force).FullName
    function Copy-TrellisComponent([string]$FromFile, [string]$Name) {
        $target = Join-Path $dest $Name
        if ((Test-Path -LiteralPath $target) -and
            ((Get-FileHash -LiteralPath $target).Hash -eq (Get-FileHash -LiteralPath $FromFile).Hash)) { return }
        Copy-Item -LiteralPath $FromFile -Destination $target -Force
    }
    Copy-TrellisComponent $built['loader'] 'WebView2Loader.dll'
    Copy-TrellisComponent $built['hubd'] 'hubd.exe'
    Copy-TrellisComponent $built['trellis'] 'Trellis.exe'
    Write-Host "Trellis is ready: $dest\Trellis.exe"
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
