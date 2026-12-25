# Runs once at the first sign-in of the Windows test VM: copies the photos, installs Still, adds
# UTM's guest tools (network and display drivers) and ffmpeg for videos, then opens Still.
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$log = Join-Path $env:PUBLIC 'still-setup.log'
Start-Transcript -Path $log -Append | Out-Null

$photos = Join-Path ([Environment]::GetFolderPath('MyPictures')) 'Camera'
New-Item -ItemType Directory -Force $photos | Out-Null
if (Test-Path "$here\photos.tar") {
    # Extract as a copy on the VM's own disk; the CD stays read-only.
    & "$env:SystemRoot\System32\tar.exe" -xf "$here\photos.tar" -C $photos
}
"Photos: $((Get-ChildItem $photos -File).Count)"

Start-Process "$here\still-setup.exe" -ArgumentList '/S' -Wait
$exe = Join-Path $env:LOCALAPPDATA 'Still\Still.exe'
if (Test-Path $exe) {
    $startup = [Environment]::GetFolderPath('Startup')
    $shell = New-Object -ComObject WScript.Shell
    foreach ($folder in $startup, [Environment]::GetFolderPath('Desktop')) {
        $link = $shell.CreateShortcut("$folder\Still.lnk")
        $link.TargetPath = $exe
        $link.Save()
    }
    "Still installed: $exe"
} else { "Still did not install" }

"Photo codecs:"
Get-AppxPackage | Where-Object Name -match 'HEIF|HEVC|AV1|RawImage' | Format-Table Name, Version -AutoSize | Out-String

$tools = Get-PSDrive -PSProvider FileSystem | ForEach-Object { Get-ChildItem $_.Root -Filter 'utm-guest-tools*.exe' -ErrorAction SilentlyContinue } | Select-Object -First 1
if ($tools) {
    "Guest tools: $($tools.FullName)"
    Start-Process $tools.FullName -ArgumentList '/S' -Wait
}

# Videos need ffmpeg on PATH. No agreement is accepted here; if winget asks for one this step is skipped.
foreach ($try in 1..12) {
    try { $tcp = New-Object Net.Sockets.TcpClient('github.com', 443); $tcp.Close(); break } catch { Start-Sleep 5 }
}
# On a new Windows, winget appears a few minutes after the first sign-in.
foreach ($try in 1..18) { if (Get-Command winget -ErrorAction SilentlyContinue) { break }; if ($env:CI) { break }; Start-Sleep 10 }
if (Get-Command winget -ErrorAction SilentlyContinue) {
    winget install --id Gyan.FFmpeg --exact --source winget --silent --disable-interactivity
    "ffmpeg: winget finished with $LASTEXITCODE"
} else { "ffmpeg: winget is not ready yet; run 'winget install Gyan.FFmpeg' later" }

# Opened last, with the PATH as it is now, so that it finds ffmpeg.
$env:Path = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('Path', 'User')
if (Test-Path $exe) { Start-Process $exe; "Still opened" }

New-Item -ItemType File -Force (Join-Path $env:PUBLIC 'still-ready') | Out-Null
Stop-Transcript | Out-Null
