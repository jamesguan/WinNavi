# Keep developer paths out of panic strings and other embedded source locations.
$ErrorActionPreference = 'Stop'
$previous = $env:CARGO_ENCODED_RUSTFLAGS
$separator = [char]31
$flags = @()
if ($previous) {
    $flags += $previous.Split($separator)
} elseif ($env:RUSTFLAGS) {
    $flags += $env:RUSTFLAGS -split '\s+' | Where-Object { $_ }
}
foreach ($root in @($env:USERPROFILE, $env:CARGO_HOME, $env:RUSTUP_HOME, $PSScriptRoot) | Where-Object { $_ }) {
    $flags += "--remap-path-prefix=$root=/build"
    $flags += "--remap-path-prefix=$($root.Replace('\','/'))=/build"
}
try {
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join $separator
    cargo build --release --features "cli,gui"
    if ($LASTEXITCODE -ne 0) { throw 'Release compilation failed' }
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previous
}

$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
foreach ($name in 'winnavi-cli.exe','WinNavi.exe') {
    $bytes = [IO.File]::ReadAllBytes((Resolve-Path (Join-Path $target "release\$name")).Path)
    # ASCII also preserves separators in UTF-16 paths after removing nulls.
    $strings = [Text.Encoding]::ASCII.GetString($bytes).Replace([string][char]0,'')
    if ($strings -match '(?i)[a-z]:[\\/]+users[\\/]+[^\\/\s]+[\\/]+(?:\.cargo|\.rustup|projects|desktop|documents|source)[\\/]' -or
        ($env:USERPROFILE -and $strings.Replace('/','\').IndexOf($env:USERPROFILE,[StringComparison]::OrdinalIgnoreCase) -ge 0)) {
        throw "Local profile path in $name. Do not distribute this build."
    }
}
