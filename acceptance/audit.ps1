param([Parameter(Mandatory)][string]$Directory,[string]$CompareDirectory)
$ErrorActionPreference='Stop'
$folders=@($Directory)
if ($CompareDirectory) { $folders+=$CompareDirectory }
$result = & python -B "$PSScriptRoot/replay_audit.py" @folders
if ($LASTEXITCODE -ne 0) { throw "Replay audit failed ($LASTEXITCODE)" }
$result | ConvertFrom-Json -Depth 100
