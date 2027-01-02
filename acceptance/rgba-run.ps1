param([string]$Root = "tmp/rgba-$([guid]::NewGuid().ToString('N'))")
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
New-Item -ItemType Directory -Path $Root | Out-Null
Write-Output $Root
$inputs = @('Cargo.toml','Cargo.lock','AGENTS.md','acceptance/rgba-contract.md','acceptance/rgba.py','acceptance/rgba-run.ps1','tests/materials.rs')
$inputs += (Get-ChildItem src,vendor -Recurse -File).FullName
$hashes = (Get-FileHash -Algorithm SHA256 -LiteralPath $inputs | Select-Object Path,Hash | ConvertTo-Json)
$hashes | Set-Content -Encoding utf8 "$Root/source.json"
git rev-parse HEAD | Set-Content "$Root/head.txt"
git status --short | Set-Content "$Root/status.txt"
Get-CimInstance Win32_VideoController | Select-Object Name,DriverVersion | ConvertTo-Json | Set-Content "$Root/devices.json"
python -B acceptance/number_sources.py --output "$Root/tokens.json" *> "$Root/tokens.log"
$tokens=$LASTEXITCODE
python -B acceptance/integer_audit.py --output "$Root/raw.json" *> "$Root/raw.log"
$raw=$LASTEXITCODE
Write-Output "Source audit exits $tokens / $raw"
cargo test --locked --features hardware-tests --bin mandrel --test materials -- precision::tests sampler::tests sampler::mip_quadrants hardware_integer_material_passes_and_reload hardware_paint_alpha_and_cache --test-threads=1 --nocapture *> "$Root/test.log"
$tests=$LASTEXITCODE
Get-Content "$Root/test.log" -Tail 38
if ($tests -ne 0) { exit $tests }
if (!(Select-String -Path "$Root/test.log" -Pattern 'test precision::tests::boundaries .*ok')) {throw 'No precision tests ran'}
if ($hashes -ne (Get-FileHash -Algorithm SHA256 -LiteralPath $inputs | Select-Object Path,Hash | ConvertTo-Json)) { throw 'Source changed' }
python -B acceptance/rgba.py target/debug/mandrel.exe "$Root/cli" *> "$Root/cli.log"
$rc=$LASTEXITCODE
Get-Content "$Root/cli.log" -Tail 22
exit $rc
