# Reconcile the executable subset. Full requirements remain in requirements.json.
param([switch]$Release,
      [ValidateSet('cpu','hardware','all')][string]$Device='all',
      [switch]$IncludeIntegration)
$ErrorActionPreference='Stop'
$manifest=Get-Content "$PSScriptRoot/tests.json" -Raw | ConvertFrom-Json -AsHashtable
$hardware=Get-Content "$PSScriptRoot/hardware.json" -Raw | ConvertFrom-Json -AsHashtable
$suites=@($manifest.Keys)
if ($IncludeIntegration) {
    $suites+=@($hardware.Keys | Where-Object { !$manifest.Contains($_) })
}
# Historical local assets are not present in a public checkout. These are
# exact exclusions, not substring filters applied to unrelated new tests.
$localCli=@(
    'warp_all_passes_have_real_foreground_in_each_view_and_exact_id_coverage',
    'auto_selects_hardware_when_present_and_explicit_hardware_never_falls_back',
    'inspect_export_and_machine_readable_failures',
    'cine_lens_on_real_adapters_and_nine_visible_iris_leaves',
    'cine_lens_export_matches_closed_assembly_and_4k_atlas',
    'sliding_pad_ao_keeps_the_milled_slot_but_ignores_the_mating_surface',
    'caliper_reports_closed_galleries_seats_and_clearances_and_embeds_each_set',
    'caliper_window_reveals_four_pistons_on_physical_device_and_warp',
    'cloth::sewn_cotton_on_d3d11_and_warp',
    'motion::gripper_parallelism_and_shared_geometry',
    'rebuild::coilover_stroke_keeps_one_connected_assembly_and_rebuilds_the_export',
    'rebuild::coilover_hydraulic_sections_show_the_working_parts_on_hardware'
)
$records=@()
$resultPath="target/acceptance-$([guid]::NewGuid().ToString('N')).json"
Write-Host $resultPath
foreach ($name in $suites) {
    $opts=@('test','--locked','-p','mandrel')
    if ($Release) {$opts+='--release'}
    if ($name -eq 'unit') {$opts+=@('--bin','mandrel','studio::subpixel::alignment')}
    else {$opts+=@('--test',$name)}
    $discovered=@(& cargo @opts -- --list)
    if ($LASTEXITCODE) {throw "Test discovery failed in $name"}
    $found=@($discovered | Where-Object {$_ -match ': test$'} | ForEach-Object {$_ -replace ': test$',''})
    if (!$found.Count -or ($manifest.Contains($name) -and (Compare-Object $manifest[$name] $found))) {
        throw "Discovery mismatch in $name"
    }
    if ($name -eq 'cli') {
        $found=@($found | Where-Object { $_ -notin $localCli })
    }
    $gpu=$hardware[$name]
    foreach ($test in $gpu) {
        if ($test -cnotin $found) {throw "Missing physical GPU test ${name}::$test"}
    }
    $required=@($found | Where-Object {
        $Device -eq 'all' -or (($_ -cin $gpu) -eq ($Device -eq 'hardware'))
    })
    if (!$required.Count) {continue}
    Write-Host "${name}: $($required.Count) required ($Device)"
    $log=@(& cargo @opts -- --test-threads=1 --exact @required)
    $exitCode=$LASTEXITCODE
    $log | Write-Host
    $passed=@($log | Where-Object {$_ -match '^test .* \.\.\. ok$'} | ForEach-Object {$_ -replace '^test (.+) \.\.\. ok$','$1'})
    $failed=@($log | Where-Object {$_ -match '^test .* \.\.\. FAILED$'})
    $skipped=@($log | Where-Object {$_ -match '^test .* \.\.\. ignored'})
    $filtered=$null
    if(($log -join " ") -match '(\d+) filtered out'){$filtered=[int]$Matches[1]}
    $missing=@($required | Where-Object {$_ -notin $passed})
    $records+=[ordered]@{
        suite=$name;device=$Device;required=$required.Count;discovered=$found.Count
        ran=$passed.Count+$failed.Count;passed=$passed;failed=$failed;skipped=$skipped
        filtered_outside_manifest=$filtered;unconfirmed=$missing;exit_code=$exitCode
        not_run=$required.Count-$passed.Count-$failed.Count-$skipped.Count
        timeout=if($null -ne $filtered){0}else{$null}
    }
    ConvertTo-Json -InputObject $records -Depth 6 | Set-Content -LiteralPath $resultPath -Encoding utf8NoBOM
    if ($exitCode -or !$passed.Count -or (Compare-Object $required $passed)) {throw "Missing, skipped or failing tests in $name"}
}
if (!$records.Count) {throw "No $Device tests selected"}
$total=($records.ran|Measure-Object -Sum).Sum
Write-Host "Required and passed $total. No failures, skips, required filters, timeouts or missing tests."
