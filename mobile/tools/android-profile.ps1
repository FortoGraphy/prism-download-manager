# Makes app/src/main/baseline-prof.txt: the methods the start and the first screens need, which
# the phone compiles when the app is installed. Run it after bigger changes of the shell or Home.
#
#   mobile\tools\android-profile.ps1 -Serial emulator-5554 [-Core last]
#
# Needs an emulator with root (google_apis). The APK is a release without R8, so names are real.
param([Parameter(Mandatory)][string]$Serial, [ValidateSet('build', 'last')][string]$Core = 'build', [string]$Abis = 'x86_64')
$ErrorActionPreference = 'Stop'
$android = (Resolve-Path "$PSScriptRoot\..\android").Path
$line = Get-Content "$android\local.properties" | Where-Object { $_ -like 'sdk.dir=*' } | Select-Object -First 1
$adb = "$($line.Substring(8) -replace '\\(.)', '$1')\platform-tools\adb.exe"
$package = 'app.prism.mobile'
function Adb { & $adb -s $Serial @args }

& "$android\gradlew.bat" -p $android :app:assembleRelease "-Pprism.abis=$Abis" "-Pprism.core=$Core" '-Pprism.minify=false' --console=plain -q
if ($LASTEXITCODE -ne 0) { throw 'The build failed.' }
Adb install -r "$android\app\build\outputs\apk\release\app-release.apk" | Out-Null
Adb root | Out-Null
Start-Sleep 3
Adb shell cmd package compile --reset $package | Out-Null
Adb shell pm clear --cache-only $package | Out-Null
for ($run = 0; $run -lt 3; $run++) {
    Adb shell am force-stop $package
    Adb shell "am start -W -n $package/.MainActivity >/dev/null 2>&1"
    Start-Sleep 4
    foreach ($screen in 'files', 'send', 'add', 'downloads') {
        # Its warnings are thrown away on the phone: PowerShell would take one for an error and stop.
        Adb shell "am start -n $package/.MainActivity -a $package.SCREEN --es $package.SCREEN $screen >/dev/null 2>&1"
        Start-Sleep 1
        Adb shell input swipe 500 1500 500 700 200
        Start-Sleep 1
    }
}
# SIGUSR1 makes the runtime write its profile now.
Adb shell "kill -10 `$(pidof $package)"
Start-Sleep 2
Adb shell pm dump-profiles --dump-classes-and-methods $package | Out-Null
$raw = Adb shell cat "/data/misc/profman/$package-primary.prof.txt"
# Compose, AndroidX and Coil bring their own profiles; with them this file would be ten times
# as large and the start no faster (measured).
$rules = $raw | Where-Object { $_ -match '^[HSP]*L(app/prism|kotlin/|kotlinx/|okio|com/sun/jna|org/rustls)' } | Sort-Object -Unique
if ($rules.Count -lt 1000) { throw "Only $($rules.Count) rules: the profile wasn't written." }
[IO.File]::WriteAllLines("$android\app\src\main\baseline-prof.txt", $rules, (New-Object Text.UTF8Encoding $false))
"$($rules.Count) rules"
