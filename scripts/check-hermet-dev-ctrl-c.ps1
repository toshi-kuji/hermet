# Windows: what Ctrl-C in the console of a running `hermet dev` leaves behind (2026-11-29).
# Usage, in a site folder that is built: pwsh ../../scripts/check-hermet-dev-ctrl-c.ps1 <port>
# hermet dev is started in a console of its own (as in a terminal window), and this script sends that console a Ctrl-C
# the way the keyboard would: it attaches to the console and raises CTRL_C_EVENT for every process in it (hermet dev
# and the workerd it started). Then it looks at what is left: the two processes, the port, admin.json.
param([Parameter(Mandatory = $true)][int]$Port)
$ErrorActionPreference = "Stop"
Add-Type -Namespace Hermet -Name Console -MemberDefinition @"
[DllImport("kernel32.dll", SetLastError = true)] public static extern bool FreeConsole();
[DllImport("kernel32.dll", SetLastError = true)] public static extern bool AttachConsole(uint pid);
[DllImport("kernel32.dll", SetLastError = true)] public static extern bool SetConsoleCtrlHandler(IntPtr handler, bool add);
[DllImport("kernel32.dll", SetLastError = true)] public static extern bool GenerateConsoleCtrlEvent(uint ctrlEvent, uint group);
"@
$failed = 0
function Check([string]$name, [bool]$ok, [string]$detail = "") {
  if (-not $ok) { $script:failed++ }
  Write-Output ("{0}  {1}{2}" -f ($(if ($ok) { "OK" } else { "NG" })), $name, $(if ($detail) { "  ($detail)" } else { "" }))
}
# Whether something listens on the port (any answer of the site would do; a connection is enough)
function Answers {
  $client = [System.Net.Sockets.TcpClient]::new()
  try { $client.Connect("127.0.0.1", $Port); $true } catch { $false } finally { $client.Dispose() }
}
function Workerds { @(Get-Process -Name workerd -ErrorAction SilentlyContinue).Count }

$before = Workerds
$admin = Join-Path (Get-Location) ".hermet/dev/default/admin.json"
# A console of its own: Start-Process without -NoNewWindow gives the new process a new console
$dev = Start-Process -FilePath "hermet" -ArgumentList "dev", "--no-build", "--fresh", "--port", "$Port" -PassThru -WindowStyle Hidden
$up = $false
foreach ($i in 1..120) { if ($dev.HasExited) { break }; if ((Test-Path $admin) -and (Answers)) { $up = $true; break }; Start-Sleep -Milliseconds 500 }
Check "hermet dev is up in a console of its own" $up "exited: $($dev.HasExited)"
Check "one workerd runs for it" ((Workerds) -eq $before + 1) "$(Workerds) now, $before before"

if ($up) {
  # Ctrl-C to that console. This process leaves its own console first and ignores the event itself
  [void][Hermet.Console]::FreeConsole()
  $attached = [Hermet.Console]::AttachConsole([uint32]$dev.Id)
  $attachError = [Runtime.InteropServices.Marshal]::GetLastWin32Error()
  [void][Hermet.Console]::SetConsoleCtrlHandler([IntPtr]::Zero, $true)
  $sent = $attached -and [Hermet.Console]::GenerateConsoleCtrlEvent(0, 0)
  Start-Sleep -Milliseconds 500
  [void][Hermet.Console]::FreeConsole()
  [void][Hermet.Console]::SetConsoleCtrlHandler([IntPtr]::Zero, $false)
  Check "Ctrl-C was sent to its console" $sent "attached: $attached, error $attachError"
  foreach ($i in 1..40) { if ($dev.HasExited -and (Workerds) -le $before) { break }; Start-Sleep -Milliseconds 500 }
  Check "hermet dev has ended" $dev.HasExited
  Check "no workerd is left" ((Workerds) -le $before) "$(Workerds) now, $before before"
  Check "the port no longer answers" (-not (Answers))
  # Not a failure either way: Ctrl-C ends hermet dev at once on Windows, so the file may stay (the next start removes it)
  Write-Output ("--  admin.json after Ctrl-C: {0}" -f $(if (Test-Path $admin) { "still there" } else { "gone" }))
}
# Leave nothing behind for the steps that follow
if (-not $dev.HasExited) { Stop-Process -Id $dev.Id -Force -ErrorAction SilentlyContinue }
Get-Process -Name workerd -ErrorAction SilentlyContinue | Stop-Process -Force -ErrorAction SilentlyContinue
Write-Output "$failed NG"
exit $(if ($failed -eq 0) { 0 } else { 1 })
