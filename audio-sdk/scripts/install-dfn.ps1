<#
.SYNOPSIS
  Installs DeepFilterNet (the `heavy` noise filter) for Novyse on Windows.

.DESCRIPTION
  Windows PowerShell 5.1 or newer. No admin rights, no toolchain needed.

    .\install-dfn.ps1            # download the prebuilt library
    .\install-dfn.ps1 -Build     # build libdf from upstream sources instead
    .\install-dfn.ps1 -Dev       # install for the development build
    .\install-dfn.ps1 -Force     # install again
    .\install-dfn.ps1 -Dir DIR   # install somewhere else

  Same result as install-dfn.sh in Git Bash: the files land in
  <app data>\audio\dfn, inside the folder the client already owns, so nobody
  has to search for a path afterwards and uninstalling removes the pack. The
  default is the production build; -Dev writes to the development one.

  Run it as:
    powershell -ExecutionPolicy Bypass -File install-dfn.ps1

.EXAMPLE
  powershell -ExecutionPolicy Bypass -File .\install-dfn.ps1
#>
[CmdletBinding()]
param(
    [switch]$Build,
    [switch]$Dev,
    [switch]$Force,
    [string]$Dir,
    [switch]$Help
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
# Invoke-WebRequest is roughly ten times slower with the progress bar on 5.1.
$ProgressPreference = 'SilentlyContinue'
# Windows PowerShell 5.1 still negotiates TLS 1.0 by default.
try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
} catch {
    # .NET already uses a modern default
}

$ModelName = 'DeepFilterNet3_onnx.tar.gz'
$ModelSha  = 'c94d91f70911001c946e0fabb4aa9adc37045f45a03b56008cb0c8244cb63616'
$DfnCommit = '7b14b895fe7fc42cab72b4a4c1e49c982bd6404b'
$DfnRepo   = 'https://github.com/Rikorose/DeepFilterNet.git'

$WheelSha  = 'de8f866bebdb52b41026aee3be2ee081bb8bfeabf371e642c487950f469fa777'
$WheelName = 'deepfilternet_slim-0.1.0-py3-none-win_amd64.whl'
$WheelDir  = 'ec/a6/7b35f6b960494f2081bb340e97d584e99aa27b2eaafd77d5d270bac16176'
$WheelUrl  = "https://files.pythonhosted.org/packages/$WheelDir/$WheelName"

$LibName = 'df.dll'

function Fail([string]$Message) {
    [Console]::Error.WriteLine("error: $Message")
    exit 1
}

function Get-Sha256([string]$Path) {
    (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Unblock-FileIfNeeded([string]$Path) {
    # A file downloaded through a browser carries Mark of the Web; curl and
    # Invoke-WebRequest here do not, but a copied folder might.
    Unblock-File -LiteralPath $Path -ErrorAction SilentlyContinue
}

if ($Help) {
    Get-Help $PSCommandPath -Detailed
    exit 0
}

# --- platform -------------------------------------------------------------

if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') {
    Fail 'Windows on ARM has no prebuilt wheel: rerun with -Build.'
}
if ($env:PROCESSOR_ARCHITECTURE -ne 'AMD64') {
    Fail "unsupported architecture: $($env:PROCESSOR_ARCHITECTURE)"
}

# --- destination ----------------------------------------------------------

if (-not $Dir) {
    # path_provider_windows: Roaming AppData\CompanyName\ProductName.
    $roaming = [Environment]::GetFolderPath('ApplicationData')
    if (-not $roaming) {
        $roaming = Join-Path $env:USERPROFILE 'AppData\Roaming'
    }
    $product = if ($Dev) { 'Novyse.dev' } else { 'Novyse' }
    $Dir = Join-Path $roaming "Novyse\$product\audio\dfn"
}
$Dir = [System.IO.Path]::GetFullPath($Dir)

$destLib   = Join-Path $Dir $LibName
$destModel = Join-Path $Dir $ModelName

if ((Test-Path $destLib) -and (Test-Path $destModel) -and -not $Force) {
    Write-Host 'DeepFilterNet is already installed in:'
    Write-Host "  $Dir"
    Write-Host 'Use -Force to install it again.'
    exit 0
}

# --- work -----------------------------------------------------------------

$work = Join-Path ([System.IO.Path]::GetTempPath()) ('novyse-dfn-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null

try {
    New-Item -ItemType Directory -Path $Dir -Force | Out-Null

    if ($Build) {
        if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
            throw "cargo not found. Install Rust from https://rustup.rs and the 'Desktop development with C++' workload (Visual Studio Build Tools)."
        }
        if (-not (Get-Command git -ErrorAction SilentlyContinue)) {
            throw 'git not found.'
        }

        $src = Join-Path $work 'src'
        Write-Host '1/3  fetching libdf ...'
        git init --quiet $src
        if ($LASTEXITCODE -ne 0) { throw 'git init failed.' }
        git -C $src remote add origin $DfnRepo
        git -C $src fetch --quiet --depth 1 origin $DfnCommit
        if ($LASTEXITCODE -ne 0) {
            git -C $src fetch --quiet origin $DfnCommit
            if ($LASTEXITCODE -ne 0) { throw "cannot fetch $DfnCommit" }
        }
        git -C $src checkout --quiet FETCH_HEAD
        if ($LASTEXITCODE -ne 0) { throw 'git checkout failed.' }

        Write-Host '2/3  building (a few minutes, ~1 GB of scratch space) ...'
        Push-Location $src
        try {
            cargo build --lib --release -p deep_filter --features 'capi,default-model,tract'
            if ($LASTEXITCODE -ne 0) { throw 'cargo build failed.' }
        } finally {
            Pop-Location
        }

        Copy-Item (Join-Path $src "target\release\$LibName") (Join-Path $work $LibName)
        $builtModel = Join-Path $src $ModelName
        if (Test-Path $builtModel) {
            Copy-Item $builtModel (Join-Path $work $ModelName)
        } else {
            Write-Host '3/3  fetching the model ...'
            Invoke-WebRequest -Uri "https://raw.githubusercontent.com/Rikorose/DeepFilterNet/main/models/$ModelName" -OutFile (Join-Path $work $ModelName) -UseBasicParsing
        }
        $sourceNote = "upstream $DfnCommit, built locally"
    }
    else {
        Write-Host "1/3  downloading the prebuilt library ($WheelName) ..."
        $wheelPath = Join-Path $work $WheelName
        Invoke-WebRequest -Uri $WheelUrl -OutFile $wheelPath -UseBasicParsing

        $actual = Get-Sha256 $wheelPath
        if ($actual -ne $WheelSha) {
            throw "checksum mismatch: got $actual, expected $WheelSha"
        }

        Write-Host '2/3  extracting ...'
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        $x = Join-Path $work 'x'
        [System.IO.Compression.ZipFile]::ExtractToDirectory($wheelPath, $x)
        Copy-Item (Join-Path $x "deepfilternet_slim\_native\deepfilter.dll") (Join-Path $work $LibName)
        Copy-Item (Join-Path $x "deepfilternet_slim\_models\$ModelName") (Join-Path $work $ModelName)

        Write-Host '3/3  checking the model ...'
        $sourceNote = "pypi deepfilternet-slim 0.1.0 ($WheelName)"
    }

    $actual = Get-Sha256 (Join-Path $work $ModelName)
    if ($actual -ne $ModelSha) {
        throw "model checksum mismatch: got $actual, expected $ModelSha"
    }

    Write-Host "installing to $Dir ..."
    Copy-Item (Join-Path $work $LibName) $destLib -Force
    Copy-Item (Join-Path $work $ModelName) $destModel -Force
    Unblock-FileIfNeeded $destLib
    Unblock-FileIfNeeded $destModel

    if ($Build) {
        Get-ChildItem -LiteralPath (Join-Path $work 'src') -Filter 'LICENSE*' -File -ErrorAction SilentlyContinue |
            ForEach-Object { Copy-Item -LiteralPath $_.FullName -Destination $Dir -Force }
    } else {
        $pkg = Join-Path $x 'deepfilternet_slim'
        Get-ChildItem -LiteralPath (Join-Path $pkg '_licenses') -File -ErrorAction SilentlyContinue |
            ForEach-Object { Copy-Item -LiteralPath $_.FullName -Destination $Dir -Force }
        Get-ChildItem -LiteralPath $x -Directory -Filter '*.dist-info' -ErrorAction SilentlyContinue | ForEach-Object {
            $notice = Join-Path $_.FullName 'licenses\NOTICE'
            if (Test-Path $notice) { Copy-Item -LiteralPath $notice -Destination $Dir -Force }
        }
    }

    $provenance = [ordered]@{
        component      = 'DeepFilterNet (libdf + DFN3 model)'
        source         = $sourceNote
        library        = $LibName
        library_bytes  = (Get-Item -LiteralPath $destLib).Length
        model          = $ModelName
        model_sha256   = $ModelSha
        license        = 'MIT OR Apache-2.0'
    }
    $json = ($provenance | ConvertTo-Json) + "`r`n"
    [System.IO.File]::WriteAllText((Join-Path $Dir 'provenance.json'), $json, ([System.Text.UTF8Encoding]::new($false)))

    Write-Host ''
    Write-Host 'DeepFilterNet installed in:'
    Write-Host "  $Dir"
    Write-Host ''
    Write-Host 'Restart Novyse, then Settings -> Comms -> Voice -> DeepFilterNet.'
    Write-Host 'The library is loaded once at startup: if the app was open, restart it.'
}
catch {
    [Console]::Error.WriteLine("error: $($_.Exception.Message)")
    exit 1
}
finally {
    if (Test-Path $work) { Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue }
}
