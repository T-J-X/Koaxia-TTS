# What the starter pack's two scripts share (sovits_pack.ps1 and sovits_speed_test.ps1; tools/sovits_bundle.py packs them).
#
# KOAXIA_PACK=ci is for the `sovits` workflow: nobody is asked, the answers come from KOAXIA_ANSWERS (a file with a JSON
# list), and every measurement takes seconds.

$attended = $env:KOAXIA_PACK -ne 'ci'

# One click in the classic console starts a selection, and a script that writes then stops until it ends; and a PC that is
# left alone may go to sleep. Neither while this runs. Both end with this window.
function Set-Quiet {
    try {
        Add-Type -Namespace '' -Name KoaxiaTest -MemberDefinition @'
[DllImport("kernel32.dll")] public static extern System.IntPtr GetStdHandle(int n);
[DllImport("kernel32.dll")] public static extern bool GetConsoleMode(System.IntPtr h, out uint m);
[DllImport("kernel32.dll")] public static extern bool SetConsoleMode(System.IntPtr h, uint m);
[DllImport("kernel32.dll")] public static extern uint SetThreadExecutionState(uint flags);
'@
        [void][KoaxiaTest]::SetThreadExecutionState([uint32]2147483651)   # continuous, system and display required
        $h = [KoaxiaTest]::GetStdHandle(-10)
        $mode = [uint32]0
        if ([KoaxiaTest]::GetConsoleMode($h, [ref]$mode)) {
            [void][KoaxiaTest]::SetConsoleMode($h, (($mode -band (-bnot [uint32]0x40)) -bor [uint32]0x80))
        }
    } catch { }
}

function Say([string]$Text, [string]$Color = 'Gray') { Write-Host $Text -ForegroundColor $Color }

# The file names of the player's own weights and clips, once they are known: they name people.
if ($null -eq $ownFiles) { $ownFiles = New-Object System.Collections.ArrayList }

# Nothing that names the player or a folder of theirs: a reason from Windows or ONNX Runtime can hold a path. Folders
# go, the file's own name stays, and so does the rest of the reason.
function Hide-Private([string]$Text) {
    foreach ($name in $ownFiles) { $Text = $Text -replace [regex]::Escape($name), '<your file>' }
    # The folders it knows, first: an apostrophe in one would end the search below. Python doubles the backslashes.
    foreach ($folder in @($PSScriptRoot, $env:USERPROFILE) | Where-Object { $_ }) {
        foreach ($name in $folder.Replace('\', '\\'), $folder) { $Text = $Text -replace ('(?i)' + [regex]::Escape($name) + '\\+'), 'X:\' }
    }
    $Text = $Text -replace '(?i)(?:\b[a-z]:|\\)[\\/]+(?:[^\\/"''<>|\r\n:]+[\\/]+)*', ''
    $Text = $Text -replace '(?i)hostname=\S*', 'hostname=<name>'   # ONNX Runtime puts it in every CUDA failure
    foreach ($name in @($env:USERNAME, $env:COMPUTERNAME, $env:USERDOMAIN, (Split-Path "$env:USERPROFILE" -Leaf))) {
        if ("$name".Length -ge 3) { $Text = $Text -replace ('(?i)(?<![a-z0-9])' + [regex]::Escape($name) + '(?![a-z0-9])'), '<name>' }
    }
    return (($Text -replace '\s+', ' ').Trim())
}

# Whether every file of the pack is there and whole: better known now than after ten minutes.
function Test-Whole([string]$Pack) {
    $bad = @(Get-Content -LiteralPath (Join-Path $Pack 'files.txt') | Where-Object { $_.Trim() } | ForEach-Object {
        $size, $name = $_ -split ' ', 2
        $file = Get-Item -LiteralPath (Join-Path $Pack $name) -ErrorAction SilentlyContinue
        if ($null -eq $file -or $file.Length -ne [long]$size) { $name }
    })
    if ($bad.Count) { Say "The download is not whole ($($bad.Count) files, such as $($bad[0])). Please download it again and paste the same line again." 'Red' }
    return ($bad.Count -eq 0)
}
