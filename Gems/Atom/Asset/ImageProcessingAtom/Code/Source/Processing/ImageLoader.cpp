/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#include <Processing/ImageLoader.h>

#include <Atom/ImageProcessing/ImageProcessingDefines.h>
#include <AzCore/Debug/Trace.h>
#include <AzCore/IO/GenericStreams.h>
#include <AzCore/IO/Path/Path.h>
#include <AzCore/IO/SystemFile.h>
#include <AzCore/std/algorithm.h>
#include <AzCore/std/containers/vector.h>
#include <AzCore/std/limits.h>
#include <AzCore/std/smart_ptr/unique_ptr.h>
#include <AzCore/std/string/string_view.h>
#include <AzCore/StringFunc/StringFunc.h>
#include <Processing/DDSHeader.h>
#include <Processing/ImageFlags.h>
#include <Processing/PixelFormatInfo.h>

#include <OpenImageIO/filesystem.h>
#include <OpenImageIO/imageio.h>

namespace ImageProcessingAtom
{
    static void NormalizeGeoTiff(
        const OIIO::ImageSpec& spec,
        float* pixels,
        const size_t count,
        const size_t stride)
    {
        double scales[3]{};
        if (!spec.getattribute("tiff:ModelPixelScale", OIIO::TypeDesc(OIIO::TypeDesc::DOUBLE, 3), OIIO::make_span(scales)))
        {
            return;
        }

        float scale = 1.0f;
        if (scales[2] != 0.0)
        {
            scale = static_cast<float>(scales[2]);
        }

        // Legacy GeoTIFFs scale every source band and normalize the first using the range of all bands.
        constexpr float noData = AZStd::numeric_limits<float>::lowest();
        float minimum = AZStd::numeric_limits<float>::max();
        float maximum = noData;
        for (size_t i = 0; i < count * stride; i += stride)
        {
            for (int32_t channel = 0; channel < spec.nchannels; ++channel)
            {
                float& value = pixels[i + channel];
                if (value > noData)
                {
                    value *= scale;
                    minimum = AZStd::min(minimum, value);
                    maximum = AZStd::max(maximum, value);
                }
            }
        }

        const float range = maximum - minimum;
        for (size_t i = 0; i < count * stride; i += stride)
        {
            if (range > 0 && pixels[i] > noData)
            {
                pixels[i] = AZStd::clamp((pixels[i] - minimum) / range, 0.0f, 1.0f);
            }
            else
            {
                pixels[i] = 0;
            }
        }
    }

    template <typename T>
    static void InvertTiffSamples(
        T* pixels,
        const size_t count,
        const size_t stride,
        const int32_t channels)
    {
        for (size_t i = 0; i < count * stride; i += stride)
        {
            for (int32_t channel = 0; channel < channels; ++channel)
            {
                T& value = pixels[i + channel];
                value = AZStd::numeric_limits<T>::max() - value;
            }
        }
    }

    static void RestoreTiffChannels(
        const OIIO::ImageSpec& spec,
        AZ::u8* data,
        const size_t count,
        const size_t stride)
    {
        if (spec.format == OIIO::TypeDesc::FLOAT)
        {
            NormalizeGeoTiff(spec, reinterpret_cast<float*>(data), count, stride);
            return;
        }

        // Atom treats TIFF samples as texture data. OIIO flips white-is-zero bytes but leaves two inks raw.
        constexpr int32_t whiteIsZero = 0;
        constexpr int32_t separated = 5;
        const int32_t photometric = spec.get_int_attribute("tiff:PhotometricInterpretation", -1);
        const bool twoInks = photometric == separated && spec.nchannels == 2;
        if ((photometric == whiteIsZero && spec.format == OIIO::TypeDesc::UINT8)
            || (twoInks && spec.format.size() == 1))
        {
            InvertTiffSamples(data, count, stride, spec.nchannels);
        }
        else if (twoInks && (spec.format == OIIO::TypeDesc::UINT16 || spec.format == OIIO::TypeDesc::INT16))
        {
            InvertTiffSamples(reinterpret_cast<AZ::u16*>(data), count, stride, spec.nchannels);
        }
    }

    struct ChannelLayout final
    {
        int32_t m_red = 0;
        int32_t m_green = 1;
        int32_t m_blue = 2;
        int32_t m_alpha = 3;
    };

    template <typename T>
    static void ExpandChannels(
        AZ::u8* data,
        const size_t count,
        const ChannelLayout& layout,
        T opaque)
    {
        T* pixel = reinterpret_cast<T*>(data);
        for (size_t i = 0; i < count; ++i, pixel += 4)
        {
            T rgba[4] = {0, 0, 0, opaque};
            if (layout.m_red >= 0)
            {
                rgba[0] = pixel[layout.m_red];
            }
            if (layout.m_green >= 0)
            {
                rgba[1] = pixel[layout.m_green];
            }
            if (layout.m_blue >= 0)
            {
                rgba[2] = pixel[layout.m_blue];
            }
            if (layout.m_alpha >= 0)
            {
                rgba[3] = pixel[layout.m_alpha];
            }
            memcpy(pixel, rgba, sizeof(rgba));
        }
    }

    constexpr AZStd::string_view BitmapReaderName = "bmp";
    constexpr AZStd::string_view GifReaderName = "gif";
    constexpr AZStd::string_view OpenExrReaderName = "openexr";
    constexpr AZStd::string_view PngReaderName = "png";
    constexpr AZStd::string_view TargaReaderName = "targa";
    constexpr AZStd::string_view TiffReaderName = "tiff";

    static EPixelFormat GetSourceFormat(
        const OIIO::ImageSpec& spec,
        const AZStd::string_view reader,
        ChannelLayout& layout)
    {
        if (spec.nchannels < 1
            || spec.nchannels > 4
            || spec.deep
            || spec.depth != 1)
        {
            return ePixelFormat_Unknown;
        }

        if (reader == OpenExrReaderName
            && spec.nchannels > 1)
        {
            layout = {
                spec.channelindex("R"),
                spec.channelindex("G"),
                spec.channelindex("B"),
                spec.channelindex("A"),
            };
            if ((layout.m_red >= 0) + (layout.m_green >= 0) + (layout.m_blue >= 0) + (layout.m_alpha >= 0) != spec.nchannels)
            {
                return ePixelFormat_Unknown;
            }
        }
        else if (spec.nchannels == 2)
        {
            layout = {0, 1, -1, -1};
            if (spec.alpha_channel == 1
                && reader != TiffReaderName)
            {
                layout = {0, 0, 0, 1};
            }
        }
        else if (spec.nchannels == 3)
        {
            layout.m_alpha = -1;
        }

        // The previous TIFF loader preserved signed sample bits. Other readers have no such convention.
        if (reader != TiffReaderName
            && (spec.format == OIIO::TypeDesc::INT8 || spec.format == OIIO::TypeDesc::INT16))
        {
            return ePixelFormat_Unknown;
        }

        switch (spec.format.basetype)
        {
        case OIIO::TypeDesc::UINT8:
        case OIIO::TypeDesc::INT8:
            if (spec.nchannels == 1)
            {
                return ePixelFormat_R8;
            }
            if (reader == TargaReaderName
                && spec.nchannels == 3)
            {
                return ePixelFormat_R8G8B8;
            }
            if (reader == TiffReaderName
                && spec.nchannels < 4)
            {
                return ePixelFormat_R8G8B8X8;
            }
            return ePixelFormat_R8G8B8A8;
        case OIIO::TypeDesc::UINT16:
        case OIIO::TypeDesc::INT16:
            if (spec.nchannels == 1)
            {
                return ePixelFormat_R16;
            }
            return ePixelFormat_R16G16B16A16;
        case OIIO::TypeDesc::HALF:
            if (spec.nchannels == 1)
            {
                return ePixelFormat_R16F;
            }
            return ePixelFormat_R16G16B16A16F;
        case OIIO::TypeDesc::FLOAT:
            if (spec.nchannels == 1)
            {
                return ePixelFormat_R32F;
            }
            return ePixelFormat_R32G32B32A32F;
        default:
            return ePixelFormat_Unknown;
        }
    }

    // The compression field follows the 14-byte BMP file header and the first 16 bytes of the DIB header.
    constexpr size_t BitmapCompressionOffset = 30;

    // Some RLE writers end the last row before ending the bitmap.
    // OIIO rejects that final row advance.
    // Retry only this encoding and leave the file untouched.
    static bool ReadRleBitmap(const char* filename, AZStd::vector<AZ::u8>& bytes)
    {
        OIIO::Filesystem::IOFile file(filename, OIIO::Filesystem::IOProxy::Read);
        constexpr AZ::u8 endMarkers[] = { 0, 0, 0, 1 };
        AZ::u32 compression = 0;
        AZ::u8 tail[sizeof(endMarkers)];
        if (!file.opened() || file.size() < 54
            || file.pread(&compression, sizeof(compression), BitmapCompressionOffset) != sizeof(compression)
            || (compression != 1 && compression != 2)
            || file.pread(tail, sizeof(tail), file.size() - sizeof(tail)) != sizeof(tail)
            || memcmp(tail, endMarkers, sizeof(tail)) != 0)
        {
            return false;
        }

        bytes.resize_no_construct(file.size());
        if (file.read(bytes.data(), bytes.size()) != bytes.size())
        {
            return false;
        }
        // Replace the redundant end-of-line escape with end-of-bitmap without changing the declared size.
        bytes[bytes.size() - 3] = 1;
        return true;
    }

    static bool IsGrayscalePngWithTransparencyKey(const char* filename)
    {
        // OIIO expands tRNS to an alpha channel.
        // IHDR distinguishes it from an explicit gray-alpha image.
        constexpr size_t bitDepthOffset = 24;
        AZ::u8 fields[2];
        return OIIO::Filesystem::read_bytes(filename, fields, sizeof(fields), bitDepthOffset) == sizeof(fields)
            && fields[0] > 1
            && fields[0] <= 8
            && fields[1] == 0;
    }

    // OIIO returns a transparent canvas without exposing the first gif frames rectangle or background.
    // Recover just that metadata, leaving all pixel and animation decoding to the reader.
    static void RestoreGifBackground(const char* filename, AZ::u8* data, const int width, const int height)
    {
        OIIO::Filesystem::IOFile file(filename, OIIO::Filesystem::IOProxy::Read);
        AZ::u8 header[13];
        if (!file.opened()
            || file.read(header, sizeof(header)) != sizeof(header)
            || memcmp(header, "GIF", 3) != 0)
        {
            return;
        }

        constexpr AZ::u8 hasPalette = 0x80;
        AZ::u8 palette[256][3];
        size_t colors = 0;
        if (header[10] & hasPalette)
        {
            colors = 2u << (header[10] & 7);
            if (file.read(palette, colors * 3) != colors * 3)
            {
                return;
            }
        }

        AZ::u8 index = header[11];
        AZ::u8 alpha = 255;
        AZ::u8 marker = 0;
        while (file.read(&marker, 1) == 1 && marker == 0x21)
        {
            // Skip extension sub-blocks, remembering the graphics control extensions transparent index.
            AZ::u8 label = 0;
            if (file.read(&label, 1) != 1)
            {
                return;
            }
            AZ::u8 size = 0;
            while (file.read(&size, 1) == 1 && size != 0)
            {
                AZ::u8 block[255];
                if (file.read(block, size) != size)
                {
                    return;
                }
                if (label == 0xf9 && size == 4 && (block[0] & 1))
                {
                    index = block[3];
                    alpha = 0;
                }
            }
        }

        AZ::u8 frame[9];
        if (marker != 0x2c)
        {
            return;
        }
        if (file.read(frame, sizeof(frame)) != sizeof(frame))
        {
            return;
        }
        const int left = frame[0] | (frame[1] << 8);
        const int top = frame[2] | (frame[3] << 8);
        const int right = left + (frame[4] | (frame[5] << 8));
        const int bottom = top + (frame[6] | (frame[7] << 8));
        if (left == 0 && top == 0 && right == width && bottom == height)
        {
            return;
        }

        if (alpha == 0 && (frame[8] & hasPalette))
        {
            colors = 2u << (frame[8] & 7);
            if (file.read(palette, colors * 3) != colors * 3)
            {
                return;
            }
        }
        if (index >= colors)
        {
            return;
        }

        const AZ::u8 background[] = { palette[index][0], palette[index][1], palette[index][2], alpha };
        for (int y = 0; y < height; ++y)
        {
            for (int x = 0; x < width; ++x, data += 4)
            {
                if (x < left || x >= right || y < top || y >= bottom)
                {
                    memcpy(data, background, sizeof(background));
                }
            }
        }
    }

    static IImageObject* ReadImagePixels(const char* filename, OIIO::ImageInput& input)
    {
        // For layered images and animations, use the first subimage at full resolution.
        const OIIO::ImageSpec& spec = input.spec();
        const AZStd::string_view reader = input.format_name();
        ChannelLayout layout;
        const EPixelFormat format = GetSourceFormat(spec, reader, layout);

        // Pixel counts and row pitches (including the RGBA32F working image) are 32-bit.
        if (format == ePixelFormat_Unknown
            || spec.width <= 0
            || spec.height <= 0
            || static_cast<size_t>(spec.width) * spec.height > AZStd::numeric_limits<AZ::u32>::max()
            || static_cast<size_t>(spec.width) * sizeof(float) * 4 > AZStd::numeric_limits<AZ::u32>::max())
        {
            AZ_Error(
                "Image Processing", false,
                "Unsupported image layout in %s (%dx%dx%d, %d channels, %s)",
                filename, spec.width, spec.height, spec.depth, spec.nchannels, spec.format.c_str());
            return nullptr;
        }

        AZStd::unique_ptr<IImageObject> image(IImageObject::CreateImage(spec.width, spec.height, 1, format));
        AZ::u8* data = nullptr;
        AZ::u32 pitch = 0;
        image->GetImagePointer(0, data, pitch);
        const auto pixelBytes = CPixelFormats::GetInstance().GetPixelFormatInfo(format)->bitsPerBlock / 8;
        // Read directly into the Atom buffer, leaving room for missing channels in each pixel.
        const OIIO::image_span destination(
            reinterpret_cast<std::byte*>(data),
            spec.nchannels,
            spec.width,
            spec.height,
            1,
            OIIO::AutoStride,
            pixelBytes,
            pitch,
            OIIO::AutoStride,
            aznumeric_cast<uint32_t>(spec.format.size()));
        if (!input.read_image(0, 0, 0, spec.nchannels, spec.format, destination))
        {
            AZ_Error("Image Processing", false, "Cannot read %s. %s", filename, input.geterror().c_str());
            return nullptr;
        }

        const size_t count = image->GetPixelCount(0);

        if (reader == TiffReaderName)
        {
            RestoreTiffChannels(spec, data, count, pixelBytes / spec.format.size());
        }
        else if (reader == GifReaderName
            && format == ePixelFormat_R8G8B8A8)
        {
            RestoreGifBackground(filename, data, spec.width, spec.height);
        }
        else if (reader == BitmapReaderName
            && spec.nchannels == 4)
        {
            // In 32-bit BI_RGB the high byte is reserved. Explicit alpha masks still apply to bitfields.
            AZ::u32 compression = 0;
            if (OIIO::Filesystem::read_bytes(filename, &compression, sizeof(compression), BitmapCompressionOffset) == sizeof(compression)
                && compression == 0)
            {
                layout.m_alpha = -1;
            }
        }
        else if (reader == PngReaderName
            && spec.nchannels == 2
            && spec.format == OIIO::TypeDesc::UINT8
            && IsGrayscalePngWithTransparencyKey(filename))
        {
            // The legacy indexed grayscale reader mapped the keyed palette entry to transparent black.
            for (size_t i = 0; i < count; ++i)
            {
                if (data[i * 4 + 1] == 0)
                {
                    data[i * 4] = 0;
                }
            }
        }

        if (spec.nchannels > 1
            && format != ePixelFormat_R8G8B8
            && (layout.m_red != 0 || layout.m_green != 1 || layout.m_blue != 2 || layout.m_alpha != 3))
        {
            switch (format)
            {
            case ePixelFormat_R8G8B8X8:
            case ePixelFormat_R8G8B8A8:
                ExpandChannels<AZ::u8>(data, count, layout, 255);
                break;
            case ePixelFormat_R16G16B16A16:
                ExpandChannels<AZ::u16>(data, count, layout, 65535);
                break;
            case ePixelFormat_R16G16B16A16F:
                {
                    // The legacy TIFF loader wrote integer 1 into the half slot.
                    // Changing those bits changes preset selection.
                    AZ::u16 alpha = 0x3c00; // Half precision 1.0
                    if (reader == TiffReaderName)
                    {
                        alpha = 1;
                    }
                    ExpandChannels<AZ::u16>(data, count, layout, alpha);
                    break;
                }
            case ePixelFormat_R32G32B32A32F:
                ExpandChannels<float>(data, count, layout, 1.0f);
                break;
            default:
                break;
            }
        }
        return image.release();
    }

    static IImageObject* ReadImage(
        const char* filename,
        const AZStd::string_view suffix)
    {
        OIIO::ImageSpec config;
        // Texture channels may contain independent data, including under zero alpha.
        config.attribute("oiio:UnassociatedAlpha", 1);
        if (AZ::StringFunc::Equal(suffix, ".tif")
            || AZ::StringFunc::Equal(suffix, ".tiff"))
        {
            // Preserve all four CMYK samples instead of converting them to RGB.
            config.attribute("oiio:RawColor", 1);
        }
        if (auto input = OIIO::ImageInput::open(filename, &config))
        {
            return ReadImagePixels(filename, *input);
        }

        auto error = OIIO::geterror();
        if (AZ::StringFunc::Equal(suffix, ".bmp")
            || AZ::StringFunc::Equal(suffix, ".dib"))
        {
            AZStd::vector<AZ::u8> bitmap;
            if (ReadRleBitmap(filename, bitmap))
            {
                // Use the proxy directly. A configured open can reopen the original file after validation.
                OIIO::Filesystem::IOMemReader reader(bitmap.data(), bitmap.size());
                if (auto input = OIIO::ImageInput::open(filename, nullptr, &reader))
                {
                    return ReadImagePixels(filename, *input);
                }
                error = OIIO::geterror();
            }
        }

        AZ_Error("Image Processing", false, "Cannot open %s. %s", filename, error.c_str());
        return nullptr;
    }

    // Create an image object from a standard DDS header
    static IImageObject* CreateImageFromDdsHeader(
        const DDS_HEADER& header,
        const DDS_HEADER_DXT10& exthead)
    {
        if ((header.dwCaps & DDS_SURFACE_FLAGS_TEXTURE) != DDS_SURFACE_FLAGS_TEXTURE
            || (header.dwFlags & DDS_HEADER_FLAGS_TEXTURE) != DDS_HEADER_FLAGS_TEXTURE)
        {
            AZ_Error("Image Processing", false, "This dds file is not a valid texture");
            return nullptr;
        }

        EPixelFormat format = ePixelFormat_Unknown;
        uint32_t imageFlags = 0;

        uint32_t width = header.dwWidth;
        uint32_t height = header.dwHeight;
        const uint32_t depth = AZStd::max(header.dwDepth, 1u);
        uint32_t mips = 1;
        if (header.dwFlags & DDS_HEADER_FLAGS_MIPMAP)
        {
            mips = header.GetMipCount();
        }
        if (width == 0
            || height == 0
            || mips > AZStd::numeric_limits<AZ::u32>::digits)
        {
            AZ_Error("Image Processing", false, "Invalid DDS dimensions or mip count");
            return nullptr;
        }
        if ((header.dwCaps & DDS_SURFACE_FLAGS_CUBEMAP)
            && (header.dwCaps_2 & DDS_CUBEMAP))
        {
            if ((header.dwCaps_2 & DDS_CUBEMAP_ALLFACES) != DDS_CUBEMAP_ALLFACES)
            {
                AZ_Error("Image Processing", false, "Only support cubemap in dds file with all faces");
                return nullptr;
            }
            imageFlags |= EIF_Cubemap;
            height *= 6;
        }
        else if (depth > 1)
        {
            AZ_Warning(
                "Image Processing", header.dwCaps_2 & DDS_FLAGS_VOLUME,
                "Treating a 3D image with depth %u as a volume texture despite the missing volume flag.",
                depth);
            imageFlags |= EIF_Volumetexture;
        }

        // Get pixel format
        if (header.ddspf.dwFlags & DDS_FOURCC)
        {
            // dx10 formats
            if (header.ddspf.dwFourCC == FOURCC_DX10)
            {
                uint32_t dxgiFormat = exthead.dxgiFormat;

                //remove the SRGB from dxgi format and add sRGB to image flag
                if (dxgiFormat == DXGI_FORMAT_R8G8B8A8_UNORM_SRGB)
                {
                    dxgiFormat = DXGI_FORMAT_R8G8B8A8_UNORM;
                }
                else if (dxgiFormat == DXGI_FORMAT_BC1_UNORM_SRGB)
                {
                    dxgiFormat = DXGI_FORMAT_BC1_UNORM;
                }
                else if (dxgiFormat == DXGI_FORMAT_BC2_UNORM_SRGB)
                {
                    dxgiFormat = DXGI_FORMAT_BC2_UNORM;
                }
                else if (dxgiFormat == DXGI_FORMAT_BC3_UNORM_SRGB)
                {
                    dxgiFormat = DXGI_FORMAT_BC3_UNORM;
                }
                else if (dxgiFormat == DXGI_FORMAT_BC7_UNORM_SRGB)
                {
                    dxgiFormat = DXGI_FORMAT_BC7_UNORM;
                }

                //add rgb flag if the dxgiformat was changed (which means it was sRGB format) above
                if (dxgiFormat != exthead.dxgiFormat)
                {
                    imageFlags |= EIF_SRGBRead;
                }

                //check all the pixel formats and find matching one
                if (dxgiFormat != DXGI_FORMAT_UNKNOWN)
                {
                    uint32_t i = 0;
                    for (; i < ePixelFormat_Count; i++)
                    {
                        const PixelFormatInfo* info = CPixelFormats::GetInstance().GetPixelFormatInfo(static_cast<EPixelFormat>(i));
                        if (static_cast<uint32_t>(info->d3d10Format) == dxgiFormat)
                        {
                            format = static_cast<EPixelFormat>(i);
                            break;
                        }
                    }
                    if (i == ePixelFormat_Count)
                    {
                        AZ_Error("Image Processing", false, "Unhandled d3d10 format: %d", dxgiFormat);
                        return nullptr;
                    }
                }
            }
            else if (header.ddspf.dwFourCC == FOURCC_DXT1)
            {
                format = ePixelFormat_BC1;
            }
            else if (header.ddspf.dwFourCC == FOURCC_DXT5)
            {
                format = ePixelFormat_BC3;
            }
            else if (header.ddspf.dwFourCC == FOURCC_3DCP)
            {
                format = ePixelFormat_BC4;
            }
            else if (header.ddspf.dwFourCC == FOURCC_3DC)
            {
                format = ePixelFormat_BC5;
            }
            else if (header.ddspf.dwFourCC == DDS_FOURCC_R32F)
            {
                format = ePixelFormat_R32F;
            }
            else if (header.ddspf.dwFourCC == DDS_FOURCC_G32R32F)
            {
                format = ePixelFormat_R32G32F;
            }
            else if (header.ddspf.dwFourCC == DDS_FOURCC_A32B32G32R32F)
            {
                format = ePixelFormat_R32G32B32A32F;
            }
            else if (header.ddspf.dwFourCC == DDS_FOURCC_R16F)
            {
                format = ePixelFormat_R16F;
            }
            else if (header.ddspf.dwFourCC == DDS_FOURCC_G16R16F)
            {
                format = ePixelFormat_R16G16F;
            }
            else if (header.ddspf.dwFourCC == DDS_FOURCC_A16B16G16R16F)
            {
                format = ePixelFormat_R16G16B16A16F;
            }
            else if (header.ddspf.dwFourCC == DDS_FOURCC_A16B16G16R16)
            {
                format = ePixelFormat_R16G16B16A16;
            }
        }
        else
        {
            const auto& pixelFormat = header.ddspf;
            if ((pixelFormat.dwFlags == DDS_RGBA || pixelFormat.dwFlags == DDS_RGB)
                && pixelFormat.dwGBitMask == 0x0000ff00)
            {
                const bool rgb = pixelFormat.dwRBitMask == 0x000000ff && pixelFormat.dwBBitMask == 0x00ff0000;
                const bool bgr = pixelFormat.dwRBitMask == 0x00ff0000 && pixelFormat.dwBBitMask == 0x000000ff;
                if (pixelFormat.dwRGBBitCount == 32)
                {
                    if (rgb)
                    {
                        format = ePixelFormat_R8G8B8A8;
                    }
                    else if (bgr)
                    {
                        format = ePixelFormat_B8G8R8A8;
                    }
                }
                else if (pixelFormat.dwRGBBitCount == 24)
                {
                    if (rgb)
                    {
                        format = ePixelFormat_R8G8B8;
                    }
                    else if (bgr)
                    {
                        format = ePixelFormat_B8G8R8;
                    }
                }
            }
            else if (header.ddspf.dwFlags == DDS_LUMINANCEA
                && header.ddspf.dwRGBBitCount == 8)
            {
                format = ePixelFormat_R8G8;
            }
            else if (header.ddspf.dwFlags == DDS_LUMINANCE
                && header.ddspf.dwRGBBitCount == 8)
            {
                format = ePixelFormat_A8;
            }
            else if ((header.ddspf.dwFlags == DDS_A || header.ddspf.dwFlags == DDS_A_ONLY || header.ddspf.dwFlags == (DDS_A | DDS_A_ONLY))
                && header.ddspf.dwRGBBitCount == 8)
            {
                format = ePixelFormat_A8;
            }
        }

        if (format == ePixelFormat_Unknown)
        {
            AZ_Error(
                "Image Processing", false,
                "Unhandled dds pixel format fourCC: %d, flags: %d",
                header.ddspf.dwFourCC, header.ddspf.dwFlags);
            return nullptr;
        }

        // A small compressed texture still occupies at least one block.
        // [GFX TODO] [ATOM-181] We may want to add padding support for bc formats so we can remove this temporary fix
        const PixelFormatInfo* const pFormatInfo = CPixelFormats::GetInstance().GetPixelFormatInfo(format);
        if (width < pFormatInfo->blockWidth
            && height < pFormatInfo->blockHeight)
        {
            width = pFormatInfo->blockWidth;
            height = pFormatInfo->blockHeight;
        }

        IImageObject* newImage = IImageObject::CreateImage(width, height, depth, mips, format);

        //set properties
        newImage->SetImageFlags(imageFlags);

        return newImage;
    }

    static IImageObject* ReadDdsImage(const AZStd::string& filename)
    {
        AZ::IO::SystemFileStream fileLoadStream(filename.c_str(), AZ::IO::OpenMode::ModeRead);
        if (!fileLoadStream.IsOpen())
        {
            AZ_Warning("Image Processing", false, "%s: failed to open file %s", __FUNCTION__, filename.c_str());
            return nullptr;
        }

        DDS_FILE_DESC desc{};
        DDS_HEADER_DXT10 exthead{};
        if (fileLoadStream.Read(sizeof(desc), &desc) != sizeof(desc)
            || desc.dwMagic != FOURCC_DDS
            || !desc.IsValid())
        {
            AZ_Error("Image Processing", false, "Invalid DDS header in %s", filename.c_str());
            return nullptr;
        }

        const DDS_HEADER& header = desc.header;
        if (header.IsDX10Ext()
            && fileLoadStream.Read(sizeof(exthead), &exthead) != sizeof(exthead))
        {
            AZ_Error("Image Processing", false, "Incomplete DDS DX10 header in %s", filename.c_str());
            return nullptr;
        }

        AZStd::unique_ptr<IImageObject> image(CreateImageFromDdsHeader(header, exthead));
        if (!image)
        {
            return nullptr;
        }

        AZ::u32 faces = 1;
        size_t skippedBytes = 0;
        if (image->HasImageFlags(EIF_Cubemap))
        {
            faces = 6;
            // DDS stores a complete mip chain per face. Atom stops at the last block-aligned mip.
            const auto* format = CPixelFormats::GetInstance().GetPixelFormatInfo(image->GetPixelFormat());
            for (AZ::u32 mip = image->GetMipCount(); mip < header.GetMipCount() && (header.dwFlags & DDS_HEADER_FLAGS_MIPMAP); ++mip)
            {
                const size_t width = AZStd::max(1u, header.dwWidth >> mip);
                const size_t height = AZStd::max(1u, header.dwHeight >> mip);
                const size_t blocksX = (width + format->blockWidth - 1) / format->blockWidth;
                const size_t blocksY = (height + format->blockHeight - 1) / format->blockHeight;
                skippedBytes += blocksX * blocksY * (format->bitsPerBlock / 8);
            }
        }

        for (AZ::u32 face = 0; face < faces; ++face)
        {
            for (AZ::u32 mip = 0; mip < image->GetMipCount(); ++mip)
            {
                AZ::u32 pitch;
                AZ::u8* mem;
                image->GetImagePointer(mip, mem, pitch);
                const size_t faceSize = image->GetMipBufSize(mip) / faces;
                if (fileLoadStream.Read(faceSize, mem + faceSize * face) != faceSize)
                {
                    AZ_Error("Image Processing", false, "Incomplete DDS mip data in %s", filename.c_str());
                    return nullptr;
                }
            }

            if (skippedBytes > 0)
            {
                if (skippedBytes > fileLoadStream.GetLength() - fileLoadStream.GetCurPos())
                {
                    AZ_Error("Image Processing", false, "Incomplete DDS cubemap in %s", filename.c_str());
                    return nullptr;
                }
                fileLoadStream.Seek(aznumeric_cast<AZ::IO::OffsetType>(skippedBytes), AZ::IO::GenericStream::ST_SEEK_CUR);
            }
        }

        return image.release();
    }

    bool IsExtensionSupported(const char* extension)
    {
        if (extension && *extension)
        {
            const AZStd::string_view extensionView = extension;
            // The ICO reader also handles cursors. Keep these available to direct callers only.
            if (AZ::StringFunc::Equal(extensionView, "cur"))
            {
                return true;
            }
            for (AZStd::string_view pattern : s_SupportedImageExtensions)
            {
                if (AZ::StringFunc::Equal(extensionView, pattern.substr(2)))
                {
                    return true;
                }
            }
        }
        return false;
    }

    IImageObject* LoadImageFromFile(const AZStd::string& filename)
    {
        const AZStd::string_view suffix = AZ::IO::PathView(filename).Extension().Native();
        if (suffix.size() < 2
            || !IsExtensionSupported(suffix.data() + 1)
            || !AZ::IO::SystemFile::Exists(filename.c_str()))
        {
            return nullptr;
        }

        IImageObject* image;
        if (AZ::StringFunc::Equal(suffix, ".dds"))
        {
            // Preserve the original compressed blocks, mips, texture flags and volume slices.
            image = ReadDdsImage(filename);
        }
        else
        {
            image = ReadImage(filename.c_str(), suffix);
        }

        if (image && IsHDRFormat(image->GetPixelFormat()))
        {
            image->AddImageFlags(EIF_HDR);
        }

        return image;
    }
} // namespace ImageProcessingAtom
