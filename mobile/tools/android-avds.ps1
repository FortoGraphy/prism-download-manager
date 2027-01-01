# Makes the four emulators of the project (needs the system images 36 and 29, google_apis x86_64):
#   phone36  a phone, 1080x2424 (Pixel 9), Android 16
#   tablet36 a tablet on its side, 2560x1600 at 320 dpi, Android 16
#   fold36   a foldable with a hinge, 2208x1840 open and 1080x2092 closed, Android 16
#   phone29  a small older phone, 1080x2160, Android 10
# An existing one is left as it is; -Force makes it again.
param([switch]$Force)
$ErrorActionPreference = 'Stop'
# The SDK: ANDROID_HOME, else what mobile/android/local.properties says.
function Get-Sdk {
    if ($env:ANDROID_HOME) { return $env:ANDROID_HOME }
    $line = Get-Content "$PSScriptRoot\..\android\local.properties" -ErrorAction SilentlyContinue | Where-Object { $_ -like 'sdk.dir=*' } | Select-Object -First 1
    if ($line) { return ($line.Substring(8) -replace '\\(.)', '$1') }
    "$env:LOCALAPPDATA\Android\Sdk"
}
$sdk = Get-Sdk
$home2 = if ($env:ANDROID_AVD_HOME) { $env:ANDROID_AVD_HOME } else { "$env:USERPROFILE\.android\avd" }
New-Item -ItemType Directory -Force $home2 | Out-Null

function New-Avd([string]$name, [int]$api, [hashtable]$more) {
    $image = "system-images\android-$api\google_apis\x86_64"
    if (-not (Test-Path "$sdk\$image\system.img")) { Write-Warning "$name skipped: $image isn't installed."; return }
    $dir = "$home2\$name.avd"
    if (Test-Path $dir) {
        if (-not $Force) { return }
        Remove-Item $dir -Recurse -Force
    }
    New-Item -ItemType Directory $dir | Out-Null
    $config = [ordered]@{
        'AvdId' = $name; 'avd.ini.displayname' = $name; 'avd.ini.encoding' = 'UTF-8'; 'abi.type' = 'x86_64'; 'hw.cpu.arch' = 'x86_64'
        'image.sysdir.1' = "$image\"; 'tag.id' = 'google_apis'; 'tag.display' = 'Google APIs'; 'target' = "android-$api"
        'hw.cpu.ncore' = '4'; 'hw.ramSize' = '3072'; 'vm.heapSize' = '256'; 'disk.dataPartition.size' = '8G'
        'hw.gpu.enabled' = 'yes'; 'hw.gpu.mode' = 'auto'; 'hw.keyboard' = 'yes'; 'hw.mainKeys' = 'no'; 'hw.camera.back' = 'none'; 'hw.camera.front' = 'none'
        'hw.sensors.orientation' = 'yes'; 'hw.accelerometer' = 'yes'; 'hw.battery' = 'yes'; 'hw.audioInput' = 'no'; 'hw.gps' = 'no'
        'fastboot.forceColdBoot' = 'no'; 'PlayStore.enabled' = 'false'; 'showDeviceFrame' = 'no'; 'skin.dynamic' = 'yes'
    }
    foreach ($k in $more.Keys) { $config[$k] = $more[$k] }
    $config['skin.name'] = "$($config['hw.lcd.width'])x$($config['hw.lcd.height'])"
    $config['skin.path'] = '_no_skin'
    $utf8 = New-Object Text.UTF8Encoding $false
    [IO.File]::WriteAllLines("$dir\config.ini", ($config.Keys | ForEach-Object { "$_=$($config[$_])" }), $utf8)
    [IO.File]::WriteAllLines("$home2\$name.ini", @('avd.ini.encoding=UTF-8', "path=$dir", "path.rel=avd\$name.avd", "target=android-$api"), $utf8)
    "$name made"
}

New-Avd phone36 36 @{ 'hw.lcd.width' = 1080; 'hw.lcd.height' = 2424; 'hw.lcd.density' = 420; 'hw.initialOrientation' = 'portrait' }
New-Avd tablet36 36 @{ 'hw.lcd.width' = 2560; 'hw.lcd.height' = 1600; 'hw.lcd.density' = 320; 'hw.initialOrientation' = 'landscape' }
New-Avd fold36 36 @{
    'hw.lcd.width' = 2208; 'hw.lcd.height' = 1840; 'hw.lcd.density' = 420; 'hw.initialOrientation' = 'portrait'
    'hw.sensor.hinge' = 'yes'; 'hw.sensor.hinge.count' = 1; 'hw.sensor.hinge.type' = 1; 'hw.sensor.hinge.sub_type' = 1
    'hw.sensor.hinge.ranges' = '0-180'; 'hw.sensor.hinge.defaults' = 180; 'hw.sensor.hinge.areas' = '1080-0-0-1840'
    'hw.sensor.posture_list' = '1,2,3'; 'hw.sensor.hinge_angles_posture_definitions' = '0-30, 30-150, 150-180'
    'hw.displayRegion.0.1.width' = 1080; 'hw.displayRegion.0.1.height' = 1840; 'hw.displayRegion.0.1.xOffset' = 0; 'hw.displayRegion.0.1.yOffset' = 0
}
New-Avd phone29 29 @{ 'hw.lcd.width' = 1080; 'hw.lcd.height' = 2160; 'hw.lcd.density' = 440; 'hw.initialOrientation' = 'portrait'; 'hw.ramSize' = '2048' }
