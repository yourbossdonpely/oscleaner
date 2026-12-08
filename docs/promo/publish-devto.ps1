# Publishes docs/promo/devto-launch.md to dev.to from YOUR machine.
# Your API key is typed hidden, used once, and never leaves this run:
# it is NOT printed, logged, or sent anywhere except dev.to over HTTPS.
#
#   .\publish-devto.ps1            # creates a private DRAFT (safe default)
#   .\publish-devto.ps1 -Publish   # goes LIVE immediately (confirm first!)
#
# Get a key: dev.to -> Settings -> Account -> API keys (bottom of page).
param([switch]$Publish)

$ErrorActionPreference = 'Stop'

$title = 'OS Cleaner by Don PELY — the system cleaner that never scares you into deleting'
$tags = @('opensource', 'rust', 'showdev', 'productivity')
$cover = 'https://raw.githubusercontent.com/yourbossdonpely/oscleaner/main/docs/screenshots/v0.13-polish-care.png'

$md = Join-Path $PSScriptRoot 'devto-launch.md'
if (-not (Test-Path $md)) { throw "draft not found: $md" }
$raw = Get-Content $md -Raw -Encoding utf8
$parts = $raw -split '--- body starts below this line ---'
if ($parts.Count -lt 2) { throw 'body marker missing in draft file' }
$body = $parts[1].Trim()
if ($body.Length -lt 100) { throw 'parsed body suspiciously short, aborting' }

$sec = Read-Host 'dev.to API key (hidden input)' -AsSecureString
$ptr = [Runtime.InteropServices.Marshal]::SecureStringToBSTR($sec)
try {
  $apiKey = [Runtime.InteropServices.Marshal]::PtrToStringAuto($ptr)
} finally {
  [Runtime.InteropServices.Marshal]::ZeroFreeBSTR($ptr)
}
if ([string]::IsNullOrWhiteSpace($apiKey)) { throw 'empty key' }

if ($Publish) {
  Write-Host "LIVE publish: $title"
  $yn = Read-Host 'Type YES to publish it live now'
  if ($yn -ne 'YES') { throw 'aborted: type exactly YES to go live' }
} else {
  Write-Host 'Creating private draft...'
}

$payload = @{
  article = @{
    title         = $title
    body_markdown = $body
    tags          = $tags
    cover_image   = $cover
    published     = [bool]$Publish
  }
} | ConvertTo-Json -Depth 5

try {
  $res = Invoke-RestMethod -Uri 'https://dev.to/api/articles' -Method Post `
    -Headers @{ 'api-key' = $apiKey } -ContentType 'application/json' `
    -Body $payload -TimeoutSec 60
  Write-Host ''
  Write-Host "id:  $($res.id)"
  Write-Host "url: $($res.url)"
} catch {
  $detail = $_.ErrorDetails.Message
  if ($detail) { Write-Host $detail }
  throw "dev.to POST failed: $($_.Exception.Message)"
} finally {
  $apiKey = $null
  Remove-Variable apiKey -ErrorAction SilentlyContinue
}
