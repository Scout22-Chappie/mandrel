# Preserve the replay entry point. Parse all numbers in the integer verifier.
param([Parameter(Mandatory)][string]$Directory)
$ErrorActionPreference='Stop'
& python -B "$PSScriptRoot/ordered_prism.py" $Directory
if ($LASTEXITCODE -ne 0) { throw "Independent ordered prism check failed ($LASTEXITCODE)" }
