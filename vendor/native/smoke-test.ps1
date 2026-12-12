param(
    [string]$DllDir = "",
    [string]$SamplesDir = ""
)

$ErrorActionPreference = "Stop"

$nativeRoot = $PSScriptRoot
$repoRoot = Split-Path -Path (Split-Path -Path $nativeRoot -Parent) -Parent
if ([string]::IsNullOrWhiteSpace($DllDir)) {
    $DllDir = Join-Path $nativeRoot "x64"
}
if ([string]::IsNullOrWhiteSpace($SamplesDir)) {
    $SamplesDir = Join-Path $repoRoot "tests\format_compatibility\samples"
}

$libheifPath = Join-Path $DllDir "libheif.dll"
if (-not (Test-Path -LiteralPath $libheifPath -PathType Leaf)) {
    throw "Missing native DLL: $libheifPath. Run build-native.ps1 first."
}

$csharpSource = @'
using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;

public static class HeifNativeSmoke
{
    private const int HEIF_COMPRESSION_UNDEFINED = 0;
    private const int HEIF_COMPRESSION_HEVC = 1;
    private const int HEIF_COMPRESSION_AV1 = 4;

    private const int HEIF_COLORSPACE_RGB = 1;
    private const int HEIF_CHROMA_INTERLEAVED_RGBA = 11;
    private const int HEIF_CHANNEL_INTERLEAVED = 10;

    [StructLayout(LayoutKind.Sequential)]
    public struct HeifError
    {
        public int Code;
        public int Subcode;
        public IntPtr Message;
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool SetDllDirectoryW(string lpPathName);

    [DllImport("libheif.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern HeifError heif_init(IntPtr initParams);

    [DllImport("libheif.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern void heif_deinit();

    [DllImport("libheif.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern IntPtr heif_get_version();

    [DllImport("libheif.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern int heif_have_decoder_for_format(int format);

    [DllImport("libheif.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern int heif_have_encoder_for_format(int format);

    [DllImport("libheif.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern int heif_get_decoder_descriptors(int formatFilter, IntPtr[] outDecoders, int count);

    [DllImport("libheif.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern IntPtr heif_decoder_descriptor_get_id_name(IntPtr descriptor);

    [DllImport("libheif.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern IntPtr heif_decoder_descriptor_get_name(IntPtr descriptor);

    [DllImport("libheif.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern IntPtr heif_context_alloc();

    [DllImport("libheif.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern void heif_context_free(IntPtr ctx);

    [DllImport("libheif.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern HeifError heif_context_read_from_memory_without_copy(
        IntPtr ctx, IntPtr mem, UIntPtr size, IntPtr readingOptions);

    [DllImport("libheif.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern HeifError heif_context_get_primary_image_handle(
        IntPtr ctx, out IntPtr outHandle);

    [DllImport("libheif.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern void heif_image_handle_release(IntPtr handle);

    [DllImport("libheif.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern HeifError heif_decode_image(
        IntPtr inHandle, out IntPtr outImg, int colorspace, int chroma, IntPtr decodingOptions);

    [DllImport("libheif.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern int heif_image_get_width(IntPtr img, int channel);

    [DllImport("libheif.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern int heif_image_get_height(IntPtr img, int channel);

    [DllImport("libheif.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern IntPtr heif_image_get_plane_readonly2(
        IntPtr img, int channel, out UIntPtr outStride);

    [DllImport("libheif.dll", CallingConvention = CallingConvention.Cdecl)]
    private static extern void heif_image_release(IntPtr img);

    private static string PtrToStringAnsiSafe(IntPtr ptr)
    {
        return ptr == IntPtr.Zero ? string.Empty : (Marshal.PtrToStringAnsi(ptr) ?? string.Empty);
    }

    private static void ThrowIfHeifError(HeifError err, string step)
    {
        if (err.Code != 0)
        {
            string msg = PtrToStringAnsiSafe(err.Message);
            throw new InvalidOperationException(
                string.Format("{0} failed (code={1}, subcode={2}): {3}", step, err.Code, err.Subcode, msg));
        }
    }

    public static int Run(string dllDir, string samplesDir)
    {
        if (!SetDllDirectoryW(dllDir))
        {
            throw new InvalidOperationException("SetDllDirectoryW failed: " + Marshal.GetLastWin32Error());
        }

        ThrowIfHeifError(heif_init(IntPtr.Zero), "heif_init");
        try
        {
            string version = PtrToStringAnsiSafe(heif_get_version());
            int hasHevcDec = heif_have_decoder_for_format(HEIF_COMPRESSION_HEVC);
            int hasAv1Dec = heif_have_decoder_for_format(HEIF_COMPRESSION_AV1);
            int hasHevcEnc = heif_have_encoder_for_format(HEIF_COMPRESSION_HEVC);
            int hasAv1Enc = heif_have_encoder_for_format(HEIF_COMPRESSION_AV1);

            Console.WriteLine("libheif version       : " + version);
            Console.WriteLine("HEVC decoder available: " + (hasHevcDec != 0));
            Console.WriteLine("AV1 decoder available : " + (hasAv1Dec != 0));
            Console.WriteLine("HEVC encoder present  : " + (hasHevcEnc != 0));
            Console.WriteLine("AV1 encoder present   : " + (hasAv1Enc != 0));

            int decCount = heif_get_decoder_descriptors(HEIF_COMPRESSION_UNDEFINED, null, 0);
            var decList = new List<string>();
            if (decCount > 0)
            {
                var ptrs = new IntPtr[decCount];
                int actual = heif_get_decoder_descriptors(HEIF_COMPRESSION_UNDEFINED, ptrs, decCount);
                for (int i = 0; i < actual; i++)
                {
                    string id = PtrToStringAnsiSafe(heif_decoder_descriptor_get_id_name(ptrs[i]));
                    string name = PtrToStringAnsiSafe(heif_decoder_descriptor_get_name(ptrs[i]));
                    decList.Add(id + " (" + name + ")");
                }
            }
            Console.WriteLine("Registered decoders   : " + string.Join(", ", decList.ToArray()));

            if (hasHevcDec == 0 || hasAv1Dec == 0)
            {
                Console.Error.WriteLine("ERROR: Required HEVC and/or AV1 decoder missing.");
                return 1;
            }

            string[] targets = new[] { "sample_heic.heic", "sample_avif.avif" };
            int failures = 0;
            foreach (string name in targets)
            {
                string path = Path.Combine(samplesDir, name);
                if (!File.Exists(path))
                {
                    Console.WriteLine("Sample " + name + " : SKIP (not present in samples directory)");
                    continue;
                }

                try
                {
                    byte[] data = File.ReadAllBytes(path);
                    GCHandle pin = GCHandle.Alloc(data, GCHandleType.Pinned);
                    IntPtr ctx = IntPtr.Zero;
                    IntPtr handle = IntPtr.Zero;
                    IntPtr img = IntPtr.Zero;
                    try
                    {
                        ctx = heif_context_alloc();
                        if (ctx == IntPtr.Zero) throw new InvalidOperationException("heif_context_alloc returned null");

                        ThrowIfHeifError(
                            heif_context_read_from_memory_without_copy(ctx, pin.AddrOfPinnedObject(), (UIntPtr)data.Length, IntPtr.Zero),
                            "heif_context_read_from_memory_without_copy");

                        ThrowIfHeifError(
                            heif_context_get_primary_image_handle(ctx, out handle),
                            "heif_context_get_primary_image_handle");

                        ThrowIfHeifError(
                            heif_decode_image(handle, out img, HEIF_COLORSPACE_RGB, HEIF_CHROMA_INTERLEAVED_RGBA, IntPtr.Zero),
                            "heif_decode_image");

                        int w = heif_image_get_width(img, HEIF_CHANNEL_INTERLEAVED);
                        int h = heif_image_get_height(img, HEIF_CHANNEL_INTERLEAVED);
                        UIntPtr strideU;
                        IntPtr plane = heif_image_get_plane_readonly2(img, HEIF_CHANNEL_INTERLEAVED, out strideU);
                        ulong stride = strideU.ToUInt64();
                        if (w <= 0 || h <= 0 || plane == IntPtr.Zero || stride < (ulong)(w * 4))
                        {
                            throw new InvalidOperationException(
                                string.Format("Invalid decoded RGBA plane: {0}x{1}, stride={2}", w, h, stride));
                        }
                        Console.WriteLine(string.Format("Sample {0} : PASS ({1}x{2}, stride={3}, {4} bytes)", name, w, h, stride, data.Length));
                    }
                    finally
                    {
                        if (img != IntPtr.Zero) heif_image_release(img);
                        if (handle != IntPtr.Zero) heif_image_handle_release(handle);
                        if (ctx != IntPtr.Zero) heif_context_free(ctx);
                        if (pin.IsAllocated) pin.Free();
                    }
                }
                catch (Exception ex)
                {
                    Console.Error.WriteLine("Sample " + name + " : FAIL - " + ex.Message);
                    failures++;
                }
            }

            return failures == 0 ? 0 : 1;
        }
        finally
        {
            heif_deinit();
        }
    }
}
'@

if (-not ("HeifNativeSmoke" -as [type])) {
    Add-Type -TypeDefinition $csharpSource -Language CSharp
}

$rc = [HeifNativeSmoke]::Run($DllDir, $SamplesDir)
exit $rc
