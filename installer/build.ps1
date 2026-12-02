param(
    [Parameter(Mandatory=$true)][string]$Cargo,
    [Parameter(Mandatory=$true)][string]$MakeNsis,
    [ValidateSet('debug','release')][string]$Profile = 'debug',
    [string]$PublicKeyFile,
    [string]$TargetDirectory
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$version = ([regex]::Match((Get-Content (Join-Path $root 'Cargo.toml') -Raw), '(?m)^version = "([^"]+)"')).Groups[1].Value
$target = if ($TargetDirectory) {
    [IO.Path]::GetFullPath($TargetDirectory)
} else {
    Join-Path $root "target\setup-$version-$Profile"
}
$folder = if ($Profile -eq 'release') { 'release' } else { 'debug' }
$flags = @()
if ($Profile -eq 'release') { $flags += '--release' }
$previousEngine = $env:ORGANAZIO_SETUP_ENGINE
$previousKey = $env:ORGANAZIO_UPDATE_PUBLIC_KEY_HEX
try {
    Remove-Item Env:ORGANAZIO_SETUP_ENGINE -ErrorAction SilentlyContinue
    Remove-Item Env:ORGANAZIO_UPDATE_PUBLIC_KEY_HEX -ErrorAction SilentlyContinue
    if ($PublicKeyFile) {
        $key = (Get-Content -LiteralPath $PublicKeyFile -Raw).Trim()
        if ($key -notmatch '^[a-fA-F0-9]{64}$') { throw 'Expected a 32-byte Ed25519 public key in hexadecimal' }
        $env:ORGANAZIO_UPDATE_PUBLIC_KEY_HEX = $key
    }
    Push-Location $root
    try {
        & $Cargo build --bin organazio --target-dir $target @flags
        if ($LASTEXITCODE -ne 0) { throw 'Manager compilation failed' }
        $app = Join-Path $target "$folder\organazio.exe"
        $engine = Join-Path $target 'engine.exe'
        & $MakeNsis "/DAPP_VERSION=$version" "/DAPP_EXE=$app" "/DOUTPUT=$engine" (Join-Path $PSScriptRoot 'engine.nsi')
        if ($LASTEXITCODE -ne 0) { throw 'NSIS compilation failed' }
        $env:ORGANAZIO_SETUP_ENGINE = $engine
        & $Cargo build --bin organazio-setup --features setup --target-dir $target @flags
        if ($LASTEXITCODE -ne 0) { throw 'Setup compilation failed' }
        $output = Join-Path $target "Organazio-Setup-$version.exe"
        Copy-Item -LiteralPath (Join-Path $target "$folder\organazio-setup.exe") -Destination $output
        Get-FileHash -LiteralPath $output -Algorithm SHA256
        Write-Output "Setup: $output"
    } finally { Pop-Location }
} finally {
    $env:ORGANAZIO_SETUP_ENGINE = $previousEngine
    $env:ORGANAZIO_UPDATE_PUBLIC_KEY_HEX = $previousKey
}
