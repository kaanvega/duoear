# Writes the licences of every crate built into the Windows programs to one text file.
param([string]$Out = 'THIRD-PARTY.txt', [string]$Target = 'x86_64-pc-windows-msvc')
$ErrorActionPreference = 'Stop'
[cultureinfo]::CurrentCulture = [cultureinfo]::InvariantCulture   # in Turkish, LICENSE does not match license
$meta = cargo metadata --format-version 1 --locked --filter-platform $Target | ConvertFrom-Json -Depth 64
$packages = @{}; foreach ($p in $meta.packages) { $packages[$p.id] = $p }
$nodes = @{}; foreach ($n in $meta.resolve.nodes) { $nodes[$n.id] = $n }

# Only what is linked in: normal dependencies, reached from our own package.
$seen = @{}; $todo = [Collections.Generic.Queue[string]]::new(); $todo.Enqueue($meta.resolve.root)
while ($todo.Count) {
  $id = $todo.Dequeue(); if ($seen[$id]) { continue }; $seen[$id] = $true
  foreach ($d in $nodes[$id].deps) { if ($d.dep_kinds | Where-Object { $null -eq $_.kind }) { $todo.Enqueue($d.pkg) } }
}
$text = [Text.StringBuilder]::new("DuoEar contains the following open source packages.`n")
$missing = @()
foreach ($p in $seen.Keys | Where-Object { $_ -ne $meta.resolve.root } | ForEach-Object { $packages[$_] } | Sort-Object name, version) {
  [void]$text.Append("`n$('=' * 78)`n$($p.name) $($p.version)  ($($p.license))`n$($p.repository)`n")
  $files = Get-ChildItem (Split-Path $p.manifest_path) -File | Where-Object Name -Match '^(licen[sc]e|copying|copyright|notice|unlicense)'
  if (-not $files) { $missing += $p.name }
  foreach ($f in $files) { [void]$text.Append("`n--- $($f.Name)`n$([IO.File]::ReadAllText($f.FullName).Trim())`n") }
}
[IO.File]::WriteAllText((Join-Path (Get-Location) $Out), $text.ToString())
"$($seen.Count - 1) packages; without a licence file of their own: $($missing -join ', ')"
