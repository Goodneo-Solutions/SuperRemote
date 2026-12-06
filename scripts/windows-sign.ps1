# Signs Windows files with Superroute's Trusted Signing profile through jsign.
#
#   scripts\windows-sign.ps1 <file-or-folder> [...]
#
# A folder is signed recursively: every .exe and .dll in it that has no valid signature yet
# (files that arrive signed by their own publisher keep that signature).
#
# Needs: Java, JSIGN_JAR pointing at the jsign jar, and SIGNING_ENV_FILE pointing at a file of
# KEY=value lines with AZ_ENDPOINT, AZ_ACCOUNT, AZ_PROFILE, AZURE_TENANT_ID, AZURE_CLIENT_ID and
# AZURE_CLIENT_SECRET. A missing piece is an error, never an unsigned release.
$ErrorActionPreference = 'Stop'
if (-not $env:SIGNING_ENV_FILE -or -not (Test-Path $env:SIGNING_ENV_FILE)) { throw 'SIGNING_ENV_FILE is missing.' }
if (-not $env:JSIGN_JAR -or -not (Test-Path $env:JSIGN_JAR)) { throw 'JSIGN_JAR is missing.' }

foreach ($line in Get-Content $env:SIGNING_ENV_FILE) {
    if ($line -match '^\s*(?:export\s+)?([A-Za-z_][A-Za-z0-9_]*)=(.*)$') {
        Set-Item -Path "Env:$($Matches[1])" -Value $Matches[2].Trim().Trim('"').Trim("'")
    }
}
foreach ($k in 'AZ_ENDPOINT', 'AZ_ACCOUNT', 'AZ_PROFILE', 'AZURE_TENANT_ID', 'AZURE_CLIENT_ID', 'AZURE_CLIENT_SECRET') {
    if (-not (Get-Item "Env:$k" -ErrorAction SilentlyContinue)) { throw "$k is missing from the signing file." }
}

$token = (Invoke-RestMethod -Method Post `
    -Uri "https://login.microsoftonline.com/$($env:AZURE_TENANT_ID)/oauth2/v2.0/token" `
    -Body @{
        client_id     = $env:AZURE_CLIENT_ID
        client_secret = $env:AZURE_CLIENT_SECRET
        scope         = 'https://codesigning.azure.net/.default'
        grant_type    = 'client_credentials'
    }).access_token
if (-not $token) { throw 'No signing token.' }

$files = @()
foreach ($p in $args) {
    if (Test-Path $p -PathType Container) {
        $files += Get-ChildItem $p -Recurse -File |
            Where-Object { $_.Extension -in '.exe', '.dll' } |
            Where-Object { (Get-AuthenticodeSignature -LiteralPath $_.FullName).Status -ne 'Valid' } |
            ForEach-Object { $_.FullName }
    } elseif (Test-Path $p) {
        $files += (Resolve-Path $p).Path
    } else {
        throw "Not found: $p"
    }
}
if ($files.Count -eq 0) { throw 'Nothing to sign.' }

foreach ($f in $files) {
    & java -jar $env:JSIGN_JAR --storetype TRUSTEDSIGNING --keystore $env:AZ_ENDPOINT --storepass $token `
        --alias "$($env:AZ_ACCOUNT)/$($env:AZ_PROFILE)" --alg SHA-256 --tsmode RFC3161 `
        --tsaurl http://timestamp.acs.microsoft.com --name SuperRemote --url https://superroute.ca $f
    if ($LASTEXITCODE -ne 0) { throw "jsign failed on $f" }
    $s = Get-AuthenticodeSignature -LiteralPath $f
    if ($s.Status -ne 'Valid') { throw "Signature of $f is $($s.Status)" }
}
Write-Host "Signed $($files.Count) file(s)."
