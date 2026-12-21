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
