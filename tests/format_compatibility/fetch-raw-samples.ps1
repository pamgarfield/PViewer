param(
    [switch]$Force,
    [switch]$VerifyOnly
)

$ErrorActionPreference = "Stop"
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$rawDir = Join-Path $PSScriptRoot "samples\raw"
New-Item -ItemType Directory -Force -Path $rawDir | Out-Null

# CC0 1.0 Public Domain camera RAW samples from raw.pixls.us
# Selected for minimal file size and compatibility with rawler 0.8.0.
# Note: sample_raw.raw uses a Panasonic DMC-FZ8, which natively saves RAW files with the .RAW extension.
$samples = @(
    @{
        File   = "sample_cr2.cr2"
        Ext    = ".cr2"
        Camera = "Canon EOS 20D (RAW 3:2)"
        Url    = "https://raw.pixls.us/getfile.php/1018/nice/Canon%20-%20EOS%2020D%20-%20RAW%20(3:2).CR2"
        Sha256 = "db78660d48589130d99e0bc621424851eb0f84df052634fb5bc89c7a02fe7033"
    },
    @{
        File   = "sample_cr3.cr3"
        Ext    = ".cr3"
        Camera = "Canon EOS R6 (3:2)"
        Url    = "https://raw.pixls.us/getfile.php/4659/nice/Canon%20-%20EOS%20R6%20-%203:2.CR3"
        Sha256 = "74abb0a113d075ad9887a058082f40dd2a938c4813a08474d82356f11a027778"
    },
    @{
        File   = "sample_nef.nef"
        Ext    = ".nef"
        Camera = "Nikon D2H (12-bit compressed 3:2)"
        Url    = "https://raw.pixls.us/getfile.php/5227/nice/Nikon%20-%20D2H%20-%2012bit%2012bit%20compressed%20(Lossy%20(type%201))%20(3:2).NEF"
        Sha256 = "155edb938f884ea7372ce98d4ff5f965c3e413b43b95bc9923da6e92082cf914"
    },
    @{
        File   = "sample_nrw.nrw"
        Ext    = ".nrw"
        Camera = "Nikon COOLPIX P1000 (12-bit uncompressed 4:3)"
        Url    = "https://raw.pixls.us/getfile.php/3381/nice/Nikon%20-%20COOLPIX%20P1000%20-%2012bit%2012bit%20uncompressed%20(4:3).NRW"
        Sha256 = "1d9470ee083f914e51aa0be782161b432f27f87dbef551a59ec435f5dbc289dd"
    },
    @{
        File   = "sample_arw.arw"
        Ext    = ".arw"
        Camera = "Sony ILCE-7S (14-bit compressed 3:2)"
        Url    = "https://raw.pixls.us/getfile.php/1582/nice/Sony%20-%20ILCE-7S%20-%2014bit%2014bit%20compressed%20(3:2).ARW"
        Sha256 = "a35ebb2fbec929daa5beb20d1ce5c15a8aac7b1a7a231455387f3df8a7442e07"
    },
    @{
        File   = "sample_dng.dng"
        Ext    = ".dng"
        Camera = "Canon EOS 5D Mark III (16-bit 16:9)"
        Url    = "https://raw.pixls.us/getfile.php/2649/nice/Canon%20-%20EOS%205D%20Mark%20III%20-%2016bit%20(16:9).dng"
        Sha256 = "bc29ac8a37c800346749b9a5a1adc2722357f7f0e49df05a7104454881604b92"
    },
    @{
        File   = "sample_orf.orf"
        Ext    = ".orf"
        Camera = "Olympus E-420 (16-bit 4:3)"
        Url    = "https://raw.pixls.us/getfile.php/2150/nice/Olympus%20-%20E-420%20-%2016bit%20(4:3).ORF"
        Sha256 = "4b981b6e82357514b00183f3c676202625a61684373cc32decb361639ed2eec4"
    },
    @{
        File   = "sample_rw2.rw2"
        Ext    = ".rw2"
        Camera = "Panasonic DMC-LX7 (3:2)"
        Url    = "https://raw.pixls.us/getfile.php/7010/nice/Panasonic%20-%20DMC-LX7%20-%203:2.RW2"
        Sha256 = "18dfc3877e944020299635a8c2fad61fca2485b1c9b67645a495ee870a86e599"
    },
    @{
        File   = "sample_pef.pef"
        Ext    = ".pef"
        Camera = "Pentax K10D (12-bit compressed 3:2)"
        Url    = "https://raw.pixls.us/getfile.php/2239/nice/Pentax%20-%20K10D%20-%2012bit%2012bit%20compressed%20(3:2).PEF"
        Sha256 = "e35ae4154a468be3154f5f462e884ba5941f010d3e8f23d347fbec14809f44d3"
    },
    @{
        File   = "sample_raf.raf"
        Ext    = ".raf"
        Camera = "Fujifilm FinePix S5000 (4:3)"
        Url    = "https://raw.pixls.us/getfile.php/2726/nice/Fujifilm%20-%20FinePix%20S5000%20-%204:3.RAF"
        Sha256 = "dabd5e74521a6980156be9fd4b88d0c37b0fe4d0e0e6f5c12db8cffff1b76297"
    },
    @{
        File   = "sample_raw.raw"
        Ext    = ".raw"
        Camera = "Panasonic DMC-FZ8 (4:3, native .RAW)"
        Url    = "https://raw.pixls.us/getfile.php/2282/nice/Panasonic%20-%20DMC-FZ8%20-%204:3.RAW"
        Sha256 = "a11f1534f3092a4d5f2b57d182f6b06f8d26cf766eb463c3e02b26a338b63b8b"
    }
)

foreach ($item in $samples) {
    $dst = Join-Path $rawDir $item.File
    $exists = Test-Path -LiteralPath $dst

    if ($VerifyOnly) {
        if (-not $exists) {
            throw "Missing RAW sample: $dst (run fetch-raw-samples.ps1 without -VerifyOnly)"
        }
        $actual = (Get-FileHash -LiteralPath $dst -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($actual -ne $item.Sha256) {
            throw "SHA-256 mismatch for $($item.File): expected $($item.Sha256), got $actual"
        }
        $len = (Get-Item -LiteralPath $dst).Length
        Write-Host ("  OK  {0,-16} {1,10} B  {2}  [{3}]" -f $item.File, $len, $item.Sha256.Substring(0, 12), $item.Camera)
        continue
    }

    $needsDownload = $Force -or -not $exists
    if (-not $needsDownload) {
        $existingHash = (Get-FileHash -LiteralPath $dst -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($existingHash -ne $item.Sha256) {
            Write-Warning "$($item.File) hash mismatch; re-downloading..."
            $needsDownload = $true
        }
    }

    if ($needsDownload) {
        Write-Host "Downloading $($item.File) ($($item.Camera))..."
        $tmp = "$dst.tmp"
        $wc = New-Object System.Net.WebClient
        try {
            $wc.Headers.Add("User-Agent", "PViewer-FormatCorpus/1.0")
            $wc.DownloadFile($item.Url, $tmp)
        } finally {
            $wc.Dispose()
        }
        $actual = (Get-FileHash -LiteralPath $tmp -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($actual -ne $item.Sha256) {
            Remove-Item -LiteralPath $tmp -Force -ErrorAction SilentlyContinue
            throw "SHA-256 mismatch for $($item.File): expected $($item.Sha256), got $actual"
        }
        Move-Item -LiteralPath $tmp -Destination $dst -Force
    }

    $len = (Get-Item -LiteralPath $dst).Length
    Write-Host ("  OK  {0,-16} {1,10} B  {2}  [{3}]" -f $item.File, $len, $item.Sha256.Substring(0, 12), $item.Camera)
}

Write-Host "All 11 RAW samples verified (CC0 1.0)."
