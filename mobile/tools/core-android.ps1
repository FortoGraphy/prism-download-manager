# Builds the Rust core for Android in WSL and gives it to Gradle (task buildCore).
#
#   core-android.ps1 -Libs <folder> -Bindings <folder> [-Abis arm64-v8a,x86_64] [-Mode build|last]
#
# -Mode last copies the last good build instead of building, for work on screens while the core is
# being changed. Every good build is kept for it in PrismBuild\android\core-last.
#
# Nothing is deleted: what was in a folder before goes into `stare\<time>` beside it, and so does
# what a failed build left.
param(
    [Parameter(Mandatory)][string]$Libs,
    [Parameter(Mandatory)][string]$Bindings,
    [string]$Abis = 'arm64-v8a,x86_64',
    [ValidateSet('build', 'last')][string]$Mode = 'build',
    [string]$Distro = $(if ($env:PRISM_WSL) { $env:PRISM_WSL } else { 'PrismBuild' })
)
$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path "$PSScriptRoot\..\..").Path
$last = Join-Path (Split-Path $repo) 'PrismBuild\android\core-last'

# Moves a folder into `stare\<time>` beside `$beside`.
function Move-Aside([string]$folder, [string]$beside) {
    if (-not (Test-Path $folder)) { return }
    $aside = Join-Path (Split-Path ([IO.Path]::GetFullPath($beside))) "stare\$(Get-Date -Format 'yyyyMMdd-HHmmss-fff')-$PID"
    New-Item -ItemType Directory -Force $aside | Out-Null
    Move-Item $folder $aside
}

function Copy-Core([string]$from, [string]$libsTo, [string]$bindingsTo) {
    foreach ($abi in $Abis.Split(',')) {
        $so = Join-Path $from "libs\$abi\libprism_mobile.so"
        if (-not (Test-Path $so)) { throw "There is no finished core for $abi in $from." }
        New-Item -ItemType Directory -Force (Join-Path $libsTo $abi) | Out-Null
        Copy-Item $so (Join-Path $libsTo $abi) -Force
    }
    # Beside the folder, not in it: Gradle compiles everything it finds there.
    Move-Aside "$bindingsTo\app" $bindingsTo
    New-Item -ItemType Directory -Force $bindingsTo | Out-Null
    Copy-Item "$from\bindings\app" $bindingsTo -Recurse -Force
}

if ($Mode -eq 'last') {
    Copy-Core $last $Libs $Bindings
    return
}

function Get-LinuxPath([string]$path) {
    $full = [IO.Path]::GetFullPath($path)
    '/mnt/' + $full.Substring(0, 1).ToLower() + $full.Substring(2).Replace('\', '/')
}

# Built to a folder of its own first: a failed build leaves the last good one as it was.
$fresh = "$last-$PID"
New-Item -ItemType Directory -Force "$fresh\libs", "$fresh\bindings" | Out-Null
try {
    & wsl.exe -d $Distro --exec bash (Get-LinuxPath "$PSScriptRoot\core-android.sh") $Abis (Get-LinuxPath "$fresh\libs") (Get-LinuxPath "$fresh\bindings")
    if ($LASTEXITCODE -ne 0) { throw "The core didn't build (exit code $LASTEXITCODE)." }
    Copy-Core $fresh $Libs $Bindings
    # Kept together with ABIs this build didn't make only when nothing changed; so: all or nothing.
    Move-Aside $last $last
    Rename-Item $fresh (Split-Path $last -Leaf)
} finally {
    Move-Aside $fresh $last
}
