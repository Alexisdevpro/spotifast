# Install the custom executable separately. Spotify login stays in the Windows credential store.
$ErrorActionPreference = 'Stop'
$exe = Join-Path $PSScriptRoot 'target\release\spotifast.exe'
if (!(Test-Path -LiteralPath $exe)) { throw 'Compilez Spotifast en mode release avant cette étape.' }
$folder = Join-Path $env:LOCALAPPDATA 'Programs\Sonora'
New-Item -ItemType Directory -Force -Path $folder | Out-Null
$target = Join-Path $folder 'Sonora.exe'
Copy-Item -LiteralPath $exe -Destination $target
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'LICENSE') -Destination $folder
if ((Get-FileHash $target).Hash -ne (Get-FileHash $exe).Hash) { throw 'Copie incomplète.' }
$ws = New-Object -ComObject WScript.Shell
foreach ($location in 'Desktop','Programs') {
    $dir = [Environment]::GetFolderPath($location)
    $old = Join-Path $dir 'Spotifast - Titres locaux.lnk'
    $file = Join-Path $dir 'Sonora.lnk'
    if ((Test-Path -LiteralPath $file) -and $ws.CreateShortcut($file).TargetPath -ne $target) {
        throw "Raccourci existant pour une autre application : $file"
    }
    $link = $ws.CreateShortcut($file)
    $link.TargetPath = $target
    $link.Arguments = '--local-music'
    $link.WorkingDirectory = $folder
    $link.IconLocation = "$target,0"
    $link.Description = 'Spotifast avec bibliothèque locale'
    $link.Save()
    if ((Test-Path -LiteralPath $old) -and $ws.CreateShortcut($old).TargetPath -eq "$env:LOCALAPPDATA\Programs\SpotifastLocal\spotifast.exe") {
        Remove-Item -LiteralPath $old
    }
    $file
}
