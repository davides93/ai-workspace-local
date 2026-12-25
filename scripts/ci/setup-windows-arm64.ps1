# Prepares a windows-11-arm runner to build the Rust workspace with the embedded llama.cpp
# (CMake + bindgen). Used by .github/workflows/release.yml and release-check.yml.
#
#   setup-windows-arm64.ps1 -Step rust    before dtolnay/rust-toolchain: rustup and a native libclang
#   setup-windows-arm64.ps1 -Step tools   after ilammy/msvc-dev-cmd (arch: arm64): CMake, Ninja and clang-cl as C/C++ compiler
#
# Nothing here has been run on a real windows-11-arm runner yet: every step checks first what the
# image already has and only installs what is missing, so it is a no-op where the image is complete.
param([Parameter(Mandatory = $true)][ValidateSet('rust', 'tools')][string]$Step)
$ErrorActionPreference = 'Stop'

function Add-ToPath([string]$dir) {
  if ($env:GITHUB_PATH) { Add-Content -Path $env:GITHUB_PATH -Value $dir }
  $env:PATH = "$dir;$env:PATH"
}

# The PE machine type of a DLL: 0xAA64 is ARM64. bindgen loads libclang.dll into the arm64 build
# script process, so an x64 libclang.dll (the default of most LLVM installers) cannot be used.
function Get-PEMachine([string]$path) {
  $fs = [IO.File]::OpenRead($path)
  try {
    $br = New-Object IO.BinaryReader($fs)
    $fs.Position = 0x3C
    $pe = $br.ReadInt32()
    $fs.Position = $pe + 4
    return $br.ReadUInt16()
  } finally { $fs.Dispose() }
}

$fetchScript = Join-Path $PSScriptRoot 'fetch-verified-binary.ps1'

if ($Step -eq 'rust') {
  if (-not (Get-Command rustup -ErrorAction SilentlyContinue)) {
    Write-Host 'rustup not found: installing pinned arm64 rustup-init'
    $exe = Join-Path $env:RUNNER_TEMP 'rustup-init.exe'
    & $fetchScript -Tool 'rustup-init-windows-arm64' -Destination $exe
    & $exe -y --default-toolchain none --profile minimal
    if ($LASTEXITCODE -ne 0) { throw "rustup-init exited with $LASTEXITCODE" }
    Add-ToPath (Join-Path $env:USERPROFILE '.cargo\bin')
  }

  $candidates = @()
  if ($env:LIBCLANG_PATH) { $candidates += (Join-Path $env:LIBCLANG_PATH 'libclang.dll') }
  $candidates += 'C:\Program Files\LLVM\bin\libclang.dll', 'C:\LLVM-woa64\bin\libclang.dll'
  $native = $candidates | Where-Object { (Test-Path $_) -and ((Get-PEMachine $_) -eq 0xAA64) } | Select-Object -First 1
  if (-not $native) {
    # Official arm64-native LLVM installer (the "woa64" build), pinned and SHA-256 verified via scripts/ci/release-tools.json.
    $installer = Join-Path $env:RUNNER_TEMP 'LLVM-woa64.exe'
    Write-Host 'No arm64 libclang.dll found: installing pinned LLVM (woa64)'
    & $fetchScript -Tool 'llvm-windows-arm64' -Destination $installer
    # NSIS installer: /D must be the last argument and unquoted.
    $p = Start-Process -FilePath $installer -ArgumentList @('/S', '/D=C:\LLVM-woa64') -Wait -PassThru
    if ($p.ExitCode -ne 0) { throw "the LLVM installer exited with $($p.ExitCode)" }
    $native = 'C:\LLVM-woa64\bin\libclang.dll'
    if (-not (Test-Path $native)) { throw "libclang.dll not found at $native after the install" }
    if ((Get-PEMachine $native) -ne 0xAA64) { throw 'the installed libclang.dll is not arm64' }
  }
  $dir = Split-Path $native -Parent
  Write-Host "libclang (arm64): $dir"
  if ($env:GITHUB_ENV) { Add-Content -Path $env:GITHUB_ENV -Value "LIBCLANG_PATH=$dir" }
}

if ($Step -eq 'tools') {
  $missing = @('cmake', 'ninja') | Where-Object { -not (Get-Command $_ -ErrorAction SilentlyContinue) }
  if ($missing) {
    $requirements = Join-Path $PSScriptRoot 'requirements-windows-arm64.txt'
    Write-Host "Missing from the image: $($missing -join ', '): installing hash-pinned pip wheels from $requirements"
    & python -m pip install --user --disable-pip-version-check --require-hashes -r $requirements
    if ($LASTEXITCODE -ne 0) { throw "pip could not install pinned tools from $requirements" }
    $scripts = (& python -c "import sysconfig; print(sysconfig.get_path('scripts', 'nt_user'))").Trim()
    Add-ToPath $scripts
  }
  & cmake --version
  & ninja --version
  # llama.cpp's nested CMake projects want Ninja (see the Vulkan notes in docs/release/RELEASE.md).
  if ($env:GITHUB_ENV) { Add-Content -Path $env:GITHUB_ENV -Value 'CMAKE_GENERATOR=Ninja' }

  # ggml refuses MSVC's cl.exe on ARM ("MSVC on ARM requires GGML_NATIVE=ON, use clang"): compile the
  # C/C++ of the build scripts with the arm64 clang-cl that ships next to libclang. The linker and
  # the Windows SDK stay the MSVC ones set up by msvc-dev-cmd.
  $clangCl = $null
  if ($env:LIBCLANG_PATH) { $clangCl = Join-Path $env:LIBCLANG_PATH 'clang-cl.exe' }
  if (-not ($clangCl -and (Test-Path $clangCl))) {
    $found = Get-Command clang-cl -ErrorAction SilentlyContinue
    if (-not $found) { throw 'clang-cl.exe not found: llama.cpp cannot be built for Windows arm64 without it' }
    $clangCl = $found.Source
  }
  if ((Get-PEMachine $clangCl) -ne 0xAA64) { Write-Host "warning: $clangCl is not an arm64 binary (it will run emulated)" }
  $clangCl = $clangCl -replace '\\', '/'
  Write-Host "C/C++ compiler: $clangCl"
  if ($env:GITHUB_ENV) {
    Add-Content -Path $env:GITHUB_ENV -Value "CC=$clangCl"
    Add-Content -Path $env:GITHUB_ENV -Value "CXX=$clangCl"
    # cc-rs does not pass /EHsc to clang-cl, and clang-cl disables C++
    # exceptions without it: the llama.cpp wrapper uses try/throw.
    Add-Content -Path $env:GITHUB_ENV -Value "CXXFLAGS=/EHsc"
  }
}
