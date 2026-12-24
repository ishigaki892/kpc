inline i64 kp_gcd_i64(i64 a, i64 b) {
    return std::gcd(a, b);
}
inline i64 kp_lcm_i64(i64 a, i64 b) {
    if (a == 0 || b == 0) {
        return 0;
    }
    return std::abs(a / std::gcd(a, b) * b);
}
inline i64 kp_isqrt_i64(i64 n) {
    i64 r = (i64)std::sqrt((long double)n);
    while (r > 0 && (i128)r * r > n) {
        r--;
    }
    while ((i128)(r + 1) * (r + 1) <= n) {
        r++;
    }
    return r;
}
inline i64 kp_popcount_i64(i64 x) {
    return (i64)__builtin_popcountll((u64)x);
}
inline double kp_round_f64(double x) {
    return std::round(x);
}
inline long double kp_round_f80(long double x) {
    return std::round(x);
}
inline i128 kp_gcd_i128(i128 a, i128 b) {
    if (a < 0) {
        a = -a;
    }
    if (b < 0) {
        b = -b;
    }
    while (b != 0) {
        i128 t = a % b;
        a = b;
        b = t;
    }
    return a;
}
inline i128 kp_lcm_i128(i128 a, i128 b) {
    if (a == 0 || b == 0) {
        return 0;
    }
    i128 r = a / kp_gcd_i128(a, b) * b;
    return r < 0 ? -r : r;
}
inline i64 kp_popcount_i128(i128 x) {
    unsigned __int128 u = (unsigned __int128)x;
    return (i64)(__builtin_popcountll((u64)u) + __builtin_popcountll((u64)(u >> 64)));
}
inline i64 kp_ctz_i64(i64 x) {
    return x == 0 ? 64 : (i64)__builtin_ctzll((u64)x);
}
inline i64 kp_ctz_i128(i128 x) {
    unsigned __int128 u = (unsigned __int128)x;
    return (u64)u != 0 ? (i64)__builtin_ctzll((u64)u) : 64 + kp_ctz_i64((i64)(u64)(u >> 64));
}
inline i64 kp_abs_i64(i64 x) {
    return x < 0 ? -x : x;
}
inline i128 kp_abs_i128(i128 x) {
    return x < 0 ? -x : x;
}
inline i64 kp_abs_diff_i64(i64 a, i64 b) {
    return a < b ? b - a : a - b;
}
inline i128 kp_abs_diff_i128(i128 a, i128 b) {
    return a < b ? b - a : a - b;
}
inline double kp_abs_diff_f64(double a, double b) {
    return std::fabs(a - b);
}
inline long double kp_abs_diff_f80(long double a, long double b) {
    return std::fabs(a - b);
}
inline i128 kp_isqrt_i128(i128 n) {
    u128 r = (u128)std::sqrt((double)n);
    // 倍精度の近似をニュートン法で直してから、1 ずつ合わせる
    if (r > 0) {
        r = (r + (u128)n / r) / 2;
    }
    while (r > 0 && r > (u128)n / r) {
        r--;
    }
    while (r + 1 <= (u128)n / (r + 1)) {
        r++;
    }
    return (i128)r;
}
inline i64 kp_icbrt_i64(i64 n) {
    i64 r = (i64)std::cbrt((double)n);
    while (r > 0 && (i128)r * r * r > n) {
        r--;
    }
    while ((i128)(r + 1) * (r + 1) * (r + 1) <= n) {
        r++;
    }
    return r;
}
inline i128 kp_icbrt_i128(i128 n) {
    u128 r = (u128)std::cbrt((double)n);
    while (r > 0 && r * r * r > (u128)n) {
        r--;
    }
    while ((r + 1) * (r + 1) * (r + 1) <= (u128)n) {
        r++;
    }
    return (i128)r;
}
inline i64 kp_bit_length_i64(i64 x) {
    return x == 0 ? 0 : 64 - __builtin_clzll((u64)x);
}
inline i64 kp_bit_length_i128(i128 x) {
    u64 hi = (u64)((u128)x >> 64);
    return hi != 0 ? 128 - __builtin_clzll(hi) : kp_bit_length_i64((i64)(u64)x);
}
inline bool kp_bit_i64(i64 x, i64 i) {
    return ((u64)x >> i & 1) != 0;
}
inline bool kp_bit_i128(i128 x, i64 i) {
    return ((u128)x >> i & 1) != 0;
}
// あふれた分を捨てる（2^64 で割った余りを符号付きで読む）計算。ハッシュなどに使う。
inline i64 kp_wrapping_add(i64 a, i64 b) {
    return (i64)((u64)a + (u64)b);
}
inline i64 kp_wrapping_sub(i64 a, i64 b) {
    return (i64)((u64)a - (u64)b);
}
inline i64 kp_wrapping_mul(i64 a, i64 b) {
    return (i64)((u64)a * (u64)b);
}
