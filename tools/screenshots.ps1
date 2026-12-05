# Refreshes the README screenshots in docs/screenshots (run from the app folder after a build).
$exe = '.\target\debug\open_optimizer.exe'
foreach ($pg in 'dashboard', 'tweaks', 'inputlag', 'debloat', 'personalize', 'cleanup', 'network', 'settings') {
    $env:OO_PAGE = $pg
    & $exe --screenshot "docs/screenshots/$pg.png" | Out-Null
}
$env:OO_PAGE = 'tweaks'; $env:OO_SIDEBAR_OPEN = '1'
& $exe --screenshot 'docs/screenshots/menu-aberto.png' | Out-Null
Remove-Item Env:OO_PAGE, Env:OO_SIDEBAR_OPEN
Get-ChildItem docs/screenshots | Select-Object Name, Length
