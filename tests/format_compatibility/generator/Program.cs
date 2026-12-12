using System.Buffers.Binary;
using System.IO.Compression;
using System.Text;
using ImageMagick;
using ImageMagick.Drawing;

namespace SampleGenerator;

internal static class Program
{
    private const long MaxGeneratedFileBytes = 200 * 1024;

    public static int Main(string[] args)
    {
        try
        {
            if (args.Length >= 2 && args[0] == "--inspect-raw")
            {
                InspectRawDirectory(Path.GetFullPath(args[1]));
                return 0;
            }

            if (args.Length < 1)
            {
                Console.Error.WriteLine("Usage: SampleGenerator <samplesDir>");
                Console.Error.WriteLine("       SampleGenerator --inspect-raw <rawDir>");
                return 2;
            }

            string samplesDir = Path.GetFullPath(args[0]);
            Directory.CreateDirectory(samplesDir);
            Directory.CreateDirectory(Path.Combine(samplesDir, "corrupt"));
            Directory.CreateDirectory(Path.Combine(samplesDir, "large"));

            GenerateFormatSamples(samplesDir);
            GenerateExtraFixtures(samplesDir);
            GenerateCorruptFixtures(samplesDir);
            GenerateLargePng(samplesDir);
            VerifyCorpus(samplesDir);

            Console.WriteLine("All generated, copied, and downloaded samples verified successfully.");
            return 0;
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine($"ERROR: {ex}");
            return 1;
        }
    }

    private static MagickImage CreatePatternImage(
        uint width,
        uint height,
        IMagickColor<ushort> bg,
        IMagickColor<ushort> fg,
        IMagickColor<ushort> accent)
    {
        var img = new MagickImage(bg, width, height)
        {
            Depth = 8
        };
        var draw = new Drawables()
            .FillColor(fg)
            .Rectangle(
                Math.Max(2.0, width * 0.1),
                Math.Max(2.0, height * 0.12),
                Math.Max(4.0, width * 0.9),
                Math.Max(4.0, height * 0.88))
            .FillColor(accent)
            .Rectangle(
                Math.Max(2.0, width * 0.14),
                Math.Max(2.0, height * 0.16),
                Math.Max(6.0, width * 0.42),
                Math.Max(6.0, height * 0.45));
        img.Draw(draw);
        img.Depth = 8;
        return img;
    }

    private static void GenerateFormatSamples(string samplesDir)
    {
        // .jpeg, .jpe, .jfif (baseline JPEGs)
        WriteJpeg(Path.Combine(samplesDir, "sample_jpeg.jpeg"), 300, 200, MagickColors.CornflowerBlue, MagickColors.Gold, MagickColors.Crimson, progressive: false);
        WriteJpeg(Path.Combine(samplesDir, "sample_jpe.jpe"), 280, 180, MagickColors.SeaGreen, MagickColors.Wheat, MagickColors.DarkRed, progressive: false);
        WriteJpeg(Path.Combine(samplesDir, "sample_jfif.jfif"), 260, 170, MagickColors.SlateBlue, MagickColors.PeachPuff, MagickColors.Navy, progressive: false);

        // .dib (24-bit uncompressed BMP3)
        {
            using var img = CreatePatternImage(240, 160, MagickColors.Teal, MagickColors.Cornsilk, MagickColors.DarkOrange);
            img.Alpha(AlphaOption.Remove);
            img.ColorType = ColorType.TrueColor;
            img.Settings.Compression = CompressionMethod.NoCompression;
            img.Write(Path.Combine(samplesDir, "sample_dib.dib"), MagickFormat.Bmp3);
        }

        // .rle (8-bit palettized Windows BMP with RLE8 compression)
        {
            using var img = CreatePatternImage(220, 140, MagickColors.MidnightBlue, MagickColors.LightSkyBlue, MagickColors.Coral);
            img.Alpha(AlphaOption.Remove);
            img.Quantize(new QuantizeSettings { Colors = 16, DitherMethod = DitherMethod.No });
            img.ColorType = ColorType.Palette;
            img.Settings.Compression = CompressionMethod.RLE;
            img.Write(Path.Combine(samplesDir, "sample_rle.rle"), MagickFormat.Bmp3);
        }

        // .tiff (single-page RGB LZW)
        {
            using var img = CreatePatternImage(250, 160, MagickColors.DarkOliveGreen, MagickColors.Khaki, MagickColors.Firebrick);
            img.Alpha(AlphaOption.Remove);
            img.ColorType = ColorType.TrueColor;
            img.Settings.Compression = CompressionMethod.LZW;
            img.Write(Path.Combine(samplesDir, "sample_tiff.tiff"), MagickFormat.Tiff);
        }

        // .cur (Windows cursor: ICO container with type=2 and hotspot)
        {
            using var img = CreatePatternImage(48, 32, MagickColors.Indigo, MagickColors.White, MagickColors.Yellow);
            byte[] bytes = img.ToByteArray(MagickFormat.Ico);
            // ICONDIR.idType = 2 (Cursor), ICONDIRENTRY hotspot (4, 4)
            bytes[2] = 2;
            bytes[3] = 0;
            bytes[10] = 4;
            bytes[11] = 0;
            bytes[12] = 4;
            bytes[13] = 0;
            File.WriteAllBytes(Path.Combine(samplesDir, "sample_cur.cur"), bytes);
        }

        // .avif
        {
            using var img = CreatePatternImage(230, 150, MagickColors.DarkSlateBlue, MagickColors.LightGoldenrodYellow, MagickColors.Tomato);
            img.Alpha(AlphaOption.Remove);
            img.Quality = 80;
            img.Write(Path.Combine(samplesDir, "sample_avif.avif"), MagickFormat.Avif);
        }

        // .jxl
        {
            using var img = CreatePatternImage(210, 130, MagickColors.ForestGreen, MagickColors.MintCream, MagickColors.DarkOrange);
            img.Alpha(AlphaOption.Remove);
            img.Quality = 85;
            img.Write(Path.Combine(samplesDir, "sample_jxl.jxl"), MagickFormat.Jxl);
        }

        // .psd (8-bit RGB with composite + 2 layers)
        {
            using var col = new MagickImageCollection();
            var composite = CreatePatternImage(200, 120, MagickColors.SteelBlue, MagickColors.Crimson, MagickColors.Gold);
            composite.Alpha(AlphaOption.Remove);
            composite.ColorType = ColorType.TrueColor;
            composite.Settings.Compression = CompressionMethod.RLE;

            var layer1 = new MagickImage(MagickColors.SteelBlue, 200, 120)
            {
                Depth = 8,
                Label = "Background"
            };
            layer1.Alpha(AlphaOption.Remove);
            layer1.ColorType = ColorType.TrueColor;

            var layer2 = new MagickImage(MagickColors.Crimson, 120, 70)
            {
                Depth = 8,
                Label = "Overlay",
                Page = new MagickGeometry(40, 25, 120, 70)
            };
            layer2.Draw(new Drawables().FillColor(MagickColors.Gold).Rectangle(10, 10, 45, 35));
            layer2.Depth = 8;
            layer2.Alpha(AlphaOption.Remove);
            layer2.ColorType = ColorType.TrueColor;

            col.Add(composite);
            col.Add(layer1);
            col.Add(layer2);
            col.Write(Path.Combine(samplesDir, "sample_psd.psd"), MagickFormat.Psd);
        }

        // .psd (16-bit RGB)
        {
            using var img = CreatePatternImage(140, 90, MagickColors.Teal, MagickColors.Gold, MagickColors.Coral);
            img.Depth = 16;
            img.Alpha(AlphaOption.Remove);
            img.ColorType = ColorType.TrueColor;
            img.Settings.Compression = CompressionMethod.RLE;
            img.Write(Path.Combine(samplesDir, "sample_psd16.psd"), MagickFormat.Psd);
        }

        // .pcx
        {
            using var img = CreatePatternImage(190, 120, MagickColors.DarkCyan, MagickColors.Bisque, MagickColors.Crimson);
            img.Alpha(AlphaOption.Remove);
            img.ColorType = ColorType.TrueColor;
            img.Write(Path.Combine(samplesDir, "sample_pcx.pcx"), MagickFormat.Pcx);
        }

        // .dds (DXT1 / BC1)
        {
            using var img = CreatePatternImage(128, 96, MagickColors.Navy, MagickColors.Gold, MagickColors.Coral);
            img.Alpha(AlphaOption.Remove);
            img.Settings.SetDefine(MagickFormat.Dds, "compression", "dxt1");
            img.Settings.SetDefine(MagickFormat.Dds, "mipmaps", "0");
            img.Write(Path.Combine(samplesDir, "sample_dds.dds"), MagickFormat.Dds);
        }

        // .dds (DXT5 / BC3 with alpha)
        {
            using var img = CreatePatternImage(160, 96, MagickColors.DarkMagenta, MagickColors.Cyan, MagickColors.White);
            img.Alpha(AlphaOption.Set);
            img.Draw(new Drawables()
                .FillColor(new MagickColor(0, 0, 65535, 32768))
                .Rectangle(24, 18, 120, 74));
            img.Depth = 8;
            img.Settings.SetDefine(MagickFormat.Dds, "compression", "dxt5");
            img.Settings.SetDefine(MagickFormat.Dds, "mipmaps", "0");
            img.Write(Path.Combine(samplesDir, "sample_dds_dxt5.dds"), MagickFormat.Dds);
        }

        // .svg (hand-written clean SVG, intrinsic 200x120 -> 300x180 at 144 DPI)
        {
            const string svg = """
                <svg xmlns="http://www.w3.org/2000/svg" width="200" height="120" viewBox="0 0 200 120">
                  <rect x="10" y="10" width="180" height="100" rx="12" fill="#2B5B84" />
                  <rect x="24" y="24" width="64" height="44" rx="6" fill="#F2C14E" />
                  <circle cx="140" cy="60" r="28" fill="#E05A47" />
                  <polygon points="105,94 175,94 140,48" fill="#F7FFF7" fill-opacity="0.85" />
                </svg>
                """;
            File.WriteAllText(Path.Combine(samplesDir, "sample_svg.svg"), svg.Replace("\r\n", "\n") + "\n", new UTF8Encoding(false));
        }

        // .jp2 (JP2 container)
        {
            using var img = CreatePatternImage(230, 155, MagickColors.RoyalBlue, MagickColors.PaleGreen, MagickColors.Crimson);
            img.Alpha(AlphaOption.Remove);
            img.Quality = 80;
            img.Write(Path.Combine(samplesDir, "sample_jp2.jp2"), MagickFormat.Jp2);
        }

        // .j2k (raw JPEG 2000 codestream)
        {
            using var img = CreatePatternImage(195, 125, MagickColors.SaddleBrown, MagickColors.Moccasin, MagickColors.SteelBlue);
            img.Alpha(AlphaOption.Remove);
            img.Quality = 80;
            img.Write(Path.Combine(samplesDir, "sample_j2k.j2k"), MagickFormat.J2k);
        }

        // .pbm (1-bit binary PBM P4)
        {
            using var img = CreatePatternImage(136, 88, MagickColors.Black, MagickColors.White, MagickColors.Black);
            img.Threshold(new Percentage(50));
            img.Depth = 1;
            img.Write(Path.Combine(samplesDir, "sample_pbm.pbm"), MagickFormat.Pbm);
        }

        // .pgm (8-bit binary PGM P5)
        {
            using var img = CreatePatternImage(132, 86, MagickColors.DarkSlateGray, MagickColors.LightGray, MagickColors.White);
            img.ColorType = ColorType.Grayscale;
            img.Depth = 8;
            img.Write(Path.Combine(samplesDir, "sample_pgm.pgm"), MagickFormat.Pgm);
        }

        // .ppm (8-bit binary PPM P6)
        {
            using var img = CreatePatternImage(144, 92, MagickColors.DarkBlue, MagickColors.LightYellow, MagickColors.OrangeRed);
            img.Alpha(AlphaOption.Remove);
            img.ColorType = ColorType.TrueColor;
            img.Depth = 8;
            img.Write(Path.Combine(samplesDir, "sample_ppm.ppm"), MagickFormat.Ppm);
        }

        // .qoi
        {
            using var img = CreatePatternImage(176, 112, MagickColors.CadetBlue, MagickColors.Cornsilk, MagickColors.Tomato);
            img.Alpha(AlphaOption.Remove);
            img.Depth = 8;
            img.Write(Path.Combine(samplesDir, "sample_qoi.qoi"), MagickFormat.Qoi);
        }

        // .exr (16-bit half-float RGB with ZIP compression)
        {
            using var img = CreatePatternImage(120, 80, MagickColors.MidnightBlue, MagickColors.Gold, MagickColors.Crimson);
            img.Alpha(AlphaOption.Remove);
            img.Settings.SetDefine(MagickFormat.Exr, "compression", "zip");
            img.Settings.SetDefine(MagickFormat.Exr, "color-type", "RGB");
            img.Write(Path.Combine(samplesDir, "sample_exr.exr"), MagickFormat.Exr);
        }

        // .hdr (Radiance RGBE)
        {
            using var img = CreatePatternImage(140, 90, MagickColors.DarkRed, MagickColors.LightCyan, MagickColors.Gold);
            img.Alpha(AlphaOption.Remove);
            img.Write(Path.Combine(samplesDir, "sample_hdr.hdr"), MagickFormat.Hdr);
        }
    }

    private static void WriteJpeg(
        string path,
        uint width,
        uint height,
        IMagickColor<ushort> bg,
        IMagickColor<ushort> fg,
        IMagickColor<ushort> accent,
        bool progressive)
    {
        using var img = CreatePatternImage(width, height, bg, fg, accent);
        img.Alpha(AlphaOption.Remove);
        img.Quality = 85;
        img.Write(path, progressive ? MagickFormat.Pjpeg : MagickFormat.Jpeg);
    }

    private static void GenerateExtraFixtures(string samplesDir)
    {
        // exif_orientation_6.jpg: stored 300x200 with EXIF Orientation=6 (displayed 200x300)
        {
            using var img = CreatePatternImage(300, 200, MagickColors.SteelBlue, MagickColors.Gold, MagickColors.Crimson);
            img.Alpha(AlphaOption.Remove);
            img.Quality = 88;
            img.Orientation = OrientationType.RightTop;
            var profile = new ExifProfile();
            profile.SetValue(ExifTag.Orientation, (ushort)6);
            img.SetProfile(profile);
            img.Write(Path.Combine(samplesDir, "exif_orientation_6.jpg"), MagickFormat.Jpeg);
        }

        // exif_camera.jpg: metadata fixture
        {
            using var img = CreatePatternImage(264, 176, MagickColors.ForestGreen, MagickColors.Wheat, MagickColors.Orange);
            img.Alpha(AlphaOption.Remove);
            img.Quality = 88;
            var profile = new ExifProfile();
            profile.SetValue(ExifTag.Make, "PViewerCam");
            profile.SetValue(ExifTag.Model, "Test 1");
            profile.SetValue(ExifTag.LensModel, "50mm Lens");
            profile.SetValue(ExifTag.FNumber, new Rational(28, 10, simplify: false));
            profile.SetValue(ExifTag.ExposureTime, new Rational(1, 60, simplify: false));
            profile.SetValue(ExifTag.ISOSpeedRatings, new ushort[] { 100 });
            profile.SetValue(ExifTag.FocalLength, new Rational(42, 10, simplify: false));
            profile.SetValue(ExifTag.DateTimeOriginal, "2024:05:01 12:34:56");
            img.SetProfile(profile);
            img.Write(Path.Combine(samplesDir, "exif_camera.jpg"), MagickFormat.Jpeg);
        }

        // progressive.jpg
        WriteJpeg(Path.Combine(samplesDir, "progressive.jpg"), 272, 184, MagickColors.DarkCyan, MagickColors.Bisque, MagickColors.Coral, progressive: true);

        // png16.png (16-bit RGB PNG)
        {
            using var img = CreatePatternImage(164, 108, MagickColors.DarkSlateBlue, MagickColors.LightGreen, MagickColors.Coral);
            img.Alpha(AlphaOption.Remove);
            img.Depth = 16;
            img.Write(Path.Combine(samplesDir, "png16.png"), MagickFormat.Png48);
        }

        // alpha.png (8-bit RGBA PNG with transparent and semi-transparent regions)
        {
            using var img = new MagickImage(MagickColors.Transparent, 184, 124)
            {
                Depth = 8
            };
            img.Alpha(AlphaOption.Set);
            img.Draw(new Drawables()
                .FillColor(new MagickColor(65535, 20000, 10000, 65535))
                .Rectangle(16, 14, 110, 86)
                .FillColor(new MagickColor(8000, 45000, 65535, 32768))
                .Rectangle(60, 38, 168, 110));
            img.Depth = 8;
            img.Write(Path.Combine(samplesDir, "alpha.png"), MagickFormat.Png32);
        }

        // gif_delays.gif (3 frames, delays 10, 1, 50 centiseconds)
        {
            using var col = new MagickImageCollection();
            var f1 = CreatePatternImage(140, 90, MagickColors.Crimson, MagickColors.White, MagickColors.Black);
            f1.AnimationDelay = 10;
            var f2 = CreatePatternImage(140, 90, MagickColors.SeaGreen, MagickColors.White, MagickColors.Gold);
            f2.AnimationDelay = 1;
            var f3 = CreatePatternImage(140, 90, MagickColors.RoyalBlue, MagickColors.White, MagickColors.Coral);
            f3.AnimationDelay = 50;
            col.Add(f1);
            col.Add(f2);
            col.Add(f3);
            col.Write(Path.Combine(samplesDir, "gif_delays.gif"), MagickFormat.Gif);
        }
    }

    private static void GenerateCorruptFixtures(string samplesDir)
    {
        string corruptDir = Path.Combine(samplesDir, "corrupt");

        // 1. zero_bytes.jpg
        File.WriteAllBytes(Path.Combine(corruptDir, "zero_bytes.jpg"), Array.Empty<byte>());

        // 2. truncated.jpg (first 50% of sample_jpeg.jpeg)
        byte[] validJpeg = File.ReadAllBytes(Path.Combine(samplesDir, "sample_jpeg.jpeg"));
        File.WriteAllBytes(Path.Combine(corruptDir, "truncated.jpg"), validJpeg.AsSpan(0, validJpeg.Length / 2).ToArray());

        // 3. garbage.png (4 KB deterministic random bytes, not PNG magic)
        var rng = new Random(0x50564945);
        byte[] garbage = new byte[4096];
        rng.NextBytes(garbage);
        if (garbage[0] == 0x89)
        {
            garbage[0] = 0x42;
        }
        File.WriteAllBytes(Path.Combine(corruptDir, "garbage.png"), garbage);

        // 4. png_named.jpg (exact copy of valid sample_02.png)
        File.Copy(
            Path.Combine(samplesDir, "sample_02.png"),
            Path.Combine(corruptDir, "png_named.jpg"),
            overwrite: true);

        // 5. text_named.bmp
        File.WriteAllText(
            Path.Combine(corruptDir, "text_named.bmp"),
            "This is plain UTF-8 text, not a Windows BMP image.\n",
            new UTF8Encoding(false));

        // 6. bomb_header.png (valid PNG signature + 100000x100000 IHDR + tiny IDAT + IEND)
        string bombPath = Path.Combine(corruptDir, "bomb_header.png");
        using var fs = File.Create(bombPath);
        WritePngSignature(fs);
        WritePngIhdr(fs, 100_000, 100_000, bitDepth: 8, colorType: 2);
        using (var idatMs = new MemoryStream())
        {
            using (var zlib = new ZLibStream(idatMs, CompressionLevel.Optimal, leaveOpen: true))
            {
                zlib.Write(new byte[10]);
            }
            WritePngChunk(fs, "IDAT", idatMs.ToArray());
        }
        WritePngChunk(fs, "IEND", ReadOnlySpan<byte>.Empty);
    }

    private static void GenerateLargePng(string samplesDir)
    {
        const int width = 20_000;
        const int height = 15_000;
        string largePath = Path.Combine(samplesDir, "large", "huge_20000x15000.png");

        using var compressed = new MemoryStream();
        using (var zlib = new ZLibStream(compressed, CompressionLevel.Fastest, leaveOpen: true))
        {
            byte[] firstRow = new byte[1 + width * 3];
            firstRow[0] = 0; // None filter
            for (int x = 0; x < width; x++)
            {
                byte r = (byte)((x / 1000) % 2 == 0 ? 0x33 : 0x55);
                firstRow[1 + x * 3] = r;
                firstRow[2 + x * 3] = 0x66;
                firstRow[3 + x * 3] = 0x99;
            }
            zlib.Write(firstRow);

            // Filter type 2 (Up) with zero deltas repeats the first row identically
            byte[] upZeroRow = new byte[1 + width * 3];
            upZeroRow[0] = 2;
            for (int y = 1; y < height; y++)
            {
                zlib.Write(upZeroRow);
            }
        }

        byte[] idatBytes = compressed.ToArray();
        using var fs = File.Create(largePath);
        WritePngSignature(fs);
        WritePngIhdr(fs, width, height, bitDepth: 8, colorType: 2);

        const int maxChunk = 65_536;
        for (int offset = 0; offset < idatBytes.Length; offset += maxChunk)
        {
            int len = Math.Min(maxChunk, idatBytes.Length - offset);
            WritePngChunk(fs, "IDAT", idatBytes.AsSpan(offset, len));
        }
        WritePngChunk(fs, "IEND", ReadOnlySpan<byte>.Empty);
    }

    private static void WritePngSignature(Stream s) =>
        s.Write(new byte[] { 0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A });

    private static void WritePngIhdr(Stream s, int width, int height, byte bitDepth, byte colorType)
    {
        Span<byte> ihdr = stackalloc byte[13];
        BinaryPrimitives.WriteInt32BigEndian(ihdr[..4], width);
        BinaryPrimitives.WriteInt32BigEndian(ihdr.Slice(4, 4), height);
        ihdr[8] = bitDepth;
        ihdr[9] = colorType;
        ihdr[10] = 0; // deflate
        ihdr[11] = 0; // standard filter
        ihdr[12] = 0; // non-interlaced
        WritePngChunk(s, "IHDR", ihdr);
    }

    private static void WritePngChunk(Stream s, string type, ReadOnlySpan<byte> payload)
    {
        Span<byte> lenBuf = stackalloc byte[4];
        BinaryPrimitives.WriteUInt32BigEndian(lenBuf, (uint)payload.Length);
        s.Write(lenBuf);

        byte[] typeAndData = new byte[4 + payload.Length];
        Encoding.ASCII.GetBytes(type, typeAndData.AsSpan(0, 4));
        payload.CopyTo(typeAndData.AsSpan(4));
        s.Write(typeAndData);

        uint crc = ComputeCrc32(typeAndData);
        Span<byte> crcBuf = stackalloc byte[4];
        BinaryPrimitives.WriteUInt32BigEndian(crcBuf, crc);
        s.Write(crcBuf);
    }

    private static uint ComputeCrc32(ReadOnlySpan<byte> data)
    {
        uint crc = 0xFFFFFFFFu;
        foreach (byte b in data)
        {
            crc ^= b;
            for (int bit = 0; bit < 8; bit++)
            {
                crc = (crc & 1) != 0 ? (crc >> 1) ^ 0xEDB88320u : crc >> 1;
            }
        }
        return ~crc;
    }

    private static void VerifyCorpus(string samplesDir)
    {
        Console.WriteLine("Verifying generated, copied, and downloaded samples...");

        // 1. Legacy 8 samples
        AssertSingleOrMulti(samplesDir, "sample_01.jpg", 320, 240, 1);
        AssertSingleOrMulti(samplesDir, "sample_02.png", 256, 192, 1);
        AssertSingleOrMulti(samplesDir, "sample_03.webp", 200, 150, 1);
        AssertSingleOrMulti(samplesDir, "sample_04.bmp", 160, 120, 1);
        AssertSingleOrMulti(samplesDir, "sample_05.ico", 64, 64, 1);
        AssertSingleOrMulti(samplesDir, "sample_06_anim.gif", 120, 90, 2);
        AssertSingleOrMulti(samplesDir, "sample_07_multipage.tif", 180, 140, 2);
        AssertSingleOrMulti(samplesDir, "sample_08.tga", 100, 80, 1);

        // 2. Generated samples (under 200 KB)
        AssertGenerated(samplesDir, "sample_jpeg.jpeg", 300, 200, 1);
        AssertGenerated(samplesDir, "sample_jpe.jpe", 280, 180, 1);
        AssertGenerated(samplesDir, "sample_jfif.jfif", 260, 170, 1);
        AssertGenerated(samplesDir, "sample_dib.dib", 240, 160, 1);
        AssertGenerated(samplesDir, "sample_rle.rle", 220, 140, 1);
        AssertGenerated(samplesDir, "sample_tiff.tiff", 250, 160, 1);
        AssertGenerated(samplesDir, "sample_cur.cur", 48, 32, 1, MagickFormat.Cur);
        AssertGenerated(samplesDir, "sample_avif.avif", 230, 150, 1);
        AssertGenerated(samplesDir, "sample_jxl.jxl", 210, 130, 1);
        AssertGenerated(samplesDir, "sample_psd.psd", 200, 120, 3); // composite + 2 layers in Magick collection
        AssertGenerated(samplesDir, "sample_psd16.psd", 140, 90, 2); // composite + 1 layer in Magick collection
        AssertGenerated(samplesDir, "sample_pcx.pcx", 190, 120, 1);
        AssertGenerated(samplesDir, "sample_dds.dds", 128, 96, 1);
        AssertGenerated(samplesDir, "sample_dds_dxt5.dds", 160, 96, 1);
        AssertGenerated(samplesDir, "sample_jp2.jp2", 230, 155, 1);
        AssertGenerated(samplesDir, "sample_j2k.j2k", 195, 125, 1);
        AssertGenerated(samplesDir, "sample_pbm.pbm", 136, 88, 1);
        AssertGenerated(samplesDir, "sample_pgm.pgm", 132, 86, 1);
        AssertGenerated(samplesDir, "sample_ppm.ppm", 144, 92, 1);
        AssertGenerated(samplesDir, "sample_qoi.qoi", 176, 112, 1);
        AssertGenerated(samplesDir, "sample_exr.exr", 120, 80, 1);
        AssertGenerated(samplesDir, "sample_hdr.hdr", 140, 90, 1);

        // Format-specific structural assertions
        // RLE8 BMP check
        byte[] rleBytes = File.ReadAllBytes(Path.Combine(samplesDir, "sample_rle.rle"));
        ushort rleBpp = BinaryPrimitives.ReadUInt16LittleEndian(rleBytes.AsSpan(28, 2));
        uint rleComp = BinaryPrimitives.ReadUInt32LittleEndian(rleBytes.AsSpan(30, 4));
        if (rleBpp != 8 || rleComp != 1)
            throw new InvalidOperationException($"sample_rle.rle invalid BMP header: bpp={rleBpp}, compression={rleComp}");

        // CUR type=2 check
        byte[] curBytes = File.ReadAllBytes(Path.Combine(samplesDir, "sample_cur.cur"));
        if (BinaryPrimitives.ReadUInt16LittleEndian(curBytes.AsSpan(2, 2)) != 2)
            throw new InvalidOperationException("sample_cur.cur does not have ICONDIR type=2");

        // PSD 8-bit 2-layer + composite check, PSD 16-bit check
        byte[] psd8 = File.ReadAllBytes(Path.Combine(samplesDir, "sample_psd.psd"));
        if (Encoding.ASCII.GetString(psd8, 0, 4) != "8BPS" ||
            BinaryPrimitives.ReadUInt16BigEndian(psd8.AsSpan(12, 2)) != 3 ||
            BinaryPrimitives.ReadUInt16BigEndian(psd8.AsSpan(22, 2)) != 8 ||
            BinaryPrimitives.ReadUInt16BigEndian(psd8.AsSpan(24, 2)) != 3)
            throw new InvalidOperationException("sample_psd.psd header check failed.");

        byte[] psd16 = File.ReadAllBytes(Path.Combine(samplesDir, "sample_psd16.psd"));
        if (Encoding.ASCII.GetString(psd16, 0, 4) != "8BPS" ||
            BinaryPrimitives.ReadUInt16BigEndian(psd16.AsSpan(12, 2)) != 3 ||
            BinaryPrimitives.ReadUInt16BigEndian(psd16.AsSpan(22, 2)) != 16 ||
            BinaryPrimitives.ReadUInt16BigEndian(psd16.AsSpan(24, 2)) != 3)
            throw new InvalidOperationException("sample_psd16.psd header check failed.");

        // DDS FourCC checks
        byte[] dds1 = File.ReadAllBytes(Path.Combine(samplesDir, "sample_dds.dds"));
        if (Encoding.ASCII.GetString(dds1, 84, 4) != "DXT1")
            throw new InvalidOperationException("sample_dds.dds is not DXT1.");
        byte[] dds5 = File.ReadAllBytes(Path.Combine(samplesDir, "sample_dds_dxt5.dds"));
        if (Encoding.ASCII.GetString(dds5, 84, 4) != "DXT5")
            throw new InvalidOperationException("sample_dds_dxt5.dds is not DXT5.");

        // EXR half-float check
        byte[] exrBytes = File.ReadAllBytes(Path.Combine(samplesDir, "sample_exr.exr"));
        if (exrBytes[0] != 0x76 || exrBytes[1] != 0x2F || exrBytes[2] != 0x31 || exrBytes[3] != 0x01)
            throw new InvalidOperationException("sample_exr.exr invalid magic.");
        string exrAscii = Encoding.Latin1.GetString(exrBytes, 0, Math.Min(512, exrBytes.Length));
        int chIdx = exrAscii.IndexOf("chlist\0", StringComparison.Ordinal);
        if (chIdx < 0)
            throw new InvalidOperationException("sample_exr.exr missing chlist.");
        // First channel entry: "B\0" + int32 pixelType (1 == HALF)
        int bIdx = chIdx + "chlist\0".Length + 4; // skip "chlist\0" + attrSize(4)
        int firstPixelType = BinaryPrimitives.ReadInt32LittleEndian(exrBytes.AsSpan(bIdx + 2, 4));
        if (firstPixelType != 1)
            throw new InvalidOperationException($"sample_exr.exr expected HALF pixel type (1), got {firstPixelType}");

        // SVG check at 144 DPI -> 300x180
        string svgPath = Path.Combine(samplesDir, "sample_svg.svg");
        AssertUnderMaxSize(svgPath);
        using (var svgImg = new MagickImage(svgPath, new MagickReadSettings
        {
            Density = new Density(144, 144),
            BackgroundColor = MagickColors.Transparent
        }))
        {
            if (svgImg.Width != 300 || svgImg.Height != 180)
                throw new InvalidOperationException($"sample_svg.svg rendered to {svgImg.Width}x{svgImg.Height} at 144 DPI, expected 300x180.");
        }

        // HEIC/HEIF (downloaded by generate-samples.ps1)
        if (File.Exists(Path.Combine(samplesDir, "sample_heic.heic")))
            AssertGenerated(samplesDir, "sample_heic.heic", 451, 461, 1);
        if (File.Exists(Path.Combine(samplesDir, "sample_heif.heif")))
            AssertGenerated(samplesDir, "sample_heif.heif", 29, 100, 1);

        // 3. Extra fixtures
        // exif_orientation_6.jpg
        string orientPath = Path.Combine(samplesDir, "exif_orientation_6.jpg");
        AssertUnderMaxSize(orientPath);
        using (var oImg = new MagickImage(orientPath))
        {
            var ep = oImg.GetExifProfile() ?? throw new InvalidOperationException("exif_orientation_6.jpg missing EXIF.");
            ushort? orient = ep.GetValue(ExifTag.Orientation)?.Value;
            if (oImg.Width != 300 || oImg.Height != 200 || orient != 6)
                throw new InvalidOperationException($"exif_orientation_6.jpg invalid stored state: {oImg.Width}x{oImg.Height}, orient={orient}");
            oImg.AutoOrient();
            if (oImg.Width != 200 || oImg.Height != 300)
                throw new InvalidOperationException($"exif_orientation_6.jpg AutoOrient gave {oImg.Width}x{oImg.Height}");
        }

        // exif_camera.jpg
        string camPath = Path.Combine(samplesDir, "exif_camera.jpg");
        AssertGenerated(samplesDir, "exif_camera.jpg", 264, 176, 1);
        using (var cImg = new MagickImage(camPath))
        {
            var ep = cImg.GetExifProfile() ?? throw new InvalidOperationException("exif_camera.jpg missing EXIF.");
            if (ep.GetValue(ExifTag.Make)?.Value != "PViewerCam" ||
                ep.GetValue(ExifTag.Model)?.Value != "Test 1" ||
                ep.GetValue(ExifTag.LensModel)?.Value != "50mm Lens" ||
                ep.GetValue(ExifTag.FNumber)?.Value.ToString() != "28/10" ||
                ep.GetValue(ExifTag.ExposureTime)?.Value.ToString() != "1/60" ||
                ep.GetValue(ExifTag.ISOSpeedRatings)?.Value?[0] != 100 ||
                ep.GetValue(ExifTag.FocalLength)?.Value.ToString() != "42/10" ||
                ep.GetValue(ExifTag.DateTimeOriginal)?.Value != "2024:05:01 12:34:56")
            {
                throw new InvalidOperationException("exif_camera.jpg EXIF tags did not match expected values.");
            }
        }

        // progressive.jpg (SOF2 FF C2)
        AssertGenerated(samplesDir, "progressive.jpg", 272, 184, 1);
        byte[] progBytes = File.ReadAllBytes(Path.Combine(samplesDir, "progressive.jpg"));
        bool hasSof2 = false;
        for (int i = 0; i < progBytes.Length - 1; i++)
        {
            if (progBytes[i] == 0xFF && progBytes[i + 1] == 0xC2)
            {
                hasSof2 = true;
                break;
            }
        }
        if (!hasSof2)
            throw new InvalidOperationException("progressive.jpg missing SOF2 marker (FF C2).");

        // png16.png (IHDR bitDepth=16, colorType=2)
        AssertGenerated(samplesDir, "png16.png", 164, 108, 1);
        byte[] p16 = File.ReadAllBytes(Path.Combine(samplesDir, "png16.png"));
        if (p16[24] != 16 || p16[25] != 2)
            throw new InvalidOperationException($"png16.png IHDR unexpected: depth={p16[24]}, colorType={p16[25]}");

        // alpha.png (IHDR bitDepth=8, colorType=6)
        AssertGenerated(samplesDir, "alpha.png", 184, 124, 1);
        byte[] pa = File.ReadAllBytes(Path.Combine(samplesDir, "alpha.png"));
        if (pa[24] != 8 || pa[25] != 6)
            throw new InvalidOperationException($"alpha.png IHDR unexpected: depth={pa[24]}, colorType={pa[25]}");

        // gif_delays.gif (delays 10, 1, 50)
        AssertGenerated(samplesDir, "gif_delays.gif", 140, 90, 3);
        using (var gifCol = new MagickImageCollection(Path.Combine(samplesDir, "gif_delays.gif")))
        {
            if (gifCol[0].AnimationDelay != 10 || gifCol[1].AnimationDelay != 1 || gifCol[2].AnimationDelay != 50)
                throw new InvalidOperationException("gif_delays.gif animation delays mismatch.");
        }

        // 4. Corrupt fixtures
        if (new FileInfo(Path.Combine(samplesDir, "corrupt", "zero_bytes.jpg")).Length != 0)
            throw new InvalidOperationException("zero_bytes.jpg is not 0 bytes.");

        long truncLen = new FileInfo(Path.Combine(samplesDir, "corrupt", "truncated.jpg")).Length;
        long origJpegLen = new FileInfo(Path.Combine(samplesDir, "sample_jpeg.jpeg")).Length;
        if (truncLen != origJpegLen / 2)
            throw new InvalidOperationException("truncated.jpg size mismatch.");

        if (new FileInfo(Path.Combine(samplesDir, "corrupt", "garbage.png")).Length != 4096)
            throw new InvalidOperationException("garbage.png size mismatch.");

        AssertSingleOrMulti(samplesDir, Path.Combine("corrupt", "png_named.jpg"), 256, 192, 1);

        var bombInfo = new MagickImageInfo(Path.Combine(samplesDir, "corrupt", "bomb_header.png"));
        if (bombInfo.Width != 100_000 || bombInfo.Height != 100_000)
            throw new InvalidOperationException($"bomb_header.png parsed as {bombInfo.Width}x{bombInfo.Height}");

        // 5. Large PNG
        var largeInfo = new MagickImageInfo(Path.Combine(samplesDir, "large", "huge_20000x15000.png"));
        if (largeInfo.Width != 20_000 || largeInfo.Height != 15_000 || largeInfo.Format != MagickFormat.Png)
            throw new InvalidOperationException($"huge_20000x15000.png parsed as {largeInfo.Width}x{largeInfo.Height} ({largeInfo.Format})");
    }

    private static void AssertUnderMaxSize(string path)
    {
        long len = new FileInfo(path).Length;
        if (len > MaxGeneratedFileBytes)
            throw new InvalidOperationException($"{Path.GetFileName(path)} is {len} bytes (> {MaxGeneratedFileBytes} bytes).");
    }

    private static void AssertGenerated(
        string samplesDir,
        string relativePath,
        uint expectedW,
        uint expectedH,
        int expectedFrames,
        MagickFormat? explicitFormat = null)
    {
        AssertUnderMaxSize(Path.Combine(samplesDir, relativePath));
        AssertSingleOrMulti(samplesDir, relativePath, expectedW, expectedH, expectedFrames, explicitFormat);
    }

    private static void AssertSingleOrMulti(
        string samplesDir,
        string relativePath,
        uint expectedW,
        uint expectedH,
        int expectedFrames,
        MagickFormat? explicitFormat = null)
    {
        string fullPath = Path.Combine(samplesDir, relativePath);
        if (!File.Exists(fullPath))
            throw new FileNotFoundException($"Missing sample: {relativePath}", fullPath);

        using var col = new MagickImageCollection();
        if (explicitFormat.HasValue)
            col.Read(fullPath, explicitFormat.Value);
        else
            col.Read(fullPath);

        if (col.Count != expectedFrames)
            throw new InvalidOperationException($"{relativePath}: expected {expectedFrames} frames, got {col.Count}.");

        var first = col[0];
        if (first.Width != expectedW || first.Height != expectedH)
            throw new InvalidOperationException($"{relativePath}: expected {expectedW}x{expectedH}, got {first.Width}x{first.Height}.");

        long len = new FileInfo(fullPath).Length;
        Console.WriteLine($"  OK  {relativePath,-26} {len,8} B   {first.Width}x{first.Height}   frames={col.Count}   fmt={first.Format}");
    }

    private static void InspectRawDirectory(string rawDir)
    {
        if (!Directory.Exists(rawDir))
            throw new DirectoryNotFoundException($"RAW directory not found: {rawDir}");

        foreach (string file in Directory.GetFiles(rawDir).OrderBy(f => f, StringComparer.OrdinalIgnoreCase))
        {
            var fi = new FileInfo(file);
            byte[] head = new byte[Math.Min(16, (int)fi.Length)];
            using (var fs = File.OpenRead(file))
            {
                _ = fs.Read(head, 0, head.Length);
            }
            string hex = string.Join(" ", head.Select(b => b.ToString("X2")));

            string infoSummary;
            try
            {
                var info = new MagickImageInfo(file);
                infoSummary = $"MagickInfo={info.Width}x{info.Height} ({info.Format})";
            }
            catch (Exception ex)
            {
                infoSummary = $"MagickInfo=err({ex.Message})";
            }

            string exifSummary = "";
            try
            {
                using var img = new MagickImage(file);
                img.AutoOrient();
                var ep = img.GetExifProfile();
                var make = ep?.GetValue(ExifTag.Make)?.Value ?? "?";
                var model = ep?.GetValue(ExifTag.Model)?.Value ?? "?";
                var orient = ep?.GetValue(ExifTag.Orientation)?.Value;
                exifSummary = $"MagickDecode={img.Width}x{img.Height} orient={orient} Make={make} Model={model}";
            }
            catch (Exception ex)
            {
                exifSummary = $"MagickDecode=err({ex.Message})";
            }

            Console.WriteLine($"{fi.Name,-18} {fi.Length,10} B  magic=[{hex}]  {infoSummary}  {exifSummary}");
        }
    }
}
