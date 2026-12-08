$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$manifest = Join-Path $PSScriptRoot '../Cargo.toml'
$cargoArgs = @(
    '+stable-x86_64-pc-windows-msvc', 'test', '--manifest-path', $manifest,
    '--locked', '-p', 'irui-backend-gpu', '--all-features', '--lib'
)

$listing = cargo @cargoArgs -- --list
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$tests = @($listing | ForEach-Object {
    if ($_ -match '^(vello_gpu_backend::tests::\w+): test$') { $Matches[1] }
})
if ($tests.Count -eq 0) { throw 'No Vello GPU tests were discovered.' }

$previousProbe = $env:IRUI_VELLO_PROBE
$failed = $false
try {
    $env:IRUI_VELLO_PROBE = '1'
    foreach ($test in $tests) {
        cargo @cargoArgs $test -- --exact --nocapture --test-threads=1
        if ($LASTEXITCODE -ne 0) { $failed = $true }
    }
} finally {
    $env:IRUI_VELLO_PROBE = $previousProbe
}
if ($failed) { exit 1 }
