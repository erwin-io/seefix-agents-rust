$ErrorActionPreference = 'Stop'
$env:SEEFIX_RUST_DEVELOPMENT_ONLY = '1'
$env:SEEFIX_REQUIRE_API_KEY = 'false'
$env:SEEFIX_RUST_PORT = '8000'
$env:DATABASE_URL = 'postgresql://127.0.0.1:1/seefix_test?sslmode=disable'
$env:SEEFIX_OLLAMA_BASE_URL = 'http://127.0.0.1:1'

$exe = Join-Path $PSScriptRoot '..\target\release\seefix-agents-rust.exe'
$stderr = [System.IO.Path]::GetTempFileName()
try {
    $agent = Start-Process -FilePath $exe -PassThru -RedirectStandardError $stderr
    $ready = $false
    for ($i = 0; $i -lt 20; $i++) {
        if ($agent.HasExited) { throw "Rust process exited with code $($agent.ExitCode)" }
        try {
            $index = Invoke-RestMethod 'http://127.0.0.1:8000/' -TimeoutSec 2
            if ($index.service -eq 'seefix-agents') { $ready = $true; break }
        } catch {
            Write-Host "Waiting for the loopback listener: $($_.Exception.Message)"
        }
        Start-Sleep -Milliseconds 250
    }
    if (!$ready) { throw 'SEEFIX did not respond on loopback port 8000' }

    # An intentionally unavailable database can consume the five-second health deadline.
    $health = Invoke-RestMethod 'http://127.0.0.1:8000/health' -TimeoutSec 15
    if ($health.status -ne 'degraded' -or $health.components.database.reachable -ne $false -or
        $health.components.ollama.reachable -ne $false) {
        throw ('Unexpected diagnostic health response: ' + ($health | ConvertTo-Json -Depth 5 -Compress))
    }
    Write-Host 'SEEFIX Windows listener and degraded health verified.'
} finally {
    if ($agent -and !$agent.HasExited) {
        Stop-Process -Id $agent.Id
        $agent.WaitForExit()
    }
    Get-Content $stderr
    Remove-Item $stderr
}
