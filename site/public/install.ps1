# Installs Fennec on Windows, in PowerShell: irm https://fennec-lang.dev/install.ps1 | iex
#
# As install.sh does on macOS and Linux: it installs the launcher, `fennec`, into
# %USERPROFILE%\.fennec\bin: the newest launcher release, as two of the release keys say in
# `newest`, or the one FENNEC_LAUNCHER_VERSION names (like 0.1.0), checked against the release's
# SHA256SUMS, which two of the release keys have to have signed, as they sign the launcher itself.
# A launcher installed already that's newer is kept. Then the launcher installs the newest Fennec,
# which it checks is signed by the release keys, unless one is installed already. From then on
# `fennec` runs the version each kit's kit.toml pins, and installs one the first time a kit asks
# for it. Nothing outside .fennec is changed: it says what to add to PATH instead of changing it.
#
# FENNEC_HOME puts it somewhere other than .fennec. FENNEC_LAUNCHER_DIST is where launcher releases
# are fetched from, as `fennec self update` reads it, for a mirror or a test.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

function Say([string] $said) { [Console]::Error.WriteLine("fennec: $said") }
# Thrown, not `exit`: run through `iex`, an exit would close the person's own PowerShell window.
function Fail([string] $said) { throw "fennec: $said" }

# The keys that sign releases, as `RELEASE_KEYS` in crates/dist/src/lib.rs holds them, an OpenSSH
# public key line each: a test holds the two lists the same. There are none yet: until there are,
# nothing verifies, so nothing is installed, as the launcher installs nothing.
$releaseKeys = @'
'@

# Checks that two of the release keys signed the file $file, in the namespace $namespace, with the
# signatures in $signatures, one after another, said as $what if they didn't. OpenSSH's ssh-keygen
# checks each, in a folder of its own in $work. Not the bucket's word, a mirror's or TLS's: only
# the keys'.
function Assert-Signed([string] $file, [string] $signatures, [string] $work, [string] $namespace, [string] $what) {
    $keygen = Get-Command ssh-keygen -ErrorAction SilentlyContinue
    if (-not $keygen) { Fail "checking the launcher's signatures needs ssh-keygen, which comes with Windows' OpenSSH Client: add it, and run this again" }
    $keys = @($releaseKeys -split "`r?`n" | Where-Object { $_.Trim() })
    if ($keys.Count -eq 0) { Fail 'this installer trusts no release keys yet, so it installs nothing' }
    $work = Join-Path $work "checking-$namespace"
    New-Item -ItemType Directory -Force -Path $work | Out-Null
    $allowed = Join-Path $work 'allowed_signers'
    $n = 0
    $lines = foreach ($key in $keys) { $n++; "fennec-release-$n namespaces=`"$namespace`" $($key.Trim())" }
    Set-Content -Path $allowed -Value $lines -Encoding ascii
    $blocks = @()
    $block = $null
    foreach ($line in Get-Content $signatures) {
        if ($line -eq '-----BEGIN SSH SIGNATURE-----') {
            if ($block) { $blocks += , $block }
            $block = @()
        }
        if ($null -ne $block) { $block += $line }
    }
    if ($block) { $blocks += , $block }
    $signers = @{}
    $i = 0
    foreach ($text in $blocks) {
        $i++
        $at = Join-Path $work "signature.$i"
        Set-Content -Path $at -Value $text -Encoding ascii
        $signer = & $keygen.Source -Y find-principals -s $at -f $allowed 2> $null
        if ($LASTEXITCODE -ne 0 -or -not $signer) { continue }
        $signer = "$signer".Trim()
        # The file goes in as its bytes: piped from PowerShell, it would be text, and changed.
        $quoted = @('-Y', 'verify', '-f', "`"$allowed`"", '-I', $signer, '-n', $namespace, '-s', "`"$at`"")
        $checked = Start-Process -FilePath $keygen.Source -ArgumentList $quoted -RedirectStandardInput $file `
            -RedirectStandardOutput (Join-Path $work 'verified') -RedirectStandardError (Join-Path $work 'refused') `
            -NoNewWindow -Wait -PassThru
        if ($checked.ExitCode -eq 0) { $signers[$signer] = $true }
    }
    if ($signers.Count -lt 2) {
        Fail "$what is signed by $($signers.Count) of the $($keys.Count) release keys, and it needs 2, so nothing was installed"
    }
}

# Everything is in `Install-Fennec`, called on the last line: a download cut short anywhere
# defines functions and runs nothing.
function Install-Fennec {
    $dist = if ($env:FENNEC_LAUNCHER_DIST) { $env:FENNEC_LAUNCHER_DIST } else { 'https://dl.fennec-lang.dev/launcher' }
    # Over HTTPS only, as the launcher fetches: plain HTTP only from this machine itself, as a
    # mirror served here for a test is.
    if (-not ($dist -match '^https://' -or $dist -match '^http://(127\.0\.0\.1|localhost)(:\d+)?(/|$)')) {
        Fail "FENNEC_LAUNCHER_DIST is ${dist}: only an https:// address is taken"
    }
    $fennecHome = if ($env:FENNEC_HOME) { $env:FENNEC_HOME } else { Join-Path $env:USERPROFILE '.fennec' }

    # Windows on x86-64 is the one there's a release for; Arm Windows runs it too, translated.
    $machine = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture
    if ($machine -ne 'X64' -and $machine -ne 'Arm64') { Fail "there's no Fennec release for Windows on $machine yet" }
    $target = 'x86_64-pc-windows-gnullvm'

    $work = Join-Path ([System.IO.Path]::GetTempPath()) ("fennec-install-" + [System.Guid]::NewGuid())
    New-Item -ItemType Directory -Path $work | Out-Null
    try {
        function Fetch([string] $from, [string] $to) {
            try { Invoke-WebRequest -UseBasicParsing -Uri $from -OutFile $to } catch { return $false }
            return $true
        }

        $version = $env:FENNEC_LAUNCHER_VERSION
        if (-not $version) {
            # Which launcher is newest is what two of the release keys say in `newest`, not the
            # bucket's or a mirror's word, as the launcher itself reads it: its number never below
            # one read before, as the launcher keeps the last it read, and not past its day.
            $newest = Join-Path $work 'newest'
            if (-not (Fetch "$dist/newest" $newest)) { Fail "couldn't find what's newest at $dist/newest" }
            if (-not (Fetch "$dist/newest.sig" "$newest.sig")) { Fail "$dist/newest has no newest.sig, so it isn't signed, and nothing was installed" }
            Assert-Signed $newest "$newest.sig" $work 'fennec-newest' "what's newest"
            $said = Get-Content $newest
            $number = ($said | Select-String -Pattern '^fennec newest (\d+)$' | Select-Object -First 1).Matches.Groups[1].Value
            $expires = ($said | Select-String -Pattern '^expires (\d{4}-\d{2}-\d{2})$' | Select-Object -First 1).Matches.Groups[1].Value
            $version = ($said | Select-String -Pattern '^launcher (.*)$' | Select-Object -First 1).Matches.Groups[1].Value
            if (-not $number -or -not $expires -or -not $version) {
                Fail "$dist/newest doesn't say its number, the day it's good until and the newest launcher; set FENNEC_LAUNCHER_VERSION to the one you want"
            }
            if ((Get-Date).ToUniversalTime().ToString('yyyy-MM-dd') -gt $expires) {
                Fail "what's newest at $dist/newest was good until ${expires}: one is signed at each release, so it hasn't had a new one since, and what's newest can't be told from it"
            }
            $kept = Join-Path $fennecHome 'newest'
            if (Test-Path $kept) {
                $known = (Get-Content $kept | Select-String -Pattern '^fennec newest (\d+)$' | Select-Object -First 1).Matches.Groups[1].Value
                if ($known -and ([decimal] $number) -lt ([decimal] $known)) {
                    Fail "what's newest at $dist/newest is number $number, older than number $known read before: a mirror behind the releases, or one holding Fennec back"
                }
            }
        }
        $version = $version.TrimStart('v')
        # A version as the launcher takes one, and nothing else: it goes into addresses and file
        # names, so `latest`, a mirror's word, can't hold a `/` or `..` that takes the download
        # elsewhere.
        if ($version -notmatch '^[0-9][0-9A-Za-z.+-]{0,63}$') { Fail "``$version`` isn't a version, so nothing was installed" }

        $archive = "fennec-launcher-v$version-$target.zip"
        Say "downloading the Fennec launcher $version for $target"
        if (-not (Fetch "$dist/v$version/$archive" (Join-Path $work $archive))) { Fail "there's no launcher $version for $target" }
        if (-not (Fetch "$dist/v$version/SHA256SUMS" (Join-Path $work 'SHA256SUMS'))) { Fail "launcher $version has no SHA256SUMS to check it against" }
        if (-not (Fetch "$dist/v$version/SHA256SUMS.sig" (Join-Path $work 'SHA256SUMS.sig'))) {
            Fail "launcher $version's SHA256SUMS has no SHA256SUMS.sig, so it isn't signed, and nothing was installed"
        }
        Assert-Signed (Join-Path $work 'SHA256SUMS') (Join-Path $work 'SHA256SUMS.sig') $work 'fennec-launcher' "the launcher's SHA256SUMS"

        $expected = $null
        foreach ($line in Get-Content (Join-Path $work 'SHA256SUMS')) {
            $fields = $line -split '\s+', 2
            if ($fields.Count -eq 2 -and ($fields[1] -eq $archive -or $fields[1] -eq "*$archive")) { $expected = $fields[0].ToLowerInvariant() }
        }
        if (-not $expected) { Fail "$archive isn't in the release's SHA256SUMS" }
        $actual = (Get-FileHash -Algorithm SHA256 (Join-Path $work $archive)).Hash.ToLowerInvariant()
        if ($actual -ne $expected) { Fail "$archive doesn't match its checksum, so it wasn't installed" }

        Expand-Archive -Path (Join-Path $work $archive) -DestinationPath $work
        $unpacked = Join-Path $work "fennec-launcher-v$version-$target"
        $programs = @('fennec.exe', 'fennec-setup.exe', 'fennec-fetch.exe')
        foreach ($program in $programs) {
            if (-not (Test-Path (Join-Path $unpacked $program))) { Fail "$archive has no $program in it" }
        }
        $bin = Join-Path $fennecHome 'bin'
        # Never an older launcher over a newer one, as `fennec self update` never puts one: run again
        # when what's newest, or FENNEC_LAUNCHER_VERSION, names an older launcher, it keeps the one there. One too old to say its version
        # is older than any that can.
        $installed = $null
        $fennec = Join-Path $bin 'fennec.exe'
        if (Test-Path $fennec) {
            $env:FENNEC_HOME = $fennecHome
            try { $installed = (& $fennec self version 2> $null | Out-String).Trim() } catch { $installed = $null }
            if ($LASTEXITCODE -ne 0) { $installed = $null }
        }
        $newer = $false
        if ($installed) { try { $newer = ([version] $version) -lt ([version] $installed) } catch { $newer = $false } }
        if ($newer) {
            Say "the launcher installed, $installed, is newer than $version, so it's kept"
        } else {
            New-Item -ItemType Directory -Force -Path $bin | Out-Null
            # Each moved aside first, as `fennec self update` does: Windows won't let a program
            # that's running be written over, but will let it be renamed, so a running `fennec.exe`
            # doesn't stop the install partway with old and new programs mixed. What an earlier
            # install moved aside goes now, when it's no longer running. `fennec-setup.exe` goes
            # last, as in `self update`: its version says which launcher this is.
            Get-ChildItem -Path $bin -Filter '.replaced.*' -ErrorAction SilentlyContinue |
                ForEach-Object { Remove-Item -Force $_.FullName -ErrorAction SilentlyContinue }
            foreach ($program in @('fennec-fetch.exe', 'fennec.exe', 'fennec-setup.exe')) {
                $at = Join-Path $bin $program
                if (Test-Path $at) { Rename-Item -Path $at -NewName ".replaced.$program.$PID" }
                Copy-Item (Join-Path $unpacked $program) $at
            }
            Say "installed the Fennec launcher $version in $bin"
        }

        # The launcher alone can't start a kit: it runs a version of Fennec, and none is installed yet.
        # Only a version's folder with its manifest is one: what a stopped install or remove left, a
        # folder starting with `.` or one with no manifest, isn't.
        $toolchains = Join-Path $fennecHome 'toolchains'
        $whole = (Test-Path $toolchains) -and (Get-ChildItem -Directory $toolchains |
                Where-Object { -not $_.Name.StartsWith('.') -and (Test-Path (Join-Path $_.FullName 'manifest')) } |
                Select-Object -First 1)
        if ($whole) {
            Say "Fennec is installed already: ``fennec toolchain install --latest`` adds the newest"
        } else {
            Say 'installing the newest Fennec'
            $env:FENNEC_HOME = $fennecHome
            $installed = & (Join-Path $bin 'fennec.exe') toolchain install --latest
            if ($LASTEXITCODE -ne 0) { Fail "the launcher is installed, but it couldn't install Fennec: ``fennec toolchain install --latest`` tries again" }
            Say "installed Fennec $installed"
        }

        $path = [Environment]::GetEnvironmentVariable('Path', 'User')
        if (-not (($path -split ';') -contains $bin)) {
            Say "add it to PATH, for your user: [Environment]::SetEnvironmentVariable('Path', '$bin;' + [Environment]::GetEnvironmentVariable('Path', 'User'), 'User'), then open a new terminal"
        }
    } finally {
        Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
    }
}

Install-Fennec
