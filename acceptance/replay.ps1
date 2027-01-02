# Run from the repository root after the alignment integration tests.
param([ValidateSet('hardware')][string]$Adapter='hardware',
      [string]$Binary='target/release/mandrel.exe',
      [string]$Fixture)
$ErrorActionPreference='Stop'
$arguments=@($Binary,$Adapter)
if ($Fixture) { $arguments+=$Fixture }
& python -B "$PSScriptRoot/replay.py" @arguments
if ($LASTEXITCODE -ne 0) { throw "Replay failed ($LASTEXITCODE)" }
