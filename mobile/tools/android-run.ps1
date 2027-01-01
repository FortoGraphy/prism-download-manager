# Builds the Android app, installs it on an emulator or a phone, starts it and takes a picture.
#
#   mobile\tools\android-run.ps1 -Serial emulator-5554 -Shot C:\somewhere\home.png
#   mobile\tools\android-run.ps1 -Avd phone36 -Port 5554           # starts the emulator too
#   mobile\tools\android-run.ps1 -Release -Core last -Build C:\work\me  # own output, last good core
#
# Several people can work at once: give each an own -Build folder and an own emulator.
param(
    [string]$Serial,
    [string]$Avd,
    [int]$Port = 5554,
    [switch]$Release,
    # 'build' compiles the Rust core when it changed, 'last' takes the last good one.
    [ValidateSet('build', 'last')][string]$Core = 'build',
    [string]$Abis = 'x86_64',
    [string]$Build,
    [string]$Shot,
    # Opens a screen by its name: downloads, files, browser, send, settings, add, tube…
    [string]$Screen,
    [int]$Wait = 4,
    [switch]$NoBuild,
    [switch]$Window
)
$ErrorActionPreference = 'Stop'
$android = (Resolve-Path "$PSScriptRoot\..\android").Path
# The SDK: ANDROID_HOME, else what mobile/android/local.properties says.
function Get-Sdk {
    if ($env:ANDROID_HOME) { return $env:ANDROID_HOME }
    $line = Get-Content "$PSScriptRoot\..\android\local.properties" -ErrorAction SilentlyContinue | Where-Object { $_ -like 'sdk.dir=*' } | Select-Object -First 1
    if ($line) { return ($line.Substring(8) -replace '\\(.)', '$1') }
    "$env:LOCALAPPDATA\Android\Sdk"
}
$sdk = Get-Sdk
$adb = "$sdk\platform-tools\adb.exe"
$package = 'app.prism.mobile'

if ($Avd) {
    $Serial = "emulator-$Port"
    $there = (& $adb devices) -match "^$Serial\s"
    if (-not $there) {
        $arguments = @('-avd', $Avd, '-port', $Port, '-no-boot-anim', '-no-audio', '-no-snapshot-save', '-gpu', 'auto')
        if (-not $Window) { $arguments += '-no-window' }
        Start-Process "$sdk\emulator\emulator.exe" $arguments -WindowStyle Hidden | Out-Null
    }
    & $adb -s $Serial wait-for-device
    for ($i = 0; $i -lt 180 -and "$(& $adb -s $Serial shell getprop sys.boot_completed)".Trim() -ne '1'; $i++) { Start-Sleep 1 }
}
if (-not $Serial) { throw 'Give -Serial of a running device, or -Avd of an emulator to start.' }

$kind = if ($Release) { 'release' } else { 'debug' }
$out = if ($Build) { "$Build\app" } else { "$android\app\build" }
if (-not $NoBuild) {
    $task = if ($Release) { ':app:assembleRelease' } else { ':app:assembleDebug' }
    $arguments = @('-p', $android, $task, "-Pprism.abis=$Abis", "-Pprism.core=$Core", '--console=plain', '-q')
    if ($Build) { $arguments += "-Pprism.build=$($Build.Replace('\', '/'))/app", '--project-cache-dir', "$Build\cache" }
    & "$android\gradlew.bat" @arguments
    if ($LASTEXITCODE -ne 0) { throw 'The build failed.' }
}
$apk = "$out\outputs\apk\$kind\app-$kind.apk"
& $adb -s $Serial install -r -t $apk
if ($LASTEXITCODE -ne 0) { throw 'The APK could not be installed.' }

$start = @('shell', 'am', 'start', '-W', '-n', "$package/.MainActivity")
if ($Screen) { $start += '-a', "$package.SCREEN", '--es', "$package.SCREEN", $Screen }
& $adb -s $Serial @start

if ($Shot) {
    Start-Sleep $Wait
    # Through a file on the device: PowerShell would damage a picture in a pipe.
    & $adb -s $Serial shell screencap -p /data/local/tmp/prism.png
    & $adb -s $Serial pull /data/local/tmp/prism.png $Shot
    & $adb -s $Serial shell rm /data/local/tmp/prism.png
}
