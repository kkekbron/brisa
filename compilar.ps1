# Compila Brisa y deja el programa listo en la carpeta "programa".
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
$cargo = "$env:USERPROFILE\.cargo\bin\cargo.exe"
$salida = 'target\x86_64-pc-windows-gnullvm\release'
# Las rutas de esta carpeta de usuario no quedan escritas en el programa.
$oculta = "target.x86_64-pc-windows-gnullvm.rustflags=['--remap-path-prefix=$env:USERPROFILE=~','--remap-path-prefix=$PSScriptRoot=.']"
& $cargo build --release --config $oculta
if ($LASTEXITCODE) { throw 'No compiló' }
New-Item -ItemType Directory -Force programa | Out-Null
$dll = Get-ChildItem 'target' -Recurse -Filter WebView2Loader.dll | Where-Object { $_.DirectoryName -like '*x64' } | Select-Object -First 1
Copy-Item $dll.FullName programa -Force
Copy-Item "$salida\brisa.exe" programa -Force
Get-ChildItem programa -File | Select-Object Name, Length
