param(
    [string]$IsccPath,
    [switch]$SkipBuild,
    [switch]$SkipInstaller
)

$ErrorActionPreference = "Stop"
Set-StrictMode -Version Latest

$root = (Resolve-Path -LiteralPath "$PSScriptRoot\..\..").Path
$binary = Join-Path $root "target\release\viewrs.exe"
$output = Join-Path $root "target\package"
$version = $null
$inPackage = $false
foreach ($line in Get-Content -LiteralPath (Join-Path $root "Cargo.toml") -Encoding utf8) {
    if ($line -match '^\s*\[') {
        $inPackage = $line -match '^\s*\[workspace\.package\]'
    } elseif ($inPackage -and $line -match '^\s*version\s*=\s*"(\d+\.\d+\.\d+)"') {
        $version = $Matches[1]
        break
    }
}
if (!$version) {
    throw "Cannot read workspace.package.version from Cargo.toml"
}

if ($PSBoundParameters.ContainsKey('IsccPath')) {
    if (!$IsccPath -or !(Test-Path -LiteralPath $IsccPath -PathType Leaf)) {
        throw "ISCC.exe not found at specified path: $IsccPath"
    }
    $IsccPath = (Resolve-Path -LiteralPath $IsccPath).Path
} elseif (!$SkipInstaller) {
    $isccCommand = Get-Command ISCC.exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($isccCommand) {
        $IsccPath = $isccCommand.Source
    }
    if (!$IsccPath) {
        $IsccPath = @(
            "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
            "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
            "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
        ) | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
    }
    if (!$IsccPath) {
        throw "ISCC.exe not found. Specify -IsccPath or use -SkipInstaller."
    }
}

if (!$SkipBuild) {
    Push-Location -LiteralPath $root
    try {
        cargo build --release --locked
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build failed with exit code $LASTEXITCODE"
        }
    } finally {
        Pop-Location
    }
}
if (!(Test-Path -LiteralPath $binary -PathType Leaf)) {
    throw "Release binary not found: $binary"
}

$name = "viewrs-$version-windows-x64-portable"
$zip = Join-Path $output "$name.zip"
$staging = Join-Path $output "staging-$([guid]::NewGuid())"
$portable = Join-Path $staging $name
New-Item -ItemType Directory -Path $portable | Out-Null
try {
    Copy-Item -LiteralPath $binary, (Join-Path $root "LICENSE") -Destination $portable
    New-Item -ItemType File -Path (Join-Path $portable "portable") | Out-Null
    Compress-Archive -LiteralPath $portable -DestinationPath $zip -Force
} finally {
    Remove-Item -LiteralPath $staging -Recurse -Force
}

$artifacts = @($zip)
if (!$SkipInstaller) {
    & $IsccPath "/DAppVersion=$version" "/DBinaryPath=$binary" "/DOutputDir=$output" "$PSScriptRoot\viewrs.iss"
    if ($LASTEXITCODE -ne 0) {
        throw "ISCC.exe failed with exit code $LASTEXITCODE"
    }
    $artifacts += Join-Path $output "viewrs-$version-windows-x64-setup.exe"
}

$checksums = foreach ($artifact in $artifacts) {
    $hash = (Get-FileHash -LiteralPath $artifact -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  $([System.IO.Path]::GetFileName($artifact))"
}
[System.IO.File]::WriteAllText(
    (Join-Path $output "SHA256SUMS.txt"),
    ($checksums -join "`n") + "`n",
    [System.Text.UTF8Encoding]::new($false)
)
