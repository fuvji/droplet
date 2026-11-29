#Requires -Version 5.1
<#
.SYNOPSIS
    Run the whole release pass in order, then verify every surface that names it.

.DESCRIPTION
    Droplet ships one executable and describes it in five places: the crate
    metadata, the prose docs, the Obsidian vault, the static site, and the
    per-version release note. tools/check-release.ps1 already fails when any of
    them disagrees with Cargo.toml or the checked-in artifact, so this wrapper
    is the ordered pass that satisfies it: format, test, reproducible build,
    copy the artifact to both distribution points, rewrite the derived checksum
    file, then verify.

    Prose is never rewritten for you. When the checker reports a stale version,
    size, hash, or test count, edit that surface and run again. The checker is
    the reminder; do not relax it.

    -Tag, -Push, and -PublishSite are the only steps with effects outside this
    checkout and none of them is implied by a build.

.PARAMETER Captures
    Regenerate the four native 624x408 captures and the three DPI captures.
    Requires an interactive desktop; run it whenever the panel changed.

.PARAMETER Tag
    Create the annotated v<version> tag, which is what triggers the release
    workflow.

.PARAMETER Push
    Push main (and the tag with -Tag) to origin.

.PARAMETER PublishSite
    Copy site/public/ into the gh-pages worktree, commit it, and push it.
    Requires -Push.

.EXAMPLE
    powershell -NoProfile -ExecutionPolicy Bypass -File tools/release-everywhere.ps1

.EXAMPLE
    powershell -NoProfile -ExecutionPolicy Bypass -File tools/release-everywhere.ps1 -Captures -Tag -Push -PublishSite
#>
param(
    [switch]$SkipTests,
    [switch]$Captures,
    [switch]$Tag,
    [switch]$Push,
    [switch]$PublishSite,
    [string]$TargetDir = "target"
)

$ErrorActionPreference = "Stop"

# A native command's stderr becomes a terminating NativeCommandError under
# $ErrorActionPreference = "Stop", including through 2>&1 and *>. A child
# powershell.exe with file redirects is the one form that stays quiet, so both
# helpers below go through it and return the exit code plus the full log.
function Invoke-ChildScript([string]$Script, [string[]]$Arguments) {
    $name = [IO.Path]::GetFileNameWithoutExtension($Script)
    $outLog = Join-Path ([IO.Path]::GetTempPath()) "droplet-$name-out.log"
    $errLog = Join-Path ([IO.Path]::GetTempPath()) "droplet-$name-err.log"
    $argString = "-NoProfile -ExecutionPolicy Bypass -File `"$Script`""
    foreach ($argument in $Arguments) { $argString += " `"$argument`"" }
    $process = Start-Process -FilePath "powershell.exe" -ArgumentList $argString -Wait -NoNewWindow -PassThru `
        -RedirectStandardOutput $outLog -RedirectStandardError $errLog
    $text = ""
    if (Test-Path -LiteralPath $outLog) { $text += [IO.File]::ReadAllText($outLog) }
    if (Test-Path -LiteralPath $errLog) { $text += [IO.File]::ReadAllText($errLog) }
    return @{ ExitCode = $process.ExitCode; Text = $text }
}

$root = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Push-Location $root
try {
    $cargoText = [IO.File]::ReadAllText((Join-Path $root "Cargo.toml"))
    $versionMatch = [regex]::Match($cargoText, '(?m)^version\s*=\s*"([^"]+)"')
    if (-not $versionMatch.Success) { throw "Cargo.toml has no package version" }
    $ver = $versionMatch.Groups[1].Value
    $tagName = "v$ver"
    $culture = [System.Globalization.CultureInfo]::InvariantCulture

    Write-Host "Droplet $ver - release pass" -ForegroundColor Cyan
    $dirty = & git status --porcelain
    if ($dirty) {
        Write-Host "note: the tree has uncommitted changes; commit before tagging" -ForegroundColor Yellow
    }

    Write-Host "`n[1/6] formatting" -ForegroundColor Cyan
    & cargo fmt -- --check
    if ($LASTEXITCODE -ne 0) { throw "cargo fmt --check failed" }

    if ($SkipTests) {
        Write-Host "`n[2/6] release tests skipped (-SkipTests)" -ForegroundColor Yellow
    } else {
        Write-Host "`n[2/6] release tests" -ForegroundColor Cyan
        & cargo test --release --locked
        if ($LASTEXITCODE -ne 0) { throw "cargo test --release failed" }
    }

    Write-Host "`n[3/6] reproducible build" -ForegroundColor Cyan
    $build = Invoke-ChildScript (Join-Path $PSScriptRoot "build-release.ps1") @("-TargetDir", $TargetDir)
    Write-Host $build.Text
    if ($build.ExitCode -ne 0) { throw "build-release.ps1 failed with exit code $($build.ExitCode)" }
    $hashMatch = [regex]::Match($build.Text, '(?m)^sha256:\s+([0-9a-f]{64})')
    if (-not $hashMatch.Success) { throw "could not read the build hash" }
    $hash = $hashMatch.Groups[1].Value
    $artifact = Join-Path (Join-Path $root $TargetDir) "x86_64-pc-windows-gnu\release\droplet.exe"
    if (-not (Test-Path -LiteralPath $artifact -PathType Leaf)) { throw "missing build artifact: $artifact" }
    $sizeText = (Get-Item -LiteralPath $artifact).Length.ToString("N0", $culture)
    Write-Host "artifact: $sizeText bytes, SHA-256 $hash" -ForegroundColor Green

    Write-Host "`n[4/6] copy the artifact to both distribution points" -ForegroundColor Cyan
    $appDir = Join-Path $root "apps\droplet"
    New-Item -ItemType Directory -Force -Path $appDir | Out-Null
    Copy-Item -LiteralPath $artifact -Destination (Join-Path $appDir "droplet.exe") -Force
    Copy-Item -LiteralPath $artifact -Destination (Join-Path $root "site\public\downloads\droplet.exe") -Force
    $sums = "Droplet $ver - SHA-256`n`n$hash  droplet.exe`n"
    [IO.File]::WriteAllText((Join-Path $root "site\public\downloads\SHA256SUMS.txt"), $sums, (New-Object System.Text.UTF8Encoding($false)))
    Write-Host "copied to apps/droplet/ and site/public/downloads/, rewrote SHA256SUMS.txt" -ForegroundColor Green

    if ($Captures) {
        Write-Host "`n[5/6] regenerating captures" -ForegroundColor Cyan
        $capture = Invoke-ChildScript (Join-Path $PSScriptRoot "capture-tabs.ps1") @()
        Write-Host $capture.Text
        if ($capture.ExitCode -ne 0) { throw "capture-tabs.ps1 failed with exit code $($capture.ExitCode)" }
    } else {
        Write-Host "`n[5/6] captures left alone (pass -Captures when the panel changed)" -ForegroundColor Yellow
    }

    Write-Host "`n[6/6] verifying every surface" -ForegroundColor Cyan
    $checkArguments = @()
    if ($SkipTests) { $checkArguments += "-SkipTests" }
    $check = Invoke-ChildScript (Join-Path $PSScriptRoot "check-release.ps1") $checkArguments
    Write-Host $check.Text
    if ($check.ExitCode -ne 0) {
        throw "check-release.ps1 failed: update the surfaces it names, then run this again"
    }

    if ($Tag) {
        $existing = & git tag --list $tagName
        if ($existing -eq $tagName) {
            Write-Host "tag $tagName already exists" -ForegroundColor Yellow
        } else {
            & git tag -a $tagName -m "Droplet $tagName"
            if ($LASTEXITCODE -ne 0) { throw "git tag failed" }
            Write-Host "created tag $tagName" -ForegroundColor Green
        }
    }

    if ($Push) {
        & git push origin main
        if ($LASTEXITCODE -ne 0) { throw "git push origin main failed" }
        if ($Tag) {
            & git push origin $tagName
            if ($LASTEXITCODE -ne 0) { throw "git push origin $tagName failed" }
        }
        Write-Host "pushed to origin" -ForegroundColor Green
    }

    if ($PublishSite) {
        if (-not $Push) { throw "-PublishSite requires -Push" }
        $worktree = Join-Path $root "target\gh-pages-worktree"
        if (-not (Test-Path -LiteralPath (Join-Path $worktree ".git"))) {
            & git worktree prune
            if (Test-Path -LiteralPath $worktree) { Remove-Item -LiteralPath $worktree -Recurse -Force }
            & git worktree add $worktree gh-pages
            if ($LASTEXITCODE -ne 0) { throw "could not create the gh-pages worktree" }
        }
        Get-ChildItem -LiteralPath $worktree -Force |
            Where-Object { $_.Name -ne ".git" } |
            Remove-Item -Recurse -Force
        Copy-Item -Path (Join-Path $root "site\public\*") -Destination $worktree -Recurse -Force
        & git -C $worktree add -A
        & git -C $worktree commit -m "Publish Droplet $ver site and captures."
        if ($LASTEXITCODE -ne 0) { throw "gh-pages commit failed" }
        & git -C $worktree push origin gh-pages
        if ($LASTEXITCODE -ne 0) { throw "gh-pages push failed" }
        Write-Host "published site/public/ to gh-pages" -ForegroundColor Green
    }

    Write-Host "`nDroplet $ver release pass finished." -ForegroundColor Green
    if (-not $Push) { Write-Host "Nothing left this machine. Use -Tag -Push -PublishSite to publish." -ForegroundColor Cyan }
} finally {
    Pop-Location
}
