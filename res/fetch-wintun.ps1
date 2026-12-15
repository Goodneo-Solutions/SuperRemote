# SuperRemote (docs/DESIGN.md 3.11): puts Wintun beside the Windows program.
#
# The private network's interface on Windows is made through wintun.dll, WireGuard LLC's
# prebuilt library. Its licence ("Prebuilt Binaries License", copied beside it) allows it to be
# distributed only unmodified and alongside software that uses it through its documented API -
# so it is never committed to this repository, never signed again and never changed: each
# build fetches the published archive, checks it against the checksum below and copies the
# library for the build's architecture with its licence.
#
# Usage: fetch-wintun.ps1 -Arch <x64|arm64> -Destination <folder of the program>
param(
    [Parameter(Mandatory = $true)][ValidateSet('x64', 'arm64')][string]$Arch,
    [Parameter(Mandatory = $true)][string]$Destination
)
$ErrorActionPreference = 'Stop'

$Version = '0.14.1'
$Url = "https://www.wintun.net/builds/wintun-$Version.zip"
# As published on https://www.wintun.net/ for this version.
$Sha256 = '07c256185d6ee3652e09fa55c0b673e2624b565e02c4b9091c79ca7d2f24ef51'

$work = Join-Path ([System.IO.Path]::GetTempPath()) ("wintun-" + [System.Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work | Out-Null
try {
    $zip = Join-Path $work "wintun-$Version.zip"
    Invoke-WebRequest -Uri $Url -OutFile $zip
    $got = (Get-FileHash -Path $zip -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($got -ne $Sha256) {
        throw "wintun-$Version.zip has checksum $got, expected $Sha256"
    }
    Expand-Archive -Path $zip -DestinationPath $work
    $folder = if ($Arch -eq 'arm64') { 'arm64' } else { 'amd64' }
    $dll = Join-Path $work "wintun\bin\$folder\wintun.dll"
    $signature = Get-AuthenticodeSignature -LiteralPath $dll
    if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch 'WireGuard LLC') {
        throw "wintun.dll is not signed by WireGuard LLC ($($signature.Status))"
    }
    Copy-Item -LiteralPath $dll -Destination (Join-Path $Destination 'wintun.dll') -Force
    Copy-Item -LiteralPath (Join-Path $work 'wintun\LICENSE.txt') -Destination (Join-Path $Destination 'wintun-LICENSE.txt') -Force
    Write-Output "wintun.dll $Version ($folder) copied to $Destination"
}
finally {
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
