#pragma once

#ifndef _WIN32

#include <cmath>
#include <cstdarg>
#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <cwchar>
#include <locale>
#include <string>
#if __cplusplus >= 202002L
#include <bit>
#endif

#ifndef __declspec
#define __declspec(x)
#endif

#ifndef _countof
template <typename T, std::size_t N>
constexpr std::size_t ffx_array_countof(const T (&)[N]) noexcept
{
    return N;
}
#define _countof(arr) ffx_array_countof(arr)
#endif

inline int strcpy_s(char* dest, std::size_t destsz, const char* src)
{
    if (!dest || !src || destsz == 0)
        return 22;
    std::strncpy(dest, src, destsz - 1);
    dest[destsz - 1] = '\0';
    return 0;
}

template <std::size_t N>
inline int strcpy_s(char (&dest)[N], const char* src)
{
    return strcpy_s(dest, N, src);
}

inline int wcscpy_s(wchar_t* dest, std::size_t destsz, const wchar_t* src)
{
    if (!dest || !src || destsz == 0)
        return 22;
    std::wcsncpy(dest, src, destsz - 1);
    dest[destsz - 1] = L'\0';
    return 0;
}

template <std::size_t N>
inline int wcscpy_s(wchar_t (&dest)[N], const wchar_t* src)
{
    return wcscpy_s(dest, N, src);
}

inline int sprintf_s(char* buf, std::size_t bufsz, const char* fmt, ...)
{
    va_list args;
    va_start(args, fmt);
    int rc = std::vsnprintf(buf, bufsz, fmt, args);
    va_end(args);
    return rc;
}

#endif // !_WIN32
