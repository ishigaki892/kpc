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
inline i64 kp_abs_i64(i64 x) {
    return x < 0 ? -x : x;
}
inline i128 kp_abs_i128(i128 x) {
    return x < 0 ? -x : x;
}
