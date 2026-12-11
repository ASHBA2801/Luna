param(
    [Parameter(Mandatory)][string]$BenchmarkExe,
    [Parameter(Mandatory)][string]$Model,
    [ValidateRange(1, 16)][int]$Threads = 2
)

$ErrorActionPreference = 'Stop'
$BenchmarkExe = (Resolve-Path -LiteralPath $BenchmarkExe).Path
$Model = (Resolve-Path -LiteralPath $Model).Path
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../..')).Path
$evidence = Join-Path (Join-Path $root 'evidence') ('model-' + [guid]::NewGuid())
$null = New-Item -ItemType Directory -Force -Path $evidence

function Measure-ModelRun {
    param([string]$Name, [string[]]$Workload)

    $stdout = Join-Path $evidence "$Name.json"
    $stderr = Join-Path $evidence "$Name.log"
    $arguments = @('--offline', '-m', ('"' + $Model + '"'), '-r', '1', '-t', "$Threads",
        '-ngl', '0', '-b', '128', '-ub', '128', '-lm', 'mmap', '--no-warmup', '-o', 'json') + $Workload
    $stopwatch = [Diagnostics.Stopwatch]::StartNew()
    $process = Start-Process -FilePath $BenchmarkExe -ArgumentList $arguments -WindowStyle Hidden `
        -RedirectStandardOutput $stdout -RedirectStandardError $stderr -PassThru
    $peakWorking = 0L
    $peakPrivate = 0L
    $samples = 0
    try {
        $null = $process.Handle
        while (!$process.HasExited) {
            if ($stopwatch.Elapsed.TotalSeconds -gt 90) { throw "Run $Name exceeded 90 seconds" }
            $process.Refresh()
            try {
                $peakWorking = [Math]::Max($peakWorking, $process.PeakWorkingSet64)
                $peakPrivate = [Math]::Max($peakPrivate, $process.PrivateMemorySize64)
                $samples++
            } catch [InvalidOperationException] {
                if (!$process.HasExited) { throw }
            }
            Start-Sleep -Milliseconds 25
        }
        $process.WaitForExit()
        if ($process.ExitCode -ne 0) { throw "Run $Name failed with exit code $($process.ExitCode). See $stderr" }
        $test = @(Get-Content -Raw -LiteralPath $stdout | ConvertFrom-Json)
        if ($test.Count -ne 1 -or $test[0].avg_ts -le 0 -or $samples -eq 0) { throw "Run $Name produced incomplete measurements" }
        [pscustomobject]@{
            Workload = $Name
            PromptTokens = $test[0].n_prompt
            GeneratedTokens = $test[0].n_gen
            PeakWorkingSetBytes = $peakWorking
            LargestSampledPrivateBytes = $peakPrivate
            Samples = $samples
            ElapsedMilliseconds = $stopwatch.ElapsedMilliseconds
        }
    } finally {
        if (!$process.HasExited) { $process.Kill(); $process.WaitForExit() }
        $process.Dispose()
    }
}

$results = @(
    Measure-ModelRun -Name 'startup-and-one-token' -Workload @('-p', '0', '-n', '1')
    foreach ($context in 512, 1024, 2048) {
        Measure-ModelRun -Name "context-$context" -Workload @('-p', '0', '-n', '0', '-pg', "$($context - 32),32")
    }
)
$results | ConvertTo-Json | Set-Content -Encoding UTF8 -LiteralPath (Join-Path $evidence 'summary.json')
$results | Format-Table -AutoSize
