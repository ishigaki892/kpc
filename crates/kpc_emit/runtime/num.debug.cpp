inline i64 kp_isqrt_i64_c(i64 n, kp_span sp) {
    if (n < 0) {
        kp_fail(sp, "isqrt の引数が負です (" + std::to_string(n) + ")");
    }
    return kp_isqrt_i64(n);
}
inline i64 kp_abs_i64_c(i64 x, kp_span sp) {
    if (x == kp_INT_MIN) {
        kp_fail(sp, "int のオーバーフローです (abs(" + std::to_string(x) + "))");
    }
    return kp_abs_i64(x);
}
inline i128 kp_abs_i128_c(i128 x, kp_span sp) {
    if (x == kp_I128_MIN) {
        kp_fail(sp, "i128 のオーバーフローです (abs)");
    }
    return kp_abs_i128(x);
}
