inline i64 kp_isqrt_i64_c(i64 n, kp_span sp) {
    if (n < 0) {
        kp_fail(sp, "X0019", "isqrt の引数が負です (" + std::to_string(n) + ")");
    }
    return kp_isqrt_i64(n);
}
inline i64 kp_abs_i64_c(i64 x, kp_span sp) {
    if (x == kp_INT_MIN) {
        kp_fail(sp, "X0003", "int のオーバーフローです (abs(" + std::to_string(x) + "))");
    }
    return kp_abs_i64(x);
}
inline i128 kp_abs_i128_c(i128 x, kp_span sp) {
    if (x == kp_I128_MIN) {
        kp_fail(sp, "X0003", "i128 のオーバーフローです (abs)");
    }
    return kp_abs_i128(x);
}
inline i64 kp_abs_diff_i64_c(i64 a, i64 b, kp_span sp) {
    i64 r = 0;
    if (__builtin_sub_overflow(a < b ? b : a, a < b ? a : b, &r)) {
        kp_fail(sp, "X0003", "int のオーバーフローです (abs_diff(" + std::to_string(a) + ", " + std::to_string(b) + "))");
    }
    return r;
}
inline i128 kp_abs_diff_i128_c(i128 a, i128 b, kp_span sp) {
    i128 r = 0;
    if (__builtin_sub_overflow(a < b ? b : a, a < b ? a : b, &r)) {
        kp_fail(sp, "X0003", "i128 のオーバーフローです (abs_diff)");
    }
    return r;
}
inline i128 kp_isqrt_i128_c(i128 n, kp_span sp) {
    if (n < 0) {
        kp_fail(sp, "X0019", "isqrt の引数が負です");
    }
    return kp_isqrt_i128(n);
}
inline i64 kp_icbrt_i64_c(i64 n, kp_span sp) {
    if (n < 0) {
        kp_fail(sp, "X0019", "icbrt の引数が負です (" + std::to_string(n) + ")");
    }
    return kp_icbrt_i64(n);
}
inline i128 kp_icbrt_i128_c(i128 n, kp_span sp) {
    if (n < 0) {
        kp_fail(sp, "X0019", "icbrt の引数が負です");
    }
    return kp_icbrt_i128(n);
}
inline i64 kp_bit_length_i64_c(i64 x, kp_span sp) {
    if (x < 0) {
        kp_fail(sp, "X0019", "bit_length の引数が負です (" + std::to_string(x) + ")");
    }
    return kp_bit_length_i64(x);
}
inline i64 kp_bit_length_i128_c(i128 x, kp_span sp) {
    if (x < 0) {
        kp_fail(sp, "X0019", "bit_length の引数が負です");
    }
    return kp_bit_length_i128(x);
}
inline bool kp_bit_i64_c(i64 x, i64 i, kp_span sp) {
    if (i < 0 || i >= 64) {
        kp_fail(sp, "X0006", "ビットの番号 " + std::to_string(i) + " が範囲外です (0 <= i < 64)");
    }
    return kp_bit_i64(x, i);
}
inline bool kp_bit_i128_c(i128 x, i64 i, kp_span sp) {
    if (i < 0 || i >= 128) {
        kp_fail(sp, "X0006", "ビットの番号 " + std::to_string(i) + " が範囲外です (0 <= i < 128)");
    }
    return kp_bit_i128(x, i);
}
inline i64 kp_lcm_i64_c(i64 a, i64 b, kp_span sp) {
    i64 g = kp_gcd_i64(a, b);
    i64 r = 0;
    if (g != 0 && __builtin_mul_overflow(a / g, b, &r)) {
        kp_fail(sp, "X0003", "int のオーバーフローです (lcm(" + std::to_string(a) + ", " + std::to_string(b) + "))");
    }
    return kp_lcm_i64(a, b);
}
inline i128 kp_lcm_i128_c(i128 a, i128 b, kp_span sp) {
    i128 g = kp_gcd_i128(a, b);
    i128 r = 0;
    if (g != 0 && __builtin_mul_overflow(a / g, b, &r)) {
        kp_fail(sp, "X0003", "i128 のオーバーフローです (lcm)");
    }
    return kp_lcm_i128(a, b);
}
