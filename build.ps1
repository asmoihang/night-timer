[CmdletBinding()]
param([switch]$DesktopTest)

$ErrorActionPreference = 'Stop'
$previous = @{
    Path = $env:PATH
    Flags = $env:CARGO_ENCODED_RUSTFLAGS
    Target = $env:CARGO_TARGET_DIR
}
Push-Location -LiteralPath $PSScriptRoot
try {
    $hostName = ((rustc -vV | Select-String '^host:').Line -replace '^host: ', '').Trim()
    if ($hostName -notin @('x86_64-pc-windows-gnu', 'x86_64-pc-windows-msvc')) {
        throw "Use an x64 Windows toolchain, found $hostName"
    }
    $sysroot = rustc --print sysroot
    $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $HOME '.cargo' }
    $env:CARGO_TARGET_DIR = Join-Path $PSScriptRoot 'target'
    $flags = @(
        "--remap-path-prefix=$HOME=/home/builder"
        "--remap-path-prefix=$sysroot=/rust"
        "--remap-path-prefix=$cargoHome=/cargo"
        "--remap-path-prefix=$PSScriptRoot=/night-timer"
    )
    if ($hostName -eq 'x86_64-pc-windows-gnu') {
        $bin = Join-Path $sysroot "lib\rustlib\$hostName\bin"
        $outDir = (New-Item -ItemType Directory -Force -Path 'target\tools').FullName
        $env:PATH = "$outDir;$bin;$env:PATH"
        if (-not (Get-Command llvm-dlltool.exe -ErrorAction SilentlyContinue)) {
            $ar = Get-Command llvm-ar.exe -ErrorAction SilentlyContinue
            if (-not $ar) { throw 'Install llvm-tools-preview for this Rust toolchain first.' }
            # LLVM chooses the dlltool interface by executable name.
            Copy-Item -LiteralPath $ar.Source -Destination "$outDir\llvm-dlltool.exe"
        }
        $flags += @('-Cdlltool=llvm-dlltool.exe','-Clinker=rust-lld.exe','-Clinker-flavor=ld.lld','-Clink-self-contained=yes')
    }
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
    cargo test --release --locked -- --test-threads=1
    if ($LASTEXITCODE -ne 0) { throw 'Tests failed' }
    if ($DesktopTest) {
        cargo test --release --locked native_window_flow -- --ignored --test-threads=1
        if ($LASTEXITCODE -ne 0) { throw 'Desktop test failed' }
    }
    cargo build --release --locked
    if ($LASTEXITCODE -ne 0) { throw 'Build failed' }
    rustc --edition=2021 package.rs -o 'target\package.exe'
    if ($LASTEXITCODE -ne 0) { throw 'Could not build resource tool' }
    & '.\target\package.exe'
    if ($LASTEXITCODE -ne 0) { throw 'Resource packaging failed' }
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previous.Flags
    $env:CARGO_TARGET_DIR = $previous.Target
    $env:PATH = $previous.Path
    Pop-Location
}
