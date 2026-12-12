# Installs the Scylla runner on Windows, joins its App, and starts it. In PowerShell as administrator,
# the runner is the service ScyllaRunner. With no administrator, the runner is for this user only, and a
# task of the user starts it at each sign-in, with no window.
#
#   & ([scriptblock]::Create((irm <server>/install.ps1))) -JoinCode <join-code> -Url <server> [options]
#   & ([scriptblock]::Create((irm <server>/install.ps1))) -Update
#   & ([scriptblock]::Create((irm <server>/install.ps1))) -Uninstall
#
# Options:
#   -Url <url>                 the address of the server for this machine
#   -Capacity <n>              the largest number of jobs at the same time (default 1)
#   -ContainerRuntime <name>   auto, docker, podman, or none (default auto)
#   -CurrentUser               for this user only, with the task, also as administrator
#   -NoService                 no service and no task: all files for this user
#   -Binary <file>             use this binary and download nothing
#   -Force                     replace the file of a machine that joined before, with a new key
#
# With no administrator, -Update and -Uninstall change the runner of this user only. As
# administrator, they also change the service. SCYLLA_RUNNER_DOWNLOADS_URL replaces the folder of
# the downloads.
param(
    [string]$JoinCode = '',
    [string]$Url = '',
    [ValidateRange(1, 10000)][int]$Capacity = 1,
    [ValidatePattern('^[a-z0-9_-]+$')][string]$ContainerRuntime = 'auto',
    [switch]$CurrentUser,
    [switch]$NoService,
    [string]$Binary = '',
    [switch]$Update,
    [switch]$Uninstall,
    [switch]$Force
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$ScyllaUrl = '@SCYLLA_URL@'
$Version = '@SCYLLA_VERSION@'
$MinProtocol = [int]'@MIN_PROTOCOL@'
$CurrentProtocol = [int]'@CURRENT_PROTOCOL@'
$Downloads = '@DOWNLOADS_URL@'
if ($env:SCYLLA_AGENT_DOWNLOADS_URL) { $Downloads = $env:SCYLLA_AGENT_DOWNLOADS_URL }
if ($env:SCYLLA_RUNNER_DOWNLOADS_URL) { $Downloads = $env:SCYLLA_RUNNER_DOWNLOADS_URL }
$ServiceName = 'ScyllaRunner'
$ServiceAccount = "NT SERVICE\$ServiceName"
$TaskName = "ScyllaRunner-$env:USERNAME"
$OldServiceName = 'ScyllaAgent'
$OldTaskName = "ScyllaAgent-$env:USERNAME"
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$admin = ([Security.Principal.WindowsPrincipal]$identity).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
$installed = Get-Service $ServiceName -ErrorAction SilentlyContinue
$task = Get-ScheduledTask -TaskName $TaskName -ErrorAction SilentlyContinue
$serviceBin = Join-Path $env:ProgramFiles 'Scylla Runner'
$serviceData = Join-Path $env:ProgramData 'scylla-runner'
$userBin = Join-Path $env:LOCALAPPDATA 'Programs\scylla-runner'
$userData = Join-Path $env:LOCALAPPDATA 'scylla-runner'
$userExe = Join-Path $userBin 'scylla-runner.exe'
$userJoined = (Test-Path (Join-Path $userData 'runner.json')) -or [bool]$task
$conhost = Join-Path $env:SystemRoot 'System32\conhost.exe'
$oldInstalled = Get-Service $OldServiceName -ErrorAction SilentlyContinue
$oldTask = Get-ScheduledTask -TaskName $OldTaskName -ErrorAction SilentlyContinue
$oldServiceBin = Join-Path $env:ProgramFiles 'Scylla Agent'
$oldServiceData = Join-Path $env:ProgramData 'scylla-agent'
$oldServiceConfig = Join-Path $oldServiceData 'agent.json'
$oldUserBin = Join-Path $env:LOCALAPPDATA 'Programs\scylla-agent'
$oldUserData = Join-Path $env:LOCALAPPDATA 'scylla-agent'
$oldUserExe = Join-Path $oldUserBin 'scylla-agent.exe'
$oldUserConfig = Join-Path $oldUserData 'agent.json'
$anyService = if ($installed) { $ServiceName } elseif ($oldInstalled) { $OldServiceName } else { '' }

function Get-Binary([string]$Folder) {
    $file = Join-Path $Folder 'scylla-runner.exe'
    if ($Binary) {
        if (-not (Test-Path $Binary -PathType Leaf)) { throw "$Binary does not exist" }
        Copy-Item $Binary $file
    } else {
        $target = switch ($env:PROCESSOR_ARCHITECTURE) {
            'AMD64' { 'x86_64-pc-windows-msvc' }
            'ARM64' { 'aarch64-pc-windows-msvc' }
            default { throw "no build for the CPU $env:PROCESSOR_ARCHITECTURE" }
        }
        $archive = "scylla-runner-$target.zip"
        Write-Host "downloading scylla-runner $Version for $target"
        Invoke-WebRequest "$Downloads/$archive" -OutFile (Join-Path $Folder $archive) -UseBasicParsing
        Invoke-WebRequest "$Downloads/SHA256SUMS" -OutFile (Join-Path $Folder 'SHA256SUMS') -UseBasicParsing
        $expected = Get-Content (Join-Path $Folder 'SHA256SUMS') | ForEach-Object {
            $hash, $name = $_ -split '\s+', 2
            if ($name -eq $archive -or $name -eq "*$archive") { $hash }
        } | Select-Object -First 1
        if (-not $expected) { throw "no checksum for $archive" }
        $actual = (Get-FileHash (Join-Path $Folder $archive) -Algorithm SHA256).Hash
        if ($actual -ne $expected) { throw "the checksum of $archive does not match" }
        Expand-Archive (Join-Path $Folder $archive) -DestinationPath $Folder -Force
    }
    $found = & $file --version
    $protocol = 0
    try { $protocol = [int](& $file --protocol 2>$null) } catch { $protocol = 0 }
    if ($protocol -lt $MinProtocol) {
        throw "$found has the runner protocol $protocol, and the server needs at least $MinProtocol. Use a newer runner"
    }
    if ($protocol -lt $CurrentProtocol) {
        Write-Warning "$found has the runner protocol $protocol, and the server has $CurrentProtocol. The runner gets only the jobs that it can run"
    }
    return $file
}

function New-TempFolder {
    $tmp = Join-Path ([IO.Path]::GetTempPath()) ('scylla-runner-' + [guid]::NewGuid())
    New-Item -ItemType Directory -Path $tmp | Out-Null
    return $tmp
}

function Find-GitBin {
    $folders = @()
    $git = Get-Command git.exe -ErrorAction SilentlyContinue
    if ($git) { $folders += Join-Path (Split-Path (Split-Path $git.Source)) 'bin' }
    $folders += Join-Path $env:ProgramFiles 'Git\bin'
    foreach ($folder in $folders) {
        if (Test-Path (Join-Path $folder 'sh.exe')) { return $folder }
    }
    return $null
}

function Write-ShellWarning {
    Write-Warning 'a script step needs sh, and this machine has no Git for Windows. Install it with: winget install --id Git.Git -e'
}

function Set-ServicePath {
    $key = "HKLM:\SYSTEM\CurrentControlSet\Services\$ServiceName"
    $gitBin = Find-GitBin
    if ($gitBin) {
        $machine = [Environment]::GetEnvironmentVariable('PATH', 'Machine')
        New-ItemProperty $key -Name Environment -PropertyType MultiString -Value @("PATH=$gitBin;$machine") -Force | Out-Null
    } else {
        Remove-ItemProperty $key -Name Environment -ErrorAction SilentlyContinue
        Write-ShellWarning
    }
}

function Set-ServiceAccount {
    sc.exe config $ServiceName obj= $ServiceAccount | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "the account $ServiceAccount cannot run the service" }
    icacls $serviceData /inheritance:r /grant:r '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' "${ServiceAccount}:(OI)(CI)M" | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "the access of $serviceData cannot change" }
}

function Get-UserLaunch([string[]]$Arguments, [string]$Log) {
    $line = @('/d', '/c', 'set', 'NO_COLOR=1', '&&')
    $gitBin = Find-GitBin
    if ($gitBin) {
        $line += @('set', "`"PATH=$gitBin;%PATH%`"", '&&')
    } elseif (-not (Get-Command sh.exe -ErrorAction SilentlyContinue)) {
        Write-ShellWarning
    }
    $line += @("`"$userExe`"") + $Arguments + @('>>', "`"$Log`"", '2>&1')
    return "--headless cmd.exe $($line -join ' ')"
}

function Start-UserRunner([string]$Launch) {
    if ($admin) { Write-Warning 'this PowerShell runs as administrator, so the runner also does until the next sign-in' }
    Start-Process -FilePath $conhost -ArgumentList $Launch -WindowStyle Hidden
}

function Stop-UserRunner([string]$Exe = $userExe) {
    $name = [IO.Path]::GetFileNameWithoutExtension($Exe)
    $runners = @(Get-Process $name -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $Exe })
    if (-not $runners) { return }
    $launchers = @(Get-CimInstance Win32_Process -Filter "Name = 'cmd.exe'" |
        Where-Object { $_.CommandLine -and $_.CommandLine.Contains($Exe) } |
        ForEach-Object { Get-Process -Id $_.ProcessId -ErrorAction SilentlyContinue })
    $runners | Stop-Process -Force
    ($runners + $launchers) | Wait-Process -Timeout 10 -ErrorAction SilentlyContinue
}

function Install-UserTask([string]$Launch) {
    $action = New-ScheduledTaskAction -Execute $conhost -Argument $Launch
    $trigger = New-ScheduledTaskTrigger -AtLogOn -User $identity.User.Value
    $principal = New-ScheduledTaskPrincipal -UserId $identity.User.Value -LogonType Interactive -RunLevel Limited
    $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero)
    Register-ScheduledTask -TaskName $TaskName -Description 'Runs the jobs of Scylla.' -Action $action -Trigger $trigger `
        -Principal $principal -Settings $settings -Force | Out-Null
}

function Remove-Folder([string]$Folder) {
    for ($attempt = 1; Test-Path $Folder; $attempt++) {
        cmd.exe /d /c "rmdir /s /q `"$Folder`" >nul 2>&1"
        if (-not (Test-Path $Folder)) { return }
        if ($attempt -ge 10) { throw "$Folder cannot be removed" }
        Start-Sleep -Milliseconds 500
    }
}

function Read-OldFlags([string]$Line) {
    $count = $Capacity
    $runtime = $ContainerRuntime
    if ($Line -match '--capacity (\d+)') { $count = [int]$Matches[1] }
    if ($Line -match '--container-runtime ([a-z0-9_-]+)') { $runtime = $Matches[1] }
    return $count, $runtime
}

function Stop-OldRunner([bool]$User) {
    if ($User) {
        if (Get-ScheduledTask -TaskName $OldTaskName -ErrorAction SilentlyContinue) {
            Unregister-ScheduledTask -TaskName $OldTaskName -Confirm:$false
        }
        Stop-UserRunner $oldUserExe
    } elseif ($oldInstalled) {
        Stop-Service $OldServiceName -Force
    }
}

function Remove-OldRunner([bool]$User, [bool]$Service) {
    if ($User) {
        Stop-OldRunner $true
        Remove-Folder $oldUserBin
        Remove-Folder $oldUserData
    }
    if ($Service) {
        Stop-OldRunner $false
        if ($oldInstalled) { sc.exe delete $OldServiceName | Out-Null }
        Remove-Folder $oldServiceBin
        Remove-Folder $oldServiceData
    }
}

function Lock-Folder([string]$Folder) {
    icacls $Folder /inheritance:r /grant:r '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F' | Out-Null
    if ($LASTEXITCODE -ne 0) { throw "icacls cannot limit the rights on $Folder" }
}

function Test-Link([string]$Path) {
    [bool]((Get-Item $Path -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)
}

function Move-OldRunner([string]$File, [string]$Mode, [string]$Bin, [string]$Data, [string]$OldConfig, [string]$OldFlags) {
    $forUser = $Mode -ne 'service'
    Stop-OldRunner $forUser
    $oldFolder = Split-Path $OldConfig
    if (-not $forUser) {
        if (Test-Link $oldFolder) { throw "$oldFolder is a link, so the script does not read it. Join again with a new code and -Force" }
        Lock-Folder $oldFolder
        if ($oldInstalled) {
            icacls $oldFolder /remove:g "NT SERVICE\$OldServiceName" | Out-Null
            if ($LASTEXITCODE -ne 0) { throw "icacls cannot remove the rights of $OldServiceName on $oldFolder" }
        }
    }
    if (Test-Link $OldConfig) {
        throw "$OldConfig is a link, so the script does not read it. Join again with a new code and -Force"
    }
    $Capacity, $ContainerRuntime = Read-OldFlags $OldFlags
    $exe = Join-Path $Bin 'scylla-runner.exe'
    New-Item -ItemType Directory -Force -Path $Bin, $Data, (Join-Path $Data 'work') | Out-Null
    if (-not $forUser) { Lock-Folder $Data }
    Copy-Item $OldConfig (Join-Path $Data 'runner.json') -Force
    Copy-Item $File $exe -Force
    Remove-OldRunner $forUser (-not $forUser)
    Start-Runner $Mode $exe $Data
    Write-Host "the runner replaced the old agent ($Mode), with the same join"
}

function Install-Runner {
    if (-not $JoinCode) { throw 'give the join code of the app: -JoinCode <join-code> -Url <server>' }
    $address = if ($Url) { $Url } else { $ScyllaUrl }
    if ($address -notmatch '^https?://') { throw '-Url needs an address with http:// or https://' }
    $forUser = $NoService -or $CurrentUser -or -not $admin
    $bin = if ($forUser) { $userBin } else { $serviceBin }
    $data = if ($forUser) { $userData } else { $serviceData }
    $exe = Join-Path $bin 'scylla-runner.exe'
    $config = Join-Path $data 'runner.json'
    $work = Join-Path $data 'work'
    $joinedBefore = $config
    if (-not (Test-Path $config)) { $joinedBefore = if ($forUser) { $oldUserConfig } else { $oldServiceConfig } }
    if ((Test-Path $joinedBefore) -and -not $Force) {
        throw "$joinedBefore exists, so this machine joined before. -Update replaces the binary and keeps the key. -Force makes a new key"
    }
    $tmp = New-TempFolder
    try {
        $file = Get-Binary $tmp
        $joined = Join-Path $tmp 'runner.json'
        & $file --config $joined join $address $JoinCode | Out-Null
        if ($LASTEXITCODE -ne 0) { throw 'the join failed, and this machine did not change' }
        Write-Host "the machine joined $address"
        if (Test-Path $joinedBefore) { Write-Host 'the old key stays on the App until you revoke it' }

        if ($forUser) { Stop-UserRunner } elseif ($installed) { Stop-Service $ServiceName -Force }
        New-Item -ItemType Directory -Force -Path $bin, $data, $work | Out-Null
        if (-not $forUser) { Lock-Folder $data }
        Copy-Item $file $exe -Force
        Copy-Item $joined $config -Force
        Remove-OldRunner $forUser (-not $forUser)
    } finally {
        Remove-Item -Recurse -Force $tmp
    }
    $mode = if ($NoService) { 'none' } elseif ($forUser) { 'user' } else { 'service' }
    Start-Runner $mode $exe $data
}

function Start-Runner([string]$Mode, [string]$Exe, [string]$Data) {
    $config = Join-Path $Data 'runner.json'
    $work = Join-Path $Data 'work'
    $arguments = @('--config', "`"$config`"", 'run', '--workspace-root', "`"$work`"", '--capacity', $Capacity)
    if ($ContainerRuntime -ne 'auto') { $arguments += @('--container-runtime', $ContainerRuntime) }
    if ($Mode -eq 'none') {
        Write-Host "start the runner with: & `"$Exe`" $($arguments -join ' ')"
        $gitBin = Find-GitBin
        if (-not (Get-Command sh.exe -ErrorAction SilentlyContinue)) {
            if ($gitBin) { Write-Host "a script step needs sh: add $gitBin to the PATH first" }
            else { Write-ShellWarning }
        }
        return
    }
    if ($Mode -eq 'user') {
        $log = Join-Path $Data 'runner.log'
        $launch = Get-UserLaunch $arguments $log
        Install-UserTask $launch
        Start-UserRunner $launch
        Write-Host "the runner runs for this user, and the task $TaskName starts it at each sign-in; logs in $log"
        return
    }
    $command = "`"$Exe`" $(($arguments + '--service') -join ' ')"
    if ($installed) {
        Set-ItemProperty "HKLM:\SYSTEM\CurrentControlSet\Services\$ServiceName" -Name ImagePath -Value $command
    } else {
        New-Service -Name $ServiceName -DisplayName 'Scylla runner' -Description 'Runs the jobs of Scylla.' `
            -BinaryPathName $command -StartupType Automatic | Out-Null
    }
    Set-ServiceAccount
    Set-ServicePath
    sc.exe failure $ServiceName reset= 86400 actions= restart/5000/restart/5000/restart/60000 | Out-Null
    Start-Service $ServiceName
    Write-Host "the runner runs as the service $ServiceName; logs in $Data\runner.*.log"
}

function Update-Runner {
    if ($JoinCode) { throw '-Update needs no join code' }
    $moveUser = (Test-Path $oldUserConfig) -and -not (Test-Path (Join-Path $userData 'runner.json'))
    $moveService = $admin -and (Test-Path $oldServiceConfig) -and -not (Test-Path (Join-Path $serviceData 'runner.json'))
    if ($moveUser -or $moveService) {
        $tmp = New-TempFolder
        try {
            $file = Get-Binary $tmp
            if ($moveUser) {
                $mode = if ($oldTask) { 'user' } else { 'none' }
                $flags = if ($oldTask) { $oldTask.Actions[0].Arguments } else { '' }
                Move-OldRunner $file $mode $userBin $userData $oldUserConfig $flags
            }
            if ($moveService) {
                $flags = ''
                if ($oldInstalled) { $flags = (Get-ItemProperty "HKLM:\SYSTEM\CurrentControlSet\Services\$OldServiceName").ImagePath }
                Move-OldRunner $file 'service' $serviceBin $serviceData $oldServiceConfig $flags
            }
        } finally {
            Remove-Item -Recurse -Force $tmp
        }
    }
    $userJoined = $userJoined -and -not $moveUser
    $service = $admin -and (Test-Path (Join-Path $serviceData 'runner.json')) -and -not $moveService
    Remove-OldRunner $userJoined $service
    if (-not ($userJoined -or $service)) {
        if ($moveUser -or $moveService) { return }
        if ($anyService) { throw "the runner is the service $anyService, so run PowerShell as administrator" }
        throw 'this machine did not join, so there is nothing to update. Give a join code'
    }

    $serviceExe = Join-Path $serviceBin 'scylla-runner.exe'
    $tmp = New-TempFolder
    try {
        $file = Get-Binary $tmp
        if ($userJoined) {
            Stop-UserRunner
            New-Item -ItemType Directory -Force -Path $userBin | Out-Null
            Copy-Item $file $userExe -Force
        }
        if ($service) {
            if ($installed) { Stop-Service $ServiceName -Force }
            New-Item -ItemType Directory -Force -Path $serviceBin | Out-Null
            Copy-Item $file $serviceExe -Force
        }
    } finally {
        Remove-Item -Recurse -Force $tmp
    }

    if ($userJoined -and $task) {
        Start-UserRunner $task.Actions[0].Arguments
        Write-Host "the runner of this user runs: $(& $userExe --version)"
    } elseif ($userJoined) {
        Write-Host "$userExe is now $(& $userExe --version). Start the runner again"
    }
    if ($service -and $installed) {
        Start-Service $ServiceName
        Write-Host "the service $ServiceName runs: $(& $serviceExe --version)"
    } elseif ($service) {
        Write-Host "$serviceExe is now $(& $serviceExe --version). Start the runner again"
    }
}

function Uninstall-Runner {
    if ($JoinCode) { throw '-Uninstall needs no join code' }
    if ($anyService -and -not $admin -and -not $userJoined) {
        throw "the runner is the service $anyService, so run PowerShell as administrator"
    }

    if ($task) { Unregister-ScheduledTask -TaskName $TaskName -Confirm:$false }
    Stop-UserRunner
    Remove-OldRunner $true $admin
    $folders = @($userBin, $userData)
    if ($admin) {
        if ($installed) {
            Stop-Service $ServiceName -Force
            sc.exe delete $ServiceName | Out-Null
        }
        $folders += @($serviceBin, $serviceData)
    } elseif ($anyService) {
        Write-Warning "the service $anyService stays. Run -Uninstall in PowerShell as administrator to remove it"
    }
    foreach ($folder in $folders) { Remove-Folder $folder }
    Write-Host 'the runner left this machine. Its key stays on the server until you revoke it or delete the runner'
}

if ($Uninstall) {
    Uninstall-Runner
} elseif ($Update) {
    Update-Runner
} else {
    Install-Runner
}
