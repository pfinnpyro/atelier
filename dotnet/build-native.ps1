# Builds the explicitly supported Windows x64 native engine and records provenance.
param([switch]$IncludeIntake, [switch]$RequireClean)

$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$manifest = Join-Path $root 'Cargo.toml'
$target = 'x86_64-pc-windows-msvc'
$revision = git -C $root rev-parse HEAD
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$changes = @(git -C $root status --porcelain --untracked-files=normal)
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$dirty = $changes.Count -ne 0
if ($RequireClean -and $dirty) { throw 'A pinned production build requires a clean Atelier checkout.' }

cargo build --locked --release --target $target -p atelier-ffi --manifest-path $manifest
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
if ($IncludeIntake) {
    cargo build --locked --release --target $target -p atelier-cli --manifest-path $manifest
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
}
$metadataJson = cargo metadata --locked --no-deps --format-version 1 --manifest-path $manifest
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$metadata = $metadataJson | ConvertFrom-Json
$release = Join-Path $metadata.target_directory "$target/release"
$dir = Join-Path $PSScriptRoot 'native/win-x64'
New-Item -ItemType Directory -Force $dir | Out-Null
$dll = Join-Path $dir 'atelier.dll'
Copy-Item -LiteralPath (Join-Path $release 'atelier.dll') -Destination $dll -Force
$dependencies = @(cargo tree --locked --target $target --edges normal,build --prefix depth --format '{p}' -p atelier-ffi --manifest-path $manifest)
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
$worker = $null
if ($IncludeIntake) {
    $workerPath = Join-Path $release 'atelier.exe'
    $workerDependencies = @(cargo tree --locked --target $target --edges normal,build --prefix depth --format '{p}' -p atelier-cli --manifest-path $manifest)
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    $worker = @{ sha256 = (Get-FileHash -LiteralPath $workerPath -Algorithm SHA256).Hash; dependencies = $workerDependencies }
}
$provenance = [ordered]@{
    revision = $revision
    dirty = $dirty
    profile = 'release'
    target = $target
    rid = 'win-x64'
    abiMajor = 1
    lockfileSha256 = (Get-FileHash -LiteralPath (Join-Path $root 'Cargo.lock') -Algorithm SHA256).Hash
    nativeSha256 = (Get-FileHash -LiteralPath $dll -Algorithm SHA256).Hash
    toolchain = @(rustc -Vv)
    dependencies = $dependencies
    intakeWorker = $worker
}
$provenance | ConvertTo-Json -Depth 5 | Set-Content -Encoding utf8 (Join-Path $dir 'atelier.provenance.json')
Write-Output $dll
if ($IncludeIntake) { Write-Output $workerPath }
