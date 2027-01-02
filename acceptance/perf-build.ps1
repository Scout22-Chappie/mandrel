# Run from repository root with PowerShell 7.4+. Copy each candidate immediately, then restore the normal release target with cargo build.
param(
  [ValidateSet('release','reference','avx2','bmi2','adx','native','units8','fat','pgo','ifma')]
  [string]$Candidate='release',
  [switch]$IntegerOnly
)
$ErrorActionPreference='Stop'
$PSNativeCommandUseErrorActionPreference=$true
$target='x86_64-pc-windows-msvc'
$native=rustc --print cfg -Ctarget-cpu=native
$features=switch ($Candidate) {
  release { @() }
  reference { @() }
  units8 { @() }
  native { @() }
  bmi2 { 'bmi2' }
  adx { 'bmi2','adx' }
  ifma { 'avx512f','avx512ifma' }
  default { 'avx2' }
}
foreach($f in $features){
  if($native -notcontains ('target_feature="'+$f+'"')){throw "Unsupported $f"}
}
$flags=@()
if($features){$flags+=('-Ctarget-feature=+'+($features -join ',+'))}
if($Candidate -eq 'native'){$flags+='-Ctarget-cpu=native'}
$profile=switch($Candidate){fat {'optimized'} pgo {'perf'} release {'release'} default {'reference'}}
$out=(New-Item -ItemType Directory "tmp/bench-$Candidate-$([guid]::NewGuid().ToString('N'))").FullName
$base=@('rustc','--locked','--profile',$profile)
$build="target/$profile"
if($Candidate -eq 'pgo'){
  $base+=@('--target',$target)
  $build="target/$target/$profile"
}
$integer="$out/mandrel-integer.exe"
$main="$out/mandrel.exe"
$ir="$out/mandrel-integer.ll"
rustc -vV | Set-Content "$out/compiler.txt"
"$base -- $flags" | Add-Content "$out/compiler.txt"
# Keep the original single-unit IR check in addition to the default PE.
if($Candidate -eq 'release'){
  cargo build --release --locked --bin mandrel-integer
  Copy-Item "$build/mandrel-integer.exe" "$out/default-integer.exe"
  python -B acceptance/integer_binary.py "$out/default-integer.exe" "$out/default-binary.json"
  python -B acceptance/fixed_solids.py "$out/default-integer.exe" "$out/default-solids" --seed 478130
}
cargo @base -p mandrel-integer --bin mandrel-integer -- @flags "--emit=llvm-ir=$ir" -Ccodegen-units=1
Copy-Item "$build/mandrel-integer.exe" $integer
# Run the unmodified audit with its fixed relative depfile location.
New-Item -ItemType Directory "$out/target/release" | Out-Null
Copy-Item "$build/mandrel-integer.d" "$out/target/release/mandrel-integer.d"
$audit=(Resolve-Path acceptance/integer_audit.py).Path
Push-Location $out
try {
  $PSNativeCommandUseErrorActionPreference=$false
  python -B $audit --integer-ir $ir --output "$out/ir.json"
  $irExit=$LASTEXITCODE
} finally {
  Pop-Location
  $PSNativeCommandUseErrorActionPreference=$true
}
python -B acceptance/integer_binary.py $integer "$out/binary.json"
if($irExit -ne 0){throw "Integer IR audit failed. See $out/ir.json"}
python -B acceptance/fixed_solids.py $integer "$out/solids" --seed 478130
if($Candidate -eq 'release'){cargo build --release --locked --bin mandrel-integer}
if ($IntegerOnly){return}
if($Candidate -eq 'units8'){$flags+='-Ccodegen-units=8'}
if($Candidate -eq 'pgo'){
  $tool="$(rustc --print sysroot)/lib/rustlib/$target/bin/llvm-profdata.exe"
  $llvm=(rustc -vV | Select-String 'LLVM version: (.*)').Matches[0].Groups[1].Value
  if(!((& $tool --version) -match [regex]::Escape($llvm))){throw "LLVM mismatch $llvm"}
  $raw=(New-Item -ItemType Directory "$out/raw").FullName
  cargo @base -p mandrel --bin mandrel -- @flags "-Cprofile-generate=$raw"
  python -B acceptance/performance.py "$build/mandrel.exe" "$out/train" --train --gpu --geometry --n 3 --frames 3
  & $tool merge -o "$out/train.profdata" $raw
  $flags+="-Cprofile-use=$out/train.profdata"
}
cargo @base -p mandrel --bin mandrel -- @flags
Copy-Item "$build/mandrel.exe" $main
python -B acceptance/performance.py $main "$out/validation" --gpu --geometry
# Keep the main image audit separate, including its nonzero exit status.
python -B acceptance/integer_binary.py $main "$out/main-binary.json"
