# The decoders the app runs, for Windows: fetches rtl_433, AIS-catcher,
# direwolf and multimon-ng from their own releases on GitHub, each at the
# version and with the SHA-256 written here, and puts them in the folder
# "decoders" beside this script, where the app beside it finds them.
# redsea (RDS) has no build for Windows.
#
#   powershell -ExecutionPolicy Bypass -File decoders.ps1
#   powershell -ExecutionPolicy Bypass -File decoders.ps1 rtl_433 direwolf
#   ... -Dir C:\somewhere     another folder (put it on the PATH then)
#
# A new version: its address, its hash (Get-FileHash) and the files to
# take, below; CI's jobs "windows" and "windows-sound" run them.
# Without this the first name given would be taken for -Dir.
[CmdletBinding(PositionalBinding = $false)]
param(
    [string]$Dir,
    [Parameter(ValueFromRemainingArguments = $true)][string[]]$Names
)
$ErrorActionPreference = 'Stop'
# Windows PowerShell 5.1 draws its progress slower than it downloads, and
# offers GitHub an old TLS.
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

# Take: the files of the archive, and the names they get here.
$decoders = [ordered]@{
    'rtl_433'     = @{
        Url  = 'https://github.com/merbanan/rtl_433/releases/download/25.12/rtl_433-win-x64-25.12.zip'
        Hash = 'ed42651d2a2a94f6419f7675955bd65449d8247e27822c65c363595b715b7de6'
        Take = @{ 'rtl_433_64bit_static.exe' = 'rtl_433.exe' }
    }
    'AIS-catcher' = @{
        Url  = 'https://github.com/jvde-github/AIS-catcher/releases/download/v0.71/AIS-catcher.x64.zip'
        Hash = '204f1902a352e7badbbdb72e7ee4ca331d322dcfe2bacf0ccb20c87db1a88b5b'
        Take = @{ 'AIS-catcher.exe' = 'AIS-catcher.exe'; '*.dll' = '' }
    }
    'direwolf'    = @{
        Url  = 'https://github.com/wb2osz/direwolf/releases/download/1.8.1/direwolf-1.8.1-a231971_x86_64.zip'
        Hash = '5389257646882f8c86cf598c1d403fd3400fa915ca70b1843cd61cc43656a1fa'
        Take = @{ '*\direwolf.exe' = 'direwolf.exe' }
    }
    'multimon-ng' = @{
        Url  = 'https://github.com/EliasOenal/multimon-ng/releases/download/1.6.1/multimon-ng-win64.zip'
        Hash = '115946771798e110c76b9dc40eedf285692c5ac0a37386509586d904d92244a0'
        Take = @{ 'multimon-ng.exe' = 'multimon-ng.exe' }
    }
}

if (-not $Dir) { $Dir = Join-Path $PSScriptRoot 'decoders' }
if (-not $Names) { $Names = @($decoders.Keys) }
foreach ($name in $Names) {
    if (-not $decoders.Contains($name)) {
        throw "no decoder '$name' here; one of: $($decoders.Keys -join ', ')"
    }
}

New-Item -ItemType Directory -Force $Dir | Out-Null
$work = Join-Path ([IO.Path]::GetTempPath()) "sdr-viewer-decoders-$PID"
New-Item -ItemType Directory -Force $work | Out-Null
try {
    foreach ($name in $Names) {
        $decoder = $decoders[$name]
        $zip = Join-Path $work "$name.zip"
        Write-Host "$name from $($decoder.Url)"
        Invoke-WebRequest -UseBasicParsing -Uri $decoder.Url -OutFile $zip
        $hash = (Get-FileHash -Algorithm SHA256 $zip).Hash
        if ($hash -ne $decoder.Hash) {
            throw "${name}: the download is not the one expected (SHA-256 $hash)"
        }
        $files = Join-Path $work $name
        Expand-Archive -Path $zip -DestinationPath $files
        foreach ($from in $decoder.Take.Keys) {
            $found = @(Get-Item (Join-Path $files $from))
            if (-not $found) { throw "${name}: no $from in its archive" }
            foreach ($file in $found) {
                $to = $decoder.Take[$from]
                if (-not $to) { $to = $file.Name }
                Copy-Item -Force $file.FullName (Join-Path $Dir $to)
            }
        }
    }
} finally {
    Remove-Item -Recurse -Force $work
}
Write-Host "in $Dir`:"
Get-ChildItem $Dir -Filter *.exe | ForEach-Object { Write-Host "  $($_.Name)" }
