inline i64 kp_ipow_i64_c(i64 a, i64 b, kp_span sp) {
    if (b < 0) {
        kp_fail(sp, "X0005", "整数の ** の指数が負です (" + std::to_string(b) + ")");
    }
    i64 a0 = a;
    i64 b0 = b;
    i64 r = 1;
    while (b > 0) {
        if (b & 1) {
            if (__builtin_mul_overflow(r, a, &r)) {
                kp_fail(sp, "X0003", "int のオーバーフローです (" + std::to_string(a0) + " ** " + std::to_string(b0) + ")");
            }
        }
        b >>= 1;
        if (b > 0 && __builtin_mul_overflow(a, a, &a)) {
            kp_fail(sp, "X0003", "int のオーバーフローです (" + std::to_string(a0) + " ** " + std::to_string(b0) + ")");
        }
    }
    return r;
}
inline i128 kp_ipow_i128_c(i128 a, i64 b, kp_span sp) {
    if (b < 0) {
        kp_fail(sp, "X0005", "整数の ** の指数が負です (" + std::to_string(b) + ")");
    }
    i128 r = 1;
    while (b > 0) {
        if (b & 1) {
            if (__builtin_mul_overflow(r, a, &r)) {
                kp_fail(sp, "X0003", "i128 のオーバーフローです (**)");
            }
        }
        b >>= 1;
        if (b > 0 && __builtin_mul_overflow(a, a, &a)) {
            kp_fail(sp, "X0003", "i128 のオーバーフローです (**)");
        }
    }
    return r;
}
