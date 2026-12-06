
# Refreshes the README screenshots in docs/screenshots (run from the app folder after a build).
$exe = '.\target\release\open_optimizer.exe'
$env:OO_WIDTH = '1360'; $env:OO_HEIGHT = '860'
foreach ($pg in 'dashboard', 'tweaks', 'inputlag', 'debloat', 'personalize', 'cleanup', 'settings') {
    $env:OO_PAGE = $pg
    & $exe --screenshot "docs/screenshots/$pg.png" | Out-Null
}
# Rede: made-up local addresses and public DNS (OO_DEMO_NET), a speed test run to the end
$env:OO_PAGE = 'network'; $env:OO_DEMO_NET = '1'; $env:OO_NETTEST = '1'; $env:OO_SHOT_SECS = '30'
& $exe --screenshot 'docs/screenshots/network.png' | Out-Null
Remove-Item Env:OO_DEMO_NET, Env:OO_NETTEST, Env:OO_SHOT_SECS
$env:OO_PAGE = 'settings'; $env:OO_TAB = '4'
& $exe --screenshot 'docs/screenshots/licencas.png' | Out-Null
Remove-Item Env:OO_TAB
$env:OO_PAGE = 'tweaks'; $env:OO_SIDEBAR_OPEN = '1'
& $exe --screenshot 'docs/screenshots/menu-aberto.png' | Out-Null
Remove-Item Env:OO_SIDEBAR_OPEN
$env:OO_PAGE = 'dashboard'; $env:OO_WIDTH = '880'; $env:OO_HEIGHT = '760'
& $exe --screenshot 'docs/screenshots/janela-pequena.png' | Out-Null
Remove-Item Env:OO_PAGE, Env:OO_WIDTH, Env:OO_HEIGHT
Get-ChildItem docs/screenshots | Select-Object Name, Length
