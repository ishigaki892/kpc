inline i64 kp_floor_div_i64_c(i64 a, i64 b, kp_span sp) {
    if (b == 0) {
        kp_fail(sp, "X0004", "0 で割りました (" + std::to_string(a) + " / 0)");
    }
    if (b == -1 && a == kp_INT_MIN) {
        kp_fail(sp, "X0003", "int のオーバーフローです (" + std::to_string(a) + " / -1)");
    }
    return kp_floor_div_i64(a, b);
}
inline i64 kp_ceil_div_i64_c(i64 a, i64 b, kp_span sp) {
    if (b == 0) {
        kp_fail(sp, "X0004", "0 で割りました (" + std::to_string(a) + " /^ 0)");
    }
    if (b == -1 && a == kp_INT_MIN) {
        kp_fail(sp, "X0003", "int のオーバーフローです (" + std::to_string(a) + " /^ -1)");
    }
    return kp_ceil_div_i64(a, b);
}
inline i64 kp_mod_floor_i64_c(i64 a, i64 b, kp_span sp) {
    if (b == 0) {
        kp_fail(sp, "X0004", "0 で割った余りを求めました (" + std::to_string(a) + " % 0)");
    }
    return kp_mod_floor_i64(a, b);
}
inline i128 kp_floor_div_i128_c(i128 a, i128 b, kp_span sp) {
    if (b == 0) {
        kp_fail(sp, "X0004", "0 で割りました (i128)");
    }
    if (b == -1 && a == kp_I128_MIN) {
        kp_fail(sp, "X0003", "i128 のオーバーフローです (I128_MIN / -1)");
    }
    return kp_floor_div_i128(a, b);
}
inline i128 kp_ceil_div_i128_c(i128 a, i128 b, kp_span sp) {
    if (b == 0) {
        kp_fail(sp, "X0004", "0 で割りました (i128)");
    }
    if (b == -1 && a == kp_I128_MIN) {
        kp_fail(sp, "X0003", "i128 のオーバーフローです (I128_MIN /^ -1)");
    }
    return kp_ceil_div_i128(a, b);
}
inline i128 kp_mod_floor_i128_c(i128 a, i128 b, kp_span sp) {
    if (b == 0) {
        kp_fail(sp, "X0004", "0 で割った余りを求めました (i128)");
    }
    return kp_mod_floor_i128(a, b);
}
