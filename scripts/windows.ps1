# Tests Chevron on Windows and builds target\windows\Chevron.exe.
#
#   scripts\windows.ps1            run the smoke and regression tests, then build the program
#   scripts\windows.ps1 install    also install for the current user, with an entry in the Start menu
#   scripts\windows.ps1 uat        only photograph every screen into uat\
#
# Windows runs no scripts unless it is told to:
#   powershell -ExecutionPolicy Bypass -File scripts\windows.ps1 install
#
# Needs Rust (https://rustup.rs), with or without Microsoft's C++ tools. The README says how.
param([Parameter(ValueFromRemainingArguments = $true)] [string[]] $Steps)
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')

# A program that fails does not stop a script by itself.
function Run([string] $What) {
    & $What @args
    if ($LASTEXITCODE -ne 0) { throw "$What $args ended with $LASTEXITCODE" }
}

$folder = Join-Path $PWD 'target\windows'
$program = Join-Path $folder 'Chevron.exe'

function Build {
    Run cargo build --release
    New-Item -ItemType Directory -Force $folder | Out-Null
    Copy-Item target\release\chevron.exe $program -Force

    # Many computers don't have the C++ package of Microsoft, so the program must not ask for it.
    if ([Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($program)) -match 'VCRUNTIME\d+') {
        throw 'Chevron.exe needs the C++ package of Microsoft. .cargo\config.toml should prevent that.'
    }
    if ((Get-Item $program).VersionInfo.ProductName -ne 'Chevron') {
        throw 'Chevron.exe has no name and no icon. build.rs should put them in.'
    }

    # The finished program starts and answers. Agents talk to it like this, and it needs no window.
    $question = Join-Path $folder 'question.txt'
    $answer = Join-Path $folder 'answer.txt'
    '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"check","version":"1"}}}' | Set-Content -Encoding Ascii $question
    Start-Process $program -ArgumentList 'mcp' -RedirectStandardInput $question -RedirectStandardOutput $answer -NoNewWindow -Wait
    $answered = (Get-Content -Raw $answer) -match '"serverInfo"'
    Remove-Item $question, $answer
    if (-not $answered) { throw 'Chevron.exe does not start, or does not answer.' }
    Write-Host "Built $program"
}

if ("$Steps" -ne 'uat') {
    Run cargo test --workspace
    Build
}
foreach ($step in $Steps) {
    switch ($step) {
        'uat' {
            Run cargo build --features shot
            New-Item -ItemType Directory -Force uat | Out-Null
            $env:CHEVRON_SHOTS = Join-Path $PWD 'uat'
            try { Run target\debug\chevron.exe } finally { Remove-Item Env:CHEVRON_SHOTS }
        }
        'install' {
            # Chevron keeps projects beside itself, so it goes where people keep their own things.
            $place = Join-Path $env:USERPROFILE 'Chevron'
            $installed = Join-Path $place 'Chevron.exe'
            New-Item -ItemType Directory -Force $place | Out-Null
            try { Copy-Item $program $installed -Force }
            catch { throw "$installed could not be replaced. If Chevron is open, close it first. ($_)" }
            $menu = Join-Path ([Environment]::GetFolderPath('Programs')) 'Chevron.lnk'
            $entry = (New-Object -ComObject WScript.Shell).CreateShortcut($menu)
            $entry.TargetPath = $installed
            $entry.WorkingDirectory = $place
            $entry.Save()
            Write-Host "Installed $installed. Start it from the Start menu."
        }
        default { throw "Unknown step: $step" }
    }
}
