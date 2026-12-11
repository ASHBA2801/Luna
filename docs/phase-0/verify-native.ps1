param([switch]$Manual)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../..')).Path
$run = Join-Path (Join-Path $root 'evidence') ('native-' + [guid]::NewGuid())
$null = New-Item -ItemType Directory -Force -Path $run
$cert = Join-Path $run 'fixture.der'
$logs = Join-Path $run 'requests.log'
$stderr = Join-Path $run 'fixture-errors.log'
$server = Start-Process -FilePath (Join-Path $root 'target/debug/luna-fixture.exe') `
    -ArgumentList ('"' + $cert + '"') -WindowStyle Hidden -PassThru `
    -RedirectStandardOutput $logs -RedirectStandardError $stderr

try {
    $ready = $false
    for ($attempt = 0; $attempt -lt 50 -and !$server.HasExited; $attempt++) {
        if (Select-String -LiteralPath $logs -Pattern '^Ready on ' -Quiet) {
            $ready = $true
            break
        }
        Start-Sleep -Milliseconds 100
    }
    if (!$ready) { throw "Fixture startup failed. See $stderr" }

    $clientArgs = @($cert)
    if (!$Manual) { $clientArgs += '--smoke' }
    & (Join-Path $root 'target/debug/luna-phase-zero.exe') @clientArgs
    if ($LASTEXITCODE -ne 0) { throw "Luna exited with code $LASTEXITCODE" }

    $requests = @(Get-Content -LiteralPath $logs | Where-Object { $_ -match '^request=' })
    if ($requests.Count -ne 1 -or $requests[0] -cne 'request="GET /reading HTTP/1.1" unexpected_header=false allowed=true') {
        throw "The fixture server did not observe exactly one approved request. See $logs"
    }
    if ((Get-Item -LiteralPath $stderr).Length -gt 0) { throw "Fixture connections reported errors. See $stderr" }
    $requests[0]
} finally {
    if (!$server.HasExited) { $server.Kill(); $server.WaitForExit() }
    $server.Dispose()
}
