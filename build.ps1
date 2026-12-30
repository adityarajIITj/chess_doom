param(
    [switch]$Debug,
    [switch]$Test
)

$ErrorActionPreference = "Stop"

# GNU ld cannot open output paths containing non-ASCII characters (e.g. OneDrive\文档).
if (-not $env:CARGO_TARGET_DIR) {
    $env:CARGO_TARGET_DIR = "C:\temp\chessdoom-target"
}

if (Test-Path "C:\msys64\ucrt64\bin") {
    $env:PATH = "C:\msys64\ucrt64\bin;" + $env:PATH
}

if ($Test) {
    cargo test --workspace
    exit $LASTEXITCODE
}

if ($Debug) {
    cargo build --workspace
} else {
    cargo build --release --workspace
}
exit $LASTEXITCODE
