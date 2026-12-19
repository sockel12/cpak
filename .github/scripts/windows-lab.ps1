# Records how the compilers and tools of a Windows machine behave, for the
# questions V1 to V16 of the Windows plan. Every experiment is isolated: one
# that fails is logged and the next one runs. The script itself always exits 0.
param(
    [Parameter(Mandatory)][string]$OutDir,
    [Parameter(Mandatory)][string]$WorkDir
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false

New-Item -ItemType Directory -Force -Path $OutDir, $WorkDir | Out-Null
$OutDir = (Resolve-Path $OutDir).Path
$WorkDir = (Resolve-Path $WorkDir).Path
$Samples = Join-Path $OutDir 'samples'
New-Item -ItemType Directory -Force -Path $Samples | Out-Null
$script:LogFile = Join-Path $OutDir 'lab.log'
$script:Failed = [System.Collections.Generic.List[string]]::new()
$script:Section = ''
$Utf8 = [System.Text.UTF8Encoding]::new($false)
# Non-ASCII file names, built from code points so the script's own encoding does not matter.
$AE = [string][char]0x00E4
$UE = [string][char]0x00FC

function Write-Log([string]$Text = '') {
    Write-Host $Text
    [System.IO.File]::AppendAllText($script:LogFile, $Text + "`n", $Utf8)
}

function Start-Section([string]$Id, [string]$Title) {
    $script:Section = $Id
    Write-Log ''
    Write-Log ('=' * 100)
    Write-Log "$Id  $Title"
    Write-Log ('=' * 100)
}

# The parameter names are unusual on purpose: the body runs in a child scope
# of this function and would see a parameter called $name instead of the
# caller's loop variable.
function Invoke-Experiment([string]$LabExperimentName, [scriptblock]$LabExperimentBody) {
    Write-Log ''
    Write-Log "--- [$script:Section] $LabExperimentName"
    try {
        & $LabExperimentBody
    } catch {
        Write-Log "!!! EXPERIMENT FAILED [$script:Section] ${LabExperimentName}: $($_.Exception.Message)"
        Write-Log "!!! at $($_.InvocationInfo.PositionMessage)"
        $script:Failed.Add("[$script:Section] $LabExperimentName")
    }
}

function Format-Arg([string]$Arg) {
    if ($Arg -eq '' -or $Arg -match '[\s"]') { '"' + ($Arg -replace '"', '\"') + '"' } else { $Arg }
}

# MaxLines 0 logs only the number of lines.
function Write-Block([string]$Prefix, [string]$Text, [int]$MaxLines) {
    if ([string]::IsNullOrEmpty($Text)) { return }
    $lines = @($Text -split "`r?`n")
    if ($lines.Count -gt 1 -and $lines[-1] -eq '') { $lines = $lines[0..($lines.Count - 2)] }
    $shown = if ($MaxLines -le 0) { @() } elseif ($lines.Count -gt $MaxLines) { $lines[0..($MaxLines - 1)] } else { $lines }
    foreach ($line in $shown) { Write-Log "  $Prefix| $line" }
    if ($shown.Count -lt $lines.Count) { Write-Log "  $Prefix| ... ($($lines.Count - $shown.Count) more lines)" }
}

# Runs a program without a shell, with arguments passed one by one, and keeps
# stdout and stderr apart. Never throws for a non-zero exit code.
function Invoke-Tool {
    param(
        [Parameter(Mandatory, Position = 0)][string]$Exe,
        [Parameter(Position = 1)][string[]]$ArgList = @(),
        [string]$Stdin,
        [hashtable]$Environment,
        [switch]$CleanEnvironment,
        [string]$Cwd = (Get-Location).Path,
        [string]$Save,
        [int]$MaxLines = 80,
        [int]$TimeoutSeconds = 900
    )
    $psi = [System.Diagnostics.ProcessStartInfo]::new($Exe)
    $ArgList = @($ArgList | Where-Object { $null -ne $_ })
    foreach ($a in $ArgList) { $psi.ArgumentList.Add($a) }
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.RedirectStandardInput = $true
    $psi.WorkingDirectory = $Cwd
    if ($CleanEnvironment) { $psi.Environment.Clear() }
    if ($Environment) { foreach ($k in $Environment.Keys) { $psi.Environment[$k] = [string]$Environment[$k] } }
    $shown = ($ArgList | ForEach-Object { Format-Arg $_ }) -join ' '
    $envNote = if ($CleanEnvironment -and $Environment.Count -gt 10) { " [environment: only $($Environment.Count) variables]" }
               elseif ($CleanEnvironment) { " [environment: only $((@($Environment.Keys) | Sort-Object) -join ', ')]" }
               elseif ($Environment) { " [plus $((@($Environment.Keys) | ForEach-Object { "$_=$($Environment[$_])" }) -join ', ')]" }
               else { '' }
    Write-Log "> $(Format-Arg $Exe) $shown$envNote"
    if ($Cwd -ne (Get-Location).Path) { Write-Log "  (in $Cwd)" }
    $p = [System.Diagnostics.Process]::Start($psi)
    $outTask = $p.StandardOutput.ReadToEndAsync()
    $errTask = $p.StandardError.ReadToEndAsync()
    try {
        if ($Stdin) { $p.StandardInput.Write($Stdin) }
        $p.StandardInput.Close()
    } catch {
        Write-Log "  (stdin not consumed: $($_.Exception.Message))"
    }
    if (-not $p.WaitForExit($TimeoutSeconds * 1000)) {
        $p.Kill($true)
        Write-Log "  TIMEOUT after $TimeoutSeconds s"
    }
    $p.WaitForExit()
    $result = [pscustomobject]@{ Exit = $p.ExitCode; Out = $outTask.Result; Err = $errTask.Result }
    $hex = '0x{0:X8}' -f $p.ExitCode
    Write-Log "  exit: $($p.ExitCode) ($hex)"
    Write-Block 'out' $result.Out $MaxLines
    Write-Block 'err' $result.Err $MaxLines
    if ($Save) {
        $dir = Split-Path (Join-Path $Samples $Save)
        New-Item -ItemType Directory -Force -Path $dir | Out-Null
        $cmdline = "$Exe $shown`nexit: $($p.ExitCode) ($hex)`n"
        [System.IO.File]::WriteAllText((Join-Path $Samples "$Save.cmd.txt"), $cmdline, $Utf8)
        if ($result.Out) { [System.IO.File]::WriteAllText((Join-Path $Samples "$Save.stdout.txt"), $result.Out, $Utf8) }
        if ($result.Err) { [System.IO.File]::WriteAllText((Join-Path $Samples "$Save.stderr.txt"), $result.Err, $Utf8) }
    }
    return $result
}

function Set-File([string]$Path, [string]$Text, [System.Text.Encoding]$Encoding = $Utf8) {
    New-Item -ItemType Directory -Force -Path (Split-Path $Path) | Out-Null
    [System.IO.File]::WriteAllText($Path, $Text, $Encoding)
}

function Show-File([string]$Path, [string]$SampleName) {
    if (-not (Test-Path -LiteralPath $Path)) { Write-Log "  (no file $Path)"; return }
    Write-Log "  file $Path ($((Get-Item -LiteralPath $Path).Length) bytes):"
    Write-Block 'file' ([System.IO.File]::ReadAllText($Path)) 200
    if ($SampleName) {
        $target = Join-Path $Samples $SampleName
        New-Item -ItemType Directory -Force -Path (Split-Path $target) | Out-Null
        Copy-Item -LiteralPath $Path -Destination $target -Force
    }
}

function New-CleanDir([string]$Path) {
    if (Test-Path -LiteralPath $Path) { Remove-Item -LiteralPath $Path -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $Path | Out-Null
    return (Resolve-Path -LiteralPath $Path).Path
}

function Find-Tool([string]$Name) {
    $found = Get-Command $Name -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($found) { $found.Source } else { $null }
}

function Require([string]$Path, [string]$What) {
    if (-not $Path -or -not (Test-Path -LiteralPath $Path)) { throw "$What not found" }
    return $Path
}

function Get-DllNames([string]$Exe) {
    $result = Invoke-Tool $script:Objdump @('-p', $Exe) -MaxLines 0
    $names = $result.Out -split "`r?`n" | Where-Object { $_ -match 'DLL Name:' } | ForEach-Object { ($_ -split 'DLL Name:')[1].Trim() }
    Write-Log "  DLLs of $(Split-Path $Exe -Leaf): $($names -join ', ')"
}

function Get-Directives([string]$Object) {
    $result = Invoke-Tool 'dumpbin.exe' @('/nologo', '/directives', $Object) -MaxLines 0
    $lines = $result.Out -split "`r?`n" | Where-Object { $_ -match '/DEFAULTLIB|/FAILIFMISMATCH' } | ForEach-Object { $_.Trim() }
    Write-Log "  directives of $(Split-Path $Object -Leaf): $($lines -join ' ')"
}

# Input for the preprocessor: fracht's probe plus the MSVC macros.
$Probe = @'
fracht_clang __clang_major__ __clang_minor__ __clang_patchlevel__
fracht_gnuc __GNUC__ __GNUC_MINOR__ __GNUC_PATCHLEVEL__
fracht_apple __apple_build_version__
fracht_msc _MSC_VER _MSC_FULL_VER _MSC_BUILD
fracht_lang _MSVC_LANG
fracht_cplusplus __cplusplus
fracht_arch _M_X64 _M_AMD64 _M_IX86 _M_ARM64
fracht_mingw __MINGW32__ __MINGW64__
fracht_win _WIN32 _WIN64
'@

function Get-ProbeLine([string]$Text, [string]$Key) {
    $line = $Text -split "`r?`n" | Where-Object { $_.Trim().StartsWith($Key) } | Select-Object -First 1
    if ($line) { $line.Trim() } else { '(missing)' }
}

Write-Log "windows-lab started $(Get-Date -Format o)"
Write-Log "OutDir: $OutDir"
Write-Log "WorkDir: $WorkDir"

# ---------------------------------------------------------------------------
Start-Section 'V0' 'Machine, tools on PATH and their versions'
# ---------------------------------------------------------------------------

$BaseEnv = @{}
Get-ChildItem env: | ForEach-Object { $BaseEnv[$_.Name] = $_.Value }

Invoke-Experiment 'operating system and locale' {
    $os = Get-CimInstance Win32_OperatingSystem
    Write-Log "  OS: $($os.Caption) $($os.Version) build $($os.BuildNumber)"
    Write-Log "  Culture: $((Get-Culture).Name), UI culture: $((Get-UICulture).Name)"
    $cp = Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\Nls\CodePage'
    Write-Log "  ANSI code page: $($cp.ACP), OEM code page: $($cp.OEMCP)"
    Write-Log "  Console output encoding: $([Console]::OutputEncoding.WebName)"
    $fs = Get-ItemProperty 'HKLM:\SYSTEM\CurrentControlSet\Control\FileSystem'
    Write-Log "  LongPathsEnabled: $($fs.LongPathsEnabled)"
    Write-Log "  PowerShell: $($PSVersionTable.PSVersion)"
    Write-Log "  HOME=$env:HOME USERPROFILE=$env:USERPROFILE TEMP=$env:TEMP TMP=$env:TMP"
}

Invoke-Experiment 'PATH entries' {
    foreach ($dir in $env:PATH -split ';') { Write-Log "  $dir" }
}

$ToolNames = @('g++', 'gcc', 'c++', 'cc', 'clang++', 'clang', 'clang-cl', 'cl', 'link', 'lib', 'ar', 'llvm-ar',
    'llvm-lib', 'lld-link', 'objdump', 'cmake', 'ninja', 'make', 'mingw32-make', 'nmake', 'git', 'clang-format',
    'clang-tidy', 'clangd', 'rc', 'mt', 'perl', 'tar', 'rustc', 'cargo')

function Write-ToolInventory {
    foreach ($name in $ToolNames) {
        $all = @(Get-Command $name -All -CommandType Application -ErrorAction SilentlyContinue | ForEach-Object Source)
        if ($all.Count -eq 0) { Write-Log ("  {0,-14} (not on PATH)" -f $name) }
        for ($i = 0; $i -lt $all.Count; $i++) {
            $label = if ($i -eq 0) { $name } else { '' }
            Write-Log ("  {0,-14} {1}" -f $label, $all[$i])
        }
    }
}

Invoke-Experiment 'tools on PATH, first match first (before vcvars64)' { Write-ToolInventory }

Invoke-Experiment 'well-known directories' {
    $dirs = @('C:\mingw64\bin', 'C:\msys64', 'C:\msys64\usr\bin', 'C:\msys64\mingw64\bin', 'C:\msys64\ucrt64\bin',
        'C:\msys64\clang64\bin', 'C:\Strawberry\c\bin', 'C:\Program Files\LLVM\bin', 'C:\Program Files\CMake\bin',
        'C:\Program Files\Git\cmd', 'C:\Program Files\Git\usr\bin', 'C:\ProgramData\chocolatey\bin')
    foreach ($dir in $dirs) {
        if (Test-Path -LiteralPath $dir) {
            $exes = Get-ChildItem -LiteralPath $dir -Filter '*.exe' -ErrorAction SilentlyContinue |
                Where-Object { $_.Name -match '^(g\+\+|gcc|c\+\+|cc|clang.*|ar|llvm-ar|llvm-lib|lld.*|ld|objdump|cmake|ninja|make|mingw32-make|pacman|link)\.exe$' } |
                ForEach-Object Name
            Write-Log "  $dir exists: $($exes -join ' ')"
        } else {
            Write-Log "  $dir does not exist"
        }
    }
}

Invoke-Experiment 'versions' {
    $candidates = [ordered]@{}
    foreach ($name in @('g++', 'clang++', 'clang-cl', 'cmake', 'ninja', 'git', 'clang-tidy', 'clangd', 'clang-format')) {
        foreach ($path in @(Get-Command $name -All -CommandType Application -ErrorAction SilentlyContinue | ForEach-Object Source)) {
            $candidates[$path] = $true
        }
    }
    foreach ($path in @('C:\mingw64\bin\g++.exe', 'C:\Strawberry\c\bin\g++.exe', 'C:\msys64\mingw64\bin\g++.exe',
            'C:\msys64\ucrt64\bin\g++.exe', 'C:\msys64\clang64\bin\clang++.exe', 'C:\msys64\usr\bin\gcc.exe',
            'C:\Program Files\LLVM\bin\clang++.exe', 'C:\Program Files\LLVM\bin\clang-cl.exe')) {
        if (Test-Path -LiteralPath $path) { $candidates[$path] = $true }
    }
    foreach ($path in $candidates.Keys) {
        Invoke-Tool $path @('--version') -MaxLines 3 | Out-Null
        if ((Split-Path $path -Leaf) -match '^(g\+\+|clang\+\+|gcc)') {
            Invoke-Tool $path @('-dumpmachine') -MaxLines 2 | Out-Null
            $v = Invoke-Tool $path @('-v') -MaxLines 0
            $thread = ($v.Err -split "`r?`n" | Where-Object { $_ -match '^Thread model' }) -join ''
            Write-Log "  thread model: $thread"
        }
    }
    Invoke-Tool 'rustc' @('-vV') | Out-Null
}

$script:VsPath = $null
$script:MsvcEnv = @{}
Invoke-Experiment 'Visual Studio instances (vswhere)' {
    $vswhere = Require "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" 'vswhere'
    Invoke-Tool $vswhere @('-all', '-products', '*', '-format', 'json') -Save 'v0/vswhere' -MaxLines 0 | Out-Null
    $r = Invoke-Tool $vswhere @('-latest', '-products', '*', '-requires', 'Microsoft.VisualStudio.Component.VC.Tools.x86.x64',
        '-property', 'installationPath')
    $script:VsPath = $r.Out.Trim()
    Invoke-Tool $vswhere @('-latest', '-products', '*', '-property', 'catalog_productDisplayVersion') | Out-Null
    $tools = Join-Path $script:VsPath 'VC\Tools\MSVC'
    Write-Log "  MSVC toolsets: $((Get-ChildItem -LiteralPath $tools | ForEach-Object Name) -join ', ')"
    $sdk = 'C:\Program Files (x86)\Windows Kits\10\Include'
    if (Test-Path $sdk) { Write-Log "  Windows SDKs: $((Get-ChildItem $sdk | ForEach-Object Name) -join ', ')" }
    foreach ($rel in @('Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja\ninja.exe',
            'Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin\cmake.exe', 'VC\Tools\Llvm\x64\bin\clang-cl.exe')) {
        $path = Join-Path $script:VsPath $rel
        Write-Log "  $path exists: $(Test-Path -LiteralPath $path)"
    }
}

Invoke-Experiment 'import the environment of vcvars64.bat' {
    $vcvars = Require (Join-Path $script:VsPath 'VC\Auxiliary\Build\vcvars64.bat') 'vcvars64.bat'
    # A path without spaces keeps cmd's quote handling out of the way.
    $cmdFile = Join-Path ([System.IO.Path]::GetTempPath()) 'lab-vcvars-env.cmd'
    Set-File $cmdFile "@call `"$vcvars`" >nul 2>&1`r`n@set`r`n"
    $r = Invoke-Tool 'cmd.exe' @('/d', '/c', $cmdFile) -MaxLines 0
    foreach ($line in $r.Out -split "`r?`n") {
        if ($line -match '^([^=]+)=(.*)$') { $script:MsvcEnv[$Matches[1]] = $Matches[2] }
    }
    $changed = $script:MsvcEnv.Keys | Where-Object { $BaseEnv[$_] -ne $script:MsvcEnv[$_] } | Sort-Object
    Write-Log "  variables set or changed by vcvars64: $($changed -join ', ')"
    foreach ($name in $changed) { Set-Item -Path "env:$name" -Value $script:MsvcEnv[$name] }
    Set-File (Join-Path $Samples 'v0/vcvars64-env.txt') (($changed | ForEach-Object { "$_=$($script:MsvcEnv[$_])" }) -join "`n")
    foreach ($name in @('INCLUDE', 'LIB', 'LIBPATH', 'VCToolsVersion', 'WindowsSDKVersion', 'VSCMD_VER', 'Platform')) {
        Write-Log "  $name=$($script:MsvcEnv[$name])"
    }
}

Invoke-Experiment 'tools on PATH, first match first (after vcvars64)' { Write-ToolInventory }

$Cl = Find-Tool 'cl'
$ClDir = if ($Cl) { Split-Path $Cl } else { $null }
$LinkExe = if ($ClDir) { Join-Path $ClDir 'link.exe' } else { $null }
$LibExe = if ($ClDir) { Join-Path $ClDir 'lib.exe' } else { $null }
$LlvmBin = 'C:\Program Files\LLVM\bin'
$ClangCl = Join-Path $LlvmBin 'clang-cl.exe'
$ClangXX = Join-Path $LlvmBin 'clang++.exe'
$LlvmAr = Join-Path $LlvmBin 'llvm-ar.exe'
$MingwBin = 'C:\mingw64\bin'
$MingwGxx = Join-Path $MingwBin 'g++.exe'
$script:Objdump = Join-Path $MingwBin 'objdump.exe'
$Cmake = Find-Tool 'cmake'
$Ninja = Find-Tool 'ninja'
if (-not $Ninja -and $script:VsPath) {
    $bundled = Join-Path $script:VsPath 'Common7\IDE\CommonExtensions\Microsoft\CMake\Ninja\ninja.exe'
    if (Test-Path -LiteralPath $bundled) { $Ninja = $bundled }
}
$Git = Find-Tool 'git'

Invoke-Experiment 'chosen tools' {
    foreach ($pair in @(('cl', $Cl), ('link', $LinkExe), ('lib', $LibExe), ('clang-cl', $ClangCl), ('clang++', $ClangXX),
            ('llvm-ar', $LlvmAr), ('MinGW g++', $MingwGxx), ('objdump', $script:Objdump), ('cmake', $Cmake),
            ('ninja', $Ninja), ('git', $Git))) {
        $exists = if ($pair[1]) { Test-Path -LiteralPath $pair[1] } else { $false }
        Write-Log ("  {0,-10} {1} (exists: {2})" -f $pair[0], $pair[1], $exists)
    }
    Invoke-Tool $Cl @() | Out-Null
}

# ---------------------------------------------------------------------------
Start-Section 'V1' 'cl and stdin; _MSVC_LANG per /std: flag'
# ---------------------------------------------------------------------------
$V1 = New-CleanDir (Join-Path $WorkDir 'v1')
Set-File (Join-Path $V1 'probe.cpp') $Probe

Invoke-Experiment 'cl /EP with "-" as the source, probe on stdin' {
    Invoke-Tool $Cl @('/nologo', '/EP', '/TP', '-') -Stdin $Probe -Cwd $V1 -Save 'v1/cl-stdin-dash' | Out-Null
}
Invoke-Experiment 'cl /EP without a source, probe on stdin' {
    Invoke-Tool $Cl @('/nologo', '/EP', '/TP') -Stdin $Probe -Cwd $V1 -Save 'v1/cl-stdin-none' | Out-Null
}
Invoke-Experiment 'clang-cl /EP with "-" as the source, probe on stdin' {
    Invoke-Tool $ClangCl @('/nologo', '/EP', '/TP', '-') -Stdin $Probe -Cwd $V1 -MaxLines 12 | Out-Null
}
Invoke-Experiment 'cl /EP /Tp- (stdin as a named C++ source)' {
    Invoke-Tool $Cl @('/nologo', '/EP', '/Tp-') -Stdin $Probe -Cwd $V1 | Out-Null
}

$StdFlags = @('', '/std:c++14', '/std:c++17', '/std:c++20', '/std:c++23', '/std:c++23preview', '/std:c++latest',
    '/std:c++26', '/std:c++11', '/std:c++98', '/std:c++bogus')
foreach ($compiler in @(@('cl', $Cl), @('clang-cl', $ClangCl))) {
    foreach ($zc in @($false, $true)) {
        $label = "$($compiler[0]) probe per /std: flag$(if ($zc) { ' with /Zc:__cplusplus' })"
        Invoke-Experiment $label {
            $rows = @()
            foreach ($flag in $StdFlags) {
                $probeArgs = @('/nologo', '/EP', '/TP')
                if ($flag) { $probeArgs += $flag }
                if ($zc) { $probeArgs += '/Zc:__cplusplus' }
                $probeArgs += 'probe.cpp'
                $save = "v1/$($compiler[0])-probe$(if ($flag) { $flag -replace '[/:+]', '_' } else { '_none' })$(if ($zc) { '_zc' })"
                $r = Invoke-Tool $compiler[1] $probeArgs -Cwd $V1 -Save $save -MaxLines 12
                $firstErr = (($r.Err -split "`r?`n") | Where-Object { $_ -and $_ -ne 'probe.cpp' } | Select-Object -First 1)
                $rows += ("  {0,-20} exit {1,-3} {2,-28} {3,-30} {4}" -f ($(if ($flag) { $flag } else { '(none)' })), $r.Exit,
                    (Get-ProbeLine $r.Out 'fracht_lang'), (Get-ProbeLine $r.Out 'fracht_cplusplus'), $firstErr)
            }
            Write-Log "  SUMMARY $label"
            foreach ($row in $rows) { Write-Log $row }
        }
    }
}

# ---------------------------------------------------------------------------
Start-Section 'V2' '/sourceDependencies output: shape and path spelling'
# ---------------------------------------------------------------------------
$V2 = New-CleanDir (Join-Path $WorkDir 'v2')
Set-File (Join-Path $V2 'src\main.cpp') @"
#include "local.h"
#include <dep/dep.h>
#include <dep/$UE.h>
#include <vector>
int main() { std::vector<int> v; return local() + dep() + uml() + (int)v.size(); }
"@
Set-File (Join-Path $V2 'src\local.h') "#pragma once`ninline int local() { return 0; }`n"
Set-File (Join-Path $V2 'include dir\dep\dep.h') "#pragma once`ninline int dep() { return 0; }`n"
Set-File (Join-Path $V2 "include dir\dep\$UE.h") "#pragma once`ninline int uml() { return 0; }`n"
New-Item -ItemType Directory -Force -Path (Join-Path $V2 'out') | Out-Null
$V2Common = @('/nologo', '/utf-8', '/EHsc', '/TP', '/c')

Invoke-Experiment 'relative paths' {
    Invoke-Tool $Cl ($V2Common + @('src\main.cpp', '/I', 'include dir', '/Foout\rel.obj', '/sourceDependencies', 'out\rel.json')) -Cwd $V2 | Out-Null
    Show-File (Join-Path $V2 'out\rel.json') 'v2/cl-relative.json'
}
Invoke-Experiment 'absolute paths' {
    Invoke-Tool $Cl ($V2Common + @("$V2\src\main.cpp", '/I', "$V2\include dir", "/Fo$V2\out\abs.obj", '/sourceDependencies', "$V2\out\abs.json")) -Cwd $V2 | Out-Null
    Show-File (Join-Path $V2 'out\abs.json') 'v2/cl-absolute.json'
}
Invoke-Experiment 'forward slashes' {
    $fw = $V2 -replace '\\', '/'
    Invoke-Tool $Cl ($V2Common + @("$fw/src/main.cpp", '/I', "$fw/include dir", "/Fo$fw/out/fw.obj", '/sourceDependencies', "$fw/out/fw.json")) -Cwd $V2 | Out-Null
    Show-File (Join-Path $V2 'out\fw.json') 'v2/cl-forward-slashes.json'
}
Invoke-Experiment 'lower-case drive and directory spelling' {
    $lower = $V2.ToLowerInvariant()
    Invoke-Tool $Cl ($V2Common + @("$lower\src\main.cpp", '/I', "$lower\include dir", "/Fo$V2\out\lower.obj", '/sourceDependencies', "$V2\out\lower.json")) -Cwd $V2 | Out-Null
    Show-File (Join-Path $V2 'out\lower.json') 'v2/cl-lower-case.json'
}
Invoke-Experiment '/sourceDependencies with a directory' {
    New-Item -ItemType Directory -Force -Path (Join-Path $V2 'out\deps') | Out-Null
    Invoke-Tool $Cl ($V2Common + @('src\main.cpp', '/I', 'include dir', '/Foout\dir.obj', '/sourceDependencies', 'out\deps\')) -Cwd $V2 | Out-Null
    Get-ChildItem -LiteralPath (Join-Path $V2 'out\deps') | ForEach-Object { Write-Log "  wrote $($_.Name)" }
}
Invoke-Experiment '/sourceDependencies- (to stdout)' {
    Invoke-Tool $Cl ($V2Common + @('src\main.cpp', '/I', 'include dir', '/Foout\stdout.obj', '/sourceDependencies-')) -Cwd $V2 -Save 'v2/cl-to-stdout' | Out-Null
}
Invoke-Experiment 'a compile that fails: is the JSON still written?' {
    Set-File (Join-Path $V2 'src\broken.cpp') "#include `"local.h`"`nint main() { return missing; }`n"
    Invoke-Tool $Cl ($V2Common + @('src\broken.cpp', '/Foout\broken.obj', '/sourceDependencies', 'out\broken.json')) -Cwd $V2 | Out-Null
    Show-File (Join-Path $V2 'out\broken.json') 'v2/cl-failed-compile.json'
}

# ---------------------------------------------------------------------------
Start-Section 'V3' 'cl output: file-name echo, streams, VSLANG'
# ---------------------------------------------------------------------------
$V3 = New-CleanDir (Join-Path $WorkDir 'v3')
Set-File (Join-Path $V3 'warn.cpp') "int main() { int unused = 1; return 0; }`n"
Set-File (Join-Path $V3 'error.cpp') "int main() { return undefined_name; }`n"
Set-File (Join-Path $V3 'clean.cpp') "int main() { return 0; }`n"
Set-File (Join-Path $V3 'undef.cpp') "int f();`nint main() { return f(); }`n"

foreach ($vslang in @($null, '1033', '1031')) {
    $envs = if ($vslang) { @{ VSLANG = $vslang } } else { $null }
    $tag = if ($vslang) { "VSLANG=$vslang" } else { 'no VSLANG' }
    Invoke-Experiment "clean, warning and error compiles ($tag)" {
        foreach ($file in @('clean.cpp', 'warn.cpp', 'error.cpp')) {
            $save = "v3/cl-$([IO.Path]::GetFileNameWithoutExtension($file))-$(if ($vslang) { $vslang } else { 'default' })"
            Invoke-Tool $Cl @('/nologo', '/W4', '/c', $file) -Cwd $V3 -Environment $envs -Save $save | Out-Null
        }
    }
}
Invoke-Experiment 'language resource directories next to cl.exe (VSLANG can only pick an installed one)' {
    Get-ChildItem -LiteralPath $ClDir -Directory | ForEach-Object { Write-Log "  $($_.Name)" }
}
Invoke-Experiment 'two sources in one call; banner without /nologo' {
    Invoke-Tool $Cl @('/nologo', '/c', 'clean.cpp', 'warn.cpp') -Cwd $V3 | Out-Null
    Invoke-Tool $Cl @('/c', 'clean.cpp') -Cwd $V3 | Out-Null
}
Invoke-Experiment 'link error and lib output' {
    Invoke-Tool $Cl @('/nologo', '/c', 'undef.cpp') -Cwd $V3 | Out-Null
    Invoke-Tool $LinkExe @('/nologo', 'undef.obj', '/OUT:undef.exe') -Cwd $V3 -Save 'v3/link-unresolved' | Out-Null
    Invoke-Tool $LinkExe @('/nologo', 'clean.obj', '/OUT:clean.exe') -Cwd $V3 | Out-Null
    Invoke-Tool $LibExe @('/nologo', 'clean.obj', '/OUT:clean.lib') -Cwd $V3 | Out-Null
    Invoke-Tool $LibExe @('/nologo', 'missing.obj', '/OUT:missing.lib') -Cwd $V3 -Save 'v3/lib-missing-input' | Out-Null
}

# ---------------------------------------------------------------------------
Start-Section 'V4' '(not in the plan''s list)'
# ---------------------------------------------------------------------------
Write-Log '  The plan numbers its questions V1-V3 and V5-V16; there is no V4.'

# ---------------------------------------------------------------------------
Start-Section 'V5' 'Response files: encodings for cl, lib, link; GNU syntax for g++, clang++, ar, llvm-ar'
# ---------------------------------------------------------------------------
$V5 = New-CleanDir (Join-Path $WorkDir 'v5')
Set-File (Join-Path $V5 'src\plain file.cpp') "int plain() { return 1; }`n"
Set-File (Join-Path $V5 "src\$AE file.cpp") "int umlaut() { return 2; }`n"
Set-File (Join-Path $V5 'src\main.cpp') "int plain();`nint umlaut();`nint main() { return plain() + umlaut() - 3; }`n"
New-Item -ItemType Directory -Force -Path (Join-Path $V5 'out') | Out-Null
Invoke-Experiment 'prepare main.obj' {
    Invoke-Tool $Cl @('/nologo', '/c', 'src\main.cpp', '/Foout\main.obj') -Cwd $V5 | Out-Null
}

$Encodings = [ordered]@{
    'utf8'       = [System.Text.UTF8Encoding]::new($false)
    'utf8-bom'   = [System.Text.UTF8Encoding]::new($true)
    'utf16le-bom' = [System.Text.UnicodeEncoding]::new($false, $true)
    'utf16le'    = [System.Text.UnicodeEncoding]::new($false, $false)
}
try { $Encodings['ansi-1252'] = [System.Text.Encoding]::GetEncoding(1252) } catch { Write-Log "  no code page 1252 encoding: $_" }

$rspRows = @()
foreach ($enc in $Encodings.Keys) {
    Invoke-Experiment "cl, lib, link with a $enc response file" {
        $encoding = $Encodings[$enc]
        $dir = Join-Path $V5 "out\$enc"
        New-Item -ItemType Directory -Force -Path $dir | Out-Null
        foreach ($kind in @('ascii', 'nonascii')) {
            $src = if ($kind -eq 'ascii') { 'src\plain file.cpp' } else { "src\$AE file.cpp" }
            $obj = if ($kind -eq 'ascii') { "out\$enc\plain.obj" } else { "out\$enc\$AE.obj" }
            Set-File (Join-Path $V5 "cl-$enc-$kind.rsp") "/nologo /c /TP `"$src`" `"/Fo$obj`"`r`n" $encoding
            $r = Invoke-Tool $Cl @("@cl-$enc-$kind.rsp") -Cwd $V5 -MaxLines 6
            $ok = Test-Path -LiteralPath (Join-Path $V5 $obj)
            $script:rspRows += ("  {0,-12} cl   {1,-9} exit {2,-4} output exists: {3}" -f $enc, $kind, $r.Exit, $ok)
        }
        foreach ($kind in @('ascii', 'nonascii')) {
            $objs = if ($kind -eq 'ascii') { "`"out\$enc\plain.obj`"" } else { "`"out\$enc\plain.obj`" `"out\$enc\$AE.obj`"" }
            $libName = if ($kind -eq 'ascii') { "out\$enc\lib-ascii.lib" } else { "out\$enc\lib-$AE.lib" }
            Set-File (Join-Path $V5 "lib-$enc-$kind.rsp") "/nologo `"/OUT:$libName`" $objs`r`n" $encoding
            $r = Invoke-Tool $LibExe @("@lib-$enc-$kind.rsp") -Cwd $V5 -MaxLines 6
            $script:rspRows += ("  {0,-12} lib  {1,-9} exit {2,-4} output exists: {3}" -f $enc, $kind, $r.Exit, (Test-Path -LiteralPath (Join-Path $V5 $libName)))
        }
        $exe = "out\$enc\m$AE.exe"
        Set-File (Join-Path $V5 "link-$enc.rsp") "/nologo `"/OUT:$exe`" out\main.obj `"out\$enc\lib-$AE.lib`"`r`n" $encoding
        $r = Invoke-Tool $LinkExe @("@link-$enc.rsp") -Cwd $V5 -MaxLines 6
        $script:rspRows += ("  {0,-12} link nonascii  exit {1,-4} output exists: {2}" -f $enc, $r.Exit, (Test-Path -LiteralPath (Join-Path $V5 $exe)))
        Copy-Item -LiteralPath (Join-Path $V5 "cl-$enc-nonascii.rsp") -Destination (Join-Path $Samples "v5-cl-$enc-nonascii.rsp") -Force
    }
}

foreach ($gnu in @(@('g++', $MingwGxx), @('clang++', $ClangXX))) {
    Invoke-Experiment "$($gnu[0]) response files: backslashes, doubled backslashes, forward slashes, UTF-8" {
        $compiler = Require $gnu[1] $gnu[0]
        $variants = [ordered]@{
            'backslash'        = "-c `"src\plain file.cpp`" -o out/$($gnu[0])-bs.o"
            'double-backslash' = "-c `"src\\plain file.cpp`" -o out/$($gnu[0])-dbs.o"
            'forward'          = "-c `"src/plain file.cpp`" -o out/$($gnu[0])-fw.o"
            'utf8-nonascii'    = "-c `"src/$AE file.cpp`" -o out/$($gnu[0])-ae.o"
            'absolute-backslash' = "-c `"$V5\src\plain file.cpp`" -o `"$V5\out\$($gnu[0])-absbs.o`""
        }
        foreach ($name in $variants.Keys) {
            Set-File (Join-Path $V5 "gnu-$($gnu[0])-$name.rsp") ($variants[$name] + "`n")
            $r = Invoke-Tool $compiler @("@gnu-$($gnu[0])-$name.rsp") -Cwd $V5 -MaxLines 6
            $script:rspRows += ("  {0,-12} {1,-18} exit {2}" -f $gnu[0], $name, $r.Exit)
        }
    }
}
foreach ($arTool in @(@('ar', (Join-Path $MingwBin 'ar.exe')), @('llvm-ar', $LlvmAr))) {
    Invoke-Experiment "$($arTool[0]) response files" {
        $tool = Require $arTool[1] $arTool[0]
        $obj = Join-Path $V5 'out\g++-fw.o'
        Require $obj 'g++-fw.o' | Out-Null
        $variants = [ordered]@{
            'backslash' = "rcs `"out\$($arTool[0])-bs.a`" `"out\g++-fw.o`""
            'forward'   = "rcs `"out/$($arTool[0])-fw.a`" `"out/g++-fw.o`""
            'absolute-backslash' = "rcs `"$V5\out\$($arTool[0])-abs.a`" `"$obj`""
        }
        foreach ($name in $variants.Keys) {
            Set-File (Join-Path $V5 "ar-$($arTool[0])-$name.rsp") ($variants[$name] + "`n")
            $r = Invoke-Tool $tool @("@ar-$($arTool[0])-$name.rsp") -Cwd $V5 -MaxLines 6
            $script:rspRows += ("  {0,-12} {1,-18} exit {2}" -f $arTool[0], $name, $r.Exit)
        }
        Get-ChildItem -LiteralPath (Join-Path $V5 'out') -Filter "$($arTool[0])-*.a" | ForEach-Object { Write-Log "  wrote $($_.Name)" }
    }
}
Invoke-Experiment 'V5 summary' { foreach ($row in $script:rspRows) { Write-Log $row } }

# ---------------------------------------------------------------------------
Start-Section 'V6' '/external:I and /external:W0 under /W4; /imsvc in clang-cl'
# ---------------------------------------------------------------------------
$V6 = New-CleanDir (Join-Path $WorkDir 'v6')
Set-File (Join-Path $V6 'ext dir\ext.h') "#pragma once`ninline int ext_function(int unused_parameter) { int unused_local = 0; return 1; }`n"
Set-File (Join-Path $V6 'main.cpp') "#include <ext.h>`nint main() { return ext_function(0) - 1; }`n"
$v6Rows = @()
$v6Variants = [ordered]@{
    'I'                  = @('/I', 'ext dir')
    'external:I W0'      = @('/external:I', 'ext dir', '/external:W0')
    'external:I only'    = @('/external:I', 'ext dir')
    'external:W0 with I' = @('/I', 'ext dir', '/external:W0')
    'external:anglebrackets W0' = @('/I', 'ext dir', '/external:anglebrackets', '/external:W0')
}
foreach ($name in $v6Variants.Keys) {
    Invoke-Experiment "cl /W4 $name" {
        $r = Invoke-Tool $Cl (@('/nologo', '/W4', '/c', 'main.cpp', '/Foout.obj') + $v6Variants[$name]) -Cwd $V6
        $warnings = @(($r.Out + $r.Err) -split "`r?`n" | Where-Object { $_ -match 'warning [CD]\d+' }).Count
        $script:v6Rows += ("  cl       {0,-28} exit {1} warnings {2}" -f $name, $r.Exit, $warnings)
    }
}
$v6ClangVariants = [ordered]@{
    'I'               = @('/I', 'ext dir')
    'imsvc'           = @('/imsvc', 'ext dir')
    'external:I W0'   = @('/external:I', 'ext dir', '/external:W0')
    'external:I only' = @('/external:I', 'ext dir')
    'isystem'         = @('-isystem', 'ext dir')
}
foreach ($name in $v6ClangVariants.Keys) {
    Invoke-Experiment "clang-cl /W4 $name" {
        $r = Invoke-Tool $ClangCl (@('/nologo', '/W4', '/c', 'main.cpp', '/Foout.obj') + $v6ClangVariants[$name]) -Cwd $V6
        $warnings = @(($r.Out + $r.Err) -split "`r?`n" | Where-Object { $_ -match 'warning' }).Count
        $script:v6Rows += ("  clang-cl {0,-28} exit {1} warnings {2}" -f $name, $r.Exit, $warnings)
    }
}
Invoke-Experiment 'V6 summary' { foreach ($row in $script:v6Rows) { Write-Log $row } }

# ---------------------------------------------------------------------------
Start-Section 'LLVM' 'Which Clang works with the MSVC STL on this machine'
# ---------------------------------------------------------------------------
# The newest MSVC STL refuses Clang versions older than the one Visual Studio
# bundles. The experiments below that include standard headers use the first
# candidate that compiles <vector>, or LLVM with the documented escape hatch.
$VLlvm = New-CleanDir (Join-Path $WorkDir 'llvm')
Set-File (Join-Path $VLlvm 'vec.cpp') "#include <vector>`nint main() { std::vector<int> v{1}; return v[0] - 1; }`n"
$ClangExtra = @()
$clangCandidates = [ordered]@{}
if ($script:VsPath) { $clangCandidates['Visual Studio bundled LLVM'] = Join-Path $script:VsPath 'VC\Tools\Llvm\x64\bin' }
$clangCandidates['LLVM installer'] = $LlvmBin
$chosenClang = $null
foreach ($label in $clangCandidates.Keys) {
    Invoke-Experiment "$label" {
        $bin = $clangCandidates[$label]
        $cc = Require (Join-Path $bin 'clang-cl.exe') "clang-cl in $bin"
        Invoke-Tool $cc @('--version') -MaxLines 2 | Out-Null
        Get-ChildItem -LiteralPath $bin -Filter '*.exe' | Where-Object Name -match '^(clang|clang\+\+|clang-cl|clangd|clang-tidy|clang-format|llvm-ar|llvm-lib|lld-link)\.exe$' |
            ForEach-Object { Write-Log "  has $($_.Name)" }
        $exeName = "/Fe$($label -replace ' ', '-').exe"
        $r = Invoke-Tool $cc @('/nologo', '/EHsc', 'vec.cpp', $exeName) -Cwd $VLlvm -MaxLines 8
        if ($r.Exit -eq 0 -and -not $script:chosenClang) { $script:chosenClang = $bin }
    }
}
Invoke-Experiment 'LLVM installer with _ALLOW_COMPILER_AND_STL_VERSION_MISMATCH' {
    Invoke-Tool $ClangCl @('/nologo', '/EHsc', '/D_ALLOW_COMPILER_AND_STL_VERSION_MISMATCH', 'vec.cpp', '/Femismatch.exe') -Cwd $VLlvm -MaxLines 8 | Out-Null
    if (Test-Path -LiteralPath (Join-Path $VLlvm 'mismatch.exe')) { Invoke-Tool (Join-Path $VLlvm 'mismatch.exe') @() | Out-Null }
}
Invoke-Experiment 'LLVM installer against an older MSVC toolset (vcvars64 -vcvars_ver)' {
    $tools = Join-Path $script:VsPath 'VC\Tools\MSVC'
    $older = Get-ChildItem -LiteralPath $tools -Directory | Sort-Object { [version]$_.Name } -Descending | Select-Object -Skip 1 -First 1
    Write-Log "  older toolset: $($older.Name)"
    $ver = ($older.Name -split '\.')[0..1] -join '.'
    $cmdFile = Join-Path ([System.IO.Path]::GetTempPath()) 'lab-vcvars-older.cmd'
    Set-File $cmdFile "@call `"$(Join-Path $script:VsPath 'VC\Auxiliary\Build\vcvars64.bat')`" -vcvars_ver=$ver >nul 2>&1`r`n@set`r`n"
    $r = Invoke-Tool 'cmd.exe' @('/d', '/c', $cmdFile) -CleanEnvironment -Environment $BaseEnv -MaxLines 0
    $olderEnv = @{}
    foreach ($line in $r.Out -split "`r?`n") { if ($line -match '^([^=]+)=(.*)$') { $olderEnv[$Matches[1]] = $Matches[2] } }
    Write-Log "  VCToolsVersion=$($olderEnv['VCToolsVersion'])"
    Invoke-Tool $ClangCl @('/nologo', '/EHsc', 'vec.cpp', '/Feolder.exe') -Cwd $VLlvm -CleanEnvironment -Environment $olderEnv -MaxLines 8 | Out-Null
}
if ($chosenClang) {
    $ClangCl = Join-Path $chosenClang 'clang-cl.exe'
    $ClangXX = Join-Path $chosenClang 'clang++.exe'
    if (Test-Path -LiteralPath (Join-Path $chosenClang 'llvm-ar.exe')) { $LlvmAr = Join-Path $chosenClang 'llvm-ar.exe' }
} else {
    $ClangExtra = @('-D_ALLOW_COMPILER_AND_STL_VERSION_MISMATCH')
}
Write-Log ''
Write-Log "  Clang used from here on: $ClangCl, $ClangXX, extra arguments: [$($ClangExtra -join ' ')]"

# ---------------------------------------------------------------------------
Start-Section 'V7' 'clang-cl: /clang:-MD /clang:-MF and /sourceDependencies'
# ---------------------------------------------------------------------------
Invoke-Experiment 'clang-cl /clang:-MD /clang:-MF' {
    Invoke-Tool $ClangCl ($V2Common + $ClangExtra + @('src\main.cpp', '/I', 'include dir', '/Foout\cc-md.obj', '/clang:-MD', '/clang:-MFout\cc-md.d')) -Cwd $V2 | Out-Null
    Show-File (Join-Path $V2 'out\cc-md.d') 'v7/clang-cl-MD.d'
}
Invoke-Experiment 'clang-cl /clang:-MMD with absolute paths' {
    Invoke-Tool $ClangCl ($V2Common + $ClangExtra + @("$V2\src\main.cpp", '/I', "$V2\include dir", "/Fo$V2\out\cc-mmd.obj", '/clang:-MMD', "/clang:-MF$V2\out\cc-mmd.d")) -Cwd $V2 | Out-Null
    Show-File (Join-Path $V2 'out\cc-mmd.d') 'v7/clang-cl-MMD-absolute.d'
}
Invoke-Experiment 'clang-cl /sourceDependencies' {
    Invoke-Tool $ClangCl ($V2Common + $ClangExtra + @('src\main.cpp', '/I', 'include dir', '/Foout\cc-sd.obj', '/sourceDependencies', 'out\cc-sd.json')) -Cwd $V2 | Out-Null
    Show-File (Join-Path $V2 'out\cc-sd.json') 'v7/clang-cl-sourceDependencies.json'
}
Invoke-Experiment 'clang-cl /showIncludes' {
    Invoke-Tool $ClangCl ($V2Common + $ClangExtra + @('src\main.cpp', '/I', 'include dir', '/Foout\cc-si.obj', '/showIncludes')) -Cwd $V2 -MaxLines 10 | Out-Null
}

# ---------------------------------------------------------------------------
Start-Section 'V8' 'clang++ (MSVC target) with the GNU driver'
# ---------------------------------------------------------------------------
$V8 = New-CleanDir (Join-Path $WorkDir 'v8')
Set-File (Join-Path $V8 'hello.cpp') "#include <thread>`n#include <cstdio>`nint main() { std::thread t([] { std::puts(`"hello from a thread`"); }); t.join(); return 0; }`n"
Set-File (Join-Path $V8 'lib.cpp') "int from_lib() { return 42; }`n"
Set-File (Join-Path $V8 'main.cpp') "int from_lib();`nint main() { return from_lib() == 42 ? 0 : 1; }`n"

Invoke-Experiment 'target' {
    Invoke-Tool $ClangXX ($ClangExtra + @('-dumpmachine')) | Out-Null
    Invoke-Tool $ClangXX ($ClangExtra + @('-print-target-triple')) | Out-Null
    Invoke-Tool $ClangXX ($ClangExtra + @('-E', '-x', 'c++', '-')) -Stdin $Probe -Save 'v8/clang++-probe' | Out-Null
}
Invoke-Experiment 'compile and link a thread program (-v shows the linker)' {
    Invoke-Tool $ClangXX ($ClangExtra + @('-v', 'hello.cpp', '-o', 'hello-default.exe')) -Cwd $V8 -MaxLines 40 | Out-Null
    if (Test-Path -LiteralPath (Join-Path $V8 'hello-default.exe')) { Invoke-Tool (Join-Path $V8 'hello-default.exe') @() | Out-Null }
}
Invoke-Experiment 'output name without .exe' {
    Invoke-Tool $ClangXX ($ClangExtra + @('hello.cpp', '-o', 'hello-noext')) -Cwd $V8 | Out-Null
    Get-ChildItem -LiteralPath $V8 -Filter 'hello-noext*' | ForEach-Object { Write-Log "  wrote $($_.Name)" }
}
foreach ($flags in @(@('-fms-runtime-lib=dll'), @('-fms-runtime-lib=static'), @('-fms-runtime-lib=dll_dbg'), @())) {
    $label = if ($flags) { $flags -join ' ' } else { 'no runtime flag' }
    Invoke-Experiment "runtime: $label" {
        $obj = "rt-$($label -replace '[^a-z_]', '').o"
        Invoke-Tool $ClangXX ($ClangExtra + @('-c', 'lib.cpp', '-o', $obj) + $flags) -Cwd $V8 | Out-Null
        Get-Directives (Join-Path $V8 $obj)
    }
}
Invoke-Experiment '-pthread' {
    Invoke-Tool $ClangXX ($ClangExtra + @('-pthread', 'hello.cpp', '-o', 'hello-pthread.exe')) -Cwd $V8 | Out-Null
    Invoke-Tool $ClangXX ($ClangExtra + @('-pthread', '-c', 'lib.cpp', '-o', 'pthread.o')) -Cwd $V8 | Out-Null
}
Invoke-Experiment '-static' {
    Invoke-Tool $ClangXX ($ClangExtra + @('-static', 'hello.cpp', '-o', 'hello-static.exe')) -Cwd $V8 | Out-Null
    Invoke-Tool $ClangXX ($ClangExtra + @('-static-libstdc++', '-static-libgcc', 'hello.cpp', '-o', 'hello-static-libs.exe')) -Cwd $V8 | Out-Null
}
Invoke-Experiment 'depfile from clang++ -MD -MF' {
    Invoke-Tool $ClangXX ($ClangExtra + @('-c', "$V2\src\main.cpp", '-I', "$V2\include dir", '-o', "$V8\dep.o", '-MD', '-MF', "$V8\dep.d")) -Cwd $V8 | Out-Null
    Show-File (Join-Path $V8 'dep.d') 'v8/clang++-absolute.d'
    Invoke-Tool $ClangXX ($ClangExtra + @('-c', 'src/main.cpp', '-I', 'include dir', '-o', 'out/clangxx-rel.o', '-MD', '-MF', 'out/clangxx-rel.d')) -Cwd $V2 | Out-Null
    Show-File (Join-Path $V2 'out\clangxx-rel.d') 'v8/clang++-relative.d'
}
Invoke-Experiment 'llvm-ar archive linked by link.exe' {
    Invoke-Tool $ClangXX ($ClangExtra + @('-c', 'lib.cpp', '-o', 'lib.o')) -Cwd $V8 | Out-Null
    Invoke-Tool $LlvmAr @('rcs', 'fromllvm.lib', 'lib.o') -Cwd $V8 | Out-Null
    Invoke-Tool $LibExe @('/nologo', '/LIST', 'fromllvm.lib') -Cwd $V8 | Out-Null
    Invoke-Tool $Cl @('/nologo', '/c', 'main.cpp', '/Fomain.obj') -Cwd $V8 | Out-Null
    Invoke-Tool $LinkExe @('/nologo', 'main.obj', 'fromllvm.lib', '/OUT:llvmar.exe') -Cwd $V8 | Out-Null
    Invoke-Tool (Join-Path $V8 'llvmar.exe') @() | Out-Null
    Invoke-Tool $LlvmAr @('rcs', 'libfromllvm.a', 'lib.o') -Cwd $V8 | Out-Null
    Invoke-Tool $ClangXX ($ClangExtra + @('main.cpp', 'libfromllvm.a', '-o', 'llvmar-clang.exe')) -Cwd $V8 | Out-Null
}
Invoke-Experiment 'clang++ without the vcvars64 environment' {
    Invoke-Tool $ClangXX ($ClangExtra + @('hello.cpp', '-o', 'hello-noenv.exe')) -Cwd $V8 -CleanEnvironment -Environment $BaseEnv | Out-Null
    Invoke-Tool $ClangCl ($ClangExtra + @('/nologo', 'hello.cpp', '/Fehello-clangcl-noenv.exe')) -Cwd $V8 -CleanEnvironment -Environment $BaseEnv | Out-Null
}

# ---------------------------------------------------------------------------
Start-Section 'V9' 'MinGW GCC: -pthread, -static, .exe, depfiles, stdin probe'
# ---------------------------------------------------------------------------
$V9 = New-CleanDir (Join-Path $WorkDir 'v9')
Set-File (Join-Path $V9 'hello.cpp') "#include <thread>`n#include <cstdio>`nint main() { std::thread t([] { std::puts(`"hello from a thread`"); }); t.join(); return 0; }`n"
Set-File (Join-Path $V9 'src dir\main.cpp') "#include `"local.h`"`n#include <dep.h>`n#include <hash.h>`nint main() { return local() + dep() + hash(); }`n"
Set-File (Join-Path $V9 'src dir\local.h') "#pragma once`ninline int local() { return 0; }`n"
Set-File (Join-Path $V9 'inc dir\dep.h') "#pragma once`ninline int dep() { return 0; }`n"
Set-File (Join-Path $V9 'hash#dir\hash.h') "#pragma once`ninline int hash() { return 0; }`n"

$Gnus = [ordered]@{}
foreach ($path in @($MingwGxx, 'C:\Strawberry\c\bin\g++.exe', 'C:\msys64\mingw64\bin\g++.exe', 'C:\msys64\ucrt64\bin\g++.exe', 'C:\msys64\clang64\bin\clang++.exe')) {
    if (Test-Path -LiteralPath $path) { $Gnus[$path] = $true }
}
$onPath = Find-Tool 'g++'
if ($onPath) { $Gnus[$onPath] = $true }
Write-Log "  GNU-driver compilers found: $($Gnus.Keys -join '; ')"

$gnuIndex = 0
foreach ($gxx in $Gnus.Keys) {
    $gnuIndex++
    $tag = "gnu$gnuIndex"
    $out = New-CleanDir (Join-Path $V9 $tag)
    Invoke-Experiment "$gxx ($tag): probe from a pipe" {
        Write-Log "  $tag is $gxx"
        Invoke-Tool $gxx @('-E', '-x', 'c++', '-') -Stdin $Probe -Save "v9/$tag-probe" -MaxLines 30 | Out-Null
        Invoke-Tool $gxx @('-std=c++23', '-E', '-x', 'c++', '-') -Stdin '' -MaxLines 4 | Out-Null
    }
    Invoke-Experiment "$tag -o without .exe" {
        Invoke-Tool $gxx @('hello.cpp', '-o', "$tag\hello") -Cwd $V9 | Out-Null
        Get-ChildItem -LiteralPath $out -Filter 'hello*' | ForEach-Object { Write-Log "  wrote $($_.Name)" }
    }
    foreach ($variant in @(@('default'), @('pthread', '-pthread'), @('static', '-static'), @('static-libs', '-static-libstdc++', '-static-libgcc'))) {
        Invoke-Experiment "$tag link $($variant[0])" {
            $exe = Join-Path $out "hello-$($variant[0]).exe"
            $flags = @($variant | Select-Object -Skip 1)
            Invoke-Tool $gxx (@('hello.cpp', '-o', $exe) + $flags) -Cwd $V9 | Out-Null
            if (Test-Path -LiteralPath $exe) {
                Get-DllNames $exe
                Invoke-Tool $exe @() | Out-Null
                Invoke-Tool $exe @() -CleanEnvironment -Environment @{ SystemRoot = $env:SystemRoot; PATH = 'C:\Windows\System32' } | Out-Null
            }
        }
    }
    Invoke-Experiment "$tag depfiles" {
        Invoke-Tool $gxx @('-c', "$V9\src dir\main.cpp", '-I', "$V9\inc dir", '-I', "$V9\hash#dir", '-o', "$out\abs.o", '-MD', '-MF', "$out\abs.d") -Cwd $V9 | Out-Null
        Show-File (Join-Path $out 'abs.d') "v9/$tag-absolute-backslash.d"
        $fw = $V9 -replace '\\', '/'
        Invoke-Tool $gxx @('-c', "$fw/src dir/main.cpp", '-I', "$fw/inc dir", '-I', "$fw/hash#dir", '-o', "$fw/$tag/fw.o", '-MD', '-MF', "$fw/$tag/fw.d") -Cwd $V9 | Out-Null
        Show-File (Join-Path $out 'fw.d') "v9/$tag-absolute-forward.d"
        Invoke-Tool $gxx @('-c', 'src dir/main.cpp', '-I', 'inc dir', '-I', 'hash#dir', '-o', "$tag/rel.o", '-MD', '-MF', "$tag/rel.d") -Cwd $V9 | Out-Null
        Show-File (Join-Path $out 'rel.d') "v9/$tag-relative.d"
    }
}
Invoke-Experiment 'MSYS2 package manager' {
    if (Test-Path 'C:\msys64\usr\bin\pacman.exe') {
        Invoke-Tool 'C:\msys64\usr\bin\pacman.exe' @('-Q') -MaxLines 400 -Save 'v9/msys2-packages' | Out-Null
    } else { Write-Log '  no pacman' }
}

# ---------------------------------------------------------------------------
Start-Section 'V10' 'CMake: generators, Ninja, CMP0091, find-root, fmt 10.2.1'
# ---------------------------------------------------------------------------
$V10 = New-CleanDir (Join-Path $WorkDir 'v10')
Invoke-Experiment 'cmake version and default generator' {
    Invoke-Tool $Cmake @('--version') | Out-Null
    $r = Invoke-Tool $Cmake @('--help') -MaxLines 0
    $gens = $r.Out -split "`r?`n" | Where-Object { $_ -match '^\*? +(Ninja|NMake|MinGW|Visual Studio|Unix)' }
    foreach ($g in $gens) { Write-Log "  $g" }
    Write-Log "  ninja: $Ninja"
    if ($Ninja) { Invoke-Tool $Ninja @('--version') | Out-Null }
    Write-Log "  CMAKE_GENERATOR in the environment: '$env:CMAKE_GENERATOR'"
}

function ConvertTo-CMakePath([string]$Path) { $Path -replace '\\', '/' }
$NinjaArg = if ($Ninja) { @('-G', 'Ninja', "-DCMAKE_MAKE_PROGRAM=$(ConvertTo-CMakePath $Ninja)") } else { @('-G', 'NMake Makefiles') }

Set-File (Join-Path $V10 'rt-old\CMakeLists.txt') "cmake_minimum_required(VERSION 3.10)`nproject(rt CXX)`nadd_executable(rt main.cpp)`n"
Set-File (Join-Path $V10 'rt-new\CMakeLists.txt') "cmake_minimum_required(VERSION 3.15)`nproject(rt CXX)`nadd_executable(rt main.cpp)`n"
Set-File (Join-Path $V10 'rt-old\main.cpp') "int main() { return 0; }`n"
Set-File (Join-Path $V10 'rt-new\main.cpp') "int main() { return 0; }`n"
$clFw = ConvertTo-CMakePath $Cl
$common = "set(CMAKE_C_COMPILER `"$clFw`")`nset(CMAKE_CXX_COMPILER `"$clFw`")`nset(CMAKE_CXX_FLAGS_RELEASE `"/O2 /DNDEBUG`" CACHE STRING `"`")`nset(CMAKE_C_FLAGS_RELEASE `"/O2 /DNDEBUG`" CACHE STRING `"`")`n"
$rtVariants = [ordered]@{
    'policy+flag MT'        = "set(CMAKE_POLICY_DEFAULT_CMP0091 NEW)`nset(CMAKE_MSVC_RUNTIME_LIBRARY MultiThreaded)`nset(CMAKE_CXX_FLAGS_INIT `"/EHsc /MT`")`n"
    'policy only MT'        = "set(CMAKE_POLICY_DEFAULT_CMP0091 NEW)`nset(CMAKE_MSVC_RUNTIME_LIBRARY MultiThreaded)`nset(CMAKE_CXX_FLAGS_INIT `"/EHsc`")`n"
    'flag only MT'          = "set(CMAKE_CXX_FLAGS_INIT `"/EHsc /MT`")`n"
    'policy MT + flag MD'   = "set(CMAKE_POLICY_DEFAULT_CMP0091 NEW)`nset(CMAKE_MSVC_RUNTIME_LIBRARY MultiThreaded)`nset(CMAKE_CXX_FLAGS_INIT `"/EHsc /MD`")`n"
    'policy+flag MD'        = "set(CMAKE_POLICY_DEFAULT_CMP0091 NEW)`nset(CMAKE_MSVC_RUNTIME_LIBRARY MultiThreadedDLL)`nset(CMAKE_CXX_FLAGS_INIT `"/EHsc /MD`")`n"
    'nothing'               = ''
    'cmdline policy+flag MT' = "set(CMAKE_MSVC_RUNTIME_LIBRARY MultiThreaded)`nset(CMAKE_CXX_FLAGS_INIT `"/EHsc /MT`")`n"
}
# Given on the command line instead of in the toolchain file.
$rtCommandLine = @{ 'cmdline policy+flag MT' = @('-DCMAKE_POLICY_DEFAULT_CMP0091=NEW') }
$rtRows = @()
$rtIndex = 0
foreach ($name in $rtVariants.Keys) {
    $rtIndex++
    foreach ($proj in @('rt-old', 'rt-new')) {
        Invoke-Experiment "runtime $name, $proj" {
            $tc = Join-Path $V10 "rt-tc-$rtIndex.cmake"
            Set-File $tc ($common + $rtVariants[$name])
            $build = New-CleanDir (Join-Path $V10 "build-$proj-$rtIndex")
            $cfg = Invoke-Tool $Cmake (@('-S', (Join-Path $V10 $proj), '-B', $build, "-DCMAKE_TOOLCHAIN_FILE=$(ConvertTo-CMakePath $tc)", '-DCMAKE_BUILD_TYPE=Release', '-DCMAKE_EXPORT_COMPILE_COMMANDS=ON') + $NinjaArg + @($rtCommandLine[$name])) -MaxLines 6
            $b = Invoke-Tool $Cmake @('--build', $build, '-v') -MaxLines 20
            $text = $cfg.Out + $cfg.Err + $b.Out + $b.Err
            $compileLine = ($b.Out -split "`r?`n" | Where-Object { $_ -match 'main\.cpp' -and $_ -match '/c|-c' } | Select-Object -First 1)
            $runtimes = ([regex]::Matches("$compileLine", '[-/]M[TD]d?\b') | ForEach-Object Value) -join ' '
            $d9025 = @($text -split "`r?`n" | Where-Object { $_ -match 'D9025' }).Count
            $script:rtRows += ("  {0,-22} {1,-7} configure {2} build {3} runtime flags on the compile line: [{4}] D9025 warnings: {5}" -f $name, $proj, $cfg.Exit, $b.Exit, $runtimes, $d9025)
            $exe = Join-Path $build 'rt.exe'
            if (Test-Path -LiteralPath $exe) {
                $deps = Invoke-Tool 'dumpbin.exe' @('/nologo', '/dependents', $exe) -MaxLines 0
                $dlls = ($deps.Out -split "`r?`n" | Where-Object { $_ -match '\.dll' } | ForEach-Object { $_.Trim() }) -join ', '
                $script:rtRows += "      rt.exe imports: $dlls"
            }
        }
    }
}
Invoke-Experiment 'CMP0091 summary' { foreach ($row in $script:rtRows) { Write-Log $row } }

Invoke-Experiment 'find-root with drive-letter prefixes' {
    $prefix = Join-Path $V10 'deps prefix'
    Set-File (Join-Path $prefix 'lib\cmake\foo\foo-config.cmake') "if(NOT TARGET foo::foo)`n  add_library(foo::foo INTERFACE IMPORTED)`nendif()`nset(foo_LAB_FOUND_AT `"`${CMAKE_CURRENT_LIST_FILE}`")`n"
    Set-File (Join-Path $prefix 'include\foo.h') "#pragma once`n"
    Invoke-Tool $Cl @('/nologo', '/c', (Join-Path $V10 'rt-old\main.cpp'), "/Fo$prefix\foo.obj") | Out-Null
    New-Item -ItemType Directory -Force -Path (Join-Path $prefix 'lib') | Out-Null
    Invoke-Tool $LibExe @('/nologo', "$prefix\foo.obj", "/OUT:$prefix\lib\foo.lib") | Out-Null
    Set-File (Join-Path $V10 'consumer\CMakeLists.txt') @'
cmake_minimum_required(VERSION 3.15)
project(consumer CXX)
find_package(foo)
message(STATUS "LAB foo_FOUND=${foo_FOUND} foo_DIR=${foo_DIR} config=${foo_LAB_FOUND_AT}")
find_library(FOO_LIB foo)
message(STATUS "LAB FOO_LIB=${FOO_LIB}")
find_path(FOO_INC foo.h)
message(STATUS "LAB FOO_INC=${FOO_INC}")
find_program(LAB_CMD cmd)
message(STATUS "LAB find_program(cmd)=${LAB_CMD}")
'@
    $fw = ConvertTo-CMakePath $prefix
    $bs = $prefix -replace '\\', '\\'
    foreach ($spelling in @(@('forward', $fw), @('escaped-backslash', $bs))) {
        $tc = Join-Path $V10 "find-$($spelling[0]).cmake"
        $text = $common + "set(CMAKE_PREFIX_PATH `"$($spelling[1])`")`nset(CMAKE_FIND_ROOT_PATH `"$($spelling[1])`")`n"
        foreach ($kind in @('PACKAGE', 'LIBRARY', 'INCLUDE')) { $text += "set(CMAKE_FIND_ROOT_PATH_MODE_$kind ONLY CACHE STRING `"`")`n" }
        $text += "set(CMAKE_FIND_PACKAGE_PREFER_CONFIG ON CACHE BOOL `"`")`n"
        Set-File $tc $text
        Show-File $tc "v10/find-root-$($spelling[0]).cmake"
        $build = New-CleanDir (Join-Path $V10 "build-find-$($spelling[0])")
        $r = Invoke-Tool $Cmake (@('-S', (Join-Path $V10 'consumer'), '-B', $build, "-DCMAKE_TOOLCHAIN_FILE=$(ConvertTo-CMakePath $tc)") + $NinjaArg) -MaxLines 0
        foreach ($line in ($r.Out + $r.Err) -split "`r?`n" | Where-Object { $_ -match 'LAB|Error|error' }) { Write-Log "  $($spelling[0]): $line" }
    }
}

function New-FmtToolchain([string]$Path, [string]$Cxx, [string]$Cc, [string]$Ar, [string]$Extra) {
    $text = "set(CMAKE_C_COMPILER `"$(ConvertTo-CMakePath $Cc)`")`nset(CMAKE_CXX_COMPILER `"$(ConvertTo-CMakePath $Cxx)`")`n"
    $text += "set(CMAKE_AR `"$(ConvertTo-CMakePath $Ar)`" CACHE FILEPATH `"`")`n"
    $text += "set(CMAKE_CXX_STANDARD 17)`nset(CMAKE_CXX_STANDARD_REQUIRED ON)`nset(CMAKE_CXX_EXTENSIONS OFF)`n"
    $text += "set(CMAKE_INSTALL_LIBDIR lib CACHE STRING `"`")`nset(BUILD_SHARED_LIBS OFF CACHE BOOL `"`")`nset(BUILD_TESTING OFF CACHE BOOL `"`")`n"
    $text += $Extra
    Set-File $Path $text
}
$fmtSrc = Join-Path $V10 'fmt'
Invoke-Experiment 'fetch fmt 10.2.1' {
    Invoke-Tool $Git @('-c', 'advice.detachedHead=false', 'clone', '--quiet', '--depth', '1', '--branch', '10.2.1', 'https://github.com/fmtlib/fmt.git', $fmtSrc) | Out-Null
}
$fmtVariants = [ordered]@{
    'cl' = @($Cl, $Cl, $LibExe, "set(CMAKE_CXX_FLAGS_INIT `"/std:c++17 /EHsc /utf-8 /MD`")`nset(CMAKE_POLICY_DEFAULT_CMP0091 NEW)`nset(CMAKE_MSVC_RUNTIME_LIBRARY MultiThreadedDLL)`nset(CMAKE_CXX_FLAGS_RELEASE `"/O2 /DNDEBUG`" CACHE STRING `"`")`nset(CMAKE_C_FLAGS_RELEASE `"/O2 /DNDEBUG`" CACHE STRING `"`")`n")
    'clang-cl' = @($ClangCl, $ClangCl, (Join-Path (Split-Path $ClangCl) 'llvm-lib.exe'), "set(CMAKE_CXX_FLAGS_INIT `"/std:c++17 /EHsc /utf-8 /MD $ClangExtra`")`nset(CMAKE_POLICY_DEFAULT_CMP0091 NEW)`nset(CMAKE_MSVC_RUNTIME_LIBRARY MultiThreadedDLL)`n")
    'clang++' = @($ClangXX, (Join-Path (Split-Path $ClangXX) 'clang.exe'), $LlvmAr, "set(CMAKE_CXX_FLAGS `"-std=c++17 $ClangExtra`" CACHE STRING `"`")`n")
    'mingw-g++' = @($MingwGxx, (Join-Path $MingwBin 'gcc.exe'), (Join-Path $MingwBin 'ar.exe'), "set(CMAKE_CXX_FLAGS `"-std=c++17`" CACHE STRING `"`")`n")
}
foreach ($name in $fmtVariants.Keys) {
    Invoke-Experiment "fmt 10.2.1 with $name" {
        Require (Join-Path $fmtSrc 'CMakeLists.txt') 'fmt sources' | Out-Null
        $v = $fmtVariants[$name]
        $tc = Join-Path $V10 "fmt-$name.cmake"
        New-FmtToolchain $tc $v[0] $v[1] $v[2] $v[3]
        $build = New-CleanDir (Join-Path $V10 "build-fmt-$name")
        $prefix = Join-Path $V10 "prefix-fmt-$name"
        Invoke-Tool $Cmake (@('-S', $fmtSrc, '-B', $build, "-DCMAKE_TOOLCHAIN_FILE=$(ConvertTo-CMakePath $tc)", "-DCMAKE_INSTALL_PREFIX=$(ConvertTo-CMakePath $prefix)", '-DCMAKE_BUILD_TYPE=Release', '-DFMT_TEST=OFF', '-DFMT_DOC=OFF') + $NinjaArg) -MaxLines 15 | Out-Null
        Invoke-Tool $Cmake @('--build', $build, '--target', 'install', '--config', 'Release') -MaxLines 15 | Out-Null
        if (Test-Path -LiteralPath $prefix) {
            Get-ChildItem -LiteralPath $prefix -Recurse -File | Where-Object { $_.FullName -notmatch '\\include\\' } |
                ForEach-Object { Write-Log "  installed $($_.FullName.Substring($prefix.Length))" }
        }
    }
}

# ---------------------------------------------------------------------------
Start-Section 'V11' 'The built-in googletest archives with cl (and MinGW g++)'
# ---------------------------------------------------------------------------
$V11 = New-CleanDir (Join-Path $WorkDir 'v11')
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$TestSource = @'
#include <gtest/gtest.h>
#include <gmock/gmock.h>
struct Calc { virtual ~Calc() {} virtual int add(int a, int b) = 0; };
struct MockCalc : Calc { MOCK_METHOD2(add, int(int, int)); };
TEST(Lab, Adds) { EXPECT_EQ(2, 1 + 1); }
TEST(Lab, Mocks) {
    MockCalc calc;
    EXPECT_CALL(calc, add(1, 2)).WillOnce(::testing::Return(3));
    EXPECT_EQ(3, calc.add(1, 2));
}
'@
$gtRows = @()
foreach ($archive in Get-ChildItem -LiteralPath (Join-Path $RepoRoot 'crates\fracht-ops\builtin') -Filter 'googletest-*.fracht' | Sort-Object Name) {
    $version = $archive.BaseName -replace '^googletest-', ''
    $root = New-CleanDir (Join-Path $V11 $version)
    $manifest = ''
    Invoke-Experiment "googletest ${version}: unpack" {
        Invoke-Tool 'tar.exe' @('-xzf', $archive.FullName, '-C', $root) | Out-Null
        $script:manifest = [System.IO.File]::ReadAllText((Join-Path $root 'Fracht.toml'))
        Write-Block 'toml' $script:manifest 30
        Set-File (Join-Path $root 'lab_test.cpp') $TestSource
    }
    $cxxStd = if ($script:manifest -match 'cxx-std = "(\d+)"') { $Matches[1] } else { '14' }
    $defines = @()
    if ($script:manifest -match 'defines = \[([^\]]*)\]') { $defines = @([regex]::Matches($Matches[1], '"([^"]+)"') | ForEach-Object { $_.Groups[1].Value }) }
    $clStd = switch ($cxxStd) { '17' { '/std:c++17' } '20' { '/std:c++20' } default { '/std:c++14' } }
    $sources = @('googletest/src/gtest-all.cc', 'googlemock/src/gmock-all.cc', 'googlemock/src/gmock_main.cc')
    $includes = @('/I', 'googletest/include', '/I', 'googlemock/include', '/I', 'googletest', '/I', 'googlemock')
    $clVariants = [ordered]@{
        'zc'   = @{ Zc = $true; Defines = $defines }
        'nozc' = @{ Zc = $false; Defines = $defines }
    }
    if ($defines.Count -gt 0) {
        $clVariants['zc-without-exported-defines'] = @{ Zc = $true; Defines = @() }
        $clVariants['zc-own-tr1-tuple'] = @{ Zc = $true; Defines = @($defines) + @('GTEST_USE_OWN_TR1_TUPLE=1') }
        $clVariants['zc-stl-tr1'] = @{ Zc = $true; Defines = @($defines) + @('_HAS_TR1_NAMESPACE=1', '_SILENCE_TR1_NAMESPACE_DEPRECATION_WARNING') }
    }
    foreach ($tag in $clVariants.Keys) {
        $zc = $clVariants[$tag].Zc
        $variantDefines = @($clVariants[$tag].Defines)
        Invoke-Experiment "googletest $version with cl $clStd, variant $tag, defines [$($variantDefines -join ' ')]" {
            $obj = New-CleanDir (Join-Path $root "obj-$tag")
            $common = @('/nologo', '/utf-8', '/EHsc', '/TP', $clStd, '/MD', '/Od', '/Z7') + @(if ($zc) { '/Zc:__cplusplus' }) + @($variantDefines | ForEach-Object { "/D$_" })
            $ok = $true
            foreach ($src in $sources) {
                $r = Invoke-Tool $Cl ($common + @('/w') + $includes + @('/c', $src, "/Fo$obj\$([IO.Path]::GetFileNameWithoutExtension($src)).obj")) -Cwd $root -MaxLines 12
                if ($r.Exit -ne 0) { $ok = $false }
            }
            $r = Invoke-Tool $Cl ($common + @('/W4', '/external:I', 'googletest/include', '/external:I', 'googlemock/include', '/external:W0', '/c', 'lab_test.cpp', "/Fo$obj\lab_test.obj")) -Cwd $root -MaxLines 12
            if ($r.Exit -ne 0) { $ok = $false }
            $objs = Get-ChildItem -LiteralPath $obj -Filter '*.obj' | Where-Object Name -ne 'lab_test.obj' | ForEach-Object FullName
            Invoke-Tool $LibExe (@('/nologo', "/OUT:$obj\googletest.lib") + $objs) -MaxLines 10 | Out-Null
            $exe = "$obj\lab_test.exe"
            # main() is in gmock_main.obj inside the library; link.exe cannot infer the subsystem from that.
            $l = Invoke-Tool $LinkExe @('/nologo', '/DEBUG', '/INCREMENTAL:NO', "/OUT:$exe", "$obj\lab_test.obj", "$obj\googletest.lib") -MaxLines 6
            $l2 = Invoke-Tool $LinkExe @('/nologo', '/DEBUG', '/INCREMENTAL:NO', '/SUBSYSTEM:CONSOLE', "/OUT:$exe", "$obj\lab_test.obj", "$obj\googletest.lib") -MaxLines 6
            $run = if (Test-Path -LiteralPath $exe) { (Invoke-Tool $exe @() -MaxLines 30).Exit } else { 'n/a' }
            $script:gtRows += ("  {0,-7} cl {1,-11} {2,-28} compiled {3,-5} link {4} link /SUBSYSTEM:CONSOLE {5} run {6}" -f $version, $clStd, $tag, $ok, $l.Exit, $l2.Exit, $run)
        }
    }
    Invoke-Experiment "googletest $version with MinGW g++ -std=c++$cxxStd -pthread" {
        $gxx = Require $MingwGxx 'MinGW g++'
        $obj = New-CleanDir (Join-Path $root 'obj-mingw')
        $gnuStd = if ($cxxStd -eq '98') { '-std=c++98' } else { "-std=c++$cxxStd" }
        $common = @($gnuStd, '-pthread', '-O0') + @($defines | ForEach-Object { "-D$_" })
        $gnuIncludes = @('-isystem', 'googletest/include', '-isystem', 'googlemock/include', '-I', 'googletest', '-I', 'googlemock')
        $ok = $true
        foreach ($src in $sources) {
            $r = Invoke-Tool $gxx ($common + @('-w') + $gnuIncludes + @('-c', $src, '-o', "$obj\$([IO.Path]::GetFileNameWithoutExtension($src)).o")) -Cwd $root -MaxLines 30
            if ($r.Exit -ne 0) { $ok = $false }
        }
        $r = Invoke-Tool $gxx ($common + @('-Wall', '-Wextra') + $gnuIncludes + @('-c', 'lab_test.cpp', '-o', "$obj\lab_test.o")) -Cwd $root -MaxLines 30
        if ($r.Exit -ne 0) { $ok = $false }
        $objs = Get-ChildItem -LiteralPath $obj -Filter '*.o' | Where-Object Name -ne 'lab_test.o' | ForEach-Object FullName
        Invoke-Tool (Join-Path $MingwBin 'ar.exe') (@('rcs', "$obj\libgoogletest.a") + $objs) | Out-Null
        $exe = "$obj\lab_test.exe"
        $l = Invoke-Tool $gxx @("$obj\lab_test.o", "$obj\libgoogletest.a", '-pthread', '-static', '-o', $exe) -MaxLines 20
        $run = if (Test-Path -LiteralPath $exe) { (Invoke-Tool $exe @() -MaxLines 30).Exit } else { 'n/a' }
        $script:gtRows += ("  {0,-7} mingw {1,-12} compiled {2,-5} link {3} run {4}" -f $version, $gnuStd, $ok, $l.Exit, $run)
    }
}
Invoke-Experiment 'V11 summary' { foreach ($row in $script:gtRows) { Write-Log $row } }

# ---------------------------------------------------------------------------
Start-Section 'HELPER' 'Build a Rust helper for V12 to V15'
# ---------------------------------------------------------------------------
$HelperDir = New-CleanDir (Join-Path $WorkDir 'labhelper')
$Helper = $null
Invoke-Experiment 'cargo build of the helper' {
    Set-File (Join-Path $HelperDir 'Cargo.toml') @'
[package]
name = "labhelper"
version = "0.0.0"
edition = "2021"

[dependencies]
find-msvc-tools = "=0.1.18"

[workspace]
'@
    Set-File (Join-Path $HelperDir 'src\main.rs') @'
use std::env;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::process::Command;
use std::time::Duration;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let rest = if args.is_empty() { &args[..] } else { &args[1..] };
    match args.first().map(String::as_str).unwrap_or("") {
        "hello" => println!("labhelper running as {:?}", env::current_exe()),
        "spawn" => spawn(&rest[0]),
        "lock-hold" => lock_hold(&rest[0], rest[1].parse().unwrap_or(60)),
        "lock-probe" => lock_probe(&rest[0]),
        "net" => net(),
        "clean-run" => clean_run(rest),
        "find-msvc" => find_msvc(),
        "with-msvc-env" => with_msvc_env(rest),
        other => {
            eprintln!("unknown command {other:?}");
            std::process::exit(2);
        }
    }
}

fn report<T, E: std::fmt::Display>(what: &str, result: &Result<T, E>) {
    match result {
        Ok(_) => println!("{what}: ok"),
        Err(e) => println!("{what}: error: {e}"),
    }
}

fn spawn(program: &str) {
    match Command::new(program).arg("hello").output() {
        Ok(out) => println!(
            "spawn {program:?}: started, {}, stdout {:?}",
            out.status,
            String::from_utf8_lossy(&out.stdout).trim()
        ),
        Err(e) => println!("spawn {program:?}: error: {e}"),
    }
}

fn lock_hold(path: &str, seconds: u64) {
    let mut file = File::create(path).expect("create");
    file.write_all(b"held\n").expect("write");
    file.lock().expect("lock");
    println!("holding");
    std::io::stdout().flush().ok();
    std::thread::sleep(Duration::from_secs(seconds));
}

fn lock_probe(path: &str) {
    let len = || std::fs::metadata(path).map(|m| m.len().to_string()).unwrap_or_else(|e| e.to_string());
    println!("length before: {}", len());
    let created = File::create(path);
    report("File::create", &created);
    if let Ok(file) = &created {
        report("try_lock after File::create", &file.try_lock());
    }
    println!("length after File::create: {}", len());
    let opened = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path);
    report("OpenOptions read+write+create without truncate", &opened);
    if let Ok(file) = &opened {
        report("try_lock after open without truncate", &file.try_lock());
    }
    report("fs::read", &std::fs::read(path));
    report("fs::write", &std::fs::write(path, b"x"));
    println!("length at the end: {}", len());
}

fn net() {
    match TcpListener::bind("127.0.0.1:0") {
        Ok(listener) => {
            println!("bind 127.0.0.1:0: ok");
            if let Ok(addr) = listener.local_addr() {
                report("connect to own listener", &TcpStream::connect(addr));
            }
        }
        Err(e) => println!("bind 127.0.0.1:0: error: {e}"),
    }
    match "github.com:443".to_socket_addrs() {
        Ok(mut addrs) => {
            let first = addrs.next();
            println!("resolve github.com: ok {first:?}");
            if let Some(addr) = first {
                report("connect github.com:443", &TcpStream::connect_timeout(&addr, Duration::from_secs(10)));
            }
        }
        Err(e) => println!("resolve github.com: error: {e}"),
    }
}

fn clean_run(args: &[String]) {
    let split = args.iter().position(|a| a == "--").expect("--");
    let mut command = Command::new(&args[split + 1]);
    command.env_clear().args(&args[split + 2..]);
    for pair in &args[..split] {
        let (key, value) = pair.split_once('=').expect("KEY=VALUE");
        command.env(key, value);
    }
    match command.output() {
        Ok(out) => {
            println!("status: {}", out.status);
            for (name, bytes) in [("stdout", &out.stdout), ("stderr", &out.stderr)] {
                for line in String::from_utf8_lossy(bytes).lines().take(30) {
                    println!("{name}| {line}");
                }
            }
        }
        Err(e) => println!("spawn error: {e}"),
    }
}

fn find_msvc() {
    for tool in ["cl.exe", "link.exe", "lib.exe", "rc.exe", "mt.exe", "nmake.exe"] {
        match find_msvc_tools::find_tool("x86_64-pc-windows-msvc", tool) {
            Some(found) => {
                println!("{tool}: {}", found.path().display());
                if tool == "cl.exe" {
                    for (key, value) in found.env() {
                        println!("  env {}={}", key.to_string_lossy(), value.to_string_lossy());
                    }
                }
            }
            None => println!("{tool}: not found"),
        }
    }
}

fn with_msvc_env(args: &[String]) {
    let start = args.iter().position(|a| a == "--").map_or(0, |p| p + 1);
    let tool = find_msvc_tools::find_tool("x86_64-pc-windows-msvc", "cl.exe").expect("cl.exe");
    let mut command = Command::new(&args[start]);
    command.args(&args[start + 1..]);
    for (key, value) in tool.env() {
        command.env(key, value);
    }
    println!("with-msvc-env: {:?}", command.status());
}
'@
    $r = Invoke-Tool 'cargo' @('build', '--quiet', '--manifest-path', (Join-Path $HelperDir 'Cargo.toml')) -Cwd $HelperDir -CleanEnvironment -Environment $BaseEnv -MaxLines 40
    $script:Helper = Require (Join-Path $HelperDir 'target\debug\labhelper.exe') 'labhelper.exe'
}

# ---------------------------------------------------------------------------
Start-Section 'V5b' 'Longest command line that starts a process'
# ---------------------------------------------------------------------------
Invoke-Experiment 'command lines of 32766 to 32768 characters' {
    # .NET quotes the program path, then joins the arguments with spaces.
    $fixed = $Helper.Length + 2 + 1 + 'hello'.Length + 1
    foreach ($total in @(32766, 32767, 32768)) {
        $filler = 'x' * ($total - $fixed)
        try {
            $r = Invoke-Tool $Helper @('hello', $filler) -MaxLines 0
            Write-Log "  command line of $total characters (without the terminating NUL): started, exit $($r.Exit)"
        } catch {
            Write-Log "  command line of $total characters (without the terminating NUL): $($_.Exception.Message)"
        }
    }
}

# ---------------------------------------------------------------------------
Start-Section 'V12' 'Does Command start a program file without .exe?'
# ---------------------------------------------------------------------------
Invoke-Experiment 'spawn variants' {
    $dir = New-CleanDir (Join-Path $WorkDir 'v12')
    Copy-Item -LiteralPath $Helper -Destination (Join-Path $dir 'prog')
    Copy-Item -LiteralPath $Helper -Destination (Join-Path $dir 'withexe.exe')
    Copy-Item -LiteralPath $Helper -Destination (Join-Path $dir 'other.bin')
    foreach ($target in @("$dir\prog", "$dir\withexe", "$dir\withexe.exe", "$dir\other.bin", (($dir -replace '\\', '/') + '/prog'), 'prog', '.\prog')) {
        Invoke-Tool $Helper @('spawn', $target) -Cwd $dir | Out-Null
    }
}

# ---------------------------------------------------------------------------
Start-Section 'V13' 'File::create on a .lock that another process holds locked'
# ---------------------------------------------------------------------------
Invoke-Experiment 'lock probe' {
    $dir = New-CleanDir (Join-Path $WorkDir 'v13')
    $lock = Join-Path $dir '.lock'
    $psi = [System.Diagnostics.ProcessStartInfo]::new($Helper)
    $psi.ArgumentList.Add('lock-hold'); $psi.ArgumentList.Add($lock); $psi.ArgumentList.Add('60')
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $holder = [System.Diagnostics.Process]::Start($psi)
    $first = $holder.StandardOutput.ReadLine()
    Write-Log "  holder says: $first"
    Invoke-Tool $Helper @('lock-probe', $lock) | Out-Null
    $holder.Kill()
    $holder.WaitForExit()
    Write-Log '  holder stopped; probe again'
    Invoke-Tool $Helper @('lock-probe', $lock) | Out-Null
}

# ---------------------------------------------------------------------------
Start-Section 'V14' 'Minimal environment after env_clear: sockets, git, cl'
# ---------------------------------------------------------------------------
$Sys32 = Join-Path $env:SystemRoot 'System32'
$GitDir = if ($Git) { Split-Path $Git } else { '' }
$envSets = [ordered]@{
    'nothing'                    = @()
    'SystemRoot'                 = @("SystemRoot=$env:SystemRoot")
    'PATH'                       = @("PATH=$Sys32;$GitDir")
    'SystemRoot PATH'            = @("SystemRoot=$env:SystemRoot", "PATH=$Sys32;$GitDir")
    'SystemRoot PATH TEMP TMP USERPROFILE' = @("SystemRoot=$env:SystemRoot", "PATH=$Sys32;$GitDir", "TEMP=$env:TEMP", "TMP=$env:TMP", "USERPROFILE=$env:USERPROFILE")
}
foreach ($name in $envSets.Keys) {
    Invoke-Experiment "sockets with: $name" {
        Invoke-Tool $Helper (@('clean-run') + $envSets[$name] + @('--', $Helper, 'net')) | Out-Null
    }
}
$V14 = New-CleanDir (Join-Path $WorkDir 'v14')
Invoke-Experiment 'prepare a local git repository' {
    $repo = Join-Path $V14 'repo'
    Invoke-Tool $Git @('init', '--quiet', $repo) | Out-Null
    Set-File (Join-Path $repo 'a.txt') "a`n"
    Invoke-Tool $Git @('-C', $repo, 'add', 'a.txt') | Out-Null
    Invoke-Tool $Git @('-C', $repo, '-c', 'user.name=lab', '-c', 'user.email=lab@example.invalid', 'commit', '--quiet', '-m', 'a') | Out-Null
}
$gitIndex = 0
foreach ($name in $envSets.Keys) {
    $gitIndex++
    Invoke-Experiment "git with: $name" {
        $url = 'file:///' + ((Join-Path $V14 'repo') -replace '\\', '/')
        Invoke-Tool $Helper (@('clean-run') + $envSets[$name] + @('--', $Git, 'clone', '--bare', '--quiet', $url, (Join-Path $V14 "clone-local-$gitIndex"))) | Out-Null
        Invoke-Tool $Helper (@('clean-run') + $envSets[$name] + @('--', $Git, 'clone', '--bare', '--quiet', 'https://github.com/octocat/Hello-World.git', (Join-Path $V14 "clone-https-$gitIndex"))) | Out-Null
        Invoke-Tool $Helper (@('clean-run') + $envSets[$name] + @('--', $Git, '--git-dir', (Join-Path $V14 "clone-local-$gitIndex"), 'archive', '--format=tar', 'HEAD', '-o', (Join-Path $V14 "archive-$gitIndex.tar"))) | Out-Null
    }
}
Invoke-Experiment 'cl and link with only INCLUDE, LIB, PATH (plus more)' {
    Set-File (Join-Path $V14 'hello.cpp') "#include <cstdio>`nint main() { std::puts(`"hi`"); return 0; }`n"
    $msvcPath = $script:MsvcEnv['PATH']
    $sets = [ordered]@{
        'INCLUDE LIB PATH'                = @("INCLUDE=$env:INCLUDE", "LIB=$env:LIB", "PATH=$msvcPath")
        '+ SystemRoot'                    = @("INCLUDE=$env:INCLUDE", "LIB=$env:LIB", "PATH=$msvcPath", "SystemRoot=$env:SystemRoot")
        '+ SystemRoot TMP'                = @("INCLUDE=$env:INCLUDE", "LIB=$env:LIB", "PATH=$msvcPath", "SystemRoot=$env:SystemRoot", "TMP=$env:TMP")
        'INCLUDE LIB, cl dir only on PATH' = @("INCLUDE=$env:INCLUDE", "LIB=$env:LIB", "PATH=$ClDir", "SystemRoot=$env:SystemRoot", "TMP=$env:TMP")
    }
    $i = 0
    foreach ($set in $sets.Keys) {
        $i++
        Write-Log "  environment: $set"
        Invoke-Tool $Helper (@('clean-run') + $sets[$set] + @('--', $Cl, '/nologo', '/EHsc', (Join-Path $V14 'hello.cpp'), "/Fe$V14\hello-$i.exe", "/Fo$V14\hello-$i.obj")) -Cwd $V14 | Out-Null
    }
}

# ---------------------------------------------------------------------------
Start-Section 'V15' 'find-msvc-tools 0.1.18 environment, with CMake (rc, mt)'
# ---------------------------------------------------------------------------
$V15 = New-CleanDir (Join-Path $WorkDir 'v15')
Invoke-Experiment 'find_tool results without a Developer Prompt' {
    Invoke-Tool $Helper @('find-msvc') -CleanEnvironment -Environment $BaseEnv -MaxLines 40 -Save 'v15/find-msvc' | Out-Null
    Invoke-Tool $Helper @('with-msvc-env', '--', 'where.exe', 'cl', 'link', 'lib', 'rc', 'mt', 'nmake') -CleanEnvironment -Environment $BaseEnv | Out-Null
}
Set-File (Join-Path $V15 'proj\CMakeLists.txt') "cmake_minimum_required(VERSION 3.15)`nproject(v15 C CXX)`nadd_executable(v15 main.cpp app.rc)`nadd_library(v15lib SHARED lib.cpp)`n"
Set-File (Join-Path $V15 'proj\main.cpp') "int main() { return 0; }`n"
Set-File (Join-Path $V15 'proj\lib.cpp') "__declspec(dllexport) int f() { return 1; }`n"
Set-File (Join-Path $V15 'proj\app.rc') "1 VERSIONINFO`nFILEVERSION 1,0,0,0`nBEGIN`nEND`n"
foreach ($gen in @(@('ninja', $NinjaArg), @('nmake', @('-G', 'NMake Makefiles')))) {
    Invoke-Experiment "CMake $($gen[0]) with the find-msvc-tools environment" {
        $build = Join-Path $V15 "build-$($gen[0])"
        Invoke-Tool $Helper (@('with-msvc-env', '--', $Cmake, '-S', (Join-Path $V15 'proj'), '-B', $build, '-DCMAKE_BUILD_TYPE=Release', '-DCMAKE_C_COMPILER=cl', '-DCMAKE_CXX_COMPILER=cl') + $gen[1]) -CleanEnvironment -Environment $BaseEnv -MaxLines 40 | Out-Null
        Invoke-Tool $Helper @('with-msvc-env', '--', $Cmake, '--build', $build, '-v') -CleanEnvironment -Environment $BaseEnv -MaxLines 40 | Out-Null
        $cache = Join-Path $build 'CMakeCache.txt'
        if (Test-Path -LiteralPath $cache) {
            Get-Content -LiteralPath $cache | Where-Object { $_ -match '^CMAKE_(RC_COMPILER|MT|LINKER|AR|CXX_COMPILER):' } | ForEach-Object { Write-Log "  cache $_" }
        }
    }
}

# ---------------------------------------------------------------------------
Start-Section 'V16' 'clangd and clang-tidy with a cl-style compile database'
# ---------------------------------------------------------------------------
$V16 = New-CleanDir (Join-Path $WorkDir 'v16')
Set-File (Join-Path $V16 'src\a.cpp') @'
#include "local.h"
#include <ext.h>
#include <optional>
#include <vector>
int main() {
    std::optional<int> o = local();
    std::vector<int> v{ext()};
    if constexpr (sizeof(int) == 4) { return *o + v[0]; }
    return FOO;
}
'@
Set-File (Join-Path $V16 'src\local.h') "#pragma once`ninline int local() { return 0; }`n"
Set-File (Join-Path $V16 'ext\ext.h') "#pragma once`ninline int ext(int unused_parameter = 0) { int unused_local = 0; return 0; }`n"
$srcA = Join-Path $V16 'src\a.cpp'
$clArgs = @($Cl, '/nologo', '/TP', '/std:c++17', '/EHsc', '/W4', '/MD', '/utf-8', '/Zc:__cplusplus', '/I', "$V16\src", '/external:I', "$V16\ext", '/external:W0', '/DFOO=1', '/c', $srcA, "/Fo$V16\a.obj")
# The define lets an older Clang (the one on PATH) accept the newest MSVC STL.
$mismatch = '/D_ALLOW_COMPILER_AND_STL_VERSION_MISMATCH'
$dbVariants = [ordered]@{
    'cl without the mismatch define' = $clArgs
    'cl'                             = $clArgs + @($mismatch)
    'cl with sourceDependencies'     = $clArgs + @($mismatch, '/sourceDependencies', "$V16\a.json")
    'clang-cl'                       = @($ClangCl) + ($clArgs | Select-Object -Skip 1) + @($mismatch)
}
foreach ($name in $dbVariants.Keys) {
    Invoke-Experiment "compile database: $name" {
        $dir = New-CleanDir (Join-Path $V16 "db-$($name -replace ' ', '-')")
        $entry = [ordered]@{ directory = $V16; file = $srcA; arguments = $dbVariants[$name] }
        $json = ConvertTo-Json -InputObject @($entry) -Depth 4
        Set-File (Join-Path $dir 'compile_commands.json') $json
        Show-File (Join-Path $dir 'compile_commands.json') "v16/compile_commands-$($name -replace ' ', '-').json"
        $tidy = Find-Tool 'clang-tidy'
        if (-not $tidy) { $tidy = Join-Path $LlvmBin 'clang-tidy.exe' }
        Invoke-Tool $tidy @('-p', $dir, $srcA, '--checks=-*,misc-unused-parameters,readability-braces-around-statements') -MaxLines 40 | Out-Null
        Invoke-Tool $tidy @('-p', $dir, $srcA, '--checks=-*,misc-unused-parameters', '--extra-arg=-Wno-unknown-warning-option') -MaxLines 40 | Out-Null
        $clangd = Find-Tool 'clangd'
        if (-not $clangd) { $clangd = Join-Path $LlvmBin 'clangd.exe' }
        $r = Invoke-Tool $clangd @("--check=$srcA", "--compile-commands-dir=$dir") -MaxLines 0 -Save "v16/clangd-$($name -replace ' ', '-')"
        $interesting = ($r.Out + $r.Err) -split "`r?`n" | Where-Object { $_ -match '^E\[|error|Compile command|argv|\[[a-z_]+\]|All checks|Found|Problem' }
        foreach ($line in $interesting | Select-Object -First 40) { Write-Log "  clangd| $line" }
    }
}

# ---------------------------------------------------------------------------
Start-Section 'END' 'Summary'
# ---------------------------------------------------------------------------
if ($script:Failed.Count -eq 0) {
    Write-Log 'All experiments ran (each one''s own result is in its section).'
} else {
    Write-Log "Experiments that threw instead of producing a result ($($script:Failed.Count)):"
    foreach ($name in $script:Failed) { Write-Log "  $name" }
}
exit 0
