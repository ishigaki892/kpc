inline i64 kp_add_i64(i64 a, i64 b, kp_span sp) {
    i64 r;
    if (__builtin_add_overflow(a, b, &r)) {
        kp_fail(sp, "X0003", "int のオーバーフローです (" + std::to_string(a) + " + " + std::to_string(b) + ")");
    }
    return r;
}
inline i64 kp_sub_i64(i64 a, i64 b, kp_span sp) {
    i64 r;
    if (__builtin_sub_overflow(a, b, &r)) {
        kp_fail(sp, "X0003", "int のオーバーフローです (" + std::to_string(a) + " - " + std::to_string(b) + ")");
    }
    return r;
}
inline i64 kp_mul_i64(i64 a, i64 b, kp_span sp) {
    i64 r;
    if (__builtin_mul_overflow(a, b, &r)) {
        kp_fail(sp, "X0003", "int のオーバーフローです (" + std::to_string(a) + " * " + std::to_string(b) + ")");
    }
    return r;
}
inline i64 kp_neg_i64(i64 a, kp_span sp) {
    if (a == kp_INT_MIN) {
        kp_fail(sp, "X0003", "int のオーバーフローです (-(" + std::to_string(a) + "))");
    }
    return -a;
}
inline i64 kp_shl_i64(i64 a, i64 k, kp_span sp) {
    if (k < 0 || k >= 64) {
        kp_fail(sp, "X0006", "シフト量 " + std::to_string(k) + " が範囲外です (0 <= k < 64)");
    }
    if (((a << k) >> k) != a) {
        kp_fail(sp, "X0003", "int のオーバーフローです (" + std::to_string(a) + " << " + std::to_string(k) + ")");
    }
    return a << k;
}
inline i64 kp_shr_i64(i64 a, i64 k, kp_span sp) {
    if (k < 0 || k >= 64) {
        kp_fail(sp, "X0006", "シフト量 " + std::to_string(k) + " が範囲外です (0 <= k < 64)");
    }
    return a >> k;
}
inline i128 kp_add_i128(i128 a, i128 b, kp_span sp) {
    i128 r;
    if (__builtin_add_overflow(a, b, &r)) {
        kp_fail(sp, "X0003", "i128 のオーバーフローです (+)");
    }
    return r;
}
inline i128 kp_sub_i128(i128 a, i128 b, kp_span sp) {
    i128 r;
    if (__builtin_sub_overflow(a, b, &r)) {
        kp_fail(sp, "X0003", "i128 のオーバーフローです (-)");
    }
    return r;
}
inline i128 kp_mul_i128(i128 a, i128 b, kp_span sp) {
    i128 r;
    if (__builtin_mul_overflow(a, b, &r)) {
        kp_fail(sp, "X0003", "i128 のオーバーフローです (*)");
    }
    return r;
}
inline i128 kp_neg_i128(i128 a, kp_span sp) {
    if (a == kp_I128_MIN) {
        kp_fail(sp, "X0003", "i128 のオーバーフローです (単項 -)");
    }
    return -a;
}
inline i128 kp_shl_i128(i128 a, i64 k, kp_span sp) {
    if (k < 0 || k >= 128) {
        kp_fail(sp, "X0006", "シフト量 " + std::to_string(k) + " が範囲外です (0 <= k < 128)");
    }
    if (((a << k) >> k) != a) {
        kp_fail(sp, "X0003", "i128 のオーバーフローです (<<)");
    }
    return a << k;
}
inline i128 kp_shr_i128(i128 a, i64 k, kp_span sp) {
    if (k < 0 || k >= 128) {
        kp_fail(sp, "X0006", "シフト量 " + std::to_string(k) + " が範囲外です (0 <= k < 128)");
    }
    return a >> k;
}
