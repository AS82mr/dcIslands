param(
  [ValidateSet("check", "build", "test", "release")]
  [string]$Mode = "build"
)

$ErrorActionPreference = 'Continue'
$tc = "$env:LOCALAPPDATA\hypergit-toolchain"
$sdk = "$tc\msvc-sdk"
$llvm = "$tc\llvm\bin"
$cargoBin = "$env:USERPROFILE\.cargo\bin"

$vcVer = (Get-ChildItem "$sdk\VC\Tools\MSVC" -Directory | Select-Object -First 1).Name
$wkVer = (Get-ChildItem "$sdk\Windows Kits\10\Lib" -Directory | Select-Object -First 1).Name

if (-not $vcVer -or -not $wkVer) {
  Write-Error "SDK not populated yet (vcVer=$vcVer wkVer=$wkVer)"
  exit 1
}

$env:PATH = "$cargoBin;$llvm;$env:PATH"
$env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER = "$llvm\lld-link.exe"
$env:CC_x86_64_pc_windows_msvc = "$llvm\clang-cl.exe"
$env:CXX_x86_64_pc_windows_msvc = "$llvm\clang-cl.exe"
$env:AR_x86_64_pc_windows_msvc = "$llvm\llvm-lib.exe"
$env:RC = "$llvm\llvm-rc.exe"

$inc = @(
  "$sdk\VC\Tools\MSVC\$vcVer\include",
  "$sdk\Windows Kits\10\Include\$wkVer\ucrt",
  "$sdk\Windows Kits\10\Include\$wkVer\shared",
  "$sdk\Windows Kits\10\Include\$wkVer\um",
  "$sdk\Windows Kits\10\Include\$wkVer\winrt"
) -join ";"

$lib = @(
  "$sdk\VC\Tools\MSVC\$vcVer\lib\x86_64",
  "$sdk\Windows Kits\10\Lib\$wkVer\ucrt\x86_64",
  "$sdk\Windows Kits\10\Lib\$wkVer\um\x86_64"
) -join ";"

$env:INCLUDE = $inc
$env:LIB = $lib
$env:GPUI_SHADERS_DIR = "$tc\gpui-shaders"
$env:CFLAGS_x86_64_pc_windows_msvc = "-Wno-unused-command-line-argument"

Write-Output "Building dcIsland (rf-gpui DX11) using MSVC=$vcVer WinSDK=$wkVer..."
Set-Location $PSScriptRoot

Remove-Item Env:\RUSTFLAGS -ErrorAction SilentlyContinue
$sep = [char]0x1f
$env:CARGO_ENCODED_RUSTFLAGS = @(
  "-C", "link-arg=/LIBPATH:$sdk\VC\Tools\MSVC\$vcVer\lib\x86_64",
  "-C", "link-arg=/LIBPATH:$sdk\Windows Kits\10\Lib\$wkVer\ucrt\x86_64",
  "-C", "link-arg=/LIBPATH:$sdk\Windows Kits\10\Lib\$wkVer\um\x86_64"
) -join $sep

switch ($Mode) {
  "check"   { & "$cargoBin\cargo.exe" check }
  "build"   { & "$cargoBin\cargo.exe" build }
  "test"    { & "$cargoBin\cargo.exe" test }
  "release" { & "$cargoBin\cargo.exe" build --release }
}
exit $LASTEXITCODE
