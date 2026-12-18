/*
 * Copyright (c) Contributors to the Open 3D Engine Project.
 * For complete copyright and license terms please see the LICENSE at the root of this distribution.
 *
 * SPDX-License-Identifier: Apache-2.0 OR MIT
 *
 */

#pragma once

#include <AzCore/Math/Vector2.h>
#include <AzCore/Math/Vector3.h>
#include <AzCore/Math/Vector4.h>
#include <AzCore/std/typetraits/is_integral.h>
#include <AzCore/std/typetraits/is_floating_point.h>

AZ_EXPORT namespace AZ
{
    //! A color class with 4 components, RGBA.
    class AZCORE_API Color
    {
    public:

        AZ_TYPE_INFO(Color, "{7894072A-9050-4F0F-901B-34B1A0D29417}");

        //! AzCore Reflection.
        //! @param context reflection context
        static void Reflect(ReflectContext* context);

        //! Default constructor, components are uninitialized.
        Color() = default;
        Color(const Vector4& v)   { m_color = v; }

        explicit Color(const Vector2& source);

        explicit Color(const Vector3& source);

        //! Constructs vector with all components set to the same specified value.
        explicit Color(float rgba);

        //! Constructs a color from the given floating point RGBA values in the range [0..1].
        //! This must be a template function so that constructing a Color with mixed floating point and integer arguments is not possible.
        template<typename T> requires AZStd::is_floating_point_v<T>
        Color(T r, T g, T b, T a = T(1));

        //! Constructs a color from the given integer RGBA values in the range [0..255].
        //! This must be a template function so that calling the constructor with non-u8 integer types such as int/uint is not ambiguous.
        template<typename T> requires AZStd::is_integral_v<T>
        Color(T r, T g, T b, T a = T(255));

        //! Creates a vector with all components set to zero, more efficient than calling Color(0.0f).
        static Color CreateZero();

        //! Creates a vector with all components set to one.
        static Color CreateOne();

        //! Sets components from rgba.
        static Color CreateFromRgba(u8 r, u8 g, u8 b, u8 a);

        //! Sets components from an array of 4 floats, stored in xyzw order.
        static Color CreateFromFloat4(const float* values);

        //! Copies r,g,b components from a Vector3, sets w to 1.0.
        static Color CreateFromVector3(const Vector3& v);

        //! Copies r,g,b components from a Vector3, specify w separately.
        static Color CreateFromVector3AndFloat(const Vector3& v, float w);

        //! Color from u32 => 0xAABBGGRR.
        static Color CreateFromU32(u32 c);

        //! r,g,b,a to u32 => 0xAABBGGRR (COLREF format).
        static u32 CreateU32(u8 r, u8 g, u8 b, u8 a);

        //! Stores the vector to an array of 4 floats.
        //! The floats need only be 4 byte aligned, 16 byte alignment is not required.
        void StoreToFloat4(float* values) const;

        u8 GetR8() const;
        u8 GetG8() const;
        u8 GetB8() const;
        u8 GetA8() const;

        void SetR8(u8 r);
        void SetG8(u8 g);
        void SetB8(u8 b);
        void SetA8(u8 a);

        float GetR() const;
        float GetG() const;
        float GetB() const;
        float GetA() const;

        void SetR(float r);
        void SetG(float g);
        void SetB(float b);
        void SetA(float a);

        float GetElement(int32_t index) const;
        void SetElement(int32_t index, float v);

        Vector3 GetAsVector3() const;

        Vector4 GetAsVector4() const;

        //! Sets all components to the same specified value.
        void Set(float x);

        void Set(float r, float g, float b, float a);

        //! Sets components from an array of 4 floats, stored in rgba order.
        void Set(const float values[4]);

        //! Sets r,g,b components from a Vector3, sets a to 1.0.
        void Set(const Vector3& v);

        //! Sets r,g,b components from a Vector3, specify a separately.
        void Set(const Vector3& v, float a);

        //! Sets the RGB values of this Color based on a passed in hue, saturation, and value. Alpha is unchanged.
        void SetFromHSVRadians(float hueRadians, float saturation, float value);

        //! Checks the color is equal to another within a floating point tolerance.
        bool IsClose(const Color& v, float tolerance = Constants::Tolerance) const;

        bool IsZero(float tolerance = Constants::FloatEpsilon) const;

        //! Checks whether all components are finite.
        bool IsFinite() const;

        bool operator==(const Color& rhs) const;
        bool operator!=(const Color& rhs) const;

        explicit operator Vector3() const;
        explicit operator Vector4() const;

        Color& operator=(const Vector3& rhs);

        //! Color to u32 => 0xAABBGGRR.
        u32 ToU32() const;

        //! Color to u32 => 0xAABBGGRR, RGB convert from Linear to Gamma corrected values.
        u32 ToU32LinearToGamma() const;

        //! Color from u32 => 0xAABBGGRR.
        void FromU32(u32 c);

        //! Color from u32 => 0xAABBGGRR, RGB convert from Gamma corrected to Linear values.
        void FromU32GammaToLinear(u32 c);

        //! Convert SRGB gamma space to linear space
        static float ConvertSrgbGammaToLinear(float x);

        //! Convert SRGB linear space to gamma space
        static float ConvertSrgbLinearToGamma(float x);

        //! Clamps the color to the range [0..1]
        void Saturate();

        //! Returns a color which was clamped in the range [0..1]
        Color GetSaturated() const;

        //! Convert color from linear to gamma corrected space.
        Color LinearToGamma() const;

        //! Convert color from gamma corrected to linear space.
        Color GammaToLinear() const;

        //! Comparison functions, not implemented as operators since that would probably be a little dangerous. These
        //! functions return true only if all components pass the comparison test.
        //! @{
        bool IsLessThan(const Color& rhs) const;
        bool IsLessEqualThan(const Color& rhs) const;
        bool IsGreaterThan(const Color& rhs) const;
        bool IsGreaterEqualThan(const Color& rhs) const;
        //! @}

        //! Linear interpolation between this color and a destination.
        //! @return (*this)*(1-t) + dest*t
        Color Lerp(const Color& dest, float t) const;

        //! Dot product of two colors, uses all 4 components.
        float Dot(const Color& rhs) const;

        //! Dot product of two colors, using only the r,g,b components.
        float Dot3(const Color& rhs) const;

        Color operator-() const;
        Color operator+(const Color& rhs) const;
        Color operator-(const Color& rhs) const;
        Color operator*(const Color& rhs) const;
        Color operator/(const Color& rhs) const;
        Color operator*(float multiplier) const;
        Color operator/(float divisor) const;

        Color& operator+=(const Color& rhs);
        Color& operator-=(const Color& rhs);
        Color& operator*=(const Color& rhs);
        Color& operator/=(const Color& rhs);
        Color& operator*=(float multiplier);
        Color& operator/=(float divisor);

    private:

        Vector4 m_color;

    };

    // Named colors, from CSS specification: https://www.w3.org/TR/2011/REC-SVG11-20110816/types.html#ColorKeywords
    namespace Colors
    {
        // Basic Colors (CSS 1 standard)
        extern AZCORE_API const Color White;
        extern AZCORE_API const Color Silver;
        extern AZCORE_API const Color Gray;
        extern AZCORE_API const Color Black;
        extern AZCORE_API const Color Red;
        extern AZCORE_API const Color Maroon;
        extern AZCORE_API const Color Lime;
        extern AZCORE_API const Color Green;
        extern AZCORE_API const Color Blue;
        extern AZCORE_API const Color Navy;
        extern AZCORE_API const Color Yellow;
        extern AZCORE_API const Color Orange;
        extern AZCORE_API const Color Olive;
        extern AZCORE_API const Color Purple;
        extern AZCORE_API const Color Fuchsia;
        extern AZCORE_API const Color Teal;
        extern AZCORE_API const Color Aqua;
        // CSS3 colors
        // Reds
        extern AZCORE_API const Color IndianRed;
        extern AZCORE_API const Color LightCoral;
        extern AZCORE_API const Color Salmon;
        extern AZCORE_API const Color DarkSalmon;
        extern AZCORE_API const Color LightSalmon;
        extern AZCORE_API const Color Crimson;
        extern AZCORE_API const Color FireBrick;
        extern AZCORE_API const Color DarkRed;
        // Pinks
        extern AZCORE_API const Color Pink;
        extern AZCORE_API const Color LightPink;
        extern AZCORE_API const Color HotPink;
        extern AZCORE_API const Color DeepPink;
        extern AZCORE_API const Color MediumVioletRed;
        extern AZCORE_API const Color PaleVioletRed;
        // Oranges
        extern AZCORE_API const Color Coral;
        extern AZCORE_API const Color Tomato;
        extern AZCORE_API const Color OrangeRed;
        extern AZCORE_API const Color DarkOrange;
        // Yellows
        extern AZCORE_API const Color Gold;
        extern AZCORE_API const Color LightYellow;
        extern AZCORE_API const Color LemonChiffon;
        extern AZCORE_API const Color LightGoldenrodYellow;
        extern AZCORE_API const Color PapayaWhip;
        extern AZCORE_API const Color Moccasin;
        extern AZCORE_API const Color PeachPuff;
        extern AZCORE_API const Color PaleGoldenrod;
        extern AZCORE_API const Color Khaki;
        extern AZCORE_API const Color DarkKhaki;
        // Purples
        extern AZCORE_API const Color Lavender;
        extern AZCORE_API const Color Thistle;
        extern AZCORE_API const Color Plum;
        extern AZCORE_API const Color Violet;
        extern AZCORE_API const Color Orchid;
        extern AZCORE_API const Color Magenta;
        extern AZCORE_API const Color MediumOrchid;
        extern AZCORE_API const Color MediumPurple;
        extern AZCORE_API const Color BlueViolet;
        extern AZCORE_API const Color DarkViolet;
        extern AZCORE_API const Color DarkOrchid;
        extern AZCORE_API const Color DarkMagenta;
        extern AZCORE_API const Color RebeccaPurple;
        extern AZCORE_API const Color Indigo;
        extern AZCORE_API const Color MediumSlateBlue;
        extern AZCORE_API const Color SlateBlue;
        extern AZCORE_API const Color DarkSlateBlue;
        // Greens
        extern AZCORE_API const Color GreenYellow;
        extern AZCORE_API const Color Chartreuse;
        extern AZCORE_API const Color LawnGreen;
        extern AZCORE_API const Color LimeGreen;
        extern AZCORE_API const Color PaleGreen;
        extern AZCORE_API const Color LightGreen;
        extern AZCORE_API const Color MediumSpringGreen;
        extern AZCORE_API const Color SpringGreen;
        extern AZCORE_API const Color MediumSeaGreen;
        extern AZCORE_API const Color SeaGreen;
        extern AZCORE_API const Color ForestGreen;
        extern AZCORE_API const Color DarkGreen;
        extern AZCORE_API const Color YellowGreen;
        extern AZCORE_API const Color OliveDrab;
        extern AZCORE_API const Color DarkOliveGreen;
        extern AZCORE_API const Color MediumAquamarine;
        extern AZCORE_API const Color DarkSeaGreen;
        extern AZCORE_API const Color LightSeaGreen;
        extern AZCORE_API const Color DarkCyan;
        // Blues
        extern AZCORE_API const Color Cyan;
        extern AZCORE_API const Color LightCyan;
        extern AZCORE_API const Color PaleTurquoise;
        extern AZCORE_API const Color Aquamarine;
        extern AZCORE_API const Color Turquoise;
        extern AZCORE_API const Color MediumTurquoise;
        extern AZCORE_API const Color DarkTurquoise;
        extern AZCORE_API const Color CadetBlue;
        extern AZCORE_API const Color SteelBlue;
        extern AZCORE_API const Color LightSteelBlue;
        extern AZCORE_API const Color PowderBlue;
        extern AZCORE_API const Color LightBlue;
        extern AZCORE_API const Color SkyBlue;
        extern AZCORE_API const Color LightSkyBlue;
        extern AZCORE_API const Color DeepSkyBlue;
        extern AZCORE_API const Color DodgerBlue;
        extern AZCORE_API const Color CornflowerBlue;
        extern AZCORE_API const Color RoyalBlue;
        extern AZCORE_API const Color MediumBlue;
        extern AZCORE_API const Color DarkBlue;
        extern AZCORE_API const Color MidnightBlue;
        // Browns
        extern AZCORE_API const Color Cornsilk;
        extern AZCORE_API const Color BlanchedAlmond;
        extern AZCORE_API const Color Bisque;
        extern AZCORE_API const Color NavajoWhite;
        extern AZCORE_API const Color Wheat;
        extern AZCORE_API const Color BurlyWood;
        extern AZCORE_API const Color Tan;
        extern AZCORE_API const Color RosyBrown;
        extern AZCORE_API const Color SandyBrown;
        extern AZCORE_API const Color Goldenrod;
        extern AZCORE_API const Color DarkGoldenrod;
        extern AZCORE_API const Color Peru;
        extern AZCORE_API const Color Chocolate;
        extern AZCORE_API const Color SaddleBrown;
        extern AZCORE_API const Color Sienna;
        extern AZCORE_API const Color Brown;
        // Whites
        extern AZCORE_API const Color Snow;
        extern AZCORE_API const Color Honeydew;
        extern AZCORE_API const Color MintCream;
        extern AZCORE_API const Color Azure;
        extern AZCORE_API const Color AliceBlue;
        extern AZCORE_API const Color GhostWhite;
        extern AZCORE_API const Color WhiteSmoke;
        extern AZCORE_API const Color Seashell;
        extern AZCORE_API const Color Beige;
        extern AZCORE_API const Color OldLace;
        extern AZCORE_API const Color FloralWhite;
        extern AZCORE_API const Color Ivory;
        extern AZCORE_API const Color AntiqueWhite;
        extern AZCORE_API const Color Linen;
        extern AZCORE_API const Color LavenderBlush;
        extern AZCORE_API const Color MistyRose;
        // Grays
        extern AZCORE_API const Color Gainsboro;
        extern AZCORE_API const Color LightGray;
        extern AZCORE_API const Color LightGrey;
        extern AZCORE_API const Color DarkGray;
        extern AZCORE_API const Color DarkGrey;
        extern AZCORE_API const Color Grey;
        extern AZCORE_API const Color DimGray;
        extern AZCORE_API const Color DimGrey;
        extern AZCORE_API const Color LightSlateGray;
        extern AZCORE_API const Color LightSlateGrey;
        extern AZCORE_API const Color SlateGray;
        extern AZCORE_API const Color SlateGrey;
        extern AZCORE_API const Color DarkSlateGray;
        extern AZCORE_API const Color DarkSlateGrey;
    }
}

#include <AzCore/Math/Color.inl>
